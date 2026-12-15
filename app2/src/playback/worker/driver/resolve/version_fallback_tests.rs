use crate::playlist::{PlaylistKey, PlaylistTrack};

use super::*;

fn entry(provider: ProviderId, id: &str) -> QueueEntry {
    QueueEntry {
        playlist: PlaylistKey::Source {
            provider,
            id: "fixture-playlist".into(),
            profile: None,
        },
        playlist_revision: None,
        recommendations: Vec::new(),
        index: 0,
        track: PlaylistTrack {
            id: id.into(),
            title: "Unknown version".into(),
            artist: "Fixture artist".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(3),
            media: Some(Media::Provider {
                provider,
                id: id.into(),
            }),
        },
    }
}

#[test]
fn unverified_offline_audio_requires_an_explicit_source_choice() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let file = dir.path().join("fixture.wav");
    std::fs::write(&file, b"offline audio fixture").unwrap();
    let seed_cache = |entry: &QueueEntry| {
        assert!(
            store
                .publish_cached_audio(
                    entry,
                    &file,
                    &AudioQuality::new("pcm_s16le".into(), None, 48_000),
                    None
                )
                .unwrap()
        );
        store.cached_audio(entry).unwrap().unwrap().path
    };
    let yandex_entry = entry(ProviderId::YandexMusic, "199999998");
    let path = seed_cache(&yandex_entry);
    let mut request = Resolve {
        generation: 1,
        entry: yandex_entry,
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: true,
        preference: SourcePreference::Automatic,
    };
    let load = |request: &Resolve, path: &std::path::Path| {
        let Ok(Route::Ready(result)) = resolve(
            request,
            || Ok(store.clone()),
            || panic!("offline fixture must not start a download"),
        ) else {
            panic!("expected an ordinary cached source");
        };
        assert_eq!(result.source, SoundSource::Cached);
        assert_eq!(result.candidate, Candidate::Cached(path.to_owned()));
        assert!(!result.candidate.is_uncensored());
        assert_eq!(result.content_version, ContentVersion::Unknown);
        result.fallback
    };
    let assert_unavailable = |request: &Resolve| {
        assert!(matches!(
            resolve(request, || Ok(store.clone()), || panic!("offline fixture must not start a download")),
            Err(Failure::Track(message)) if message.contains(crate::tr!("playback.uncensored-version-unavailable"))
        ));
    };
    assert_unavailable(&request);

    request.preference =
        SourcePreference::ProfilePriority(ProviderId::YandexMusic, Some("offline".into()));
    assert_unavailable(&request);

    request.preference = SourcePreference::Only(SourceKey::Cached(path.clone()));
    assert_eq!(load(&request, &path), None);

    request.preference = SourcePreference::Priority(SourcePriority::PreferLocal);
    assert_unavailable(&request);

    request.preference =
        SourcePreference::StrictProfile(ProviderId::YandexMusic, Some("offline".into()));
    assert!(matches!(
        resolve(&request, || Ok(store.clone()), || panic!("strict profile was absent")),
        Err(Failure::Track(message)) if message.contains(&crate::trf!(
            "playback.strict-source-unavailable", provider = ProviderId::YandexMusic.display_name()
        ))
    ));

    request.preference = SourcePreference::Automatic;
    request.prefer_uncensored = false;
    assert_eq!(load(&request, &path), None);

    request.prefer_uncensored = true;
    request.entry = entry(ProviderId::Spotify, "0000000000000000000001");
    seed_cache(&request.entry);
    assert_unavailable(&request);
}

#[cfg(all(windows, feature = "capture"))]
#[test]
#[ignore = "requires libmpv null output and a local MEDIADEKA_AUDIO_CACHE_FIXTURE"]
fn windows_cache_guard_pins_automatic_and_manual_sources_until_loaded() {
    use std::{fs, time::Instant};

    use super::super::{Driver, Status};

    assert_eq!(
        std::env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let fixture = PathBuf::from(std::env::var_os("MEDIADEKA_AUDIO_CACHE_FIXTURE").unwrap());
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let entry = entry(ProviderId::YandexMusic, "199999998");
    let quality = AudioQuality::new("flac".into(), None, 16_000);
    assert!(
        store
            .publish_cached_audio(&entry, &fixture, &quality, None)
            .unwrap()
    );
    let path = store.cached_audio(&entry).unwrap().unwrap().path;
    let moved = profile.path().join("moved");
    let replacement = profile.path().join("replacement");
    let fixture_size = fs::metadata(&fixture).unwrap().len();
    let other = fs::File::create(&replacement).unwrap();
    other.set_len(fixture_size).unwrap();
    drop(other);
    assert!(PreparedFileGuard::open_cached(&path, fixture_size + 1).is_err());
    let choose = |preference, prefer_uncensored| {
        let request = Resolve {
            generation: 1,
            entry: entry.clone(),
            room_account: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            rejected: Vec::new(),
            setup_failed: false,
            prefetched: None,
            prefer_uncensored,
            preference,
        };
        let Ok(Route::Ready(input)) = resolve(
            &request,
            || Ok(store.clone()),
            || panic!("cache fixture must not start a download"),
        ) else {
            panic!("expected cache playback");
        };
        assert_eq!(input.source, SoundSource::Cached);
        assert_eq!(input.content_version, ContentVersion::Unknown);
        assert_eq!(input.candidate, Candidate::Cached(path.clone()));
        assert!(
            input
                .file_guard
                .as_ref()
                .unwrap()
                .matches_path(&path)
                .unwrap()
        );
        assert!(fs::rename(&replacement, &path).is_err());
        input
    };
    let manual = SourcePreference::Only(SourceKey::Cached(path.clone()));
    for (preference, manual_choice) in
        [(SourcePreference::Automatic, false), (manual.clone(), true)]
    {
        let started_at = Instant::now();
        let input = choose(preference, manual_choice);
        let resolved_after = started_at.elapsed();
        let mut driver = Driver::default();
        driver.load(*input).unwrap();
        assert!(driver.file.as_ref().unwrap().file_guard.is_some());
        assert!(fs::rename(&replacement, &path).is_err());
        assert!(fs::rename(&path, &moved).is_err());

        let deadline = Instant::now() + Duration::from_secs(8);
        while driver.frame.status != Status::Playing || driver.frame.position <= 0.02 {
            assert!(
                Instant::now() < deadline,
                "cache start: {:?}",
                driver.frame.status
            );
            driver.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(driver.frame.output.as_deref(), Some("null"));
        let loaded = driver.file.as_ref().unwrap();
        assert!(loaded.loaded && loaded.file_guard.is_none());
        println!(
            "cache manual={manual_choice} version=Unknown output=null position={:.3}s resolve={resolved_after:?} start={:?}",
            driver.frame.position,
            started_at.elapsed()
        );
        driver.stop().unwrap();
        drop(driver);
        fs::rename(&path, &moved).unwrap();
        fs::rename(&moved, &path).unwrap();
    }

    let mut driver = Driver::default();
    driver.load(*choose(manual, true)).unwrap();
    assert!(driver.file.as_ref().unwrap().file_guard.is_some());
    driver.stop().unwrap();
    assert!(driver.file.is_none());
    drop(driver);
    fs::rename(&replacement, &path).unwrap();
}
