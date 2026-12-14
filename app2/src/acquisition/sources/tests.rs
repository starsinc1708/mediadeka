use super::*;
use serde_json::{Value, json};

fn document() -> Value {
    json!({
        "schema":1,"catalog_id":"my-demo",
        "entries":[{"source_id":"single","artist":"Вера","title":"Local piece",
        "info_hash":"f".repeat(40),"metainfo_file":"demo.torrent",
        "metainfo_sha256":format!("{:x}", Sha256::digest(b"approved metainfo")),
        "magnet":format!("magnet:?xt=urn:btih:{}", "f".repeat(40)),
        "peer":"127.0.0.1:6991", "rights":{"holder":"Composer","reference":"owner:test-flac","download":true,"redistribution":true,"whole_torrent":true},
        "files":[{"index":0,"bytes":8,"sha256":"e".repeat(64),"version":"explicit"}]}]
    })
}

fn load(doc: &Value) -> Result<SourceCatalog, String> {
    SourceCatalog::parse(&serde_json::to_vec(doc).unwrap())
}

#[test]
fn trust_is_bound_to_exact_manifest_and_separate_grants() {
    let doc = document();
    let catalog = load(&doc).unwrap();
    assert_eq!(catalog.search("веРа piece")[0].source_id, "single");
    let pin = catalog.digest().to_owned();
    let token = catalog.approve(&pin, "single", true, false).unwrap();
    assert!(catalog.approve(&pin, "single", true, true).is_err());
    assert!(token.peer().ip().is_loopback());
    assert_eq!(catalog.catalog_id(), "my-demo");
    assert_eq!(token.info_hash(), "f".repeat(40));
    assert_eq!(token.file(0).unwrap().version.as_deref(), Some("explicit"));
    assert!(token.file(1).is_none());
    assert!(catalog.approve(&pin, "single", false, false).is_err());
    assert!(catalog.approve(&pin, "absent", true, false).is_err());
    let mut changed = doc.clone();
    changed["entries"][0]["peer"] = json!("127.0.0.1:1234");
    assert!(
        load(&changed)
            .unwrap()
            .approve(&pin, "single", true, false)
            .is_err()
    );
    catalog.revoke();
    assert!(token.check_current().is_err());
    assert!(catalog.approve(&pin, "single", true, false).is_err());
    for (field, value) in [
        ("download", json!(false)),
        ("redistribution", json!(false)),
        ("whole_torrent", json!(false)),
        ("expires_unix", json!(1)),
    ] {
        let mut denied = doc.clone();
        denied["entries"][0]["rights"][field] = value;
        let c = load(&denied).unwrap();
        assert!(c.approve(c.digest(), "single", true, false).is_err());
    }
}

#[test]
fn rejects_unpinned_endpoints_and_untrusted_paths_at_parse_time() {
    let doc = document();
    for (field, value) in [
        ("peer", json!("203.0.113.1:6881")),
        ("peer", json!("example.test:6881")),
        (
            "magnet",
            json!(format!("magnet:?xt=urn:btih:{}&tr=test", "f".repeat(40))),
        ),
        ("metainfo_file", json!("../a.torrent")),
        ("metainfo_file", json!("C:\\bad.torrent")),
        ("metainfo_file", json!("NUL.torrent")),
        ("metainfo_sha256", json!("not-a-digest")),
        ("files", json!([])),
    ] {
        let mut bad = doc.clone();
        bad["entries"][0][field] = value;
        assert!(load(&bad).is_err(), "{field}");
    }
    let mut duplicate = doc.clone();
    duplicate["entries"]
        .as_array_mut()
        .unwrap()
        .push(doc["entries"][0].clone());
    assert!(load(&duplicate).is_err());
    let mut injection = doc;
    injection["entries"][0]["trackers"] = json!(["test"]);
    assert!(load(&injection).is_err());
    assert!(SourceCatalog::parse(&vec![b' '; MAX_CATALOG_BYTES + 1]).is_err());
}

#[test]
fn metainfo_is_rechecked_when_read_from_reviewed_local_directory() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("approved.json");
    let torrent = dir.path().join("demo.torrent");
    std::fs::write(&manifest, serde_json::to_vec(&document()).unwrap()).unwrap();
    std::fs::write(&torrent, b"approved metainfo").unwrap();
    let catalog =
        SourceCatalog::parse(&SourceCatalog::read_local_bytes(&manifest).unwrap()).unwrap();
    let token = catalog
        .approve(catalog.digest(), "single", true, false)
        .unwrap();
    assert_eq!(
        token.read_metainfo(&manifest).unwrap(),
        b"approved metainfo"
    );
    std::fs::write(&torrent, b"edited").unwrap();
    assert!(token.read_metainfo(&manifest).is_err());
    #[cfg(unix)]
    {
        std::fs::remove_file(&torrent).unwrap();
        std::os::unix::fs::symlink(&manifest, &torrent).unwrap();
        assert!(token.read_metainfo(&manifest).is_err());
    }
}

pub(super) fn package(
    path: &Path,
    label: &str,
) -> (std::path::PathBuf, std::path::PathBuf, String) {
    use sha1::Sha1;

    let audio = vec![3; 8192];
    let mut info = b"d6:lengthi8192e4:name9:demo.flac12:piece lengthi16384e6:pieces20:".to_vec();
    info.extend_from_slice(&Sha1::digest(&audio));
    info.extend_from_slice(b"7:privatei1ee");
    let mut torrent = b"d4:info".to_vec();
    torrent.extend_from_slice(&info);
    torrent.push(b'e');

    let mut doc = document();
    doc["catalog_id"] = json!(label);
    doc["entries"][0]["info_hash"] = json!(format!("{:x}", Sha1::digest(&info)));
    doc["entries"][0]["metainfo_sha256"] = json!(format!("{:x}", Sha256::digest(&torrent)));
    doc["entries"][0]["magnet"] = json!(format!("magnet:?xt=urn:btih:{:x}", Sha1::digest(&info)));
    doc["entries"][0]["files"][0]["bytes"] = json!(audio.len());
    doc["entries"][0]["files"][0]["sha256"] = json!(format!("{:x}", Sha256::digest(&audio)));
    let manifest = path.join("approval.json");
    let metainfo = path.join("demo.torrent");
    let bytes = serde_json::to_vec(&doc).unwrap();
    std::fs::write(&manifest, &bytes).unwrap();
    std::fs::write(&metainfo, torrent).unwrap();
    (manifest, metainfo, format!("{:x}", Sha256::digest(&bytes)))
}

#[test]
fn registered_catalog_is_durable_profile_local_and_stays_revoked() {
    let profile = tempfile::tempdir().unwrap();
    let another = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let (manifest, metainfo, pin) = package(source.path(), "Artist-originals");

    assert_eq!(list_catalogs(profile.path()).unwrap(), []);
    assert!(!profile.path().join("torrent-source-catalogs").exists());
    assert!(check_not_revoked(profile.path(), &pin).is_ok());
    assert!(check_registered(profile.path(), &pin).is_err());
    let saved = install_catalog(profile.path(), &manifest, &pin.to_ascii_uppercase()).unwrap();
    assert_eq!(saved.pin, pin);
    assert_eq!(saved.label, "Artist-originals");
    assert_eq!(
        install_catalog(profile.path(), &manifest, &pin).unwrap(),
        saved
    );
    assert_eq!(list_catalogs(another.path()).unwrap(), []);

    std::fs::remove_file(&manifest).unwrap();
    std::fs::remove_file(&metainfo).unwrap();
    let (catalog, bytes) = load_catalog(profile.path(), &pin).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(bytes)), pin);
    let approved = catalog.approve(&pin, "single", true, false).unwrap();
    assert!(read_registered_metainfo(profile.path(), &pin, &approved).is_ok());
    assert_eq!(list_catalogs(profile.path()).unwrap(), [saved]);
    assert!(check_registered(profile.path(), &pin).is_ok());

    revoke_catalog(profile.path(), &pin).unwrap();
    revoke_catalog(profile.path(), &pin).unwrap();
    assert_eq!(list_catalogs(profile.path()).unwrap(), []);
    assert!(load_catalog(profile.path(), &pin).is_err());
    assert!(read_registered_metainfo(profile.path(), &pin, &approved).is_err());
    assert!(check_registered(profile.path(), &pin).is_err());
    assert!(check_not_revoked(profile.path(), &pin).is_err());
    let (manifest, _, same_pin) = package(source.path(), "Artist-originals");
    assert_eq!(pin, same_pin);
    assert!(install_catalog(profile.path(), &manifest, &same_pin).is_err());
}

#[test]
fn catalog_registry_refuses_modified_bytes_and_limits_active_packages() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let (manifest, metainfo, pin) = package(source.path(), "first");
    assert!(install_catalog(profile.path(), &manifest, &"0".repeat(64)).is_err());
    std::fs::write(metainfo, b"wrong bytes").unwrap();
    assert!(install_catalog(profile.path(), &manifest, &pin).is_err());
    assert_eq!(list_catalogs(profile.path()).unwrap(), []);

    let mut pins = Vec::new();
    for i in 0..8 {
        let (manifest, _, pin) = package(source.path(), &format!("package-{i}"));
        install_catalog(profile.path(), &manifest, &pin).unwrap();
        pins.push(pin);
    }
    let (manifest, _, overflow_pin) = package(source.path(), "extra");
    assert!(install_catalog(profile.path(), &manifest, &overflow_pin).is_err());
    revoke_catalog(profile.path(), &pins[0]).unwrap();
    install_catalog(profile.path(), &manifest, &overflow_pin).unwrap();
    assert_eq!(list_catalogs(profile.path()).unwrap().len(), 8);
}

#[test]
fn locator_finds_only_unambiguous_active_catalogs_without_network() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let (manifest, metainfo, pin) = package(source.path(), "first");
    let by_file = RegisteredLocator::TorrentFile(&metainfo);
    assert_eq!(
        resolve_catalog_source(profile.path(), by_file).unwrap(),
        None
    );
    install_catalog(profile.path(), &manifest, &pin).unwrap();
    let match0 = resolve_catalog_source(profile.path(), by_file)
        .unwrap()
        .unwrap();
    assert_eq!(match0.pin, pin);
    assert_eq!(match0.source_id, "single");

    let (catalog, _) = load_catalog(profile.path(), &pin).unwrap();
    let magnet = format!("magnet:?xt=urn:btih:{}", catalog.entries()[0].info_hash);
    let by_magnet = RegisteredLocator::Magnet(&magnet);
    assert_eq!(
        resolve_catalog_source(profile.path(), by_magnet).unwrap(),
        Some(match0.clone())
    );
    let extra =
        format!("{magnet}&dn=Display+title&tr=http%3A%2F%2F127.0.0.1%3A9&x.pe=127.0.0.1%3A9");
    assert_eq!(
        resolve_catalog_source(profile.path(), RegisteredLocator::Magnet(&extra)).unwrap(),
        Some(match0)
    );
    let ambiguous = format!("{magnet}&xt=urn:btih:{}", "a".repeat(40));
    assert!(resolve_catalog_source(profile.path(), RegisteredLocator::Magnet(&ambiguous)).is_err());

    let (another_manifest, _, another_pin) = package(source.path(), "second");
    install_catalog(profile.path(), &another_manifest, &another_pin).unwrap();
    assert!(resolve_catalog_source(profile.path(), by_file).is_err());
    assert!(resolve_catalog_source(profile.path(), by_magnet).is_err());
    revoke_catalog(profile.path(), &pin).unwrap();
    assert_eq!(
        resolve_catalog_source(profile.path(), by_magnet)
            .unwrap()
            .unwrap()
            .pin,
        another_pin,
    );
    revoke_catalog(profile.path(), &another_pin).unwrap();
    assert_eq!(
        resolve_catalog_source(profile.path(), by_file).unwrap(),
        None
    );
}
