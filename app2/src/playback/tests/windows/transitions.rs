use super::{
    Duration, Instant, Loopback, Playback, ProviderId, QueueEntry, Status, Store, wait_until,
};
use std::sync::atomic::AtomicBool;

use crate::{
    music::{ObjectKind, ObjectRef},
    playback::SoundSource,
    playlist::{Media, PlaylistKey},
    providers::{self, catalog},
};

const START_DEADLINE: Duration = Duration::from_secs(35);
const AUDIBLE: f32 = 0.0001;

#[cfg(feature = "capture")]
#[test]
#[ignore = "requires libmpv null output, a fresh profile and a local audio fixture over one second"]
fn windows_local_playlist_hands_off_the_actual_next_occurrence() {
    use std::{env, fs, path::PathBuf};

    use crate::playback::{ListeningEvent, ListeningOutcome, Repeat, tests::entry};

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(profile.read_dir().unwrap().next().is_none());
    let first = PathBuf::from(env::var_os("MEDIADEKA_AUDIO_FIXTURE").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let second = folder
        .path()
        .canonicalize()
        .unwrap()
        .join(first.file_name().unwrap());
    fs::copy(&first, &second).unwrap();
    let entries = vec![
        entry(0, Some(Media::File(first))),
        entry(1, Some(Media::File(second.clone()))),
        entry(2, Some(Media::File(second))),
    ];

    for (repeat, shuffle, start) in [
        (Repeat::Off, false, 0),
        (Repeat::All, false, 2),
        (Repeat::One, false, 0),
        (Repeat::Off, true, 0),
    ] {
        let mut playback = Playback::new();
        playback.repeat = repeat;
        playback.set_volume(0.37);
        playback.play(entries.clone(), start);
        if shuffle {
            playback.toggle_shuffle();
        }
        let next = match repeat {
            Repeat::All => 0,
            Repeat::One => start,
            Repeat::Off => start + 1,
        };
        let expected = playback.entries().nth(next).unwrap().index;
        let outgoing = playback.generation;
        wait_until(&mut playback, START_DEADLINE, |p| {
            p.status() == &Status::Playing && p.position() > 0.0
        });
        assert_eq!(playback.take_sound_started().unwrap().generation, outgoing);

        wait_until(&mut playback, START_DEADLINE, |p| p.generation != outgoing);
        assert_eq!(playback.automatic_start_from, None);
        assert_eq!(playback.current_index(), Some(next));
        assert_eq!(playback.current().unwrap().index, expected);
        assert_eq!(
            playback.take_completed_listening().unwrap().generation,
            outgoing
        );
        wait_until(&mut playback, START_DEADLINE, |p| {
            p.status() == &Status::Playing && p.position() > 0.0
        });
        assert_eq!(playback.frame.output.as_deref(), Some("null"));
        assert!((playback.volume() - 0.37).abs() < 0.001);
        let started = playback.take_sound_started().unwrap();
        assert_eq!(started.generation, playback.generation);
        assert_eq!(started.entry.index, expected);
        assert_eq!(started.source, SoundSource::LocalFile);
        assert!(playback.take_sound_started().is_none());
        let history = playback.take_listening_events();
        let [
            ListeningEvent::Started(first),
            ListeningEvent::Finished { id, outcome },
            ListeningEvent::Started(second),
        ] = history.as_slice()
        else {
            panic!("expected start, completion, start");
        };
        assert_eq!(first.entry.index, entries[start].index);
        assert_eq!(second.entry.index, expected);
        assert_eq!(*outcome, ListeningOutcome::Completed);
        assert_eq!(id, &first.id);
        assert!(!first.repeated);
        assert_eq!(second.repeated, repeat == Repeat::One);
        assert!(first.started_at <= second.started_at);
        assert_eq!(first.source, SoundSource::LocalFile);
        assert_eq!(second.source, SoundSource::LocalFile);
        assert!(playback.take_listening_events().is_empty());
    }

    let mut playback = Playback::new();
    playback.play(entries.clone(), 0);
    wait_until(&mut playback, START_DEADLINE, |p| {
        p.status() == &Status::Playing && p.position() > 0.1
    });
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 0);
    playback.play_queued(2);
    wait_until(&mut playback, START_DEADLINE, |p| {
        p.status() == &Status::Playing && p.position() > 0.0
    });
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 2);

    let missing = folder
        .path()
        .canonicalize()
        .unwrap()
        .join("unavailable.wav");
    playback.play(
        vec![entries[0].clone(), entry(1, Some(Media::File(missing)))],
        0,
    );
    wait_until(&mut playback, START_DEADLINE, |p| {
        p.status() == &Status::Playing && p.position() > 0.0
    });
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 0);
    wait_until(&mut playback, START_DEADLINE, |p| {
        matches!(p.status(), Status::Failed(_))
    });
    assert_eq!(playback.current_index(), Some(1));
    assert!(matches!(playback.status(), Status::Failed(message) if !message.is_empty()));
    assert!(playback.take_sound_started().is_none());
}

#[cfg(feature = "capture")]
#[test]
#[ignore = "requires libmpv null output, a fresh profile and two six-second local fixtures"]
fn windows_crossfade_records_the_overlap_once_on_promotion_and_cancellation() {
    use crate::playback::{ListeningEvent, ListeningOutcome};
    use std::{env, path::PathBuf, thread};

    use crate::playback::{
        tests::entry,
        transitions::{ReplayGain, TransitionPreferences},
    };

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(profile.read_dir().unwrap().next().is_none());
    let path = |name| PathBuf::from(env::var_os(name).unwrap());
    let entries = vec![
        entry(0, Some(Media::File(path("MEDIADEKA_CROSSFADE_OUTGOING")))),
        entry(1, Some(Media::File(path("MEDIADEKA_CROSSFADE_INCOMING")))),
    ];

    for cancel in [false, true] {
        let mut playback = Playback::new();
        playback.apply_transition_preferences(TransitionPreferences {
            replay_gain: ReplayGain::Off,
            crossfade_secs: 3,
        });
        playback.play(entries.clone(), 0);
        wait_until(&mut playback, START_DEADLINE, |p| {
            p.status() == &Status::Playing && p.position() > 0.1
        });
        let initial = playback.take_listening_starts();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].entry.index, 0);
        let outgoing = playback.generation;
        let deadline = Instant::now() + START_DEADLINE;
        let overlap = loop {
            playback.poll();
            assert_eq!(playback.generation, outgoing);
            assert_eq!(playback.current_index(), Some(0));
            let starts = playback.take_listening_starts();
            if !starts.is_empty() {
                assert_eq!(starts.len(), 1);
                break starts.into_iter().next().unwrap();
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(overlap.entry.index, 1);
        assert_eq!(overlap.source, SoundSource::LocalFile);

        if cancel {
            playback.seek(0.5);
            wait_until(&mut playback, START_DEADLINE, |p| {
                p.status() == &Status::Playing && (0.5..1.).contains(&p.position())
            });
            assert_eq!(playback.generation, outgoing);
            assert_eq!(playback.current_index(), Some(0));
        } else {
            wait_until(&mut playback, START_DEADLINE, |p| p.generation != outgoing);
            assert_eq!(
                playback.automatic_start_from,
                None,
                "crossfade fell back after the incoming decoder started: {:?}",
                playback.error(),
            );
            wait_until(&mut playback, START_DEADLINE, |p| {
                p.current_index() == Some(1) && p.status() == &Status::Playing
            });
            assert!(
                playback.position() > 0.5,
                "the handoff restarted at {:.3}s",
                playback.position(),
            );
            assert_eq!(playback.frame.sound_started_at, Some(overlap.started_at));
        }
        let history = playback.take_listening_events();
        if cancel {
            assert!(history.is_empty());
        } else {
            let [ListeningEvent::Finished { id, outcome }] = history.as_slice() else {
                panic!("promotion must complete the outgoing start once");
            };
            assert_eq!(id, &initial[0].id);
            assert_eq!(*outcome, ListeningOutcome::Completed);
        }
    }
}

#[cfg(feature = "capture")]
#[test]
#[ignore = "requires libmpv null output, a fresh profile and explicit local FLAC fixtures"]
fn windows_verified_file_handoff_obeys_preparation_policy() {
    use std::{env, path::PathBuf};

    use crate::playback::{
        AudioSource, PlaybackPreferences, PreparationStatus, SourcePriority, tests::entry,
    };

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(profile.read_dir().unwrap().next().is_none());
    let path = |name| PathBuf::from(env::var_os(name).unwrap());
    let entries = vec![
        entry(0, Some(Media::File(path("MEDIADEKA_EXPLICIT_OUTGOING")))),
        entry(1, Some(Media::File(path("MEDIADEKA_EXPLICIT_INCOMING")))),
    ];

    for (priority, prefer_explicit, preload) in [
        (SourcePriority::Automatic, true, true),
        (SourcePriority::Ordered, false, true),
        (SourcePriority::Automatic, true, false),
    ] {
        let mut playback = Playback::new();
        let mut settings = PlaybackPreferences {
            prefetch_count: u8::from(preload),
            ..PlaybackPreferences::default()
        };
        let local = settings
            .order
            .iter()
            .position(|source| *source == AudioSource::Local)
            .unwrap();
        settings.order.swap(0, local);
        playback.set_playback_preferences(settings);
        playback.set_source_priority(priority, None);
        playback.set_prefer_uncensored(prefer_explicit);
        playback.play(entries.clone(), 0);
        let outgoing = playback.generation;
        if preload {
            wait_until(&mut playback, START_DEADLINE, |p| {
                p.preparation()
                    .first()
                    .is_some_and(|item| item.status == PreparationStatus::AudioReady)
            });
        }
        wait_until(&mut playback, START_DEADLINE, |p| p.generation != outgoing);
        assert_eq!(
            playback.automatic_start_from.is_none(),
            preload,
            "{priority:?}"
        );
        wait_until(&mut playback, START_DEADLINE, |p| {
            p.current_index() == Some(1) && p.status() == &Status::Playing
        });
        assert_eq!(playback.sound_source(), Some(&SoundSource::LocalFile));
        if prefer_explicit {
            assert!(playback.is_uncensored());
        }
    }
}

#[test]
#[ignore = "requires an isolated profile with paired Spotify Soloist, SoundCloud, subscribed Yandex Music and WASAPI"]
fn windows_cross_provider_next_and_natural_transition() {
    assert!(
        std::env::var_os("MEDIADEKA_PROFILE_DIR").is_some(),
        "use an isolated test profile with paired Soloist"
    );
    let store = Store::open_default().unwrap();
    let soundcloud = recording(
        &store,
        ProviderId::SoundCloud,
        "MEDIADEKA_TRANSITION_SOUNDCLOUD_PLAYLIST",
        "1841554947",
    );
    let yandex = recording(
        &store,
        ProviderId::YandexMusic,
        "MEDIADEKA_TRANSITION_YANDEX",
        "10741527:1612097",
    );
    let spotify = std::env::var_os("MEDIADEKA_TRANSITION_OMIT_SOLOIST")
        .is_none()
        .then(|| {
            recording(
                &store,
                ProviderId::Spotify,
                "MEDIADEKA_TRANSITION_SPOTIFY",
                "2Fxmhks0bxGSBdJ92vM42m",
            )
        });
    let meter = Loopback::start();
    let mut playback = Playback::new();
    playback.set_volume(0.25);
    wait_until(&mut playback, START_DEADLINE, |p| {
        (p.volume() - 0.25).abs() < 0.001
    });

    let mut transitions = vec![(&soundcloud, &yandex), (&yandex, &soundcloud)];
    if let Some(spotify) = &spotify {
        transitions.extend([(spotify, &soundcloud), (&soundcloud, spotify)]);
    }
    for (from, to) in transitions {
        for manual in [true, false] {
            let mut next = to.clone();
            next.index = 1;
            playback.play(vec![from.clone(), next], 0);
            assert_playing(&mut playback, 0, from);
            meter.wait(|peak| peak > AUDIBLE);
            let started_at = if manual {
                playback.toggle_pause();
                wait_until(&mut playback, START_DEADLINE, |p| {
                    p.status() == &Status::Paused
                });
                meter.wait(|peak| peak < AUDIBLE);
                let requested = Instant::now();
                playback.next();
                requested
            } else {
                let duration = playback.duration().unwrap();
                playback.seek(duration - 1.5);
                wait_until(&mut playback, START_DEADLINE, |p| {
                    p.current_index() == Some(1)
                });
                Instant::now()
            };
            // Let the meter observe sound independently of the 25 ms transport poll.
            let first_manual_peak =
                manual.then(|| meter.wait_for(START_DEADLINE, |peak| peak > AUDIBLE));
            let manual_ms = manual.then(|| started_at.elapsed().as_millis());
            assert_playing(&mut playback, 1, to);
            let peak = first_manual_peak.unwrap_or_else(|| meter.wait(|peak| peak > AUDIBLE));
            let wasapi_ms = manual_ms.unwrap_or_else(|| started_at.elapsed().as_millis());
            let engine_ms = playback.sound_details().time_to_sound_ms.unwrap();
            let scenario = if manual {
                "Next from pause to signal"
            } else {
                "EOF advance to confirmed output (upper bound)"
            };
            println!(
                "{scenario}: {} → {}, WASAPI {wasapi_ms} ms, engine {engine_ms} ms, peak={peak:.6}",
                source(from).label(),
                source(to).label()
            );
        }
    }
}

fn source(entry: &QueueEntry) -> SoundSource {
    match entry.playlist.provider().unwrap() {
        ProviderId::Spotify => SoundSource::Soloist,
        provider => SoundSource::Stream(provider),
    }
}

fn assert_playing(playback: &mut Playback, position: usize, entry: &QueueEntry) {
    wait_until(playback, START_DEADLINE, |p| {
        p.current_index() == Some(position) && p.status() == &Status::Playing && p.position() > 0.10
    });
    assert_eq!(
        playback.sound_source(),
        Some(&source(entry)),
        "the expected native source for the selected entry"
    );
}

fn recording(store: &Store, provider: ProviderId, name: &str, default: &str) -> QueueEntry {
    let id = std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let account = store
        .preferred_account(provider)
        .unwrap()
        .expect("connected provider account");
    let credentials = store
        .credentials(&account)
        .unwrap()
        .expect("available provider account");
    let cancelled = AtomicBool::new(false);
    let tracks = if provider == ProviderId::SoundCloud {
        providers::read_playlist(provider, Some(&credentials), &id, &cancelled)
            .expect("SoundCloud test playlist")
            .tracks
    } else {
        catalog::read(
            &ObjectRef {
                provider,
                kind: ObjectKind::Track,
                id: id.clone(),
            },
            Some(&credentials),
            &cancelled,
        )
        .expect("catalog test track")
        .tracks
    };
    let track = tracks.into_iter()
        .find(|track| matches!(&track.media, Some(Media::Provider { provider: source, .. }) if *source == provider))
        .expect("playable native test track");
    QueueEntry {
        playlist: PlaylistKey::Source {
            provider,
            profile: Some(account.profile.id),
            id,
        },
        playlist_revision: None,
        recommendations: Vec::new(),
        index: 0,
        track,
    }
}
