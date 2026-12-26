use std::{fs, path::Path};

use super::*;
use crate::storage::{CacheScope, DATABASE, MIGRATIONS, Snapshot, Startup};

fn manifest_fixture() -> (tempfile::TempDir, Store, PathBuf) {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    store.connect().unwrap().execute(
        "INSERT INTO download_job(job_id,dedupe_key,attempt_id,generation,revision,state,payload)
         VALUES ('abc','key',1,1,3,'importing','{}')",[]
    ).unwrap();
    let root = profile.path().join("downloads/abc/1");
    fs::create_dir_all(&root).unwrap();
    (profile, store, root)
}

#[test]
fn import_manifest_rejects_escape_cancellation_and_stale_attempt_and_records_invalid_audio() {
    use crate::storage::import_receipt::ManifestItem;
    let (_profile, store, root) = manifest_fixture();
    let run = |path: &str, cancel: bool| {
        store.import_manifest_generation(
            "abc",
            1,
            1,
            1,
            &root,
            &[ManifestItem {
                slot: 1,
                relative_path: path.into(),
                bytes: 20,
                sha256: None,
            }],
            &AtomicBool::new(cancel),
        )
    };
    fs::write(
        root.join("bad.mp3"),
        [b"ID3\x04".as_slice(), &[0; 16]].concat(),
    )
    .unwrap();
    assert!(run("../bad.mp3", false).is_err());
    assert!(matches!(
        run("bad.mp3", true),
        Err(StoreError::ImportCancelled)
    ));
    let db = store.connect().unwrap();
    db.execute("UPDATE download_job SET attempt_id=2", [])
        .unwrap();
    assert!(run("bad.mp3", false).is_err());
    assert!(store.import_receipts("abc", 1).unwrap().is_empty());
    db.execute("UPDATE download_job SET attempt_id=1", [])
        .unwrap();
    let invalid = run("bad.mp3", false).unwrap();
    assert_eq!(invalid.len(), 1);
    assert!(!invalid[0].verified());
    assert!(invalid[0].file_id.is_none());
    assert!(run("other.mp3", false).is_err());
    assert!(store.local_library_tracks().unwrap().is_empty());
}

#[test]
#[ignore = "requires bundled libmpv"]
fn import_manifest_decodes_exact_files_rolls_back_replays_and_revalidates() {
    use crate::storage::import_receipt::ManifestItem;
    let (profile, store, root) = manifest_fixture();
    let wave = root.join("one.wav");
    write_wave(&wave);
    write_wave(&root.join("unrelated.wav"));
    let items = ["missing.wav", "one.wav"].map(|name| ManifestItem {
        slot: if name == "one.wav" { 1 } else { 2 },
        relative_path: name.into(),
        bytes: wave.metadata().unwrap().len(),
        sha256: None,
    });
    let stop = AtomicBool::new(false);
    let run = || store.import_manifest_generation("abc", 1, 1, 1, &root, &items, &stop);
    let db = store.connect().unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_last BEFORE INSERT ON import_receipt WHEN NEW.slot=2
        BEGIN SELECT RAISE(ABORT,'rollback'); END;",
    )
    .unwrap();
    assert!(run().is_err());
    assert!(store.import_receipts("abc", 1).unwrap().is_empty());
    assert!(store.local_library_tracks().unwrap().is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM native_file", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER reject_last").unwrap();
    let receipt = run().unwrap();
    assert_eq!(receipt.len(), 2);
    assert_eq!(receipt[0].slot, 1);
    assert!(receipt[0].verify_bytes(&stop));
    assert!(!receipt[1].verified());
    assert_eq!(run().unwrap()[0].file_id, receipt[0].file_id);
    assert_eq!(store.local_library_tracks().unwrap().len(), 1);
    assert!(store.connected_local_folders().unwrap().is_empty());
    let reopened = Store::open(profile.path()).unwrap();
    let persisted = reopened.import_receipts("abc", 1).unwrap();
    assert_eq!(persisted[0].track_id, receipt[0].track_id);
    write_wave(&root.join("missing.wav"));
    db.execute_batch(
        "CREATE TRIGGER keep_verified BEFORE DELETE ON import_receipt WHEN OLD.slot=1
         BEGIN SELECT RAISE(ABORT,'verified slot rewritten'); END;
         CREATE TRIGGER retry_abort BEFORE INSERT ON import_receipt WHEN NEW.slot=2
         BEGIN SELECT RAISE(ABORT,'rollback retry'); END;",
    )
    .unwrap();
    assert!(run().is_err());
    assert_eq!(store.import_receipts("abc", 1).unwrap(), persisted);
    assert_eq!(store.local_library_tracks().unwrap().len(), 1);
    db.execute_batch("DROP TRIGGER retry_abort").unwrap();
    let repaired = run().unwrap();
    assert_eq!(repaired[0], persisted[0]);
    assert_eq!(repaired.len(), 2);
    assert!(repaired.iter().all(|r| r.verify_bytes(&stop)));
    assert_eq!(store.local_library_tracks().unwrap().len(), 2);
    let roots: i64 = db
        .query_row("SELECT count(*) FROM local_playlist_folder", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(roots, 1);
    fs::write(wave, b"replacement").unwrap();
    assert!(!persisted[0].verify_bytes(&stop));
    assert!(!reopened.import_receipts("abc", 1).unwrap()[0].verified());
    assert!(run().is_err());
}

#[test]
#[ignore = "requires bundled libmpv"]
fn import_manifest_failed_then_retry_rejects_late_generation() {
    use crate::storage::import_receipt::ManifestItem;
    let (_profile, store, root) = manifest_fixture();
    let ready = root.join("staged.wav");
    write_wave(&ready);
    let items = [ManifestItem {
        slot: 1,
        relative_path: "ready.wav".into(),
        bytes: ready.metadata().unwrap().len(),
        sha256: None,
    }];
    let stop = AtomicBool::new(false);
    let run = |generation| {
        store.import_manifest_generation("abc", 1, 1, generation, &root, &items, &stop)
    };
    let failed = run(1).unwrap();
    assert_eq!(failed[0].reason.as_deref(), Some("unavailable"));
    fs::rename(ready, root.join("ready.wav")).unwrap();
    let db = store.connect().unwrap();
    db.execute("UPDATE download_job SET generation=2", [])
        .unwrap();
    assert!(run(1).is_err());
    assert_eq!(store.import_receipts("abc", 1).unwrap(), failed);
    let completed = run(2).unwrap();
    assert!(completed[0].verify_bytes(&stop));
    assert!(run(1).is_err());
    assert_eq!(store.import_receipts("abc", 1).unwrap(), completed);
    assert_eq!(store.local_library_tracks().unwrap().len(), 1);
}

#[test]
fn removing_local_track_checks_duplicate_occurrence_and_persists_revision() {
    let directory = tempfile::tempdir().unwrap();
    let version = MIGRATIONS
        .iter()
        .position(|migration| migration.contains(&LOCAL_PLAYLIST_REVISION_MIGRATION))
        .unwrap();
    let old = Store::versioned_fixture(directory.path(), version).unwrap();
    let connection = old.connect().unwrap();
    connection
        .execute(
            "INSERT INTO local_playlist (id, name) VALUES (42, 'Playlist')",
            [],
        )
        .unwrap();
    for (ordinal, path, title) in [
        (4, "first.wav", "First"),
        (6, "second.wav", "Second"),
        (10, "first.wav", "First reprise"),
    ] {
        connection.execute(
            "INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, added)
             VALUES (42, ?1, ?2, ?3, '', '2026-11-26')",
            params![ordinal, path, title],
        ).unwrap();
    }
    drop(connection);
    let current = Store::open(directory.path()).unwrap();
    assert_eq!(
        current
            .local_playlist_snapshot(42)
            .unwrap()
            .unwrap()
            .revision,
        None
    );
    assert!(
        current
            .remove_local_playlist_track(42, 1, "first.wav", None)
            .unwrap()
            .is_none()
    );
    let removed = current
        .remove_local_playlist_track(42, 2, "first.wav", None)
        .unwrap()
        .unwrap();
    assert_eq!(removed.snapshot.revision, Some(1));
    assert!(removed.unlisted_file.is_none());
    assert_eq!(
        removed
            .snapshot
            .playlist
            .tracks
            .iter()
            .map(|track| track.title.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    assert!(
        current
            .remove_local_playlist_track(42, 0, "first.wav", None)
            .unwrap()
            .is_none()
    );

    let reopened = Store::open(directory.path()).unwrap();
    let before = reopened.local_playlist_snapshot(42).unwrap().unwrap();
    assert_eq!(before.revision, Some(1));
    assert_eq!(before.playlist, removed.snapshot.playlist);
    let second = reopened
        .remove_local_playlist_track(42, 0, "first.wav", Some(1))
        .unwrap()
        .unwrap();
    assert_eq!(second.snapshot.revision, Some(2));
    assert_eq!(second.snapshot.playlist.tracks[0].title, "Second");
    assert_eq!(second.unlisted_file.as_deref(), Some("first.wav"));
}

pub(super) fn write_wave(path: &Path) {
    // One real second of 8 kHz, 16-bit PCM with an INFO title and artist.
    let sample_bytes = 16_000u32;
    let list = b"INFOINAM\x06\0\0\0Tones\0IART\x06\0\0\0Synth\0";
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + sample_bytes + 8 + list.len() as u32).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(8000u32.to_le_bytes());
    wave.extend(16000u32.to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(sample_bytes.to_le_bytes());
    wave.extend((0..8000).flat_map(|sample| {
        let frame: i16 = if sample % 20 < 10 { 1000 } else { -1000 };
        frame.to_le_bytes()
    }));
    wave.extend(b"LIST");
    wave.extend((list.len() as u32).to_le_bytes());
    wave.extend(list);
    fs::write(path, wave).unwrap();
}

#[test]
fn m3u8_keeps_distinct_local_paths_with_leading_spaces() {
    let directory = tempfile::tempdir().unwrap();
    let names = [" Intro.wav", "Intro.wav"];
    let paths = names.map(|name| directory.path().join(name));
    for path in &paths {
        write_wave(path);
    }
    let input = directory.path().join("input.m3u8");
    fs::write(
        &input,
        "\u{feff}#EXTM3U\r\n \t#EXTINF:12,Intro\r\n Intro.wav\r\n   \r\nIntro.wav\r\n",
    )
    .unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let id = store.create_local_playlist("Original", &[input]).unwrap();
    let playlist = store.local_playlist(id).unwrap().unwrap();
    let expected = paths.map(|path| {
        Some(Media::File(
            imports::display_path(&fs::canonicalize(path).unwrap()).into_owned(),
        ))
    });
    let media = |playlist: &Playlist| {
        playlist
            .tracks
            .iter()
            .map(|t| t.media.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(media(&playlist), expected);
    let output = directory.path().join("export.m3u8");
    Store::write_m3u8(&playlist, &output).unwrap();
    let id = store.create_local_playlist("Copy", &[output]).unwrap();
    assert_eq!(media(&store.local_playlist(id).unwrap().unwrap()), expected);
}

#[test]
fn m3u8_round_trip_preserves_order_duplicates_and_offline_metadata_after_move() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("source");
    let lists = original.join("Списки");
    let music = original.join("Музыка");
    fs::create_dir_all(&lists).unwrap();
    fs::create_dir_all(&music).unwrap();
    write_wave(&lists.join("#Голос.wav"));
    let offline = music.join("Пропал.wav");
    write_wave(&offline);

    let source = lists.join("input.m3u");
    fs::write(
        &source,
        "#EXTM3U\n./#Голос.wav\n../Музыка/Пропал.wav\n./#Голос.wav\n../Музыка/Пропал.wav\n",
    )
    .unwrap();
    let store = Store::open(temp.path().join("profile")).unwrap();
    let id = store.create_local_playlist("Мой микс", &[source]).unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE local_playlist_track SET title = ?2, album = ?3
             WHERE playlist_id = ?1 AND ordinal = 1",
            params![id, " Прежнее,\nназвание ", "Альбом"],
        )
        .unwrap();
    let snapshot = store.local_playlist(id).unwrap().unwrap();
    assert_eq!(snapshot.tracks[1].artist, "Synth");
    fs::remove_file(offline).unwrap();

    let destination = lists.join("Экспорт.m3u8");
    fs::write(&destination, "previous export").unwrap();
    Store::write_m3u8(&snapshot, &destination).unwrap();
    let exported = fs::read_to_string(&destination).unwrap();
    assert!(exported.starts_with("#EXTM3U\n"));
    assert_eq!(
        exported
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>(),
        [
            "./#Голос.wav",
            "../Музыка/Пропал.wav",
            "./#Голос.wav",
            "../Музыка/Пропал.wav",
        ]
    );

    let moved = temp.path().join("moved");
    fs::rename(original, &moved).unwrap();
    let imported = Store::open(temp.path().join("other-profile")).unwrap();
    let id = imported
        .create_local_playlist("Экспорт", &[moved.join("Списки/Экспорт.m3u8")])
        .unwrap();
    let round_trip = imported.local_playlist(id).unwrap().unwrap();
    assert_eq!(round_trip.tracks.len(), snapshot.tracks.len());
    let moved = fs::canonicalize(moved).unwrap();
    let moved = imports::display_path(&moved);
    for (index, (actual, expected)) in round_trip.tracks.iter().zip(snapshot.tracks).enumerate() {
        let path = if index % 2 == 0 {
            moved.join("Списки").join("#Голос.wav")
        } else {
            moved.join("Музыка").join("Пропал.wav")
        };
        assert_eq!(path.is_file(), index % 2 == 0);
        assert_eq!(actual.media, Some(Media::File(path)));
        assert_eq!(actual.title, expected.title);
        assert_eq!(actual.artist, expected.artist);
        assert_eq!(actual.album, expected.album);
        assert_eq!(actual.duration, expected.duration);
    }
}

#[test]
fn m3u8_export_with_unrepresentable_path_preserves_existing_destination() {
    let temp = tempfile::tempdir().unwrap();
    let track = temp.path().join("first.wav");
    write_wave(&track);
    let store = Store::open(temp.path().join("profile")).unwrap();
    let id = store.create_local_playlist("Tracks", &[track]).unwrap();
    let mut snapshot = store.local_playlist(id).unwrap().unwrap();
    let mut invalid_track = snapshot.tracks[0].clone();
    let invalid_path = if cfg!(windows) {
        let absolute = fs::canonicalize(temp.path()).unwrap();
        let base = imports::display_path(&absolute);
        let drive = if base
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("C:")
        {
            "D"
        } else {
            "C"
        };
        PathBuf::from(format!(r"{drive}:\unavailable.wav"))
    } else {
        PathBuf::from("relative.wav")
    };
    invalid_track.media = Some(Media::File(invalid_path));
    snapshot.tracks.push(invalid_track);
    let destination = temp.path().join("existing.m3u8");
    fs::write(&destination, "previous export").unwrap();
    let before = fs::read_dir(temp.path()).unwrap().count();
    assert!(matches!(
        Store::write_m3u8(&snapshot, &destination),
        Err(StoreError::PlaylistInput(_))
    ));
    assert_eq!(fs::read_to_string(destination).unwrap(), "previous export");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), before);
}

#[test]
fn current_profile_migrates_with_home_cache_and_guest_route_intact() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = Connection::open(directory.path().join(DATABASE)).unwrap();
    for migration in MIGRATIONS[..4].iter().flat_map(|version| *version) {
        legacy.execute_batch(migration).unwrap();
    }
    legacy
        .execute("INSERT INTO startup (id, kind) VALUES (1, 'guest')", [])
        .unwrap();
    legacy
        .execute(
            r#"INSERT INTO home_cache VALUES ('guest', 'youtube-music', '', 1, '{"title":"Guest","items":[]}')"#,
            [],
        )
        .unwrap();
    legacy.pragma_update(None, "user_version", 4).unwrap();
    drop(legacy);

    let store = Store::open(directory.path()).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Guest));
    let Snapshot {
        home,
        received_at_ms,
    } = store.cache(CacheScope::Guest).unwrap().unwrap();
    assert_eq!(home.title, "Guest");
    assert_eq!(received_at_ms, 1);
    let id = store.create_local_playlist("Empty", &[]).unwrap();
    assert!(store.local_playlist(id).unwrap().unwrap().tracks.is_empty());
}

#[test]
fn local_playlists_read_committed_rows_while_another_connection_writes() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let id = store.create_local_playlist("Saved", &[]).unwrap();
    let mut connection = store.connect().unwrap();
    let writer = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    writer
        .execute(
            "UPDATE local_playlist SET name = 'Uncommitted' WHERE id = ?1",
            [id],
        )
        .unwrap();

    let reader = Store::open(directory.path()).unwrap();
    assert_eq!(reader.local_playlists().unwrap()[0].name, "Saved");
    assert_eq!(reader.local_playlist(id).unwrap().unwrap().name, "Saved");

    writer.commit().unwrap();
    assert_eq!(
        reader.local_playlist(id).unwrap().unwrap().name,
        "Uncommitted"
    );
}

#[test]
fn large_local_playlist_survives_restart_with_order_and_duplicate_occurrences() {
    let directory = tempfile::tempdir().unwrap();
    let track = directory.path().join("Музыка.wav");
    write_wave(&track);
    let list = directory.path().join("Mix.m3u8");
    fs::write(
        &list,
        format!(
            "\u{feff}#EXTM3U\nМузыка.wav\n#EXTINF:12,Off-line track\nmissing.wav\n{}",
            "Музыка.wav\n".repeat(9998)
        ),
    )
    .unwrap();
    let store = Store::open(directory.path()).unwrap();
    let id = store.create_local_playlist(" Mix ", &[list]).unwrap();
    assert!(store.rename_local_playlist(id, "Reopened").unwrap());
    drop(store);

    let store = Store::open(directory.path()).unwrap();
    assert_eq!(
        store.local_playlists().unwrap(),
        [LocalPlaylistSummary {
            id,
            name: "Reopened".into(),
            track_count: 10_000,
            added: Some(chrono::Utc::now().format("%Y-%m-%d").to_string()),
            has_files: true,
        }]
    );
    let playlist = store.local_playlist(id).unwrap().unwrap();
    let a = &playlist.tracks[0];
    let b = &playlist.tracks[1];
    assert_eq!(
        store.local_library_tracks().unwrap(),
        [(id, a.clone()), (id, b.clone())]
    );
    assert_eq!(a.title, "Tones");
    assert_eq!(a.artist, "Synth");
    assert_eq!(a.duration, Some(1));
    assert_eq!(a, &playlist.tracks[9999]);
    assert_eq!(b.title, "Off-line track");
    assert_eq!(b.duration, Some(12));
    let Some(Media::File(path)) = &b.media else {
        panic!("expected a local path for the missing track");
    };
    assert!(path.is_absolute() && path.ends_with("missing.wav"));
    assert_eq!(
        path.parent().unwrap().canonicalize().unwrap(),
        directory.path().canonicalize().unwrap()
    );
    store
        .set_track_favorite(FavoriteScope::Local, &a.id, true, &AtomicBool::new(false))
        .unwrap();
    let second = store.create_local_playlist("Another", &[track]).unwrap();
    assert_eq!(
        store.local_playlist(second).unwrap().unwrap().tracks[0].id,
        a.id
    );
    assert!(store.delete_local_playlist(id).unwrap());
    assert!(!store.delete_local_playlist(id).unwrap());
    assert!(store.local_playlist(id).unwrap().is_none());
    assert!(
        store
            .favorite_tracks(FavoriteScope::Local)
            .unwrap()
            .contains(&a.id)
    );
    let replacement = store.create_local_playlist("Third", &[]).unwrap();
    assert!(replacement > id);
}

#[test]
fn clearing_capture_state_removes_local_playlists_and_saved_likes() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let playlist_file = directory.path().join("playlist.wav");
    write_wave(&playlist_file);
    store
        .create_local_playlist("Устаревшая сцена", &[playlist_file])
        .unwrap();
    let liked_file = directory.path().join("liked.wav");
    write_wave(&liked_file);
    let identity = LikeIdentity {
        provider: None,
        profile: None,
        id: liked_file.to_string_lossy().into_owned(),
    };
    let track = PlaylistTrack {
        id: identity.id.clone(),
        title: "Устаревшая запись".into(),
        artist: "Домашняя запись".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: Some("2026-12-06T00:00:00Z".into()),
        duration: Some(1),
        media: Some(Media::File(liked_file)),
    };
    store
        .set_local_like(&identity, &track, true, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(store.local_library_tracks().unwrap().len(), 1);
    assert_eq!(store.local_liked_tracks().unwrap().len(), 1);
    store.clear_local_capture_state().unwrap();
    assert!(store.local_playlists().unwrap().is_empty());
    assert!(store.local_library_tracks().unwrap().is_empty());
    assert!(store.local_liked_tracks().unwrap().is_empty());
    assert!(
        !store
            .favorite_tracks(crate::storage::FavoriteScope::Local)
            .unwrap()
            .contains(&identity.id)
    );
}

#[test]
fn removing_a_manual_track_prunes_its_orphaned_tag_cache() {
    let directory = tempfile::tempdir().unwrap();
    let track = directory.path().join("tagged.wav");
    write_wave(&track);
    let store = Store::open(directory.path()).unwrap();
    let id = store.create_local_playlist("Tags", &[track]).unwrap();
    let path = store.local_playlist(id).unwrap().unwrap().tracks[0]
        .id
        .clone();
    let cached = |store: &Store| {
        store
            .connect()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM local_tag_cache WHERE path = ?1 COLLATE NOCASE",
                [&path],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(cached(&store), 1);
    assert!(
        store
            .remove_local_playlist_track(id, 0, &path, None)
            .unwrap()
            .is_some()
    );
    assert_eq!(cached(&store), 0);
}

#[test]
fn manual_tag_cleanup_uses_path_indexes_and_preserves_shared_entries() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Connected");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute_batch(
            "INSERT INTO local_playlist (id, name)
             VALUES (1, 'Edited'), (2, 'Shared'), (3, 'Large'), (4, 'Folder');
             WITH RECURSIVE numbers(ordinal) AS (
                 VALUES (0) UNION ALL SELECT ordinal + 1 FROM numbers WHERE ordinal < 9999
             )
             INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, added)
             SELECT 3, ordinal, printf('large/%05d.wav', ordinal), '', '', '' FROM numbers;
             INSERT INTO local_tag_cache (path, bytes, modified)
             SELECT path, 1, '1' FROM local_playlist_track WHERE playlist_id = 3;
             INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, added)
             VALUES (1, 0, 'removed.wav', '', '', ''), (1, 1, 'shared.wav', '', '', ''),
                    (2, 0, 'SHARED.WAV', '', '', '');
             INSERT INTO local_tag_cache (path, bytes, modified)
             VALUES ('REMOVED.WAV', 1, '1'), ('shared.wav', 1, '1'), ('unrelated.wav', 1, '1');",
        )
        .unwrap();
    let root = fs::canonicalize(&folder).unwrap();
    connection
        .execute(
            "INSERT INTO local_playlist_folder (playlist_id, path) VALUES (4, ?1)",
            [root.to_str().unwrap()],
        )
        .unwrap();
    let folder_file = imports::display_path(&root).join("pending.wav");
    let folder_file = folder_file.to_str().unwrap();
    connection
        .execute(
            "INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, added)
             VALUES (1, 2, ?1, '', '', '')",
            [folder_file],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO local_tag_cache (path, bytes, modified) VALUES (?1, 1, '1')",
            [folder_file],
        )
        .unwrap();

    let plan = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {PRUNE_UNREFERENCED_TAG}"))
        .unwrap()
        .query_map(["removed.wav"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|op| op.starts_with("SEARCH local_tag_cache ")
                && op.contains("local_tag_cache_path_nocase")
                && op.contains("path=?")),
        "{plan:?}"
    );
    assert!(
        plan.iter().any(|op| op.starts_with("SEARCH track ")
            && op.contains("local_playlist_track_path_nocase")
            && op.contains("path=?")),
        "{plan:?}"
    );

    let cached = |path: &str| {
        connection
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM local_tag_cache WHERE path = ?1 COLLATE NOCASE)",
                [path],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
    };
    assert!(
        store
            .remove_local_playlist_track(1, 0, "removed.wav", None)
            .unwrap()
            .is_some()
    );
    assert!(!cached("removed.wav"));
    assert!(store.delete_local_playlist(1).unwrap());
    assert!(cached("shared.wav"));
    assert!(cached(folder_file));
    assert!(cached("unrelated.wav"));
    assert!(store.delete_local_playlist(2).unwrap());
    assert!(!cached("shared.wav"));
    let count: i64 = connection
        .query_row("SELECT COUNT(*) FROM local_tag_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 10_002);
}

#[test]
fn invalid_import_leaves_existing_playlists_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let list = directory.path().join("Remote.m3u8");
    fs::write(&list, "#EXTM3U\nhttps://example.com/track.mp3\n").unwrap();
    let store = Store::open(directory.path()).unwrap();
    let id = store.create_local_playlist("Original", &[]).unwrap();
    assert!(matches!(
        store.create_local_playlist("Invalid", &[list]),
        Err(StoreError::PlaylistInput(_))
    ));
    assert!(matches!(
        store.rename_local_playlist(id, "\t"),
        Err(StoreError::PlaylistInput(_))
    ));
    assert_eq!(store.local_playlists().unwrap().len(), 1);
    assert_eq!(store.local_playlist(id).unwrap().unwrap().name, "Original");
}

#[test]
fn folder_import_reuses_tags_across_restarts_and_checks_both_file_attributes() {
    use std::time::{Duration, Instant, UNIX_EPOCH};

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("music");
    fs::create_dir(&folder).unwrap();
    for index in 0..65 {
        write_wave(&folder.join(format!("{index:02}.wav")));
    }
    let profile = directory.path().join("profile");
    let files = [folder.clone()];
    let cancelled = AtomicBool::new(false);
    let import = |store: &Store, name| {
        let mut batches = Vec::new();
        let started = Instant::now();
        let id = store
            .import_local_playlist(name, &files, &cancelled, |event| {
                if let ImportProgress::Reading {
                    processed,
                    reused,
                    unreadable,
                    titles,
                } = event
                {
                    assert_eq!(unreadable, 0);
                    assert_eq!(titles.last().unwrap().len(), 5);
                    batches.push((processed, reused));
                }
            })
            .unwrap();
        eprintln!("{name}: {:?}, batches {batches:?}", started.elapsed());
        (id, batches)
    };

    let store = Store::open(&profile).unwrap();
    let (first, batches) = import(&store, "Cold");
    assert_eq!(batches, [(64, 0), (65, 0)]);
    assert_eq!(
        store.local_playlist(first).unwrap().unwrap().tracks.len(),
        65
    );
    drop(store);

    let store = Store::open(&profile).unwrap();
    let (_, batches) = import(&store, "Warm");
    assert_eq!(batches, [(64, 64), (65, 65)]);

    let changed = folder.join("64.wav");
    let mut bytes = fs::read(&changed).unwrap();
    let tag = bytes
        .windows(5)
        .position(|value| value == b"Tones")
        .unwrap();
    let modified = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    bytes[tag..tag + 5].copy_from_slice(b"Steps");
    fs::write(&changed, &bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&changed)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let (third, batches) = import(&store, "Changed timestamp");
    assert_eq!(batches, [(64, 64), (65, 64)]);
    assert_eq!(
        store.local_playlist(third).unwrap().unwrap().tracks[64].title,
        "Steps"
    );

    bytes[tag..tag + 5].copy_from_slice(b"Other");
    bytes.extend_from_slice(b"JUNK\0\0\0\0");
    let riff_size = (bytes.len() as u32 - 8).to_le_bytes();
    bytes[4..8].copy_from_slice(&riff_size);
    fs::write(&changed, bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&changed)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let (fourth, batches) = import(&store, "Changed size");
    assert_eq!(batches, [(64, 64), (65, 64)]);
    assert_eq!(
        store.local_playlist(fourth).unwrap().unwrap().tracks[64].title,
        "Other"
    );
}

#[test]
fn cancelling_a_folder_import_between_batches_leaves_no_partial_playlist() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    for index in 0..65 {
        write_wave(&directory.path().join(format!("{index:02}.wav")));
    }
    let files = [directory.path().to_owned()];
    let cancelled = AtomicBool::new(false);
    let result = store.import_local_playlist("Cancelled", &files, &cancelled, |event| {
        if matches!(event, ImportProgress::Reading { processed: 64, .. }) {
            cancelled.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(result, Err(StoreError::ImportCancelled)));
    assert!(store.local_playlists().unwrap().is_empty());

    let mut last = None;
    let id = store
        .import_local_playlist("Retry", &files, &AtomicBool::new(false), |event| {
            if let ImportProgress::Reading {
                processed, reused, ..
            } = event
            {
                last = Some((processed, reused));
            }
        })
        .unwrap();
    assert_eq!(last, Some((65, 64)));
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks.len(), 65);
}

#[test]
fn appending_preserves_occurrence_order_without_creating_a_playlist() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let files = ["first.wav", "second.wav", "third.wav"].map(|name| directory.path().join(name));
    for file in &files {
        write_wave(file);
    }
    let id = store
        .create_local_playlist("Keep this playlist", &files[..1])
        .unwrap();
    let cancelled = AtomicBool::new(false);
    assert!(
        store
            .append_local_playlist(id, &files[1..], &cancelled, |_| {})
            .unwrap()
            .is_some()
    );
    let summaries = store.local_playlists().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].id, id);
    assert_eq!(summaries[0].track_count, 3);
    let playlist = store.local_playlist(id).unwrap().unwrap();
    for (track, path) in playlist.tracks.iter().zip(&files) {
        assert_eq!(Path::new(&track.id).file_name(), path.file_name());
    }

    let result = store.append_local_playlist(id, &files, &cancelled, |event| {
        if let ImportProgress::Appending { count, titles } = event {
            assert_eq!(count, 3);
            assert_eq!(titles, ["Tones", "Tones", "Tones"]);
            cancelled.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(result, Err(StoreError::ImportCancelled)));
    assert_eq!(store.local_playlist(id).unwrap().unwrap(), playlist);

    let removed = store.append_local_playlist(id, &files, &AtomicBool::new(false), |event| {
        if matches!(event, ImportProgress::Reading { .. }) {
            assert!(store.delete_local_playlist(id).unwrap());
        }
    });
    assert!(removed.unwrap().is_none());
    assert!(store.local_playlists().unwrap().is_empty());
}

#[test]
fn append_offsets_are_based_on_the_committed_playlist() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let files = ["first.wav", "second.wav"].map(|name| directory.path().join(name));
    for file in &files {
        write_wave(file);
    }
    let id = store.create_local_playlist("Shared", &[]).unwrap();
    let cancelled = AtomicBool::new(false);
    let mut inserted = false;
    assert!(
        store
            .append_local_playlist(id, &files[..1], &cancelled, |progress| {
                if matches!(progress, ImportProgress::Reading { .. }) {
                    inserted = store
                        .append_local_playlist(id, &files[1..], &cancelled, |_| {})
                        .unwrap()
                        .is_some();
                }
            })
            .unwrap()
            .is_some()
    );
    assert!(inserted);
    let playlist = store.local_playlist(id).unwrap().unwrap();
    assert_eq!(playlist.tracks.len(), 2);
    assert_eq!(
        Path::new(&playlist.tracks[0].id).file_name(),
        files[1].file_name()
    );
    assert_eq!(
        Path::new(&playlist.tracks[1].id).file_name(),
        files[0].file_name()
    );
}

#[test]
fn favorites_and_local_playlists_are_profile_scoped() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let store = Store::open(first.path()).unwrap();
    let other_store = Store::open(second.path()).unwrap();
    let id = store.create_local_playlist("Local", &[]).unwrap();
    let guest = FavoriteScope::Guest(ProviderId::YouTubeMusic);
    let account = FavoriteScope::Account(ProviderId::YouTubeMusic, "one");
    let local = FavoriteScope::Local;
    let track = "shared-id";
    let active = AtomicBool::new(false);
    assert!(
        store
            .set_track_favorite(local, track, true, &active)
            .unwrap()
    );
    store
        .set_track_favorite(local, track, true, &active)
        .unwrap();
    store
        .set_track_favorite(guest, track, true, &active)
        .unwrap();
    assert!(other_store.local_playlist(id).unwrap().is_none());
    assert!(other_store.favorite_tracks(guest).unwrap().is_empty());
    assert_eq!(store.favorite_tracks(guest).unwrap().len(), 1);
    assert_eq!(store.favorite_tracks(local).unwrap().len(), 1);
    assert!(
        store
            .set_track_favorite(account, track, true, &active)
            .is_err()
    );
    let mut db = store.connect().unwrap();
    let transaction = db.transaction().unwrap();
    transaction
        .execute(
            "INSERT INTO account VALUES ('youtube-music', 'one', 'Profile 1', '{}', 'ref')",
            [],
        )
        .unwrap();
    transaction
        .execute(
            "INSERT INTO account_source VALUES ('youtube-music', 'one')",
            [],
        )
        .unwrap();
    transaction.commit().unwrap();
    store
        .set_track_favorite(account, track, true, &active)
        .unwrap();
    assert!(store.favorite_tracks(account).unwrap().contains(track));
    assert!(
        store
            .favorite_tracks(FavoriteScope::Account(ProviderId::YouTubeMusic, "two"))
            .unwrap()
            .is_empty()
    );
    delete_account_favorites(&db, ProviderId::YouTubeMusic, "one").unwrap();
    let cancelled = AtomicBool::new(true);
    assert!(
        !store
            .set_track_favorite(account, track, true, &cancelled)
            .unwrap()
    );
    assert!(store.favorite_tracks(account).unwrap().is_empty());
    store
        .set_track_favorite(guest, track, false, &active)
        .unwrap();
    assert!(store.favorite_tracks(guest).unwrap().is_empty());
    assert_eq!(store.favorite_tracks(local).unwrap().len(), 1);
}

#[test]
fn local_library_matches_apply_sql_normalization_order_and_limit() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute(
            "INSERT INTO local_playlist (id, name) VALUES (1, 'One'), (2, 'Two')",
            [],
        )
        .unwrap();
    for (playlist, ordinal, path, title, artist, album, added) in [
        (
            1,
            0,
            "a.wav",
            "Тихая гавань",
            "Полярная линия",
            "Открытая вода",
            "2026-12-01",
        ),
        (
            1,
            1,
            "b.wav",
            "Ёлка",
            "Северный ветер",
            "Зима",
            "2026-12-01",
        ),
        (
            1,
            2,
            "c.wav",
            "Голоса вдали",
            "Лунный свет",
            "Ночь",
            "2026-12-01",
        ),
        (2, 0, "a.wav", "Дубль", "Кто-то", "Что-то", "2026-12-02"),
    ] {
        connection
            .execute(
                "INSERT INTO local_playlist_track
                 (playlist_id, ordinal, path, title, artist, album, added)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![playlist, ordinal, path, title, artist, album, added],
            )
            .unwrap();
    }
    drop(connection);
    let all = store.local_library_tracks().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].1.title, "Тихая гавань");
    assert_eq!(all[0].1.id, "a.wav");
    let search = |query: &str| SearchQuery::parse(query).unwrap();
    let matched = store.local_library_matches(&search("гавань"), 10).unwrap();
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].1.title, "Тихая гавань");
    let folded = store.local_library_matches(&search("елка"), 10).unwrap();
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].1.title, "Ёлка");
    assert_eq!(
        store
            .local_library_matches(&search("северный ветер"), 10)
            .unwrap()
            .len(),
        1
    );
    assert!(
        store
            .local_library_matches(&search("нет"), 10)
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .local_library_matches(&search("гавань"), 0)
            .unwrap()
            .is_empty()
    );
    assert!(SearchQuery::parse("").is_none());
}
