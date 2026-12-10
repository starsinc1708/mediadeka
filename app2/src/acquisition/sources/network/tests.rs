use super::*;

#[test]
fn accepts_only_an_exact_public_https_endpoint_shape() {
    let good = NetworkCatalogEndpoint::parse("https://catalog.example/approved.json").unwrap();
    assert_eq!(good.as_str(), "https://catalog.example/approved.json");
    for url in [
        "http://catalog.example/approved.json",
        "https://person@catalog.example/",
        "https://person:token@catalog.example/",
        "https://catalog.example/?token=hidden",
        "https://catalog.example/#anchor",
        "https://catalog.example:444/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://192.168.0.1/",
        "https://localhost/",
        "https://test.internal/",
    ] {
        assert!(NetworkCatalogEndpoint::parse(url).is_err(), "{url}");
    }
}

#[test]
fn network_discovery_does_not_fetch_with_a_cancelled_or_empty_query() {
    let endpoint = NetworkCatalogEndpoint::parse("https://catalog.example/catalog.json").unwrap();
    let stopper = AtomicBool::new(true);
    let query = TorrentSearchQuery {
        track: Some("Approved track".into()),
        ..Default::default()
    };
    assert_eq!(
        search_with(
            &http::Client::new(),
            &query,
            std::slice::from_ref(&endpoint),
            &stopper
        ),
        Err(CANCELLED.into())
    );
    stopper.store(false, Ordering::Release);
    assert_eq!(
        search_with(
            &http::Client::new(),
            &TorrentSearchQuery::default(),
            &[endpoint],
            &stopper,
        ),
        Ok(NetworkSearchResults::default())
    );
}

#[test]
fn registered_network_receipt_pins_origin_and_fails_closed_when_incomplete() {
    use crate::acquisition::sources::{
        RegisteredLocator, SourceCatalog, check_registered_receipt, install_catalog, load_catalog,
        read_registered_metainfo, registry, resolve_catalog_source, revoke_catalog,
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};

    let fixture = tempfile::tempdir().unwrap();
    let main = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let (manifest, torrent, old_pin) =
        super::super::tests::package(fixture.path(), "independent-fixture");
    let raw = std::fs::read(&manifest).unwrap();
    let mut document: Value = serde_json::from_slice(&raw).unwrap();
    document["entries"][0]["album"] = json!("Independent release");
    let manifest_bytes = serde_json::to_vec(&document).unwrap();
    let metainfo = std::fs::read(torrent).unwrap();
    let envelope = serde_json::to_vec(&json!({
        "schema": 1,
        "manifest": STANDARD.encode(&manifest_bytes),
        "metainfo": { "demo.torrent": STANDARD.encode(&metainfo) }
    }))
    .unwrap();
    let installed = install_catalog(legacy.path(), &manifest, &old_pin).unwrap();
    assert_eq!(installed.pin, old_pin);
    let unchanged = load_catalog(legacy.path(), &old_pin).unwrap();
    assert_eq!(unchanged.1, raw);
    check_registered_receipt(legacy.path(), &unchanged.0).unwrap();
    let endpoint =
        super::super::save_network_catalog(main.path(), "https://catalog.example/approved.json")
            .unwrap();
    let query = TorrentSearchQuery {
        album: Some("Independent release".into()),
        ..Default::default()
    };
    let match_at = |endpoint: &NetworkCatalogEndpoint, package: &package::NetworkPackage| {
        let catalog = &package.catalog;
        let prepared = PreparedSearch::parse(&query).unwrap();
        let hit = prepared
            .match_source(
                &catalog.entries()[0],
                catalog.digest(),
                catalog.catalog_id(),
            )
            .unwrap();
        NetworkSearchHit::from_match(endpoint, &package.digest, hit)
    };
    let package = package::NetworkPackage::read(envelope.clone()).unwrap();
    let hit = match_at(&endpoint, &package);
    let peer = package.catalog.entries()[0].peer;
    let magnet = package.catalog.entries()[0].magnet.clone().unwrap();
    let staged = package.stage_reviewed(&hit, peer).unwrap();
    let install = |staged: &package::StagedPackage| {
        registry::install_network_catalog(
            main.path(),
            &staged.dir.path().join(package::MANIFEST_FILENAME),
            &staged.pin,
            &staged.receipt,
        )
    };
    let installed = install(&staged).unwrap();
    assert_eq!(install(&staged).unwrap(), installed);
    assert_eq!(
        resolve_catalog_source(main.path(), RegisteredLocator::Magnet(&magnet))
            .unwrap()
            .unwrap()
            .pin,
        installed.pin
    );
    let (catalog, manifest) = load_catalog(main.path(), &installed.pin).unwrap();
    assert_eq!(catalog.digest(), staged.pin);
    assert_eq!(
        SourceCatalog::parse(&manifest).unwrap().digest(),
        staged.pin
    );
    let approved = catalog
        .approve(catalog.digest(), &hit.source_id, true, false)
        .unwrap();
    assert_eq!(
        read_registered_metainfo(main.path(), &installed.pin, &approved).unwrap(),
        metainfo
    );
    let decoy_url =
        super::super::save_network_catalog(main.path(), "https://other.example/approved.json")
            .unwrap();
    let package = package::NetworkPackage::read(envelope).unwrap();
    let other_hit = match_at(&decoy_url, &package);
    assert!(install(&package.stage_reviewed(&other_hit, peer).unwrap()).is_err());
    super::super::remove_network_catalog(main.path(), &endpoint).unwrap();
    check_registered_receipt(main.path(), &catalog).unwrap();

    let db = registry::connect(main.path(), false).unwrap().unwrap();
    let before: Vec<u8> = db
        .query_row(
            "SELECT receipt FROM network_catalog_receipts WHERE pin = ?1",
            [&installed.pin],
            |row| row.get(0),
        )
        .unwrap();
    let mut changed: Value = serde_json::from_slice(&before).unwrap();
    changed["snapshot_sha256"] = json!("c".repeat(64));
    let after = serde_json::to_vec(&changed).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE network_catalog_receipts SET receipt = ?2 WHERE pin = ?1",
            rusqlite::params![installed.pin, after],
        )
        .unwrap(),
        1
    );
    assert!(check_registered_receipt(main.path(), &catalog).is_err());
    assert_eq!(
        db.execute(
            "UPDATE network_catalog_receipts SET receipt = ?2 WHERE pin = ?1",
            rusqlite::params![installed.pin, before],
        )
        .unwrap(),
        1
    );
    check_registered_receipt(main.path(), &catalog).unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM network_catalog_receipts WHERE pin = ?1",
            [&installed.pin],
        )
        .unwrap(),
        1
    );
    assert!(load_catalog(main.path(), &installed.pin).is_err());
    assert!(check_registered_receipt(main.path(), &catalog).is_err());
    assert!(resolve_catalog_source(main.path(), RegisteredLocator::Magnet(&magnet)).is_err());
    revoke_catalog(main.path(), &installed.pin).unwrap();
    assert!(load_catalog(main.path(), &installed.pin).is_err());
    assert!(load_catalog(legacy.path(), &old_pin).is_ok());
}
