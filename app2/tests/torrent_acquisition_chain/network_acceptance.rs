#[path = "network_acceptance/artist_index.rs"]
mod artist_index;

#[path = "network_acceptance/fixture.rs"]
mod fixture;

#[cfg(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
#[path = "network_acceptance/native.rs"]
mod native;

use std::{
    fs,
    io::ErrorKind,
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;

use crate::acquisition::{
    TorrentSearchQuery, accept_search_hit, list_catalogs, load_catalog, release_picker,
    search_authorized_torrents,
    sources::{TestNetworkClient, remove_network_catalog, save_network_catalog},
};

use self::fixture::{CatalogServer, Response, URL};
use super::{JobState, SECOND, catalog, playable, seed, snapshot, wait};

struct ReleaseFixture {
    peer: TcpListener,
    body: Vec<u8>,
    changed: Vec<u8>,
    query: TorrentSearchQuery,
}

impl ReleaseFixture {
    fn new() -> Self {
        let peer = TcpListener::bind("127.0.0.1:0").unwrap();
        peer.set_nonblocking(true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = catalog(dir.path(), &peer);
        let raw = fs::read(&path).unwrap();
        let mut manifest: Value = serde_json::from_slice(&raw).unwrap();
        manifest["entries"][0]["album"] = json!("Loopback Sessions");
        manifest["entries"][0]["year"] = json!(2024);
        manifest["entries"][0]["edition"] = json!("Fixture original");
        let metainfo = fs::read(dir.path().join("tones.torrent")).unwrap();
        let mut other_metainfo = metainfo.clone();
        let marker = b"Generated tones";
        let name = other_metainfo
            .windows(marker.len())
            .position(|value| value == marker)
            .unwrap();
        other_metainfo[name + marker.len() - 1] = b'z';
        assert!(other_metainfo.starts_with(b"d4:info") && other_metainfo.ends_with(b"e"));
        let hash = format!(
            "{:x}",
            Sha1::digest(&other_metainfo[7..other_metainfo.len() - 1])
        );
        let mut other = manifest["entries"][0].clone();
        other["source_id"] = json!("other-tones");
        other["artist"] = json!("Separate fixture artist");
        other["album"] = json!("Independent release");
        other["info_hash"] = json!(hash);
        other["magnet"] = json!(format!("magnet:?xt=urn:btih:{hash}"));
        other["metainfo_file"] = json!("other-tones.torrent");
        other["metainfo_sha256"] = json!(format!("{:x}", Sha256::digest(&other_metainfo)));
        manifest["entries"].as_array_mut().unwrap().push(other);
        let body = envelope(&manifest, &metainfo, &other_metainfo);
        manifest["entries"][0]["title"] = json!("Updated Generated tones");
        let changed = envelope(&manifest, &metainfo, &other_metainfo);
        Self {
            peer,
            body,
            changed,
            query: TorrentSearchQuery {
                artist: Some("Mediadeka fixture".into()),
                album: Some("Loopback Sessions".into()),
                track: Some("Fixture two".into()),
                edition: Some("Fixture original".into()),
                year: Some(2024),
            },
        }
    }

    fn assert_idle(&self) {
        assert_eq!(
            self.peer.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
}

fn envelope(manifest: &Value, metainfo: &[u8], other_metainfo: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": 1,
        "manifest": STANDARD.encode(serde_json::to_vec(manifest).unwrap()),
        "metainfo": {
            "tones.torrent": STANDARD.encode(metainfo),
            "other-tones.torrent": STANDARD.encode(other_metainfo),
        }
    }))
    .unwrap()
}

#[test]
#[ignore = "requires bundled libmpv to validate the authored FLAC"]
fn network_selection_reuses_separate_approval_picker_download_and_import() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let stand = ReleaseFixture::new();
    let server = CatalogServer::start(vec![stand.body.clone(), stand.body.clone()]);
    let endpoint = save_network_catalog(path, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(true);
    assert!(
        client
            .search(&stand.query, std::slice::from_ref(&endpoint), &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 0);
    stop.store(false, Ordering::SeqCst);
    let found = client
        .search(&stand.query, std::slice::from_ref(&endpoint), &stop)
        .unwrap();
    assert!(found.failures.is_empty());
    let [hit] = found.hits.as_slice() else {
        panic!("one approved fixture track should match");
    };
    assert_eq!(hit.file_indices, [1]);
    assert!(list_catalogs(path).unwrap().is_empty());
    stand.assert_idle();
    let peer = stand.peer.local_addr().unwrap();
    assert!(
        client
            .approve(path, &endpoint, hit, peer, false, &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 1);
    stop.store(true, Ordering::SeqCst);
    assert!(
        client
            .approve(path, &endpoint, hit, peer, true, &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 1);
    stop.store(false, Ordering::SeqCst);
    let saved = client
        .approve(path, &endpoint, hit, peer, true, &stop)
        .unwrap();
    assert_eq!(server.requests(), 2);
    server.finish();
    assert_ne!(saved.pin, hit.catalog_pin);
    assert!(
        list_catalogs(path)
            .unwrap()
            .iter()
            .all(|catalog| catalog.pin != hit.catalog_pin)
    );
    let approved = load_catalog(path, &saved.pin).unwrap();
    assert_eq!(approved.sources.len(), 1);
    assert_eq!(approved.sources[0].id, hit.source_id);
    assert_eq!(approved.sources[0].files.len(), 2);
    let results = search_authorized_torrents(path, &stand.query).unwrap();
    let [selected] = results.as_slice() else {
        panic!("one newly approved track should match");
    };
    assert_eq!(selected.catalog_pin, saved.pin);
    assert_eq!(selected.source_id, hit.source_id);
    let picker = release_picker(path, selected).unwrap();
    assert_eq!(picker.preview.sources[0].files.len(), 1);
    assert_eq!(picker.preview.sources[0].files[0].index, 1);
    assert!(accept_search_hit(path, selected, &[1], false).is_err());
    assert!(accept_search_hit(path, selected, &[0], true).is_err());
    assert!(!path.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();

    let seeder = seed(stand.peer, false);
    let ids = accept_search_hit(path, selected, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    wait(path, ids[0], JobState::Imported);
    seeder.join().unwrap();
    let entry = playable(path, ids[0]).unwrap();
    assert_eq!(fs::read(entry.library_file().unwrap()).unwrap(), SECOND);
    let jobs = snapshot(path).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].quality.as_ref().unwrap().codec, "flac");
}

#[test]
fn changed_catalog_snapshot_requires_new_review_before_it_can_be_saved() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let stand = ReleaseFixture::new();
    let server = CatalogServer::start_script(vec![
        Response::RejectCertificate,
        Response::Immediate(stand.body.clone()),
        Response::Immediate(stand.changed.clone()),
    ]);
    let stop = AtomicBool::new(false);
    let wrong = save_network_catalog(path, "https://other.example/catalog").unwrap();
    let mismatch = TestNetworkClient::new(&wrong, server.address, &server.root).unwrap();
    let refused = mismatch
        .search(&stand.query, std::slice::from_ref(&wrong), &stop)
        .unwrap();
    assert!(refused.hits.is_empty());
    assert_eq!(refused.failures.len(), 1);
    remove_network_catalog(path, &wrong).unwrap();
    let endpoint = save_network_catalog(path, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let found = client
        .search(&stand.query, std::slice::from_ref(&endpoint), &stop)
        .unwrap();
    assert_eq!(found.hits.len(), 1);
    let peer = stand.peer.local_addr().unwrap();
    remove_network_catalog(path, &endpoint).unwrap();
    assert!(
        client
            .approve(path, &endpoint, &found.hits[0], peer, true, &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 2);
    let endpoint = save_network_catalog(path, URL).unwrap();
    assert!(
        client
            .approve(
                path,
                &endpoint,
                &found.hits[0],
                stand.peer.local_addr().unwrap(),
                true,
                &stop,
            )
            .is_err()
    );
    assert_eq!(server.requests(), 3);
    server.finish();
    assert!(list_catalogs(path).unwrap().is_empty());
    assert!(!path.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
}

#[test]
fn active_catalog_request_cancels_without_returning_hits_or_registering() {
    use std::{sync::mpsc::channel, thread, time::Duration};

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let stand = ReleaseFixture::new();
    let (headers_sent, headers) = channel();
    let (release_body, release) = channel();
    let server = CatalogServer::start_script(vec![Response::Gated {
        bytes: stand.body.clone(),
        headers_sent,
        release,
    }]);
    let endpoint = save_network_catalog(path, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let task =
            scope.spawn(|| client.search(&stand.query, std::slice::from_ref(&endpoint), &stop));
        headers.recv_timeout(Duration::from_secs(3)).unwrap();
        stop.store(true, Ordering::SeqCst);
        release_body.send(()).unwrap();
        assert!(task.join().unwrap().is_err());
    });

    assert_eq!(server.requests(), 1);
    server.finish();
    assert!(list_catalogs(path).unwrap().is_empty());
    assert!(!path.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
}
