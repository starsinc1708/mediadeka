use std::{fs, io::ErrorKind, net::TcpListener};

use super::{
    JobStore, accept, acceptance::catalog, install_catalog, list_catalogs, load_catalog, preview,
    revoke_catalog,
};

#[test]
fn registered_catalog_is_profile_local_reusable_and_revocable() {
    let source = tempfile::tempdir().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let other_profile = tempfile::tempdir().unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    let (path, pin) = catalog(source.path(), &peer);
    let initial = preview(&path).unwrap();
    assert!(install_catalog(profile.path(), &initial, &"a".repeat(64)).is_err());

    let saved = install_catalog(profile.path(), &initial, &pin).unwrap();
    assert_eq!(saved.pin, pin);
    assert_eq!(list_catalogs(profile.path()).unwrap().len(), 1);
    assert!(list_catalogs(other_profile.path()).unwrap().is_empty());
    assert!(load_catalog(other_profile.path(), &pin).is_err());
    fs::remove_dir_all(source.path()).unwrap();
    let registered = load_catalog(profile.path(), &pin).unwrap();
    assert_eq!(registered.catalog_digest, pin);
    assert_eq!(registered.sources[0].id, "tones");
    assert!(accept(profile.path(), &registered, "tones", &pin, &[0], false).is_err());
    assert!(
        accept(
            profile.path(),
            &registered,
            "tones",
            &"a".repeat(64),
            &[0],
            true
        )
        .is_err()
    );

    revoke_catalog(profile.path(), &pin).unwrap();
    assert!(load_catalog(profile.path(), &pin).is_err());
    assert!(accept(profile.path(), &registered, "tones", &pin, &[0], true).is_err());
    assert!(list_catalogs(profile.path()).unwrap().is_empty());
    assert!(
        JobStore::open(profile.path())
            .unwrap()
            .list()
            .unwrap()
            .is_empty()
    );
    assert_eq!(peer.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn matching_legacy_receipt_upgrades_atomically_without_new_job_ids() {
    use super::{Admission, decode_hash, digest, encode_admission};

    let source = tempfile::tempdir().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    let (path, _) = catalog(source.path(), &peer);
    let mut admission = Admission {
        manifest: fs::read(path).unwrap(),
        metainfo: fs::read(source.path().join("tones.torrent")).unwrap(),
        source_id: "tones".into(),
        registered: false,
    };
    let store = JobStore::open(profile.path()).unwrap();
    let infohash = decode_hash("d72db533f818e9c6a6e689f69430d453344342d0").unwrap();
    let legacy = encode_admission(&admission).unwrap();
    let id = store
        .enqueue_approved(infohash, digest(&legacy), &[(0, 14675)], &legacy, &[])
        .unwrap()[0];
    let lease = store.claim(id).unwrap();
    admission.registered = true;
    let registered = encode_admission(&admission).unwrap();
    assert!(
        store
            .enqueue_approved(
                infohash,
                digest(&registered),
                &[(0, 14675)],
                &registered,
                &[]
            )
            .is_err()
    );
    store.pause(id).unwrap();
    drop(lease);
    let ids = store
        .enqueue_approved(
            infohash,
            digest(&registered),
            &[(0, 14675), (1, 41991)],
            &registered,
            &[],
        )
        .unwrap();
    assert_eq!(ids[0], id);
    assert_eq!(ids.len(), 2);
    assert_eq!(store.get(id).unwrap().approval_sha256, digest(&registered));
    assert!(
        store
            .enqueue_approved(infohash, digest(&legacy), &[(0, 14675)], &legacy, &[])
            .is_err()
    );
}
