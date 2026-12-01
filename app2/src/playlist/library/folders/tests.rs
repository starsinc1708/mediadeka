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
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if monitor.poll(cancelled).contains(&id) {
            return;
        }
        thread::sleep(WATCH_INTERVAL);
    }
    panic!("No change from the Windows folder watch");
}
