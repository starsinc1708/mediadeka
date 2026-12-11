use super::*;

#[test]
fn same_day_writers_preserve_snapshot_until_refresh_and_recover_after_clock_rollback() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let track = directory.path().join("fixture.wav");
    fs::write(&track, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
    store.create_local_playlist("Fixture", &[track]).unwrap();
    let key = Key {
        category: Category::RecentlyAdded,
        space: Space::Local,
        mode: Mode::Familiar,
    };
    let day = key.category.today();
    let cancelled = AtomicBool::new(false);
    let generate_at = |at, refresh| {
        generate(&store, key, day, at, refresh, &cancelled)
            .unwrap()
            .unwrap()
    };

    let barrier = std::sync::Barrier::new(2);
    let generate_together = |at| {
        barrier.wait();
        generate_at(at, false)
    };
    let (first, second) = std::thread::scope(|scope| {
        let early = scope.spawn(|| generate_together(10));
        let late = scope.spawn(|| generate_together(20));
        (early.join().unwrap(), late.join().unwrap())
    });
    assert_eq!(first.generated_at, second.generated_at);
    assert_eq!(generate_at(21, false).generated_at, first.generated_at);
    assert_eq!(generate_at(30, true).generated_at, 30);
    assert_eq!(generate_at(25, true).generated_at, 30);

    let other = Key {
        space: Space::All,
        ..key
    };
    assert!(load(&store, other, day, &cancelled).unwrap().is_none());
    let mut future = first;
    future.day = day + 1;
    let slot = directory.path().join("daily-mixes").join(key.slot());
    fs::write(&slot, serde_json::to_vec(&future).unwrap()).unwrap();
    assert!(load(&store, key, day, &cancelled).unwrap().is_none());
    assert_eq!(generate_at(5, false).generated_at, 5);
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    let persisted = load(&reopened, key, day, &cancelled).unwrap().unwrap();
    assert_eq!(
        (
            persisted.day,
            persisted.generated_at,
            persisted.tracks.len()
        ),
        (day, 5, 1)
    );
}

#[test]
fn existing_file_with_different_indexed_metadata_does_not_inherit_a_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let paths = ["first", "replacement", "unplugged", "last"].map(|name| {
        let path = directory.path().join(format!("{name}.wav"));
        fs::write(&path, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
        path
    });
    let playlist = store.create_local_playlist("Fixture", &paths).unwrap();
    let entries: Vec<_> = store
        .local_playlist(playlist)
        .unwrap()
        .unwrap()
        .tracks
        .into_iter()
        .enumerate()
        .map(|(index, track)| DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: Vec::new(),
            repeat_plays: None,
            last_played: None,
            favorite_artist: None,
        })
        .collect();
    assert_eq!(entries.len(), 4);
    let unchanged = [
        entries[0].entry.track.id.clone(),
        entries[3].entry.track.id.clone(),
    ];
    let database = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&database).unwrap();
    let changed = database
        .execute(
            "UPDATE local_playlist_track SET title = 'Different recording' WHERE path = ?1",
            [&entries[1].entry.track.id],
        )
        .unwrap();
    assert_eq!(changed, 1);
    fs::remove_file(&entries[2].entry.track.id).unwrap();

    let accepted = available_tracks(
        &store,
        Category::Daily,
        Category::Daily.today(),
        entries,
        &AtomicBool::new(false),
    )
    .unwrap();
    let actual = accepted
        .into_iter()
        .map(|track| track.entry.track.id)
        .collect::<Vec<_>>();
    assert_eq!(actual, unchanged);
}

#[test]
fn save_mix_keeps_only_unchanged_files_from_its_own_library_in_snapshot_order() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let paths = ["z-first", "changed", "removed", "a-last"].map(|name| {
        let path = directory.path().join(format!("{name}.wav"));
        fs::write(&path, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
        path
    });
    let playlist = store.create_local_playlist("Fixture", &paths).unwrap();
    let entries: Vec<_> = store
        .local_playlist(playlist)
        .unwrap()
        .unwrap()
        .tracks
        .into_iter()
        .enumerate()
        .map(|(index, track)| QueueEntry {
            playlist: PlaylistKey::Local(playlist),
            playlist_revision: None,
            index,
            track,
            recommendations: Vec::new(),
        })
        .collect();

    let database = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&database).unwrap();
    database
        .execute(
            "UPDATE local_playlist_track SET title = 'Different recording' WHERE path = ?1",
            [&entries[1].track.id],
        )
        .unwrap();
    database
        .execute(
            "DELETE FROM local_playlist_track WHERE path = ?1",
            [&entries[2].track.id],
        )
        .unwrap();
    assert!(paths.iter().all(|path| path.is_file()));

    let other_directory = tempfile::tempdir().unwrap();
    let other_store = Store::open(other_directory.path()).unwrap();
    assert!(save_local_mix(&other_store, "Foreign snapshot", &entries).is_err());
    assert!(other_store.local_playlists().unwrap().is_empty());
    assert!(save_local_mix(&store, "Stale snapshot", &entries[1..3]).is_err());
    assert_eq!(store.local_playlists().unwrap().len(), 1);

    let (saved, count) = save_local_mix(&store, "Valid part", &entries).unwrap();
    assert_eq!(count, 2);
    let list = store.local_playlist(saved).unwrap().unwrap();
    let actual: Vec<_> = list.tracks.iter().map(|track| track.id.as_str()).collect();
    assert_eq!(
        actual,
        [entries[0].track.id.as_str(), entries[3].track.id.as_str()]
    );
}

#[test]
fn offline_forgotten_favorites_from_measured_history_and_own_like() {
    use crate::{music::likes::LikeIdentity, playback::ListeningCheckpoint};

    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let names = ["forgotten", "not-liked", "no-recent-coverage"];
    let paths = names.map(|name| {
        let path = profile.path().join(format!("{name}.wav"));
        let mut wave = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
        wave.resize(32_044, 0);
        fs::write(&path, wave).unwrap();
        path
    });
    let playlist = PlaylistKey::Local(store.create_local_playlist("Only local", &paths).unwrap());
    let PlaylistKey::Local(id) = playlist else {
        unreachable!()
    };
    let tracks = store.local_playlist(id).unwrap().unwrap().tracks;
    assert!(tracks.iter().all(|track| track.duration == Some(2)));
    let day = Category::ForgottenFavorites.today();
    let now = chrono::DateTime::from_timestamp(day * DAY, 0)
        .unwrap()
        .date_naive();
    let old = now.checked_sub_days(chrono::Days::new(120)).unwrap();
    let recent = now.checked_sub_days(chrono::Days::new(2)).unwrap();
    let checkpoint = |index: usize, day, play_id: &str| ListeningCheckpoint {
        play_id: play_id.to_owned(),
        day,
        listened_ms: 1_500,
        playlist: playlist.clone(),
        track: tracks[index].clone(),
        account: None,
        metadata_account: None,
    };
    let key = Key {
        category: Category::ForgottenFavorites,
        space: Space::Local,
        mode: Mode::Familiar,
    };
    let cancelled = AtomicBool::new(false);
    assert!(
        generate(&store, key, day, 1, false, &cancelled)
            .unwrap()
            .is_none()
    );
    store
        .write_listening_stats(&[checkpoint(0, old, "local-a"), checkpoint(1, old, "local-b")])
        .unwrap();
    let identity = LikeIdentity::from_track(&playlist, &tracks[0]).unwrap();
    store
        .set_local_like(&identity, &tracks[0], true, &cancelled)
        .unwrap();
    assert!(
        generate(&store, key, day, 2, false, &cancelled)
            .unwrap()
            .is_none()
    );
    store
        .write_listening_stats(&[checkpoint(2, recent, "local-recent")])
        .unwrap();
    assert!(
        generate(&store, key, day, 3, false, &AtomicBool::new(true))
            .unwrap()
            .is_none()
    );

    let mix = generate(&store, key, day, 4, false, &cancelled)
        .unwrap()
        .unwrap();
    assert_eq!(mix.tracks.len(), 1);
    let picked = &mix.tracks[0];
    assert_eq!(picked.entry.track.id, tracks[0].id);
    assert_eq!(picked.last_played, Some(old.to_string()));
    assert!(picked.reasons.iter().any(|basis| matches!(
        basis,
        Basis::Taste(crate::music::recommendations::taste::Reason::LikedRecording)
    )));
    assert!(
        picked
            .reasons
            .iter()
            .any(|basis| matches!(basis, Basis::LocalLibrary))
    );

    drop(store);
    let store = Store::open(profile.path()).unwrap();
    assert!(
        load(
            &store,
            Key {
                space: Space::All,
                ..key
            },
            day,
            &cancelled
        )
        .unwrap()
        .is_none()
    );
    let restored = load(&store, key, day, &cancelled).unwrap().unwrap();
    assert_eq!(restored.generated_at, 4);
    assert_eq!(restored.tracks[0].entry.track.id, tracks[0].id);
    store
        .set_local_like(&identity, &tracks[0], false, &cancelled)
        .unwrap();
    assert!(load(&store, key, day, &cancelled).unwrap().is_none());
    store
        .set_local_like(&identity, &tracks[0], true, &cancelled)
        .unwrap();
    fs::remove_file(&tracks[0].id).unwrap();
    assert!(load(&store, key, day, &cancelled).unwrap().is_none());
}

#[test]
fn daily_hides_only_exact_local_reactions_on_reopen_and_before_play() {
    use crate::providers::ProviderId;

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let paths = ["z-first", "hidden", "a-last"].map(|name| {
        let path = directory.path().join(format!("{name}.wav"));
        fs::write(&path, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
        path
    });
    let playlist = store.create_local_playlist("Fixture", &paths).unwrap();
    let tracks: Vec<_> = store
        .local_playlist(playlist)
        .unwrap()
        .unwrap()
        .tracks
        .into_iter()
        .enumerate()
        .map(|(index, track)| DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![Basis::LocalLibrary],
            repeat_plays: None,
            last_played: None,
            favorite_artist: None,
        })
        .collect();
    assert_eq!(tracks.len(), 3);
    let key = Key {
        category: Category::Daily,
        space: Space::Local,
        mode: Mode::Familiar,
    };
    let other_key = Key {
        space: Space::All,
        ..key
    };
    let day = key.category.today();
    let cancelled = AtomicBool::new(false);
    let directory_path = directory.path().join("daily-mixes");
    fs::create_dir(&directory_path).unwrap();
    for key in [key, other_key] {
        let mix = DailyMix {
            version: VERSION,
            slot: key.slot().into(),
            day,
            generated_at: 21,
            tracks: tracks.clone(),
        };
        fs::write(
            directory_path.join(key.slot()),
            serde_json::to_vec(&mix).unwrap(),
        )
        .unwrap();
    }

    let hidden =
        LikeIdentity::from_track(&tracks[1].entry.playlist, &tracks[1].entry.track).unwrap();
    assert!(hidden.provider.is_none() && hidden.profile.is_none());
    {
        let db = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
        db.execute_batch(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES ('yandex-music', 'another-profile', 'Fixture', '{}', 'fixture-reference');
             INSERT INTO account_source (provider, profile_id)
             VALUES ('yandex-music', 'another-profile');",
        )
        .unwrap();
    }
    store
        .write_recommendation_reaction(
            &LikeIdentity {
                provider: Some(ProviderId::YandexMusic),
                profile: Some("another-profile".into()),
                id: hidden.id.clone(),
            },
            Reaction::Hide,
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        load(&store, key, day, &cancelled)
            .unwrap()
            .unwrap()
            .tracks
            .len(),
        3
    );

    store
        .write_recommendation_reaction(&hidden, Reaction::Hide, None, None)
        .unwrap();
    let expected = [
        tracks[0].entry.track.id.as_str(),
        tracks[2].entry.track.id.as_str(),
    ];
    let assert_remaining = |remaining: &[DailyTrack]| {
        assert_eq!(
            remaining
                .iter()
                .map(|track| track.entry.track.id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    };
    let before_play =
        available_tracks(&store, Category::Daily, day, tracks.clone(), &cancelled).unwrap();
    assert_remaining(&before_play);
    drop(store);

    let reopened = Store::open(directory.path()).unwrap();
    for key in [key, other_key] {
        let visible = load(&reopened, key, day, &cancelled).unwrap().unwrap();
        assert_eq!((visible.day, visible.generated_at), (day, 21));
        assert_remaining(&visible.tracks);
        let persisted = read(&directory_path.join(key.slot()), key).unwrap();
        assert_eq!(persisted.tracks.len(), 3);
    }
}

#[test]
fn weekly_requires_file_history_and_rechecks_index_dates_after_restart() {
    use crate::playback::SoundSource;

    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let paths = ["first", "second", "third"].map(|name| {
        let path = profile.path().join(format!("{name}.wav"));
        fs::write(&path, b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0").unwrap();
        path
    });
    let playlist = store.create_local_playlist("Weekly", &paths).unwrap();
    let local = PlaylistKey::Local(playlist);
    let tracks = store.local_playlist(playlist).unwrap().unwrap().tracks;
    let key = Key {
        category: Category::WeeklyDiscoveries,
        space: Space::Local,
        mode: Mode::Familiar,
    };
    let week = key.category.today();
    let (oldest, newest) = recent_dates(week, WEEKLY_CANDIDATE_DAYS).unwrap();
    let database = profile.path().join("mediadeka.sqlite3");
    let db = rusqlite::Connection::open(&database).unwrap();
    crate::storage::register_functions(&db).unwrap();
    for (index, track) in tracks.iter().enumerate() {
        db.execute(
            "UPDATE local_playlist_track SET artist = ?1, added = ?2 WHERE path = ?3",
            rusqlite::params![format!("Discovery {index}"), newest.to_string(), track.id],
        )
        .unwrap();
    }
    let history = |number: usize, file: bool, days: i64| {
        let mut track = tracks[0].clone();
        track.artist = format!("Observed {number}");
        let path = profile.path().join(format!("observed-{number}.wav"));
        track.id = path.to_str().unwrap().to_owned();
        track.media = Some(if file {
            Media::File(path)
        } else {
            Media::Url("https://example.invalid/fixture".into())
        });
        store
            .record_history(
                &local,
                &track,
                if file {
                    SoundSource::LocalFile
                } else {
                    SoundSource::Link
                },
            )
            .unwrap();
        db.execute(
            "UPDATE listening_history SET started = ?1 WHERE id = (SELECT MAX(id) FROM listening_history)",
            [chrono::Utc::now().timestamp() - days * DAY],
        )
        .unwrap();
    };
    history(0, false, 40);
    for artist in 1..=3 {
        history(artist, true, 1);
    }
    let cancel = AtomicBool::new(false);
    assert!(
        generate(&store, key, week, 1, false, &cancel)
            .unwrap()
            .is_none()
    );
    history(4, true, 40);
    let first = generate(&store, key, week, 2, false, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(first.tracks.len(), 3);
    let ids: Vec<_> = first
        .tracks
        .iter()
        .map(|t| t.entry.track.id.clone())
        .collect();
    drop(store);
    db.execute(
        "UPDATE local_playlist_track SET added = ?1 WHERE path = ?2",
        rusqlite::params![oldest.pred_opt().unwrap().to_string(), &ids[1]],
    )
    .unwrap();
    db.execute(
        "UPDATE local_playlist_track SET added = ?1 WHERE path = ?2",
        rusqlite::params![oldest.to_string(), &ids[0]],
    )
    .unwrap();
    let reopened = Store::open(profile.path()).unwrap();
    let restored = load(&reopened, key, week, &cancel).unwrap().unwrap();
    assert_eq!(restored.generated_at, 2);
    assert_eq!(
        restored
            .tracks
            .iter()
            .map(|t| &t.entry.track.id)
            .collect::<Vec<_>>(),
        [&ids[0], &ids[2]]
    );
}
