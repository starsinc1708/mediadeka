use std::{fs, sync::atomic::AtomicBool};

use crate::{
    music::likes::LikeIdentity,
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    storage::{Store, test_support},
};

#[test]
fn historical_v75_collection_survives_upgrade_and_rollback_copy() {
    const PRE_WAVE_SCHEMA: usize = 75;
    let temp = tempfile::tempdir().unwrap();
    let live = temp.path().join("live");
    let rollback = temp.path().join("pre-wave");
    let media = temp.path().join("media");
    for dir in [&live, &rollback, &media] {
        fs::create_dir(dir).unwrap();
    }
    let file = media.canonicalize().unwrap().join("original.wav");
    super::fixture::write_wave(&file, 42, "Historical title");
    let legacy = Store::versioned_fixture(&live, PRE_WAVE_SCHEMA).unwrap();
    let db = legacy.connect().unwrap();
    db.execute(
        "INSERT OR REPLACE INTO startup(id,kind) VALUES(1,'guest')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO local_playlist(name) VALUES('Historical collection')",
        [],
    )
    .unwrap();
    let id = db.last_insert_rowid();
    db.execute(
        "INSERT INTO local_playlist_folder(playlist_id,path) VALUES(?1,?2)",
        rusqlite::params![id, file.parent().unwrap().to_str().unwrap()],
    )
    .unwrap();
    db.execute("INSERT INTO local_playlist_track(playlist_id,ordinal,path,title,artist,album,duration,added)
        VALUES(?1,0,?2,'Historical title','QA','QA',1,'2026-01-01')",rusqlite::params![id,file.to_str().unwrap()]).unwrap();
    drop(db);
    let cancel = AtomicBool::new(false);
    let key = PlaylistKey::Local(id);
    let track = legacy.local_playlist(id).unwrap().unwrap().tracks.remove(0);
    legacy
        .set_local_like(
            &LikeIdentity::from_track(&key, &track).unwrap(),
            &track,
            true,
            &cancel,
        )
        .unwrap();
    legacy
        .record_history(&key, &track, SoundSource::LocalFile)
        .unwrap();
    drop(legacy);
    test_support::copy_database(&live, &rollback);
    let upgraded = Store::open(&live).unwrap();
    let db = upgraded.connect().unwrap();
    assert!(super::super::schema_version(&db).unwrap() > PRE_WAVE_SCHEMA);
    let tracks = upgraded.local_playlist(id).unwrap().unwrap().tracks;
    let likes = upgraded.local_liked_tracks().unwrap();
    let history = upgraded.listening_history().unwrap();
    assert_eq!((tracks.len(), likes.len(), history.len()), (1, 1, 1));
    for evidence in [&tracks[0], &likes[0], &history[0].track] {
        assert_eq!(evidence.title, track.title);
        assert!(matches!(&evidence.media, Some(Media::File(path)) if *path==file));
    }
    assert!(upgraded.accounts().unwrap().is_empty());
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    let saved = rusqlite::Connection::open_with_flags(
        rollback.join("mediadeka.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        super::super::schema_version(&saved).unwrap(),
        PRE_WAVE_SCHEMA
    );
    for table in [
        "local_playlist_track",
        "liked_local_record",
        "listening_history",
    ] {
        assert_eq!(
            saved
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
    assert_eq!(
        saved
            .query_row("SELECT title FROM local_playlist_track", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        track.title
    );
}
