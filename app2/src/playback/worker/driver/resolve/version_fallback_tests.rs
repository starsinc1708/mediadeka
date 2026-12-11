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
fn unavailable_uncensored_version_preserves_the_ordinary_offline_source() {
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
        result.fallback
    };
    let fallback = load(&request, &path).unwrap();
    assert!(fallback.version_label().is_some());
    assert!(fallback.profile_label().is_none());

    request.preference =
        SourcePreference::ProfilePriority(ProviderId::YandexMusic, Some("offline".into()));
    let fallback = load(&request, &path).unwrap();
    assert!(fallback.version_label().is_some());
    assert!(fallback.profile_label().is_some());

    request.preference = SourcePreference::Only(SourceKey::Cached(path.clone()));
    assert_eq!(load(&request, &path), None);

    request.preference = SourcePreference::Priority(SourcePriority::PreferLocal);
    assert_eq!(load(&request, &path), None);

    request.preference =
        SourcePreference::StrictProfile(ProviderId::YandexMusic, Some("offline".into()));
    assert!(matches!(
        resolve(&request, || Ok(store.clone()), || panic!("strict profile was absent")),
        Err(Failure::Track(message)) if message == crate::trf!(
            "playback.strict-source-unavailable", provider = ProviderId::YandexMusic.display_name()
        )
    ));

    request.preference = SourcePreference::Automatic;
    request.prefer_uncensored = false;
    assert_eq!(load(&request, &path), None);

    request.prefer_uncensored = true;
    request.entry = entry(ProviderId::Spotify, "0000000000000000000001");
    let other_path = seed_cache(&request.entry);
    assert_eq!(load(&request, &other_path), None);
}
