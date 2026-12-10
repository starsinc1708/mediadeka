use std::{fs, net::TcpListener};

use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::*;
use crate::acquisition::sources::{install_catalog, revoke_catalog};

fn install_fixture(profile: &Path) -> (String, TcpListener) {
    let source = tempfile::tempdir().unwrap();
    let manifest = source.path().join("approved.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let data = [1_u8; 8192];
    let mut info = b"d5:filesld6:lengthi4096e4:pathl6:a.flaceed6:lengthi4096e4:pathl6:b.flaceee4:name5:Album12:piece lengthi16384e6:pieces20:".to_vec();
    info.extend_from_slice(&Sha1::digest(data));
    info.extend_from_slice(b"7:privatei1ee");
    let mut metainfo = b"d4:info".to_vec();
    metainfo.extend_from_slice(&info);
    metainfo.push(b'e');
    let document = json!({
        "schema": 1,
        "catalog_id": "artist-approved",
        "entries": [{
            "source_id": "release",
            "title": "Outskirts Bundle",
            "artist": "Ёлка",
            "album": "Échos d’été",
            "edition": "Studio Remaster",
            "year": 2020,
            "info_hash": format!("{:x}", Sha1::digest(&info)),
            "metainfo_sha256": format!("{:x}", Sha256::digest(&metainfo)),
            "metainfo_file": "recording.torrent",
            "peer": listener.local_addr().unwrap(),
            "rights": {
                "holder": "Fixture Artist",
                "reference": "fixture:approved",
                "download": true, "redistribution": true, "whole_torrent": true
            },
            "files": [
                {"title":"Deuxième", "index":1, "bytes":4096,
                 "sha256":format!("{:x}", Sha256::digest(&data[4096..]))},
                {"title":"Première", "index":0, "bytes":4096, "audio_format":"flac",
                 "sha256":format!("{:x}", Sha256::digest(&data[..4096]))}
            ]
        }]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    fs::write(&manifest, bytes).unwrap();
    fs::write(source.path().join("recording.torrent"), metainfo).unwrap();
    install_catalog(profile, &manifest, &digest).unwrap();
    (digest, listener)
}

#[test]
fn searches_verified_metadata_and_narrows_track_selectors_without_connecting() {
    let profile = tempfile::tempdir().unwrap();
    let (pin, listener) = install_fixture(profile.path());
    let mut query = TorrentSearchQuery {
        artist: Some("ЕЛКА".into()),
        album: Some("echos ete".into()),
        track: Some("premiere".into()),
        edition: Some("remast".into()),
        year: Some(2020),
    };

    let matched = search_authorized_torrents(profile.path(), &query).unwrap();
    let [hit] = matched.as_slice() else {
        panic!("expected one matched release");
    };
    assert_eq!(hit.catalog_pin, pin);
    assert_eq!(hit.source_id, "release");
    assert_eq!(hit.file_indices, [0]);
    assert_eq!(hit.track.as_deref(), Some("Première"));
    assert_eq!(hit.size_bytes, 4096);
    assert_eq!(hit.declared_formats, [Some(DeclaredAudioFormat::Flac)]);
    assert!(hit.authority.contains("fixture:approved"));

    query.track = None;
    let hits = search_authorized_torrents(profile.path(), &query).unwrap();
    assert_eq!(hits[0].file_indices, [0, 1]);
    assert_eq!(hits[0].track, None);
    assert_eq!(hits[0].size_bytes, 8192);
    assert_eq!(
        hits[0].declared_formats,
        [None, Some(DeclaredAudioFormat::Flac)]
    );
    query.year = Some(2019);
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );

    query.year = Some(2020);
    query.album = Some("Outskirts".into());
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    query.album = Some("echos".into());
    revoke_catalog(profile.path(), &pin).unwrap();
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn rejects_empty_or_invalid_queries_and_invalid_optional_release_metadata() {
    let profile = tempfile::tempdir().unwrap();
    let blank = TorrentSearchQuery {
        track: Some("  ".into()),
        ..Default::default()
    };
    assert!(
        search_authorized_torrents(profile.path(), &blank)
            .unwrap()
            .is_empty()
    );
    for query in [
        TorrentSearchQuery {
            year: Some(0),
            ..Default::default()
        },
        TorrentSearchQuery {
            artist: Some("!".into()),
            ..Default::default()
        },
        TorrentSearchQuery {
            track: Some("a".repeat(513)),
            ..Default::default()
        },
    ] {
        assert!(search_authorized_torrents(profile.path(), &query).is_err());
    }
    let mut doc: Value = json!({
        "schema": 1,
        "catalog_id": "session",
        "entries": [{
            "source_id":"release", "title":"Test", "artist":"Artist",
            "info_hash":"f".repeat(40),
            "metainfo_sha256":"a".repeat(64),
            "metainfo_file":"recording.torrent",
            "peer":"127.0.0.1:1234",
            "rights": {
                "holder":"Artist", "reference":"fixture:approved",
                "download":true, "redistribution":true, "whole_torrent":true
            },
            "files":[{"index":0,"bytes":4096,"sha256":"e".repeat(64)}]
        }]
    });
    let parse = |doc: &Value| {
        crate::acquisition::sources::SourceCatalog::parse(&serde_json::to_vec(doc).unwrap())
    };
    let legacy = parse(&doc).unwrap();
    assert!(legacy.entries()[0].album.is_none());
    doc["entries"][0]["year"] = json!(0);
    assert!(parse(&doc).is_err());
    doc["entries"][0]["year"] = json!(1999);
    doc["entries"][0]["edition"] = json!("\u{202e}");
    assert!(parse(&doc).is_err());
}

#[test]
fn legacy_album_hint_is_not_reported_as_confirmed_identity() {
    let profile = tempfile::tempdir().unwrap();
    let source_dir = tempfile::tempdir().unwrap();
    let (manifest, _, _) = crate::acquisition::sources::tests::package(source_dir.path(), "legacy");
    let bytes = fs::read(&manifest).unwrap();
    let mut source = serde_json::from_slice::<Value>(&bytes).unwrap();
    source["entries"][0]["title"] = json!("Legacy release title");
    let bytes = serde_json::to_vec(&source).unwrap();
    fs::write(&manifest, &bytes).unwrap();
    let pin = format!("{:x}", Sha256::digest(&bytes));
    install_catalog(profile.path(), &manifest, &pin).unwrap();

    let mut query = TorrentSearchQuery {
        album: Some("legacy release".into()),
        ..Default::default()
    };
    let hits = search_authorized_torrents(profile.path(), &query).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].catalog_pin, pin);
    assert_eq!(hits[0].album, None);
    assert_eq!(hits[0].title, "Legacy release title");
    query.year = Some(2020);
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn composes_bounded_ranked_results_from_all_configured_adapters() {
    struct FixtureAdapter(Vec<TorrentSearchHit>);
    impl TorrentSearchAdapter for FixtureAdapter {
        fn search(&self, _: &Path, _: &PreparedSearch) -> Result<Vec<TorrentSearchHit>, String> {
            Ok(self.0.clone())
        }
    }

    let profile = tempfile::tempdir().unwrap();
    let (pin, _) = install_fixture(profile.path());
    let query = TorrentSearchQuery {
        artist: Some("ёлка".into()),
        ..Default::default()
    };
    let mut hits = search_authorized_torrents(profile.path(), &query).unwrap();
    let hit = hits.pop().unwrap();
    let mut alternate = hit.clone();
    alternate.catalog_pin = "0".repeat(64);
    let first = FixtureAdapter(vec![hit.clone(), hit]);
    let second = FixtureAdapter(vec![alternate]);
    let results = search_adapters(profile.path(), &query, &[&first, &second]).unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().any(|hit| hit.catalog_pin == pin));
    assert_ne!(results[0].catalog_pin, results[1].catalog_pin);
}
