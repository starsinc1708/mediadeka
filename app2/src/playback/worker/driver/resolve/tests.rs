use std::{
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use lofty::{config::WriteOptions, ogg::tag::VorbisComments, tag::TagExt};

use crate::{
    music::likes::LikeIdentity,
    playback::{Playback, Status, quality::validate, tests::windows::Loopback},
    playlist::{PlaylistKey, PlaylistTrack},
};

use super::*;

fn entry() -> QueueEntry {
    QueueEntry {
        playlist: PlaylistKey::Source {
            provider: ProviderId::Spotify,
            id: "fixture-playlist".into(),
            profile: None,
        },
        playlist_revision: None,
        recommendations: Vec::new(),
        index: 0,
        track: PlaylistTrack {
            id: "0000000000000000000001".into(),
            title: "Cached recording".into(),
            artist: "Fixture".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(3),
            media: Some(Media::Provider {
                provider: ProviderId::Spotify,
                id: "0000000000000000000001".into(),
            }),
        },
    }
}

#[test]
fn strict_retry_rejects_an_absent_profile_even_with_a_playable_local_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let local = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let mut entry = entry();
    entry.track.media = Some(Media::File(local.path().to_owned()));
    let db = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    db.execute_batch(
        r#"INSERT INTO account VALUES ('jellyfin', 'B', 'Other account',
           '{"home":false,"profile_selection":false,"device_code":false}', 'binding-B');
           INSERT INTO account_source VALUES ('jellyfin', 'B');"#,
    )
    .unwrap();
    let request = Resolve {
        generation: 1,
        entry,
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: false,
        preference: SourcePreference::StrictProfile(ProviderId::Jellyfin, Some("A".into())),
    };
    assert!(matches!(
        resolve(
            &request,
            || Ok(store.clone()),
            || panic!("unexpected download")
        ),
        Err(Failure::Track(_))
    ));
}

#[test]
fn cancellation_stops_the_decision_before_provider_work() {
    let request = Resolve {
        generation: 1,
        entry: entry(),
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(true)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: false,
        preference: SourcePreference::Automatic,
    };
    assert!(
        matches!(resolve(&request, Store::open_default, || {}), Err(Failure::Track(message)) if message.contains("отменён"))
    );
}

#[test]
fn spotify_sources_keep_local_cache_and_provider_identity_exact() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&db).unwrap();
    db.execute_batch(
        r#"INSERT INTO account VALUES ('spotify', 'test', 'Spotify fixture',
            '{"home":false,"profile_selection":false,"device_code":false}', 'binding');
         INSERT INTO account_source VALUES ('spotify', 'test');
         INSERT INTO local_playlist(id,name) VALUES (1,'Fixture album');"#,
    )
    .unwrap();
    let exact = profile.path().join("exact.flac");
    let remaster = profile.path().join("remaster.wav");
    let cache_fixture = profile.path().join("download.wav");
    let mut entry = entry();
    entry.track.album = Some("Fixture album".into());
    let remote = LikeIdentity {
        profile: Some("test".into()),
        ..LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap()
    };
    let account = store.account(ProviderId::Spotify, "test").unwrap().unwrap();
    for (index, path, album) in [
        (0, &exact, "Fixture album"),
        (1, &remaster, "Fixture album (2025 remaster)"),
    ] {
        std::fs::write(path, b"fixture file").unwrap();
        let name = path.to_str().unwrap();
        db.execute(
            "INSERT INTO local_playlist_track(playlist_id,ordinal,path,title,artist,album,duration,added)
             VALUES(1,?1,?2,?3,?4,?5,3,'2026-01-01')",
            (index, name, &entry.track.title, &entry.track.artist, album),
        )
        .unwrap();
        let local = LikeIdentity {
            provider: None,
            profile: None,
            id: name.into(),
        };
        store
            .remember_track_confirmation(&local, &remote, &account)
            .unwrap();
    }
    std::fs::write(&cache_fixture, b"verified fixture content").unwrap();
    assert!(
        store
            .publish_cached_audio(
                &entry,
                &cache_fixture,
                &AudioQuality::new("pcm_s16le".into(), None, 48_000),
                Some(&account),
            )
            .unwrap()
    );
    let cached = store.cached_audio(&entry).unwrap().unwrap().path;
    let provider = SourceKey::Provider {
        provider: ProviderId::Spotify,
        profile: "test".into(),
        id: entry.track.id.clone(),
        binding: Box::new(account.clone()),
    };
    let options = source_options(&entry, Some(&store));
    assert_eq!(
        options
            .into_iter()
            .map(|option| option.key)
            .collect::<Vec<_>>(),
        [
            SourceKey::Local(exact.clone()),
            SourceKey::Cached(cached.clone()),
            provider
        ]
    );
    let mut request = Resolve {
        generation: 1,
        entry,
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: false,
        preference: SourcePreference::Automatic,
    };
    let resolve = |request: &Resolve| {
        super::resolve(
            request,
            || Ok(store.clone()),
            || panic!("unexpected download"),
        )
    };
    assert!(matches!(
        resolve(&request),
        Ok(Route::Ready(result)) if result.candidate == Candidate::MatchedFile(exact.clone())
    ));
    request
        .rejected
        .push((Candidate::MatchedFile(exact.clone()), "unreadable".into()));
    assert!(matches!(
        resolve(&request),
        Ok(Route::Ready(result)) if result.candidate == Candidate::Cached(cached.clone())
    ));
    request.rejected.clear();
    let mut settings = crate::playback::PlaybackPreferences::default();
    settings.order.swap(0, 1);
    settings.fallback = false;
    request.preference = SourcePreference::Ranked {
        uncensored: false,
        original: false,
        settings: settings.clone(),
    };
    assert!(matches!(resolve(&request), Err(Failure::Track(_))));
    settings.order.swap(1, 2);
    settings.fallback = true;
    request.preference = SourcePreference::Ranked {
        uncensored: false,
        original: false,
        settings: settings.clone(),
    };
    assert!(
        matches!(resolve(&request), Ok(Route::Ready(input)) if input.candidate == Candidate::MatchedFile(exact.clone()))
    );
    request.preference = SourcePreference::Ranked {
        uncensored: false,
        original: true,
        settings,
    };
    assert!(
        matches!(resolve(&request), Ok(Route::Ready(input)) if input.candidate == Candidate::Cached(cached.clone()))
    );
    request.preference = SourcePreference::Priority(SourcePriority::PreferLocal);
    assert!(matches!(
        resolve(&request),
        Ok(Route::Ready(result)) if result.candidate == Candidate::MatchedFile(exact.clone())
    ));
    for priority in [
        SourcePriority::PreferQuality,
        SourcePriority::PreferProvider(ProviderId::Spotify),
    ] {
        request.preference = SourcePreference::Priority(priority);
        assert!(matches!(
            resolve(&request),
            Ok(Route::AlbumReady(result, None)) if result.candidate == Candidate::Cached(cached.clone())
        ));
    }
    let original = include_bytes!("../../../../../tests/torrent_acquisition_chain/one.flac");
    std::fs::write(&exact, original).unwrap();
    let mut tag = VorbisComments::new();
    tag.insert("ITUNESADVISORY".into(), "2".into());
    tag.save_to_path(&exact, WriteOptions::default()).unwrap();
    let provider_media = request.entry.track.media.clone();
    request.preference = SourcePreference::Only(SourceKey::Local(exact.clone()));
    let manual_sources = [
        (
            provider_media.clone(),
            Candidate::MatchedFile(exact.clone()),
        ),
        (Some(Media::File(exact.clone())), Candidate::File),
    ];
    for (media, candidate) in manual_sources {
        request.entry.track.media = media;
        let Ok(Route::Ready(selected)) = resolve(&request) else {
            panic!("manually selected local file unavailable");
        };
        assert_eq!(selected.candidate, candidate);
        assert_eq!(selected.content_version, ContentVersion::Clean);
        assert!(
            selected
                .file_guard
                .as_ref()
                .unwrap()
                .matches_path(&exact)
                .unwrap()
        );
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&exact)
                .is_err()
        );
        drop(selected);
        assert!(std::fs::OpenOptions::new().write(true).open(&exact).is_ok());
    }
    request.entry.track.media = provider_media;
    request.preference = SourcePreference::Only(SourceKey::Cached(cached.clone()));
    let Ok(Route::Ready(mut offline)) = resolve(&request) else {
        panic!("cached selection unavailable");
    };
    assert_eq!(offline.candidate, Candidate::Cached(cached));
    assert!(offline.statistics_eligible && offline.account.is_some());
    let mut live = offline.clone();
    live.source = SoundSource::Soloist;
    assert!(store.forget_music_account(&account).unwrap());
    let current = |account: &Account| store.account_binding_is_current(account).unwrap();
    assert!(live.revalidate_account(false, current).is_err());
    offline.revalidate_account(false, current).unwrap();
    assert!(!offline.statistics_eligible && offline.account.is_none());
    for key in [
        SourceKey::Local(remaster),
        SourceKey::Cached(cache_fixture),
        SourceKey::Provider {
            provider: ProviderId::Spotify,
            profile: "test".into(),
            id: "0000000000000000000002".into(),
            binding: Box::new(account.clone()),
        },
    ] {
        request.preference = SourcePreference::Only(key);
        assert!(matches!(resolve(&request), Err(Failure::Track(_))));
    }
}

#[test]
fn album_fallback_skips_attempted_original_but_keeps_another_exact_recording() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let cancelled = AtomicBool::new(false);
    let mut decision = Decision::new(&cancelled, &[], false, Preparation::Playback);
    let provider = ProviderId::SoundCloud;
    let source = |id: &str| Candidate::Provider {
        provider,
        profile: "test-profile".into(),
        id: id.into(),
    };
    decision.tried.push(source("111"));
    decision.tried.push(Candidate::AlbumDownload {
        provider,
        profile: "test-profile".into(),
        id: "111".into(),
    });
    assert!(matches!(
        decision.direct(&store, &entry(), source("111"), "fixture", &mut None),
        Ok(None)
    ));
    assert!(decision.downloads.is_empty());
    assert!(matches!(
        decision.direct(&store, &entry(), source("222"), "fixture", &mut None),
        Ok(None)
    ));
    assert_eq!(decision.downloads, [source("222")]);
}

#[test]
fn rejected_uncensored_yandex_recording_keeps_the_ordinary_provider_candidate() {
    let cancelled = AtomicBool::new(false);
    let replacement = Candidate::UncensoredYandex {
        profile: "7".into(),
        id: "149665384".into(),
    };
    let normal = Candidate::Provider {
        provider: ProviderId::YandexMusic,
        profile: "7".into(),
        id: "149360077".into(),
    };
    let rejected = [(replacement.clone(), String::new())];
    let decision = Decision::new(&cancelled, &rejected, false, Preparation::Playback);

    assert!(decision.rejected(&replacement));
    assert!(!decision.rejected(&normal));
}

#[test]
fn yandex_origin_account_respects_the_playlist_profile() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let db = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&db).unwrap();
    db.execute_batch(
        "INSERT INTO account VALUES ('yandex-music', '7', 'Fixture',
            '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'binding');
         INSERT INTO account_source VALUES ('yandex-music', '7');",
    )
    .unwrap();
    let provider = ProviderId::YandexMusic;
    let mut entry = entry();
    entry.playlist = PlaylistKey::Source {
        provider,
        id: "fixture".into(),
        profile: Some("8".into()),
    };
    assert!(origin_account(&store, &entry, provider).unwrap().is_none());
    entry.playlist = PlaylistKey::Source {
        provider,
        id: "fixture".into(),
        profile: Some("7".into()),
    };
    assert_eq!(
        origin_account(&store, &entry, provider)
            .unwrap()
            .unwrap()
            .profile
            .id,
        "7"
    );
    entry.playlist = PlaylistKey::Local(1);
    assert_eq!(
        origin_account(&store, &entry, provider)
            .unwrap()
            .unwrap()
            .profile
            .id,
        "7"
    );
}

#[test]
#[ignore = "requires libmpv, WASAPI and a 3-second MEDIADEKA_AUDIO_CACHE_FIXTURE"]
fn windows_stage5_profile_cache_reopens_offline_and_drives_the_queue() {
    const CHILD: &str = "MEDIADEKA_STAGE5_OFFLINE_CHILD";
    let fixture = PathBuf::from(std::env::var_os("MEDIADEKA_AUDIO_CACHE_FIXTURE").unwrap());
    let entry = entry();
    if std::env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let quality = validate(&fixture, entry.track.duration, &AtomicBool::new(false)).unwrap();
        assert!(
            store
                .publish_cached_audio(&entry, &fixture, &quality, None)
                .unwrap()
        );
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "windows_stage5_profile_cache_reopens_offline_and_drives_the_queue",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .output()
            .unwrap();
        print!("{}", String::from_utf8_lossy(&child.stdout));
        eprint!("{}", String::from_utf8_lossy(&child.stderr));
        assert!(child.status.success());
        return;
    }
    let store = Store::open_default().unwrap();
    let cached = store.cached_audio(&entry).unwrap().unwrap();
    assert_eq!(store.cached_recordings().unwrap().len(), 1);
    let mut direct = entry.clone();
    direct.track.media = Some(Media::File(fixture));
    let meter = Loopback::start();
    let mut playback = Playback::new();
    playback.set_volume(0.3);
    playback.play(vec![direct, entry.clone()], 0);
    wait(&mut playback, |playback| {
        playback.sound_source() == Some(&SoundSource::LocalFile)
    });
    let first = meter.wait(|peak| peak > 0.0001);
    playback.next();
    wait(&mut playback, |playback| {
        playback.sound_source() == Some(&SoundSource::Cached) && playback.position() > 0.1
    });
    let started = playback.take_sound_started().unwrap();
    store.record_sound(&started).unwrap();
    assert_eq!(
        playback.audio_quality().unwrap().codec,
        cached.quality.codec
    );
    assert_eq!(
        playback.audio_quality().unwrap().sample_rate_hz,
        cached.quality.sample_rate_hz
    );
    let restored = meter.wait(|peak| peak > 0.0001);
    let history = store.listening_history().unwrap().remove(0);
    assert_eq!(history.source, SoundSource::Cached);
    assert_eq!(history.details, started.details);
    assert!(history.details.time_to_sound_ms.is_some());
    println!(
        "WASAPI local_peak={first:.6}, cache_peak={restored:.6}, position={:.3}s, quality={}, startup={:?} ms",
        playback.position(),
        cached.quality.label(),
        history.details.time_to_sound_ms
    );
    let mut missing = entry;
    missing.track.id = "0000000000000000000002".into();
    missing.track.media = Some(Media::Provider {
        provider: ProviderId::Spotify,
        id: missing.track.id.clone(),
    });
    playback.play(vec![missing], 0);
    wait(
        &mut playback,
        |playback| matches!(playback.status(), Status::Failed(message) if message.contains("В кэше нет готовой копии")),
    );
    assert!(playback.sound_source().is_none());
}

fn wait(playback: &mut Playback, ready: impl Fn(&Playback) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(7);
    while !ready(playback) {
        playback.poll();
        assert!(
            Instant::now() < deadline,
            "playback: {:?}",
            playback.status()
        );
        thread::sleep(Duration::from_millis(20));
    }
}
