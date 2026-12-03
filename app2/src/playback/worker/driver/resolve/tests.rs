use std::{
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use crate::{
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
    };
    assert!(
        matches!(resolve(&request, Store::open_default, || {}), Err(Failure::Track(message)) if message.contains("отменён"))
    );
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
