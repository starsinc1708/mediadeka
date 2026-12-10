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
        backend: super::TransferBackend::LegacyLoopback,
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

#[test]
fn revoked_saved_catalog_blocks_replay_before_indexing_and_keeps_imported_originals() {
    use std::io::Write;

    use super::{
        Action, Admission, JobState, command, decode_hash, digest, drain, encode_admission,
    };

    let source = tempfile::tempdir().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let directory = profile.path().canonicalize().unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    let (path, pin) = catalog(source.path(), &peer);
    install_catalog(&directory, &preview(&path).unwrap(), &pin).unwrap();
    let packet = encode_admission(&Admission {
        manifest: fs::read(path).unwrap(),
        metainfo: fs::read(source.path().join("tones.torrent")).unwrap(),
        source_id: "tones".into(),
        registered: true,
        backend: super::TransferBackend::LegacyLoopback,
    })
    .unwrap();
    let first = include_bytes!("one.flac");
    let second = include_bytes!("two.flac");
    let db = crate::storage::Store::open(&directory).unwrap();
    let user_file = directory.join("user.flac");
    fs::write(&user_file, first).unwrap();
    let user = db
        .create_local_playlist("Existing", std::slice::from_ref(&user_file))
        .unwrap();
    let before = db.local_playlist_snapshot(user).unwrap().unwrap();
    let store = JobStore::open(&directory).unwrap();
    let ids = store
        .enqueue_approved(
            decode_hash("d72db533f818e9c6a6e689f69430d453344342d0").unwrap(),
            digest(&packet),
            &[(0, first.len() as u64), (1, second.len() as u64)],
            &packet,
            &[],
        )
        .unwrap();

    let publish = |id, bytes: &[u8]| {
        let mut lease = store.claim(id).unwrap();
        lease.data.write_all(bytes).unwrap();
        store.verifying(&lease).unwrap();
        store
            .publish_verified(&lease, &digest(bytes), "flac", b"fixture-quality")
            .unwrap()
    };
    let imported = publish(ids[0], first);
    super::finish_import(&directory, &store, &store.get(ids[0]).unwrap()).unwrap();
    let pending = publish(ids[1], second);
    revoke_catalog(&directory, &pin).unwrap();

    drain(&directory);
    assert_eq!(store.get(ids[1]).unwrap().state, JobState::Failed);
    assert!(command(&directory, ids[1], Action::Resume).is_err());
    drain(&directory);
    assert_eq!(store.get(ids[1]).unwrap().state, JobState::Failed);
    assert!(db.acquired_playlist_track(&pending).unwrap().is_none());
    assert_eq!(fs::read(&pending).unwrap(), second);
    assert!(db.acquired_playlist_track(&imported).unwrap().is_some());
    assert!(super::playable(&directory, ids[0]).unwrap().is_playable());
    assert_eq!(fs::read(&imported).unwrap(), first);
    let after = db.local_playlist_snapshot(user).unwrap().unwrap();
    assert_eq!(
        (after.playlist, after.revision),
        (before.playlist, before.revision)
    );
    assert_eq!(fs::read(&user_file).unwrap(), first);
    assert_eq!(peer.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}
