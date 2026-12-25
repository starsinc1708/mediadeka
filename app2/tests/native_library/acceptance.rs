#[path = "catalog_scale.rs"]
mod catalog_scale;
#[path = "fixture.rs"]
mod fixture;
#[path = "migration.rs"]
mod migration;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use crate::{
    music::likes::LikeIdentity,
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    storage::Store,
};

fn track_file(track: &crate::playlist::PlaylistTrack) -> PathBuf {
    let Some(Media::File(path)) = &track.media else {
        panic!("expected local playback target")
    };
    path.canonicalize().unwrap()
}

fn refers_to_path(actual: &Path, expected: &Path) -> bool {
    actual
        .canonicalize()
        .is_ok_and(|canonical| canonical == expected)
}

#[test]
fn rename_replacement_disconnect_and_reopen_preserve_personal_state() {
    let temp = tempfile::tempdir().unwrap();
    let profile = temp.path().join("profile");
    let mount = temp.path().join("volume");
    fs::create_dir(&mount).unwrap();
    let mount = mount.canonicalize().unwrap();
    let first = mount.join("first.wav");
    let moved = mount.join("moved.wav");
    let off = mount.with_file_name("offline-volume");
    fixture::write_wave(&first, 7, "Seven");
    let cancel = AtomicBool::new(false);
    let store = Store::open(&profile).unwrap();
    assert!(store.use_guest(|| Some(())).unwrap());
    let (id, _) = store.connect_local_folder(&mount, &cancel, |_| {}).unwrap();
    let key = PlaylistKey::Local(id);
    let initial = store.local_playlist(id).unwrap().unwrap().tracks.remove(0);
    assert_eq!(track_file(&initial), first);
    store
        .set_local_like(
            &LikeIdentity::from_track(&key, &initial).unwrap(),
            &initial,
            true,
            &cancel,
        )
        .unwrap();
    store
        .record_history(&key, &initial, SoundSource::LocalFile)
        .unwrap();
    let identity = store
        .native_inventory_files()
        .unwrap()
        .into_iter()
        .find(|f| refers_to_path(&f.path, &first) && f.available)
        .unwrap()
        .file_id;
    fs::rename(&first, &moved).unwrap();
    drop(store);
    let store = Store::open(&profile).unwrap();
    store.rescan_local_folder(id, &mount, &cancel).unwrap();
    let rows = store.native_inventory_files().unwrap();
    assert_eq!(rows.iter().filter(|f| f.available).count(), 1);
    assert!(rows.iter().any(|f| f.file_id == identity
        && refers_to_path(&f.path, &moved)
        && f.available
        && f.root_online));
    let likes = store.local_liked_tracks().unwrap();
    let history = store.listening_history().unwrap();
    assert_eq!((likes.len(), history.len()), (1, 1));
    assert_eq!(track_file(&likes[0]), moved);
    assert_eq!(track_file(&history[0].track), moved);
    fs::rename(&mount, &off).unwrap();
    let _ = store.rescan_local_folder(id, &mount, &cancel);
    assert!(
        !store
            .native_inventory_files()
            .unwrap()
            .iter()
            .any(|f| f.file_id == identity && f.root_online)
    );
    assert_eq!(store.local_liked_tracks().unwrap().len(), 1);
    assert_eq!(store.listening_history().unwrap().len(), 1);
    fs::rename(&off, &mount).unwrap();
    store.rescan_local_folder(id, &mount, &cancel).unwrap();
    assert!(
        store
            .native_inventory_files()
            .unwrap()
            .iter()
            .any(|f| f.file_id == identity && f.available && f.root_online)
    );
    fs::rename(&moved, &first).unwrap();
    fixture::write_wave(&moved, 381, "Completely different");
    store.rescan_local_folder(id, &mount, &cancel).unwrap();
    let rows = store.native_inventory_files().unwrap();
    assert!(
        rows.iter()
            .any(|f| refers_to_path(&f.path, &moved) && f.available && f.file_id != identity)
    );
    assert!(
        rows.iter()
            .any(|f| refers_to_path(&f.path, &first) && f.available && f.file_id == identity)
    );
    assert_eq!(track_file(&store.local_liked_tracks().unwrap()[0]), first);
    assert_eq!(
        track_file(&store.listening_history().unwrap()[0].track),
        first
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires two writable disposable filesystems"]
fn unique_move_across_physical_filesystems() {
    use std::os::unix::fs::MetadataExt;
    let second = std::env::var_os("MEDIADEKA_NATIVE_QA_SECOND_VOLUME").expect("second filesystem");
    let temp = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir_in(second).unwrap();
    assert_ne!(
        fs::metadata(temp.path()).unwrap().dev(),
        fs::metadata(dest.path()).unwrap().dev()
    );
    let source = temp.path().join("first-volume");
    fs::create_dir(&source).unwrap();
    let source = source.canonicalize().unwrap();
    let target = dest.path().canonicalize().unwrap();
    fixture::write_wave(&source.join("anchor.wav"), 41, "Anchor");
    fixture::write_wave(&target.join("anchor.wav"), 54, "Other anchor");
    let old = source.join("move.wav");
    let new = target.join("renamed.wav");
    fixture::write_wave(&old, 456, "Across volumes");
    let store = Store::open(temp.path().join("profile")).unwrap();
    let cancel = AtomicBool::new(false);
    let (a, _) = store
        .connect_local_folder(&source, &cancel, |_| {})
        .unwrap();
    let (b, _) = store
        .connect_local_folder(&target, &cancel, |_| {})
        .unwrap();
    let identity = store
        .native_inventory_files()
        .unwrap()
        .into_iter()
        .find(|f| refers_to_path(&f.path, &old) && f.available)
        .unwrap()
        .file_id;
    fs::copy(&old, &new).unwrap();
    fs::remove_file(old).unwrap();
    store.rescan_local_folder(a, &source, &cancel).unwrap();
    store.rescan_local_folder(b, &target, &cancel).unwrap();
    let rows = store.native_inventory_files().unwrap();
    assert_eq!(rows.iter().filter(|f| f.available).count(), 3);
    assert!(rows.iter().any(|f| f.file_id == identity
        && refers_to_path(&f.path, &new)
        && f.available
        && f.root_online));
}
