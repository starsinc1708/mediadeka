use super::*;
use crate::{
    music::library::read_local_library,
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    providers::collections::CollectionKind,
};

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
    assert_eq!(store.local_playlist(id).unwrap().unwrap().tracks, before);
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

fn write_album_track(file: &Path) {
    use lofty::{
        config::WriteOptions,
        tag::{Accessor as _, Tag, TagExt as _, TagType},
    };

    super::super::tests::write_wave(file);
    let mut tag = Tag::new(TagType::RiffInfo);
    tag.set_album("An Album".to_owned());
    tag.set_title("First".to_owned());
    tag.save_to_path(file, WriteOptions::default()).unwrap();
}
