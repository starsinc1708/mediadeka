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
