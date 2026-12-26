use super::*;

#[test]
fn upgrade_preserves_unverified_files_and_rolls_back_all_four_steps() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = Store::versioned_fixture(dir.path(), 80).unwrap();
    let db = legacy.connect().unwrap();
    db.execute_batch(
        "WITH RECURSIVE ids(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM ids WHERE i<513)
         INSERT INTO native_file(path,fingerprint,stamp,available)
         SELECT 'file'||i,'hash'||i,'stamp',1 FROM ids;
         CREATE TABLE library_section_cache(dummy TEXT);",
    )
    .unwrap();
    drop(db);
    assert!(Store::open(dir.path()).is_err());
    let db = legacy.connect().unwrap();
    assert_eq!(super::super::schema_version(&db).unwrap(), 80);
    db.execute_batch("DROP TABLE library_section_cache;")
        .unwrap();
    drop(db);
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        let db = store.connect().unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(DISTINCT track_id) FROM library_file_binding WHERE verified=0",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            513
        );
        let violations: i64 = db
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(violations, 0);
    }
}

#[test]
fn verified_binding_is_scoped_to_stamp_version_and_online_membership() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let path = dir.path().join("probe");
    std::fs::write(&path, b"storage fixture").unwrap();
    let stamp = native_inventory::stamp::path(&path).unwrap().0;
    let mut db = store.connect().unwrap();
    let tx = db.transaction().unwrap();
    tx.execute_batch(
        "INSERT INTO local_playlist(name) VALUES('sample');
         INSERT INTO local_playlist_folder VALUES(1,'root');
         INSERT INTO native_inventory_root(playlist_id,volume,online) VALUES(1,'test',1);",
    )
    .unwrap();
    tx.execute(
        "INSERT INTO native_file(path,fingerprint,stamp,available) VALUES(?1,'hash',?2,1)",
        params![path.to_str().unwrap(), stamp],
    )
    .unwrap();
    tx.execute_batch(
        "INSERT INTO native_file(path,fingerprint,stamp,available)
         VALUES('copy','hash','copy',1),('live','live','live',1);
         INSERT INTO native_file_member SELECT 1,file_id,0 FROM native_file;
         INSERT INTO local_playlist_track(playlist_id,ordinal,path,title,artist,added)
         SELECT 1,file_id-1,path,'Title','Artist','' FROM native_file;",
    )
    .unwrap();
    let mut tags = NativeTrackMetadata {
        recording_mbid: Some("11111111-2222-3333-4444-777777777777".into()),
        release_mbid: Some("11111111-2222-3333-4444-555555555555".into()),
        disc_number: Some(1),
        track_number: Some(2),
        title: Some("Track".into()),
        ..Default::default()
    };
    assert!(bind_verified(&tx, 1, "stale", Some(&tags)).is_err());
    let id = bind_verified(&tx, 1, &stamp, Some(&tags)).unwrap();
    assert_eq!(bind_verified(&tx, 1, &stamp, Some(&tags)).unwrap(), id);
    tags.release_mbid = Some("11111111-2222-3333-4444-666666666666".into());
    assert_eq!(bind_verified(&tx, 2, "copy", Some(&tags)).unwrap(), id);
    let editions: i64 = tx
        .query_row(
            "SELECT count(DISTINCT release_mbid) FROM library_release_slot WHERE track_id=?1",
            [id.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(editions, 2);
    tags.title = Some("Track (Live)".into());
    assert_ne!(bind_verified(&tx, 3, "live", Some(&tags)).unwrap(), id);
    tx.commit().unwrap();
    assert_eq!(store.verified_file(1, id).unwrap(), Some(path.clone()));
    store.native_root_offline(1).unwrap();
    assert!(store.verified_file(1, id).unwrap().is_none());
    db.execute("UPDATE native_inventory_root SET online=1", [])
        .unwrap();
    std::fs::write(path, b"replaced").unwrap();
    assert!(store.verified_file(1, id).unwrap().is_none());
}
