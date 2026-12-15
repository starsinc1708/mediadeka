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
#[ignore = "requires a dedicated test profile with subscribed Yandex Music and libmpv null output"]
fn windows_live_yandex_transitions_use_null_output() {
    let store = open_live_transition_profile();
    let yandex = recording(
        &store,
        ProviderId::YandexMusic,
        "MEDIADEKA_TRANSITION_YANDEX",
        "10741527:1612097",
    );
    let mut entries = vec![yandex.clone(), live_local_fixture(), yandex];
    if std::env::var_os("MEDIADEKA_TRANSITION_YANDEX_SECOND").is_some() {
        entries.push(recording(
            &store,
            ProviderId::YandexMusic,
            "MEDIADEKA_TRANSITION_YANDEX_SECOND",
            "",
        ));
    }
    verify_muted_journal(entries);
}

#[cfg(feature = "capture")]
#[test]
#[ignore = "requires an owned muted Soloist and a dedicated test profile with Spotify and Yandex Music"]
fn windows_live_muted_spotify_local_yandex_journal() {
    assert_eq!(
        std::env::var("MEDIADEKA_MUTED_SOLOIST_TEST").as_deref(),
        Ok("1")
    );
    let store = open_live_transition_profile();
    let spotify = recording(
        &store,
        ProviderId::Spotify,
        "MEDIADEKA_TRANSITION_SPOTIFY",
        "2Fxmhks0bxGSBdJ92vM42m",
    );
    let yandex = recording(
        &store,
        ProviderId::YandexMusic,
        "MEDIADEKA_TRANSITION_YANDEX",
        "10741527:1612097",
    );
    let local = live_local_fixture();
    let mut entries = vec![spotify.clone(), local.clone(), yandex.clone()];
    if std::env::var_os("MEDIADEKA_TRANSITION_SPOTIFY_SECOND").is_some()
        && std::env::var_os("MEDIADEKA_TRANSITION_YANDEX_SECOND").is_some()
    {
        let next_spotify = recording(
            &store,
            ProviderId::Spotify,
            "MEDIADEKA_TRANSITION_SPOTIFY_SECOND",
            "",
        );
        let next_yandex = recording(
            &store,
            ProviderId::YandexMusic,
            "MEDIADEKA_TRANSITION_YANDEX_SECOND",
            "",
        );
        assert!(!spotify.same_recording(&next_spotify));
        assert!(!yandex.same_recording(&next_yandex));
        entries.extend([next_yandex, local, spotify, next_spotify, yandex]);
    }
    verify_muted_journal(entries);
}

#[cfg(feature = "capture")]
fn open_live_transition_profile() -> Store {
    use std::{env, path::PathBuf};

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = PathBuf::from(env::var_os(crate::profile::OVERRIDE).unwrap())
        .canonicalize()
        .unwrap();
    let temp = env::temp_dir().canonicalize().unwrap();
    assert!(profile != temp && profile.starts_with(&temp));
    let installed = crate::profile::directory_with(|name| {
        (name != crate::profile::OVERRIDE)
            .then(|| env::var_os(name))
            .flatten()
    })
    .and_then(|path| path.canonicalize().ok());
    assert!(installed.is_none_or(|installed| !profile.starts_with(installed)));
    let database = profile.join("mediadeka.sqlite3").canonicalize().unwrap();
    assert_eq!(database.parent(), Some(profile.as_path()));
    Store::open_default().unwrap()
}

#[cfg(feature = "capture")]
fn live_local_fixture() -> QueueEntry {
    let fixture = std::path::PathBuf::from(std::env::var_os("MEDIADEKA_AUDIO_FIXTURE").unwrap());
    super::entry(0, Some(Media::File(fixture)))
}

#[cfg(feature = "capture")]
fn verify_muted_journal(mut entries: Vec<QueueEntry>) {
    use std::sync::atomic::Ordering;

    use crate::playback::SourcePriority;

    let journal_profile = tempfile::tempdir().unwrap();
    let journal_store = Store::open(journal_profile.path()).unwrap();
    for (index, entry) in entries.iter_mut().enumerate() {
        entry.index = index;
    }
    let meter = entries
        .iter()
        .any(|entry| entry.playlist.provider() == Some(ProviderId::Spotify))
        .then(Loopback::start);
    let choose = |player: &mut Playback, entry: &QueueEntry| {
        if let Some((provider, profile)) = entry.playlist.connected_source() {
            player.set_source_priority(SourcePriority::StrictProvider(provider), profile);
        } else {
            player.set_source_priority(SourcePriority::Automatic, None);
        }
    };
    let mut playback = Playback::new();
    playback.set_volume(0.);
    wait_muted_transition(&mut playback, |p| p.volume() == 0.);
    choose(&mut playback, &entries[0]);
    let mut scheduled = Instant::now();
    playback.play(entries.clone(), 0);
    let mut journal = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let expected = entry
            .playlist
            .provider()
            .map_or(SoundSource::LocalFile, |_| source(entry));
        wait_muted_transition(&mut playback, |p| {
            if let Some(meter) = &meter {
                assert!(f32::from_bits(meter.peak.load(Ordering::Relaxed)) < AUDIBLE);
            }
            p.current_index() == Some(index)
                && p.status() == &Status::Playing
                && p.position() > 0.10
        });
        assert_eq!(playback.volume(), 0.);
        assert_eq!(playback.sound_source(), Some(&expected));
        if expected != SoundSource::Soloist {
            assert_eq!(playback.frame.output.as_deref(), Some("null"));
        }
        let mut starts = playback.take_listening_starts();
        assert_eq!(starts.len(), 1);
        let start = starts.pop().unwrap();
        assert_eq!((start.entry.index, start.source), (index, expected));
        println!(
            "occurrence={index} source={} started_at={} transport_confirmation_ms={}",
            expected.label(),
            start.started_at.to_rfc3339(),
            scheduled.elapsed().as_millis(),
        );
        journal.push(start);
        if let Some(next) = entries.get(index + 1) {
            choose(&mut playback, next);
            let duration = playback.duration().unwrap();
            scheduled = Instant::now();
            playback.seek((duration - 1.5).max(0.));
        }
    }
    assert!(playback.take_listening_starts().is_empty());
    journal_store.record_sounds(&journal).unwrap();
    let mut records = journal_store.listening_history().unwrap();
    records.sort_by_key(|record| record.id);
    assert_eq!(records.len(), journal.len());
    for (record, start) in records.iter().zip(journal) {
        assert!(
            record.key == start.entry.playlist,
            "journal playlist mismatch"
        );
        assert!(
            record.track.id == start.entry.track.id,
            "journal track mismatch"
        );
        assert_eq!(record.source, start.source);
        assert_eq!(record.started, start.started_at.timestamp());
    }
}

#[cfg(feature = "capture")]
fn wait_muted_transition(playback: &mut Playback, ready: impl Fn(&Playback) -> bool) {
    let deadline = Instant::now() + START_DEADLINE;
    loop {
        playback.poll();
        if ready(playback) {
            return;
        }
        assert!(
            !matches!(playback.status(), Status::Failed(_)),
            "isolated playback failed at occurrence {:?}",
            playback.current_index()
        );
        assert!(
            Instant::now() < deadline,
            "timeout at occurrence {:?}",
            playback.current_index()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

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
        AudioSource, PlaybackPreferences, PreparationStatus, Repeat, SourcePriority, tests::entry,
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

    for (priority, prefer_explicit, preload, repeat) in [
        (SourcePriority::Automatic, true, true, Repeat::Off),
        (SourcePriority::Ordered, false, true, Repeat::Off),
        (SourcePriority::Automatic, true, false, Repeat::Off),
        (SourcePriority::Automatic, true, true, Repeat::One),
        (SourcePriority::Ordered, false, true, Repeat::All),
    ] {
        let mut playback = Playback::new();
        playback.repeat = repeat;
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
        let queue = if repeat == Repeat::All {
            vec![entries[0].clone()]
        } else {
            entries.clone()
        };
        playback.play(queue, 0);
        let outgoing = playback.generation;
        if preload {
            wait_until(&mut playback, START_DEADLINE, |p| {
                p.frame
                    .preparation
                    .first()
                    .is_some_and(|item| item.status == PreparationStatus::AudioReady)
            });
            let expected = usize::from(repeat == Repeat::Off);
            assert_eq!(playback.frame.preparation.len(), 1);
            assert_eq!(playback.frame.preparation[0].entry.index, expected);
            if repeat != Repeat::Off {
                assert!(playback.preparation().is_empty());
                assert!(playback.upcoming().next().is_none());
            }
        }
        wait_until(&mut playback, START_DEADLINE, |p| p.generation != outgoing);
        assert_eq!(
            playback.automatic_start_from.is_none(),
            preload,
            "{priority:?}"
        );
        let expected = usize::from(repeat == Repeat::Off);
        wait_until(&mut playback, START_DEADLINE, |p| {
            p.current_index() == Some(expected) && p.status() == &Status::Playing
        });
        assert_eq!(playback.sound_source(), Some(&SoundSource::LocalFile));
        if prefer_explicit {
            assert!(playback.is_uncensored());
        }
    }
}

#[cfg(feature = "capture")]
#[test]
#[ignore = "requires libmpv null output, a fresh profile and explicit local FLAC fixtures"]
fn windows_verified_preparation_blocks_replacement_until_queue_cancel() {
    use std::{env, fs, path::PathBuf};

    use crate::playback::{PreparationStatus, tests::entry};

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(profile.read_dir().unwrap().next().is_none());
    let first = PathBuf::from(env::var_os("MEDIADEKA_GUARD_OUTGOING").unwrap());
    let fixture = PathBuf::from(env::var_os("MEDIADEKA_EXPLICIT_INCOMING").unwrap());
    let scratch = tempfile::tempdir().unwrap();
    let scratch = scratch.path().canonicalize().unwrap();
    let next = scratch.join("candidate.flac");
    let replacement = scratch.join("replacement.flac");
    fs::copy(fixture, &next).unwrap();

    let mut playback = Playback::new();
    playback.set_prefer_uncensored(true);
    playback.play(
        vec![
            entry(0, Some(Media::File(first))),
            entry(1, Some(Media::File(next.clone()))),
        ],
        0,
    );
    wait_until(&mut playback, START_DEADLINE, |p| {
        p.preparation()
            .first()
            .is_some_and(|item| item.status == PreparationStatus::AudioReady)
    });
    assert!(playback.duration().unwrap() - playback.position() > 20.);
    assert!(fs::rename(&next, &replacement).is_err());
    assert!(next.is_file() && !replacement.exists());

    assert!(playback.clear_upcoming(playback.queue_revision()));
    wait_until(&mut playback, START_DEADLINE, |p| {
        p.frame.preparation.is_empty()
    });
    assert_eq!(playback.current_index(), Some(0));
    fs::rename(&next, &replacement).unwrap();
    assert!(replacement.is_file() && !next.exists());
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
