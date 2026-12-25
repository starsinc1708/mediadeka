use super::*;
use crate::{
    model::SearchQuery,
    music::library::read_local_library,
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    providers::collections::CollectionKind,
};

#[test]
fn folder_emptiness_distinguishes_an_unreadable_first_entry_from_a_real_entry() {
    assert!(folder_is_empty::<()>(None).unwrap());
    assert!(!folder_is_empty(Some(Ok(()))).unwrap());
    let error = io::ErrorKind::PermissionDenied;
    assert_eq!(
        folder_is_empty::<()>(Some(Err(error.into())))
            .unwrap_err()
            .kind(),
        error
    );
}

#[test]
fn queue_restore_does_not_confuse_ordinary_folder_names_with_managed_storage() {
    use sha2::{Digest, Sha256};

    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let store = Store::open(&profile).unwrap();
    let cancelled = AtomicBool::new(false);
    let ordinary = directory.path().join("torrent-acquisition/sound-cache");
    fs::create_dir_all(&ordinary).unwrap();
    let ordinary_file = ordinary.join("Track.wav");
    write_album_track(&ordinary_file);
    let (ordinary_id, _) = store
        .connect_local_folder(&ordinary, &cancelled, |_| {})
        .unwrap();
    let ordinary_track = store
        .local_playlist(ordinary_id)
        .unwrap()
        .unwrap()
        .tracks
        .remove(0);
    fs::rename(&ordinary, ordinary.with_file_name("detached")).unwrap();

    let managed = store.acquired_library_root().unwrap();
    fs::create_dir_all(&managed).unwrap();
    let bytes = include_bytes!("../../../../tests/torrent_acquisition_chain/one.flac");
    let digest = Sha256::digest(bytes);
    let managed_file = managed.join(format!("{digest:x}.flac"));
    fs::write(&managed_file, bytes).unwrap();
    let (managed_id, managed_track) = crate::acquisition::import::import_published(
        &store,
        &managed,
        &managed_file,
        &digest.into(),
        None,
        &cancelled,
    )
    .unwrap();
    fs::remove_file(&managed_file).unwrap();

    let foreign = directory.path().join("foreign/torrent-acquisition/library");
    fs::create_dir_all(&foreign).unwrap();
    let foreign_file = foreign.join(format!("{:064x}.wav", 0));
    write_album_track(&foreign_file);
    let (foreign_id, _) = store
        .connect_local_folder(&foreign, &cancelled, |_| {})
        .unwrap();
    let foreign_track = store
        .local_playlist(foreign_id)
        .unwrap()
        .unwrap()
        .tracks
        .remove(0);
    fs::remove_file(&foreign_file).unwrap();

    let cache = store.audio_directory();
    fs::create_dir_all(&cache).unwrap();
    let cache_file = cache.join("Cached.wav");
    write_album_track(&cache_file);
    let (cache_id, _) = store
        .connect_local_folder(&cache, &cancelled, |_| {})
        .unwrap();
    let cache_track = store
        .local_playlist(cache_id)
        .unwrap()
        .unwrap()
        .tracks
        .remove(0);
    fs::remove_file(&cache_file).unwrap();

    let db = store.connect().unwrap();
    let mut helper = OfflineFolderQueue::new(&store);
    let mut check = |id, track: crate::playlist::PlaylistTrack| {
        let Some(Media::File(path)) = track.media else {
            panic!("expected an exact indexed file");
        };
        helper.retains(&db, id, &path).unwrap()
    };
    assert!(check(ordinary_id, ordinary_track));
    assert!(!check(managed_id, managed_track));
    assert!(!check(foreign_id, foreign_track));
    assert!(!check(cache_id, cache_track));
}

#[test]
fn connected_folder_survives_restart_and_a_missing_disk() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let disk = directory.path().join("disk");
    let offline = directory.path().join("offline");
    let folder = disk.join("Music");
    let album = folder.join("Album");
    fs::create_dir_all(&album).unwrap();
    let file = album.join("First.wav");
    write_album_track(&file);
    let cancelled = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    let (id, name) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let key = PlaylistKey::Local(id);
    assert_eq!(name, "Music");
    assert_eq!(
        store
            .connect_local_folder(&album.join(".."), &cancelled, |_| {})
            .unwrap()
            .0,
        id
    );
    let first = store.local_playlist(id).unwrap().unwrap().tracks.remove(0);
    assert!(matches!(&first.media, Some(Media::File(path)) if path.is_file()));
    assert_eq!(
        read_local_library(&store, CollectionKind::Albums)
            .unwrap()
            .len(),
        1
    );
    let manual = store.create_local_playlist("Manual", &[file]).unwrap();
    store
        .record_history(&key, &first, SoundSource::LocalFile)
        .unwrap();
    let history = store.listening_history().unwrap();
    let Some(Media::File(history_file)) = &history[0].track.media else {
        panic!("expected a file in history");
    };
    drop(store);

    fs::rename(&disk, &offline).unwrap();
    let store = Store::open(&profile).unwrap();
    let folders = store.connected_local_folders().unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].0, id);
    let root = &folders[0].1;
    assert!(store.rescan_local_folder(id, root, &cancelled).is_err());
    assert_eq!(
        store.local_playlist(id).unwrap().unwrap().tracks,
        std::slice::from_ref(&first)
    );
    assert_eq!(
        store.local_playlist(manual).unwrap().unwrap().tracks,
        std::slice::from_ref(&first)
    );
    assert_eq!(store.listening_history().unwrap(), history);
    assert!(!history_file.is_file());

    fs::rename(&offline, &disk).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, root, &cancelled).unwrap(),
        FolderScan::Unchanged
    ));
    assert!(history_file.is_file());
    assert!(store.delete_local_playlist(id).unwrap());
    assert!(store.connected_local_folders().unwrap().is_empty());
    assert!(history_file.is_file());
    assert_eq!(store.listening_history().unwrap(), history);
}

#[test]
fn an_empty_mount_point_keeps_the_last_folder_scan() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let folder = directory.path().join("share");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Only.wav");
    write_album_track(&file);
    let cancelled = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let before = store.local_playlist(id).unwrap().unwrap().tracks;
    assert_eq!(before.len(), 1);

    // A disconnected SMB/NFS share can leave a readable but empty mount point.
    fs::remove_file(&file).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &folder, &cancelled).unwrap(),
        FolderScan::Unchanged
    ));
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(file.clone(), FolderChange::Updated)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Unchanged
    ));
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks, before);

    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(file, FolderChange::Removed)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert!(store.local_playlist(id).unwrap().unwrap().tracks.is_empty());
    let cached: i64 = store
        .connect()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM local_tag_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(cached, 0);
}

#[cfg(unix)]
#[test]
fn partial_directory_walk_preserves_index_until_a_complete_scan() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("share");
    let child = root.join("Album");
    fs::create_dir_all(&child).unwrap();
    let hidden = child.join("Hidden.wav");
    fs::write(&hidden, b"RIFF").unwrap();
    let store = Store::open(temp.path().join("profile")).unwrap();
    let stop = AtomicBool::new(false);
    let (id, _) = store.connect_local_folder(&root, &stop, |_| {}).unwrap();
    let count = || {
        store
            .connect()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM local_playlist_track WHERE playlist_id = ?1",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    let original = fs::metadata(&child).unwrap().permissions();
    fs::set_permissions(&child, fs::Permissions::from_mode(0)).unwrap();
    if fs::read_dir(&child).is_ok() {
        fs::set_permissions(&child, original).unwrap();
        return;
    }
    fs::write(root.join("Visible.wav"), b"RIFF").unwrap();
    let changed = store.rescan_local_folder(id, &root, &stop).unwrap();
    let after_full = count();
    let again = store.rescan_local_folder(id, &root, &stop).unwrap();
    fs::write(root.join("Another.wav"), b"RIFF").unwrap();
    let after_event = store
        .apply_local_folder_changes(
            id,
            &root,
            &HashMap::from([(root.clone(), FolderChange::Updated)]),
            &stop,
        )
        .unwrap();
    fs::set_permissions(&child, original).unwrap();
    assert!(matches!(changed, FolderScan::Changed));
    assert_eq!(after_full, 2);
    assert!(matches!(again, FolderScan::Unchanged));
    assert!(matches!(after_event, FolderScan::Changed));
    assert_eq!(count(), 3);
    fs::remove_file(hidden).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &root, &stop).unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(count(), 2);
}

#[cfg(unix)]
#[test]
fn a_directory_symlink_cycle_is_scanned_once() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let folder = directory.path().join("music");
    fs::create_dir_all(folder.join("Album")).unwrap();
    write_album_track(&folder.join("Album/Only.wav"));
    symlink(&folder, folder.join("Album/loop")).unwrap();
    let cancelled = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks.len(), 1);
}

#[cfg(unix)]
#[test]
fn connected_folder_reconciles_file_aliases_without_changing_manual_playlists() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let profile = temp.path().join("profile");
    let folder = temp.path().join("music");
    fs::create_dir(&folder).unwrap();
    let folder = fs::canonicalize(folder).unwrap();
    let file = folder.join("Original.wav");
    let alias = folder.join("Alias.wav");
    write_album_track(&file);
    symlink(&file, &alias).unwrap();
    let cancelled = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let snapshot = store.local_playlist(id).unwrap().unwrap().tracks;
    assert_eq!(snapshot.len(), 1);
    let manual = store
        .create_local_playlist("Manual", &[file, alias.clone()])
        .unwrap();
    store.connect().unwrap().execute(
        "INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, album, duration, added)
         SELECT playlist_id, ordinal + 1, path, title, artist, album, duration, added
         FROM local_playlist_track WHERE playlist_id = ?1", [id],
    ).unwrap();
    drop(store);

    let store = Store::open(&profile).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &folder, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    fs::remove_file(alias).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &folder, &cancelled).unwrap(),
        FolderScan::Unchanged
    ));
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks, snapshot);
    assert_eq!(
        store.local_playlist(manual).unwrap().unwrap().tracks.len(),
        2
    );
}

#[cfg(unix)]
#[test]
fn incremental_removals_resolve_a_symlinked_ancestor() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("disk/Music");
    let removed = folder.join("Gone/Disc");
    fs::create_dir_all(&removed).unwrap();
    write_titled_track(&folder.join("Deleted.wav"), "Deleted");
    write_titled_track(&removed.join("Nested.wav"), "Nested");
    write_titled_track(&folder.join("Kept.wav"), "Kept");
    let alias = directory.path().join("alias");
    symlink(directory.path().join("disk"), &alias).unwrap();
    let watched = alias.join("Music");
    let cancelled = AtomicBool::new(false);
    let store = Store::open(directory.path().join("profile")).unwrap();
    let (id, _) = store
        .connect_local_folder(&watched, &cancelled, |_| {})
        .unwrap();
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks.len(), 3);

    fs::remove_file(folder.join("Deleted.wav")).unwrap();
    fs::remove_file(removed.join("Nested.wav")).unwrap();
    fs::remove_dir(&removed).unwrap();
    fs::remove_dir(folder.join("Gone")).unwrap();
    let changes = HashMap::from([
        (watched.join("Deleted.wav"), FolderChange::Removed),
        (watched.join("Gone/Disc"), FolderChange::Removed),
    ]);
    assert!(matches!(
        store
            .apply_local_folder_changes(id, &watched, &changes, &cancelled)
            .unwrap(),
        FolderScan::Changed
    ));
    let tracks = store.local_playlist(id).unwrap().unwrap().tracks;
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "Kept");
    let cached: Vec<String> = store
        .connect()
        .unwrap()
        .prepare("SELECT path FROM local_tag_cache")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let kept = folder.join("Kept.wav").canonicalize().unwrap();
    assert_eq!(cached, [kept.to_str().unwrap()]);
}

#[test]
fn reconnect_prefers_the_exact_registered_root_before_an_older_alias() {
    let candidates = vec![
        ("/unmounted/Music".to_owned(), 3, "Older".to_owned()),
        ("/unmounted/music".to_owned(), 7, "Exact".to_owned()),
    ];
    assert_eq!(
        connected_playlist(&candidates, "/unmounted/music").unwrap(),
        Some((7, "Exact".to_owned()))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn connected_folder_proves_each_case_alias_before_reusing_track_identity() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    let disc = folder.join("Disc");
    fs::create_dir_all(&disc).unwrap();
    let old = disc.join("Track.wav");
    write_titled_track(&old, "Song");
    let case_insensitive = disc.join("track.wav").exists();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE local_playlist_track SET added='2001-02-03' WHERE playlist_id=?1",
            [id],
        )
        .unwrap();
    let new_dir = folder.join("disc");
    let new = new_dir.join("track.wav");
    fs::rename(&disc, &new_dir).unwrap();
    fs::rename(new_dir.join("Track.wav"), &new).unwrap();
    store.rescan_local_folder(id, &folder, &cancelled).unwrap();
    let tracks = store.local_playlist(id).unwrap().unwrap().tracks;
    assert_eq!(tracks.len(), 1);
    let expected = if case_insensitive { &old } else { &new };
    assert_eq!(Path::new(&tracks[0].id), expected);
    assert_eq!(
        tracks[0].added.as_deref() == Some("2001-02-03"),
        case_insensitive
    );
    let cache: String = store
        .connect()
        .unwrap()
        .query_row("SELECT path FROM local_tag_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(Path::new(&cache), expected);
    if !case_insensitive {
        let linked = new_dir.join("Track.wav");
        fs::hard_link(&new, &linked).unwrap();
        assert!(!linux_paths::same_entry(&linked, &new).unwrap());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn explicit_case_distinct_removals_reach_an_empty_connected_root() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let upper = folder.join("Track.wav");
    let lower = folder.join("track.wav");
    write_titled_track(&upper, "Upper");
    if lower.exists() {
        return;
    }
    write_titled_track(&lower, "Lower");
    let store = Store::open(directory.path().join("profile")).unwrap();
    let stop = AtomicBool::new(false);
    let (id, _) = store.connect_local_folder(&folder, &stop, |_| {}).unwrap();
    fs::remove_file(&upper).unwrap();
    fs::remove_file(&lower).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &folder, &stop).unwrap(),
        FolderScan::Unchanged
    ));
    let removed = HashMap::from([
        (upper, FolderChange::Removed),
        (lower, FolderChange::Removed),
    ]);
    assert!(matches!(
        store
            .apply_local_folder_changes(id, &folder, &removed, &stop)
            .unwrap(),
        FolderScan::Changed
    ));
    assert!(store.local_playlist(id).unwrap().unwrap().tracks.is_empty());
    assert_eq!(
        store
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM local_tag_cache", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[cfg(target_os = "linux")]
#[test]
fn connected_folder_keeps_case_distinct_tracks_through_reconciliation() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let upper = folder.join("Track.wav");
    let lower = folder.join("track.wav");
    write_titled_track(&upper, "Upper original");
    if lower.exists() {
        return;
    }
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let snapshot = || {
        store
            .local_playlist(id)
            .unwrap()
            .unwrap()
            .tracks
            .into_iter()
            .map(|track| (track.id, (track.title, track.added.unwrap())))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let upper_key = upper.to_str().unwrap();
    let lower_key = lower.to_str().unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE local_playlist_track SET added = '2020-01-01' WHERE playlist_id = ?1",
            [id],
        )
        .unwrap();
    write_titled_track(&lower, "Lower new");

    let mut staged = store.connect().unwrap();
    assert!(
        imports::stage_changes(
            &mut staged,
            id,
            &[],
            std::slice::from_ref(&lower),
            &cancelled
        )
        .unwrap()
    );
    let transaction = staged.transaction().unwrap();
    let changed = upsert_staged(&transaction, id).unwrap();
    assert_eq!(changed, 1);
    assert!(matches!(
        finish_changes(transaction, id, changed, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    let files = snapshot();
    assert_eq!(files.len(), 2);
    assert_eq!(
        files[upper_key],
        ("Upper original".into(), "2020-01-01".into())
    );
    assert_eq!(files[lower_key].0, "Lower new");
    let lower_added = files[lower_key].1.clone();
    assert_ne!(lower_added, "2020-01-01");

    fs::remove_file(&upper).unwrap();
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(upper, FolderChange::Removed)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(
        snapshot().into_values().collect::<Vec<_>>(),
        [("Lower new".to_owned(), lower_added)]
    );

    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE local_playlist_track SET added = '2021-01-01' WHERE playlist_id = ?1",
            [id],
        )
        .unwrap();
    let replacement = folder.join("TRACK.wav");
    fs::rename(&lower, &replacement).unwrap();
    assert!(matches!(
        store.rescan_local_folder(id, &folder, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    let cached: Vec<String> = store
        .connect()
        .unwrap()
        .prepare("SELECT path FROM local_tag_cache ORDER BY path")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let replacement = replacement.to_str().unwrap();
    assert_eq!(cached, [replacement]);
    let files = snapshot();
    assert_eq!(files.len(), 1);
    assert_eq!(files[replacement].0, "Lower new");
    assert_ne!(files[replacement].1, "2021-01-01");
}

#[test]
fn folder_title_change_refreshes_the_search_index() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Track.wav");
    write_titled_track(&file, "Old title");
    let cancelled = AtomicBool::new(false);
    let store = Store::open(directory.path().join("profile")).unwrap();
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let search = |query: &str| {
        let mut titles = store
            .local_library_fts_matches(&SearchQuery::parse(query).unwrap(), 10)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|(_, track)| track.title)
            .collect::<Vec<_>>();
        titles.sort();
        titles
    };
    assert_eq!(search("old"), ["Old title"]);

    write_titled_track(&file, "Fresh title");
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(file, FolderChange::Updated)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(search("fresh"), ["Fresh title"]);
    assert!(search("old").is_empty());
}

#[test]
fn incremental_changes_touch_only_the_reported_paths() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let folder = directory.path().join("Music");
    let album = folder.join("Album");
    fs::create_dir_all(&album).unwrap();
    let first = album.join("First.wav");
    let second = album.join("Second.wav");
    write_titled_track(&first, "First");
    write_titled_track(&second, "Second");
    let cancelled = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let titles = || {
        let mut titles = store
            .local_playlist(id)
            .unwrap()
            .unwrap()
            .tracks
            .into_iter()
            .map(|track| track.title)
            .collect::<Vec<_>>();
        titles.sort();
        titles
    };
    assert_eq!(titles(), ["First", "Second"]);
    let revision = store
        .local_playlist_snapshot(id)
        .unwrap()
        .unwrap()
        .revision
        .unwrap_or(0);

    write_titled_track(&first, "First renamed");
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(first.clone(), FolderChange::Updated)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(titles(), ["First renamed", "Second"]);
    assert!(
        store
            .local_playlist_snapshot(id)
            .unwrap()
            .unwrap()
            .revision
            .unwrap_or(0)
            > revision
    );

    let third = folder.join("Third.wav");
    write_titled_track(&third, "Third");
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(third, FolderChange::Updated)]),
                &cancelled
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(titles(), ["First renamed", "Second", "Third"]);

    fs::remove_file(&second).unwrap();
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(second, FolderChange::Removed)]),
                &cancelled,
            )
            .unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(titles(), ["First renamed", "Third"]);
    let cached: i64 = store
        .connect()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM local_tag_cache WHERE path LIKE '%Second.wav'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cached, 0);

    let moved = folder.join("Moved.wav");
    fs::rename(&first, &moved).unwrap();
    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([
                    (first, FolderChange::Removed),
                    (moved.clone(), FolderChange::Updated)
                ]),
                &cancelled
            )
            .unwrap(),
        FolderScan::Changed
    ));
    let tracks = store.local_playlist(id).unwrap().unwrap().tracks;
    let moved = fs::canonicalize(moved).unwrap();
    let moved = imports::display_path(&moved);
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().any(|track| track.title == "First renamed"
        && matches!(&track.media, Some(Media::File(path)) if path.as_path() == moved.as_ref())));

    assert!(matches!(
        store
            .apply_local_folder_changes(
                id,
                &folder,
                &HashMap::from([(folder.join("Absent.wav"), FolderChange::Updated)]),
                &cancelled
            )
            .unwrap(),
        FolderScan::Unchanged
    ));
}

fn write_album_track(file: &Path) {
    write_titled_track(file, "First");
}

fn write_titled_track(file: &Path, title: &str) {
    use lofty::{
        config::WriteOptions,
        tag::{Accessor as _, Tag, TagExt as _, TagType},
    };

    super::super::tests::write_wave(file);
    let mut tag = Tag::new(TagType::RiffInfo);
    tag.set_album("An Album".to_owned());
    tag.set_title(title.to_owned());
    tag.save_to_path(file, WriteOptions::default()).unwrap();
}

#[test]
fn managed_file_identity_separates_a_move_from_a_replacement_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("music");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let profile = dir.path().join("profile");
    let store = Store::open(&profile).unwrap();
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    write_album_track(&a);
    let cancel = AtomicBool::new(false);
    let (id, _) = store.connect_local_folder(&root, &cancel, |_| {}).unwrap();
    let key = PlaylistKey::Local(id);
    let original = store.local_playlist(id).unwrap().unwrap().tracks.remove(0);
    let identity = crate::music::likes::LikeIdentity::from_track(&key, &original).unwrap();
    store
        .set_local_like(&identity, &original, true, &cancel)
        .unwrap();
    store
        .record_history(&key, &original, SoundSource::LocalFile)
        .unwrap();
    let manual = store
        .create_local_playlist("manual", std::slice::from_ref(&a))
        .unwrap();
    let original_id = store.native_inventory_files().unwrap()[0].file_id;
    fs::rename(&a, &b).unwrap();
    fs::write(&a, b"another recording at the old location").unwrap();
    drop(store);
    let store = Store::open(&profile).unwrap();
    store.rescan_local_folder(id, &root, &cancel).unwrap();
    let files = store.native_inventory_files().unwrap();
    assert_eq!(files.len(), 2);
    let moved = files.iter().find(|f| f.file_id == original_id).unwrap();
    assert_eq!(moved.path, imports::display_path(&b).as_ref());
    let saved = store
        .local_playlist(manual)
        .unwrap()
        .unwrap()
        .tracks
        .remove(0);
    assert_eq!(saved.media, Some(Media::File(moved.path.clone())));
    assert_eq!(
        store.listening_history().unwrap()[0].track.media,
        saved.media
    );
    assert!(
        store
            .local_like(&crate::music::likes::LikeIdentity::from_track(&key, &saved).unwrap())
            .unwrap()
    );
    assert!(!store.local_like(&identity).unwrap());
    write_titled_track(&b, "retagged");
    store.rescan_local_folder(id, &root, &cancel).unwrap();
    assert!(
        store
            .native_inventory_files()
            .unwrap()
            .iter()
            .any(|f| f.file_id == original_id && f.path == moved.path)
    );
}

#[cfg(unix)]
#[test]
fn replacing_mount_or_escaping_managed_root_cannot_adopt_a_favorite() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let other = dir.path().join("other");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&other).unwrap();
    let original = root.join("original.wav");
    let outside = other.join("standalone.wav");
    fs::write(&original, b"audio one").unwrap();
    fs::write(&outside, b"audio two").unwrap();
    symlink(&outside, root.join("link.wav")).unwrap();
    symlink(&other, root.join("escape")).unwrap();
    let s = Store::open(dir.path().join("profile")).unwrap();
    let stop = AtomicBool::new(false);
    let (id, _) = s.connect_local_folder(&root, &stop, |_| {}).unwrap();
    let saved = s.native_inventory_files().unwrap();
    assert_eq!(saved.len(), 1);
    let moved = root.with_file_name("offline");
    fs::rename(&root, &moved).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("mount-placeholder"), b"x").unwrap();
    fs::copy(moved.join("original.wav"), other.join("copy.wav")).unwrap();
    s.connect_local_folder(&other, &stop, |_| {}).unwrap();
    assert!(matches!(
        s.rescan_local_folder(id, &root, &stop).unwrap(),
        FolderScan::Unchanged
    ));
    let now = s.native_inventory_files().unwrap();
    let old = now.iter().find(|f| f.file_id == saved[0].file_id).unwrap();
    assert!(!old.root_online && !old.available);
    assert!(
        now.iter()
            .any(|f| f.path.ends_with("copy.wav") && f.file_id != old.file_id && f.available)
    );
}

#[test]
#[ignore = "10,000 filesystem entries"]
fn managed_inventory_scale_10000() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("music");
    fs::create_dir(&root).unwrap();
    let mut wav = b"RIFF".to_vec();
    wav.extend(40u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(4u32.to_le_bytes());
    wav.resize(48, 0);
    for index in 0..10_000u32 {
        wav[44..].copy_from_slice(&index.to_le_bytes());
        fs::write(root.join(format!("{index:05}.wav")), &wav).unwrap();
    }
    let store = Store::open(dir.path().join("profile")).unwrap();
    let stop = AtomicBool::new(false);
    let start = std::time::Instant::now();
    let (id, _) = store.connect_local_folder(&root, &stop, |_| {}).unwrap();
    let cold = start.elapsed();
    let start = std::time::Instant::now();
    assert!(matches!(
        store.rescan_local_folder(id, &root, &stop).unwrap(),
        FolderScan::Unchanged
    ));
    let warm = start.elapsed();
    let a = root.join("00000.wav");
    let b = root.join("moved.wav");
    let first = store
        .native_inventory_files()
        .unwrap()
        .into_iter()
        .find(|f| f.path.ends_with("00000.wav"))
        .unwrap()
        .file_id;
    fs::rename(&a, &b).unwrap();
    let start = std::time::Instant::now();
    let changes = HashMap::from([(a, FolderChange::Removed), (b, FolderChange::Updated)]);
    store
        .apply_local_folder_changes(id, &root, &changes, &stop)
        .unwrap();
    let event = start.elapsed();
    let files = store.native_inventory_files().unwrap();
    assert_eq!(files.len(), 10_000);
    assert!(
        files
            .iter()
            .any(|f| f.file_id == first && f.path.ends_with("moved.wav"))
    );
    eprintln!("10k files: cold {cold:?}, warm {warm:?}, rename {event:?}");
}
