#[path = "network_acceptance/fixture.rs"]
mod fixture;

use std::{
    fs,
    io::ErrorKind,
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::acquisition::{
    TorrentSearchQuery, accept_search_hit, list_catalogs, release_picker,
    search_authorized_torrents,
    sources::{TestNetworkClient, remove_network_catalog, save_network_catalog},
};

use self::fixture::{CatalogServer, URL};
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
        let body = envelope(&manifest, &metainfo);
        manifest["entries"][0]["title"] = json!("Updated Generated tones");
        let changed = envelope(&manifest, &metainfo);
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

fn envelope(manifest: &Value, metainfo: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": 1,
        "manifest": STANDARD.encode(serde_json::to_vec(manifest).unwrap()),
        "metainfo": { "tones.torrent": STANDARD.encode(metainfo) }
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
    let server = CatalogServer::start(vec![stand.body.clone(), stand.changed.clone()]);
    let endpoint = save_network_catalog(path, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(false);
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
    assert_eq!(server.requests(), 1);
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
    assert_eq!(server.requests(), 2);
    server.finish();
    assert!(list_catalogs(path).unwrap().is_empty());
    assert!(!path.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
}
