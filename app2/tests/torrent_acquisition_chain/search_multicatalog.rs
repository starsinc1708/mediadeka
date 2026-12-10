use std::{fs, io::ErrorKind, net::TcpListener, path::Path};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    TorrentSearchQuery, acceptance::catalog, install_catalog, preview, revoke_catalog,
    search_authorized_torrents, snapshot,
};

fn register(
    profile: &Path,
    peer: &TcpListener,
    catalog_id: &str,
    year: u16,
    edition: &str,
) -> String {
    let source = tempfile::tempdir().unwrap();
    let (path, _) = catalog(source.path(), peer);
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["catalog_id"] = json!(catalog_id);
    manifest["entries"][0]["album"] = json!("Loopback Sessions");
    manifest["entries"][0]["year"] = json!(year);
    manifest["entries"][0]["edition"] = json!(edition);
    let raw = serde_json::to_vec(&manifest).unwrap();
    fs::write(&path, &raw).unwrap();
    let pin = format!("{:x}", Sha256::digest(&raw));
    let local = preview(&path).unwrap();
    assert_eq!(install_catalog(profile, &local, &pin).unwrap().pin, pin);
    pin
}

fn witness() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

#[test]
fn discovery_combines_approved_catalogs_without_connecting_or_creating_jobs() {
    let profile = tempfile::tempdir().unwrap();
    let other_profile = tempfile::tempdir().unwrap();
    let studio_peer = witness();
    let live_peer = witness();
    let other_peer = witness();

    let studio = register(
        profile.path(),
        &studio_peer,
        "fixture-studio",
        2024,
        "Studio master",
    );
    let live = register(
        profile.path(),
        &live_peer,
        "fixture-live",
        2025,
        "Live edition",
    );
    let foreign = register(
        other_profile.path(),
        &other_peer,
        "fixture-other-profile",
        2024,
        "Studio master",
    );

    let mut query = TorrentSearchQuery {
        artist: Some("MEDIADEKA fixture".into()),
        album: Some("Loopback Sessions".into()),
        track: Some("fixture two".into()),
        year: None,
        edition: None,
    };
    let hits = search_authorized_torrents(profile.path(), &query).unwrap();
    assert_eq!(hits.len(), 2);
    let pins: Vec<_> = hits.iter().map(|hit| hit.catalog_pin.clone()).collect();
    assert!(pins.contains(&studio) && pins.contains(&live) && !pins.contains(&foreign));
    assert!(
        hits.iter()
            .all(|hit| hit.source_id == "tones" && hit.file_indices == [1])
    );
    let repeated: Vec<_> = search_authorized_torrents(profile.path(), &query)
        .unwrap()
        .into_iter()
        .map(|hit| hit.catalog_pin)
        .collect();
    assert_eq!(pins, repeated);

    query.year = Some(2024);
    query.edition = Some("Studio master".into());
    let matching = search_authorized_torrents(profile.path(), &query).unwrap();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].catalog_pin, studio);
    query.edition = Some("Live edition".into());
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );

    revoke_catalog(profile.path(), &studio).unwrap();
    query.year = None;
    query.edition = None;
    let remaining = search_authorized_torrents(profile.path(), &query).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].catalog_pin, live);
    let other = search_authorized_torrents(other_profile.path(), &query).unwrap();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].catalog_pin, foreign);

    assert!(snapshot(profile.path()).unwrap().is_empty());
    assert!(snapshot(other_profile.path()).unwrap().is_empty());
    for peer in [studio_peer, live_peer, other_peer] {
        assert_eq!(peer.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }
}
