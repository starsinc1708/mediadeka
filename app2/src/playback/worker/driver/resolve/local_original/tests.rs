use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
};

use sha2::{Digest, Sha256};

use crate::{
    acquisition::import::import_published,
    playback::{QueueEntry, SoundSource, SourceKey, SourcePreference},
    playlist::{Media, PlaylistKey},
    storage::Store,
};

use super::super::{Candidate, Resolve, Route, resolve};
use super::is_managed_candidate;

#[test]
fn managed_original_uses_the_same_verified_file_for_automatic_and_manual_load() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let root = store.acquired_library_root().unwrap();
    fs::create_dir_all(&root).unwrap();
    let bytes = include_bytes!("../../../../../../tests/torrent_acquisition_chain/one.flac");
    let digest = Sha256::digest(bytes);
    let path = root.join(format!("{digest:x}.flac"));
    fs::write(&path, bytes).unwrap();
    let (playlist, track) = import_published(
        &store,
        &root,
        &path,
        &digest.into(),
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let Some(Media::File(path)) = track.media.clone() else {
        panic!("managed FLAC not indexed as a file");
    };
    let mut request = Resolve {
        generation: 1,
        entry: QueueEntry {
            playlist: PlaylistKey::Local(playlist),
            playlist_revision: None,
            index: 0,
            track,
            recommendations: Vec::new(),
        },
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: false,
        preference: SourcePreference::Automatic,
    };
    assert!(is_managed_candidate(&store, &path));

    let load = |request: &Resolve| {
        resolve(
            request,
            || Ok(store.clone()),
            || panic!("network not expected"),
        )
    };
    assert!(matches!(
        load(&request),
        Ok(Route::Ready(source))
            if source.source == SoundSource::LocalFile && source.candidate == Candidate::File
    ));
    request.preference = SourcePreference::Only(SourceKey::Local(path.clone()));
    assert!(matches!(load(&request), Ok(Route::Ready(_))));
    let saved = fs::read(&path).unwrap();
    let mut different = saved.clone();
    *different.last_mut().unwrap() ^= 1;
    fs::write(&path, different).unwrap();
    assert!(load(&request).is_err());
    fs::remove_file(path).unwrap();
    assert!(load(&request).is_err());
    request.preference = SourcePreference::Automatic;
    assert!(load(&request).is_err());
}

#[test]
fn same_leaf_outside_the_profiles_library_is_not_a_managed_file() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path().join("profile")).unwrap();
    let outside = profile.path().join("user/torrent-acquisition/library");
    fs::create_dir_all(&outside).unwrap();
    assert!(!is_managed_candidate(&store, &outside.join("same.flac")));
}
