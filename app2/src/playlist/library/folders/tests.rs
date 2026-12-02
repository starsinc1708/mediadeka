use super::*;
use std::{fs, sync::mpsc::sync_channel, thread};

#[test]
fn folder_worker_wakes_from_empty_profile_and_stops_when_owner_drops() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (reload, requests) = sync_channel(1);
    let (updates, receiver) = async_channel::bounded(1);
    let worker = watch(store.clone(), requests, updates, cancelled.clone()).unwrap();

    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    reload.try_send(()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let changed = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), receiver.recv()).await });
    assert_eq!(changed.unwrap().unwrap(), [id]);

    cancelled.store(true, Ordering::Relaxed);
    drop(reload);
    drop(receiver);
    worker.join().unwrap();
}

#[test]
fn a_full_rescan_after_a_large_batch_preserves_every_entry() {
    const COUNT: usize = 200;
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let root = store.connected_local_folders().unwrap()[0].1.clone();
    for index in 0..COUNT {
        fs::write(folder.join(format!("Track {index:03}.wav")), []).unwrap();
    }
    assert!(matches!(
        store.rescan_local_folder(id, &root, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    let copied = store.local_playlist(id).unwrap().unwrap();
    assert_eq!(copied.tracks.len(), COUNT);

    for index in 0..COUNT {
        fs::rename(
            folder.join(format!("Track {index:03}.wav")),
            folder.join(format!("Moved {index:03}.wav")),
        )
        .unwrap();
    }
    assert!(matches!(
        store.rescan_local_folder(id, &root, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    let renamed = store.local_playlist(id).unwrap().unwrap();
    assert_eq!(renamed.tracks.len(), COUNT);
    assert!(
        renamed
            .tracks
            .iter()
            .all(|track| track.title.starts_with("Moved "))
    );

    for index in (0..COUNT).step_by(2) {
        fs::remove_file(folder.join(format!("Moved {index:03}.wav"))).unwrap();
    }
    assert!(matches!(
        store.rescan_local_folder(id, &root, &cancelled).unwrap(),
        FolderScan::Changed
    ));
    assert_eq!(
        store.local_playlist(id).unwrap().unwrap().tracks.len(),
        COUNT / 2
    );
    assert!(matches!(
        store.rescan_local_folder(id, &root, &cancelled).unwrap(),
        FolderScan::Unchanged
    ));
}

#[test]
fn repeated_events_keep_the_first_debounce_deadline() {
    let start = Instant::now();
    let mut folder = Folder::new(PathBuf::from("fixture"));
    let path = PathBuf::from("a.wav");
    folder.queue_changes([(path.clone(), FolderChange::Updated)], start);
    let deadline = folder.apply_at.unwrap();
    folder.queue_changes(
        [(PathBuf::from("b.wav"), FolderChange::Updated)],
        start + DEBOUNCE / 2,
    );
    folder.queue_changes([(path.clone(), FolderChange::Removed)], start + DEBOUNCE);
    assert_eq!(folder.apply_at, Some(deadline));
    assert_eq!(folder.pending.len(), 2);
    assert!(matches!(folder.pending[&path], FolderChange::Removed));
}

#[test]
fn windows_watch_applies_a_large_copy_delete_and_rename_batch() {
    const COUNT: usize = 400;
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let mut monitor = FolderMonitor::new(store.clone());
    monitor.reload().unwrap();
    monitor.poll(&cancelled);

    for index in 0..COUNT {
        fs::write(folder.join(format!("Track {index:03}.wav")), []).unwrap();
    }
    wait_for_change_within(&mut monitor, &cancelled, id, Duration::from_secs(30));
    let copied = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert_eq!(copied.playlist.tracks.len(), COUNT);

    for index in (0..COUNT).step_by(2) {
        fs::remove_file(folder.join(format!("Track {index:03}.wav"))).unwrap();
    }
    wait_for_change_within(&mut monitor, &cancelled, id, Duration::from_secs(30));
    let trimmed = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert_eq!(trimmed.playlist.tracks.len(), COUNT / 2);
    assert!(
        trimmed
            .playlist
            .tracks
            .iter()
            .all(|track| track.title.contains("Track"))
    );

    for index in (1..COUNT).step_by(2) {
        fs::rename(
            folder.join(format!("Track {index:03}.wav")),
            folder.join(format!("Moved {index:03}.wav")),
        )
        .unwrap();
    }
    wait_for_change_within(&mut monitor, &cancelled, id, Duration::from_secs(30));
    let renamed = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert_eq!(renamed.playlist.tracks.len(), COUNT / 2);
    assert!(
        renamed
            .playlist
            .tracks
            .iter()
            .all(|track| track.title.starts_with("Moved "))
    );
}

#[test]
fn windows_watch_recovers_after_a_large_event_burst() {
    const COUNT: usize = 2_000;
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let mut monitor = FolderMonitor::new(store.clone());
    monitor.reload().unwrap();
    monitor.poll(&cancelled);

    let stem = "a".repeat(120);
    for index in 0..COUNT {
        fs::write(folder.join(format!("{stem}{index:04}.wav")), []).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        monitor.poll(&cancelled);
        let count = store
            .local_playlist_snapshot(id)
            .unwrap()
            .unwrap()
            .playlist
            .tracks
            .len();
        if count == COUNT {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the watcher recovered only {count} of {COUNT} tracks"
        );
        thread::sleep(WATCH_INTERVAL);
    }
}

#[test]
fn windows_watch_removes_the_last_track_directly_under_the_root() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    fs::create_dir(&folder).unwrap();
    let song = folder.join("Only.wav");
    fs::write(&song, []).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let mut monitor = FolderMonitor::new(store.clone());
    monitor.reload().unwrap();
    assert_eq!(monitor.poll(&cancelled), [id]);
    assert!(monitor.folders[&id].watch.is_some());

    fs::remove_file(&song).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    let removed = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert!(removed.playlist.tracks.is_empty());
    assert_eq!(removed.revision, Some(1));

    fs::write(&song, []).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks.len(), 1);

    fs::rename(&song, directory.path().join("Moved.wav")).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    let moved = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert!(moved.playlist.tracks.is_empty());
    assert_eq!(moved.revision, Some(3));
}

#[test]
fn windows_watch_updates_added_moved_and_removed_tracks_and_recovers() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Music");
    let offline = directory.path().join("Offline");
    fs::create_dir(&folder).unwrap();
    let store = Store::open(directory.path().join("profile")).unwrap();
    let cancelled = AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let mut monitor = FolderMonitor::new(store.clone());
    monitor.reload().unwrap();
    assert_eq!(monitor.poll(&cancelled), [id]);
    assert!(monitor.folders[&id].watch.is_some());

    let album = folder.join("Album");
    fs::create_dir(&album).unwrap();
    let song = album.join("Track.wav");
    fs::write(&song, []).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    let first = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert_eq!(first.playlist.tracks[0].title, "Track");
    assert_eq!(first.revision, Some(1));

    fs::rename(&song, album.join("Renamed.wav")).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    let renamed = store.local_playlist_snapshot(id).unwrap().unwrap();
    assert_eq!(renamed.playlist.tracks[0].title, "Renamed");
    assert_eq!(renamed.revision, Some(2));

    fs::rename(&folder, &offline).unwrap();
    assert_eq!(monitor.poll(&cancelled), [id]);
    assert_eq!(store.local_playlist(id).unwrap().unwrap(), renamed.playlist);
    fs::rename(&offline, &folder).unwrap();
    assert_eq!(monitor.poll(&cancelled), [id]);
    assert!(store.local_playlists().unwrap()[0].has_files);

    fs::remove_file(album.join("Renamed.wav")).unwrap();
    wait_for_change(&mut monitor, &cancelled, id);
    assert!(store.local_playlist(id).unwrap().unwrap().tracks.is_empty());
}

fn wait_for_change(monitor: &mut FolderMonitor, cancelled: &AtomicBool, id: i64) {
    wait_for_change_within(monitor, cancelled, id, Duration::from_secs(5));
}

fn wait_for_change_within(
    monitor: &mut FolderMonitor,
    cancelled: &AtomicBool,
    id: i64,
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if monitor.poll(cancelled).contains(&id) {
            return;
        }
        thread::sleep(WATCH_INTERVAL);
    }
    panic!("No change from the Windows folder watch");
}
