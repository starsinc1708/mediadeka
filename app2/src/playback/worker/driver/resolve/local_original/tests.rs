use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
};

use sha2::{Digest, Sha256};

use crate::{
    acquisition::import::import_published,
    music::likes::LikeIdentity,
    playback::{
        QueueEntry, SoundSource, SourceKey, SourcePreference, soloist::Preparation,
        source_choice::SourceReadiness,
    },
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
    storage::Store,
};

use super::super::{Candidate, Decision, Resolve, Route, local_file, resolve, source_options};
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
    let check = |entry: &QueueEntry| source_options(entry, Some(&store));
    let pending = |options: &[crate::playback::SourceOption]| {
        options.iter().any(|option| {
            option.key == SourceKey::Local(path.clone())
                && option.readiness == SourceReadiness::NeedsVerification
        })
    };
    assert!(pending(&check(&request.entry)));

    let foreign = tempfile::tempdir().unwrap();
    let foreign_store = Store::open(foreign.path()).unwrap();
    assert!(source_options(&request.entry, Some(&foreign_store)).is_empty());
    assert!(source_options(&request.entry, None).is_empty());
    assert!(local_file(&request.entry).unwrap().is_none());
    for preference in [
        SourcePreference::Automatic,
        SourcePreference::Only(SourceKey::Local(path.clone())),
    ] {
        request.preference = preference;
        assert!(
            resolve(
                &request,
                || Ok(foreign_store.clone()),
                || panic!("network not expected")
            )
            .is_err()
        );
    }
    request.preference = SourcePreference::Automatic;

    let ordinary_path = profile.path().join("ordinary.flac");
    fs::write(&ordinary_path, bytes).unwrap();
    let mut ordinary = request.entry.clone();
    ordinary.track.media = Some(Media::File(ordinary_path.clone()));
    assert!(local_file(&ordinary).unwrap().is_some());
    assert!(check(&ordinary).iter().any(|option| {
        option.key == SourceKey::Local(ordinary_path.clone())
            && option.readiness == SourceReadiness::Standard
    }));

    let unindexed_path = root.join(format!("{}.flac", "1".repeat(64)));
    fs::write(&unindexed_path, bytes).unwrap();
    let mut unindexed = request.entry.clone();
    unindexed.track.media = Some(Media::File(unindexed_path.clone()));
    assert!(check(&unindexed).is_empty());
    assert!(local_file(&unindexed).unwrap().is_none());
    let original = std::mem::replace(&mut request.entry, unindexed);
    assert!(
        resolve(
            &request,
            || Ok(store.clone()),
            || panic!("network not expected")
        )
        .is_err()
    );
    request.preference = SourcePreference::Only(SourceKey::Local(unindexed_path));
    assert!(
        resolve(
            &request,
            || Ok(store.clone()),
            || panic!("network not expected")
        )
        .is_err()
    );
    request.entry = original;
    request.preference = SourcePreference::Automatic;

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
    assert!(pending(&check(&request.entry)));
    assert!(load(&request).is_err());
    fs::remove_file(&path).unwrap();
    assert!(check(&request.entry).is_empty());
    assert!(load(&request).is_err());
    request.preference = SourcePreference::Automatic;
    assert!(load(&request).is_err());
}

#[test]
fn legacy_track_confirmation_requires_manual_selection_for_acquired_audio() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let root = store.acquired_library_root().unwrap();
    fs::create_dir_all(&root).unwrap();
    let bytes = include_bytes!("../../../../../../tests/torrent_acquisition_chain/one.flac");
    let digest = Sha256::digest(bytes);
    let path = root.join(format!("{digest:x}.flac"));
    fs::write(&path, bytes).unwrap();
    let stop = AtomicBool::new(false);
    let (playlist, local) =
        import_published(&store, &root, &path, &digest.into(), None, &stop).unwrap();
    let Some(Media::File(local_path)) = &local.media else {
        panic!("managed FLAC not indexed as a file");
    };
    let local_path = local_path.clone();
    let remote_id = "0000000000000000000001";
    let key = PlaylistKey::Source {
        provider: ProviderId::Spotify,
        profile: Some("fixture".into()),
        id: "fixture".into(),
    };
    let remote = crate::playlist::PlaylistTrack {
        id: remote_id.into(),
        album: Some("Fixture album".into()),
        media: Some(Media::Provider {
            provider: ProviderId::Spotify,
            id: remote_id.into(),
        }),
        ..local.clone()
    };
    let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&db).unwrap();
    db.execute_batch(
        r#"INSERT INTO account VALUES ('spotify', 'fixture', 'Spotify fixture',
             '{"home":false,"profile_selection":false,"device_code":false}', 'binding');
           INSERT INTO account_source VALUES ('spotify', 'fixture');"#,
    )
    .unwrap();
    db.execute(
        "UPDATE local_playlist_track SET album=?1, duration=?2 WHERE playlist_id=?3",
        ("Fixture album", 3, playlist),
    )
    .unwrap();
    let remote = crate::playlist::PlaylistTrack {
        duration: Some(3),
        ..remote
    };
    let account = store
        .account(ProviderId::Spotify, "fixture")
        .unwrap()
        .unwrap();
    store
        .remember_track_confirmation(
            &LikeIdentity {
                provider: None,
                profile: None,
                id: local_path.to_str().unwrap().into(),
            },
            &LikeIdentity::from_track(&key, &remote).unwrap(),
            &account,
        )
        .unwrap();
    let entry = QueueEntry {
        playlist: key,
        playlist_revision: None,
        index: 0,
        track: remote,
        recommendations: Vec::new(),
    };
    let mut automatic = Decision::new(&stop, &[], false, Preparation::Playback);
    assert_eq!(
        automatic.matching_files(&store, &entry),
        std::slice::from_ref(&local_path)
    );
    assert!(automatic.matching_selection(&store, &entry).is_none());
    let mut request = Resolve {
        generation: 1,
        entry,
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: true,
        preference: SourcePreference::Only(SourceKey::Local(local_path.clone())),
    };
    let options = source_options(&request.entry, Some(&store));
    assert!(options.iter().any(|option| {
        option.key == SourceKey::Local(local_path.clone())
            && option.readiness == SourceReadiness::NeedsVerification
    }));
    assert!(matches!(
        resolve(&request, || Ok(store.clone()), || panic!("network not expected")),
        Ok(Route::Ready(source)) if source.source == SoundSource::LocalFile
    ));

    let mut settings = crate::playback::PlaybackPreferences {
        fallback: false,
        ..Default::default()
    };
    settings.order.swap(0, 3);
    let explicit = std::mem::replace(
        &mut request.preference,
        SourcePreference::Ranked {
            original: false,
            uncensored: false,
            settings,
        },
    );
    assert!(
        resolve(
            &request,
            || Ok(store.clone()),
            || panic!("network not expected")
        )
        .is_err()
    );
    request.preference = explicit;
    assert_eq!(
        db.execute(
            "UPDATE local_playlist_track SET title=?1 WHERE playlist_id=?2",
            ("Recording (Explicit)", playlist),
        )
        .unwrap(),
        1,
    );
    let mut explicit_recording = request.entry.clone();
    explicit_recording.track.title = "Recording (Explicit)".into();
    assert!(matches!(
        automatic.matching_selection(&store, &explicit_recording),
        Some(source) if source.candidate == Candidate::MatchedFile(local_path.clone())
    ));
    explicit_recording.track.title = "Recording (Clean)".into();
    assert!(
        automatic
            .matching_selection(&store, &explicit_recording)
            .is_none()
    );
    request.entry.track.title = "Recording (Explicit)".into();
    let mut changed = fs::read(&path).unwrap();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&path, changed).unwrap();
    assert!(
        resolve(
            &request,
            || Ok(store.clone()),
            || panic!("network not expected")
        )
        .is_err()
    );
}

#[test]
fn same_leaf_outside_the_profiles_library_is_not_a_managed_file() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path().join("profile")).unwrap();
    let outside = profile.path().join("user/torrent-acquisition/library");
    fs::create_dir_all(&outside).unwrap();
    assert!(!is_managed_candidate(&store, &outside.join("same.flac")));
}
