#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(windows)]
pub(super) mod windows;

use crate::playlist::{Media, PlaylistKey, PlaylistTrack};
use crate::providers::ProviderId;

use super::queue::Placement;
use super::{Playback, QueueEntry, RecommendationOrigin, Repeat, SoundSource, Status};

pub(super) fn entry(index: usize, media: Option<Media>) -> QueueEntry {
    QueueEntry {
        playlist_revision: None,
        recommendations: Vec::new(),
        playlist: PlaylistKey::Local(1),
        index,
        track: PlaylistTrack {
            id: "same-recording".into(),
            title: format!("Recording {index}"),
            artist: "Test artist".into(),
            artwork: None,
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            added: None,
            duration: None,
            media,
        },
    }
}

#[cfg(feature = "capture")]
#[test]
fn retry_after_strict_failure_keeps_the_attempt_profile_until_an_explicit_fallback() {
    use super::{SourcePreference, SourcePriority, SourceStart};

    let mut playback = Playback::new();
    playback.silent_capture = true;
    playback
        .queue
        .replace(vec![entry(0, Some(Media::File("fixture.flac".into())))], 0);
    playback.start_current_with(
        19.5,
        None,
        super::ListeningLaunch::Ordinary,
        SourceStart {
            preference: SourcePreference::StrictProfile(ProviderId::Jellyfin, Some("A".into())),
            paused: true,
        },
    );
    let fail = |player: &mut Playback| {
        player.frame.generation = player.generation;
        player.frame.status = Status::Failed("offline".into());
    };
    fail(&mut playback);
    playback.set_source_priority(
        SourcePriority::StrictProvider(ProviderId::Jellyfin),
        Some("B"),
    );
    playback.toggle_pause();
    let repeated = playback
        .frame
        .sound
        .strict_source
        .clone()
        .unwrap()
        .into_start();
    assert_eq!(
        repeated.preference,
        SourcePreference::StrictProfile(ProviderId::Jellyfin, Some("A".into()))
    );
    assert!(repeated.paused);
    assert_eq!(playback.position(), 19.5);
    assert_eq!(playback.current_index(), Some(0));

    fail(&mut playback);
    playback.set_source_priority(SourcePriority::Automatic, None);
    playback.retry_strict_source();
    assert_eq!(
        playback
            .frame
            .sound
            .strict_source
            .clone()
            .unwrap()
            .into_start()
            .preference,
        repeated.preference
    );
    fail(&mut playback);
    playback.retry_audio_automatically_once();
    assert!(playback.frame.sound.strict_source.is_none());
    assert_eq!(playback.current_index(), Some(0));
}

#[test]
fn station_feedback_keeps_the_skipped_entry_and_refill_continues_at_eof() {
    let make = |index| {
        let mut entry = entry(index, Some(Media::File("audio.mp3".into())));
        entry.playlist = PlaylistKey::Station {
            provider: ProviderId::YandexMusic,
            profile: Some("profile".into()),
            id: "user:onyourwave".into(),
        };
        entry.playlist_revision = Some(1);
        entry
    };
    let mut playback = Playback::new();
    playback.queue.replace(vec![make(0), make(1)], 0);
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.frame.position = 4.0;
    playback.report_start();
    playback.next();
    let skipped = playback.take_station_ended().expect("skip after sound");
    assert_eq!(skipped.entry.index, 0);
    assert_eq!(skipped.seconds, 4.0);
    assert!(skipped.skipped);
    assert_eq!(playback.current().unwrap().index, 1);

    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.report_start();
    playback.frame.completed = true;
    playback.append_continuation(vec![make(2)]);
    assert_eq!(playback.current().unwrap().index, 2);
    assert!(playback.take_station_ended().is_none());
}

#[test]
fn playlist_selection_and_queue_commands_keep_distinct_occurrences() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut queue = super::Queue::default();
    queue.replace(vec![make(0), entry(1, None), make(2), make(3)], 2);
    assert_eq!(queue.current_index(), Some(1));
    assert_eq!(queue.current().unwrap().index, 2);
    queue.insert(vec![make(7), entry(8, None), make(9)], Placement::Next);
    queue.insert(vec![make(8)], Placement::ManualEnd);
    let order = |queue: &super::Queue| queue.entries().map(|entry| entry.index).collect::<Vec<_>>();
    assert_eq!(order(&queue), [0, 2, 7, 9, 3, 8]);
    queue.toggle_shuffle();
    assert_eq!(order(&queue)[..2], [0, 2]);
    assert_eq!(queue.current().unwrap().index, 2);
    queue.toggle_shuffle();
    assert_eq!(order(&queue), [0, 2, 7, 9, 3, 8]);
    assert!(queue.select(5));
    assert_eq!(queue.next(false), None);
    assert_eq!(queue.next(true), Some(0));
    assert_eq!(queue.previous(false), Some(4));

    let mut playback = Playback::new();
    playback.play(vec![entry(0, None)], 0);
    assert_eq!(playback.status(), &Status::Idle);
    assert!(playback.error().unwrap().contains("недоступен"));
    assert!(!playback.needs_poll());
    assert!(playback.repeat() == Repeat::Off);
    playback.cycle_repeat();
    assert!(playback.repeat() == Repeat::All);
    playback.cycle_repeat();
    assert!(playback.repeat() == Repeat::One);
}

#[test]
fn reordered_queue_preserves_occurrence_identity_and_the_playing_cursor() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut queue = super::Queue::default();
    queue.replace(vec![make(0), make(1), make(1), make(2)], 0);
    let revision = queue.revision();
    let ids: Vec<_> = (0..4).map(|index| queue.at(index).unwrap().0).collect();
    assert!(!queue.move_upcoming(revision, ids[0], 0, 1));
    assert!(queue.move_upcoming(revision, ids[1], 1, 3));
    assert!(!queue.move_upcoming(revision, ids[2], 1, 2));
    assert_eq!(queue.current().unwrap().index, 0);
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.replacement_revision(), revision);
    let ordered = [ids[0], ids[2], ids[3], ids[1]];
    let current_ids =
        |queue: &super::Queue| std::array::from_fn::<_, 4, _>(|index| queue.at(index).unwrap().0);
    assert_eq!(current_ids(&queue), ordered);
    queue.toggle_shuffle();
    queue.toggle_shuffle();
    assert_eq!(current_ids(&queue), ordered);
}

#[test]
fn removing_an_upcoming_occurrence_preserves_the_cursor_and_the_other_duplicate() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut queue = super::Queue::default();
    queue.replace(vec![make(0), make(1), make(2), make(2)], 1);
    let ids: Vec<_> = (0..4).map(|index| queue.at(index).unwrap().0).collect();
    let revision = queue.revision();
    assert!(!queue.remove_upcoming(revision, ids[0], 0));
    assert!(!queue.remove_upcoming(revision, ids[1], 1));
    assert!(queue.remove_upcoming(revision, ids[2], 2));
    assert!(!queue.remove_upcoming(revision, ids[3], 2));
    assert_eq!(queue.replacement_revision(), revision);
    assert_eq!(queue.current_index(), Some(1));
    assert_eq!(queue.current().unwrap().index, 1);
    assert_eq!(queue.at(2).unwrap().0, ids[3]);
    queue.toggle_shuffle();
    queue.toggle_shuffle();
    assert_eq!(queue.at(2).unwrap().0, ids[3]);
    assert_eq!(queue.entries().len(), 3);
}

#[test]
fn clearing_upcoming_keeps_the_shuffled_playback_prefix_and_playhead() {
    use super::queue_resume::{QueueResumePlan, ResumeEntry};

    let mut playback = Playback::new();
    let entries = (0..5)
        .map(|index| ResumeEntry {
            entry: entry(index, Some(Media::File("audio.mp3".into()))),
            autoplay: false,
        })
        .collect();
    let order = vec![4, 2, 0, 3, 1];
    playback
        .queue
        .restore(QueueResumePlan::new(entries, order, true, 0, 0), Some(1));
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.frame.position = 12.5;
    let revision = playback.queue_revision();
    let retained_ids = [0, 1].map(|position| playback.queued(position).unwrap().0);

    assert!(!playback.clear_upcoming(revision.wrapping_sub(1)));
    assert!(playback.has_queued_next());
    assert!(playback.clear_upcoming(revision));
    assert!(!playback.has_queued_next());
    assert_eq!(
        playback
            .entries()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        [4, 2]
    );
    assert_eq!(
        [0, 1].map(|position| playback.queued(position).unwrap().0),
        retained_ids
    );
    assert_eq!(playback.current_index(), Some(1));
    assert_eq!(playback.current().unwrap().index, 2);
    assert_eq!(playback.position(), 12.5);
    assert_eq!(playback.sound_source(), Some(&SoundSource::LocalFile));
    assert_eq!(playback.status(), &Status::Playing);
    assert_eq!(playback.queue_replacement_revision(), revision);
    assert_eq!(playback.queue_revision(), revision.wrapping_add(1));
    assert!(!playback.clear_upcoming(playback.queue_revision()));
}

#[test]
fn unlisting_a_local_file_keeps_current_and_played_entries_in_a_shuffled_queue() {
    use super::queue_resume::{QueueResumePlan, ResumeEntry};

    let make = |index, path: &str| {
        let mut data = entry(index, Some(Media::File(path.into())));
        data.track.id = path.into();
        ResumeEntry {
            entry: data,
            autoplay: false,
        }
    };
    let mut playback = Playback::new();
    let entries = vec![
        make(0, "removed.wav"),
        make(1, "next.wav"),
        make(2, "removed.wav"),
        make(3, "last.wav"),
        make(4, "removed.wav"),
    ];
    playback.queue.restore(
        QueueResumePlan::new(entries, vec![4, 2, 0, 3, 1], true, 0, 0),
        Some(1),
    );
    playback.frame.status = Status::Playing;
    playback.frame.position = 12.5;
    let retained = [0, 1, 3, 4].map(|position| playback.queued(position).unwrap().0);
    let replacement = playback.queue_replacement_revision();

    assert!(playback.remove_unlisted_local_file("removed.wav"));
    assert_eq!(
        [0, 1, 2, 3].map(|position| playback.queued(position).unwrap().0),
        retained
    );
    assert_eq!(playback.current_index(), Some(1));
    assert_eq!(playback.position(), 12.5);
    assert_eq!(playback.status(), &Status::Playing);
    assert_eq!(playback.queue_replacement_revision(), replacement);
    assert!(!playback.remove_unlisted_local_file("removed.wav"));
}

#[test]
fn mix_origins_follow_the_recording_through_queue_changes() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut queue = super::Queue::default();
    queue.replace(vec![make(0), make(1)], 0);
    let previous_revision = queue.revision();
    let mut recommended = make(2);
    recommended.recommendations = vec![
        RecommendationOrigin {
            provider: ProviderId::Spotify,
            playlist_id: "mix-spotify".into(),
            playlist: "Daily Mix".into(),
        },
        RecommendationOrigin {
            provider: ProviderId::YandexMusic,
            playlist_id: "mix-yandex".into(),
            playlist: "Плейлист дня".into(),
        },
    ];
    queue.replace(vec![make(0), recommended.clone()], 0);
    assert_ne!(queue.revision(), previous_revision);
    queue.insert(vec![make(3)], Placement::Next);
    queue.toggle_shuffle();

    let mixed = queue.entries().position(|entry| entry.index == 2).unwrap();
    assert!(queue.select(mixed));
    assert_eq!(
        queue.current().unwrap().recommendations,
        recommended.recommendations
    );
    assert!(
        queue
            .entries()
            .filter(|entry| entry.index != 2)
            .all(|entry| entry.recommendations.is_empty())
    );
}

#[test]
fn manual_additions_keep_priority_over_autoplay_with_and_without_shuffle() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut queue = super::Queue::default();
    queue.replace(vec![make(0)], 0);
    queue.insert(vec![make(1), make(2)], Placement::AutoplayEnd);
    assert!(queue.select(1));
    queue.insert(vec![make(3)], Placement::ManualEnd);
    queue.insert(vec![make(4)], Placement::Next);
    let order = |queue: &super::Queue| queue.entries().map(|entry| entry.index).collect::<Vec<_>>();
    assert_eq!(order(&queue), [0, 1, 4, 3, 2]);
    queue.toggle_shuffle();
    assert_eq!(order(&queue)[..2], [0, 1]);
    assert_eq!(order(&queue)[4], 2);
    queue.toggle_shuffle();
    assert_eq!(order(&queue), [0, 1, 4, 3, 2]);
}

#[test]
fn stale_completion_cannot_change_a_replacement_or_override_repeat() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut playback = Playback::new();
    playback.queue.replace(vec![make(0)], 0);
    assert!(playback.continuation_point().is_none());
    playback.frame.completed = true;
    let point = playback.continuation_point().unwrap();
    playback.cycle_repeat();
    playback.continue_after(point, vec![make(1)]);
    assert_eq!(playback.entries().len(), 1);
    playback.cycle_repeat();
    assert!(playback.continuation_point().is_none());
    playback.cycle_repeat();
    playback.queue.replace(vec![make(2)], 0);
    playback.continue_after(point, vec![make(1)]);
    assert_eq!(playback.entries().len(), 1);
    assert_eq!(playback.current().unwrap().index, 2);
}

#[test]
fn manual_entry_resumes_a_finished_queue_and_invalidates_the_pending_seed() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut playback = Playback::new();
    playback.queue.replace(vec![make(0)], 0);
    playback.frame.completed = true;
    let point = playback.continuation_point().unwrap();
    playback.append(vec![make(1)]);
    assert!(playback.has_queued_next());
    playback.continue_after(point, Vec::new());
    assert_eq!(playback.current().unwrap().index, 1);
    playback.continue_after(point, vec![make(2)]);
    assert_eq!(playback.entries().len(), 2);
}

#[test]
fn playlist_shuffle_starts_with_an_available_occurrence() {
    let make = |index| entry(index, Some(Media::File("audio.mp3".into())));
    let mut playback = Playback::new();
    playback.play_shuffled(vec![entry(0, None), make(1), make(2), make(3)]);

    assert!(playback.shuffle());
    assert_eq!(playback.current_index(), Some(0));
    let current = playback.current().unwrap().index;
    assert_eq!(playback.entries().next().unwrap().index, current);
    let mut indices = playback
        .entries()
        .map(|entry| entry.index)
        .collect::<Vec<_>>();
    indices.sort_unstable();
    assert_eq!(indices, [1, 2, 3]);

    playback.play_shuffled(vec![entry(0, None)]);
    assert_eq!(playback.current().unwrap().index, current);
    assert_eq!(playback.error(), Some("Звук этой записи недоступен."));

    playback.play(vec![make(1), make(2), make(3)], 1);
    assert!(playback.shuffle());
    assert_eq!(playback.current_index(), Some(0));
    assert_eq!(playback.current().unwrap().index, 2);
}

#[test]
fn one_sound_message_per_generation() {
    let mut playback = Playback::new();
    playback
        .queue
        .replace(vec![entry(0, Some(Media::File("audio.mp3".into())))], 0);
    playback.generation = 1;
    // The one-frame channel may have replaced the playing frame with a pause.
    playback.frame.status = Status::Paused;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.report_start();
    let started = playback.take_sound_started().expect("first sound");
    assert_eq!(started.entry.track.title, "Recording 0");
    assert_eq!(started.source, SoundSource::LocalFile);
    assert!(playback.take_sound_started().is_none());

    // A repeated frame of the same generation is not news.
    playback.report_start();
    assert!(playback.take_sound_started().is_none());

    // Pause, resume and seeking all keep the generation.
    playback.frame.status = Status::Paused;
    playback.report_start();
    playback.frame.status = Status::Playing;
    playback.frame.position = 12.5;
    playback.report_start();
    playback.report_start();
    assert!(playback.take_sound_started().is_none());

    // A new generation reports again.
    playback.start_current(0.);
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.report_start();
    assert!(
        playback.take_sound_started().is_some(),
        "a new generation reports again"
    );
    playback.report_start();
    assert!(playback.take_sound_started().is_none());
}

#[test]
fn replaying_the_same_entry_starts_a_new_generation() {
    let mut playback = Playback::new();
    let media = Some(Media::File("audio.mp3".into()));
    playback.play(vec![entry(0, media.clone()), entry(1, media)], 0);
    let first = playback.generation;
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.report_start();
    assert!(playback.take_sound_started().is_some());

    // The same record launched again is a new generation with a new message.
    playback.play(
        vec![
            entry(0, Some(Media::File("audio.mp3".into()))),
            entry(1, Some(Media::File("audio.mp3".into()))),
        ],
        0,
    );
    assert_ne!(playback.generation, first);
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::LocalFile);
    playback.report_start();
    let again = playback.take_sound_started().expect("replayed sound");
    assert_eq!(again.entry.index, playback.current().unwrap().index);
}

#[test]
fn listening_event_uses_the_playing_source_instead_of_the_catalog_source() {
    let mut playback = Playback::new();
    let entry = entry(
        0,
        Some(Media::Provider {
            provider: ProviderId::Spotify,
            id: "track".into(),
        }),
    );
    playback.queue.replace(vec![entry.clone()], 0);
    playback.frame.status = Status::Playing;
    playback.frame.source = Some(SoundSource::Stream(ProviderId::YandexMusic));
    playback.report_start();
    let started = playback.take_sound_started().unwrap();
    assert_eq!(started.entry.track, entry.track);
    assert_eq!(started.source, SoundSource::Stream(ProviderId::YandexMusic));
}

#[test]
#[ignore = "requires libmpv; verifies redirect authorization isolation"]
fn mpv_keeps_authorization_at_the_redirect_origin() {
    use std::{
        io::{Read as _, Write as _},
        net::{TcpListener, TcpStream},
        sync::mpsc,
        thread,
        time::Duration,
    };

    use crate::playback::mpv::Mpv;

    const LINE: &str = "\u{000d}\u{000a}";

    fn request_headers(stream: &mut TcpStream) -> Vec<String> {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut raw = Vec::new();
        let mut buffer = [0_u8; 4096];
        while !raw.ends_with(&[13, 10, 13, 10]) {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => raw.extend_from_slice(&buffer[..read]),
                Err(error) => panic!("request read failed: {error}"),
            }
        }
        String::from_utf8_lossy(&raw)
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn wave() -> Vec<u8> {
        const RATE: u32 = 8_000;
        const FRAMES: u32 = 16_000;
        let mut wave = Vec::new();
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(36 + FRAMES * 2).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16_u32.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&RATE.to_le_bytes());
        wave.extend_from_slice(&(RATE * 2).to_le_bytes());
        wave.extend_from_slice(&2_u16.to_le_bytes());
        wave.extend_from_slice(&16_u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(FRAMES * 2).to_le_bytes());
        for frame in 0..FRAMES {
            let value = if (frame / 20) % 2 == 0 {
                4_000_i16
            } else {
                -4_000
            };
            wave.extend_from_slice(&value.to_le_bytes());
        }
        wave
    }

    let target = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let target_address = target.local_addr().unwrap();
    let (target_tx, target_rx) = mpsc::channel();
    let target_worker = thread::spawn(move || {
        let (mut stream, _) = target.accept().unwrap();
        let headers = request_headers(&mut stream);
        let body = wave();
        write!(
            stream,
            "HTTP/1.1 200 OK{LINE}Content-Type: audio/wav{LINE}Content-Length: {}{LINE}Connection: close{LINE}{LINE}",
            body.len()
        )
        .unwrap();
        stream.write_all(&body).unwrap();
        target_tx.send(headers).unwrap();
    });

    let origin = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let origin_address = origin.local_addr().unwrap();
    let (origin_tx, origin_rx) = mpsc::channel();
    let origin_worker = thread::spawn(move || {
        let (mut stream, _) = origin.accept().unwrap();
        let headers = request_headers(&mut stream);
        write!(
            stream,
            "HTTP/1.1 302 Found{LINE}Location: http://{target_address}/audio.wav{LINE}Content-Length: 0{LINE}Connection: close{LINE}{LINE}"
        )
        .unwrap();
        origin_tx.send(headers).unwrap();
    });

    let mpv = Mpv::open_stream_probe(false).unwrap();
    mpv.load_with_headers(
        &format!("http://{origin_address}/stream"),
        0.0,
        &[(
            "Authorization".into(),
            "MediaBrowser Token=\"fixture-access\"".into(),
        )],
    )
    .unwrap();
    let origin = origin_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("origin request");
    let target = target_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("redirect request");
    origin_worker.join().unwrap();
    target_worker.join().unwrap();
    fn authorization(headers: &[String]) -> Option<&str> {
        headers
            .iter()
            .find(|header| header.to_ascii_lowercase().starts_with("authorization:"))
            .map(String::as_str)
    }
    assert_eq!(
        authorization(&origin),
        Some("Authorization: MediaBrowser Token=\"fixture-access\""),
        "origin headers: {origin:?}"
    );
    println!(
        "libmpv {}; redirect origin received authorization: {}",
        mpv.string(c"ffmpeg-version").unwrap_or_default(),
        authorization(&target).is_some()
    );
    assert!(
        authorization(&target).is_none(),
        "redirect origin received the Authorization header: {target:?}"
    );
}
#[test]
fn video_audio_hold_blocks_volume_and_device_commands() {
    let mut playback = Playback::new();
    assert!(playback.suspend_for_video().is_none());
    playback.set_volume(0.35);
    playback.request_devices();
    playback.select_device("test-device".into());
    assert!(playback.worker.is_none());
    assert_eq!(playback.volume(), 1.);
    assert!(!playback.can_select_device());
    playback.release_video();
    assert!(playback.can_select_device());
}

#[test]
fn video_audio_hold_preserves_the_resume_entry_during_play_commands() {
    let local = |index| {
        entry(
            index,
            Some(Media::File(format!("track-{index}.wav").into())),
        )
    };
    let mut playback = Playback::new();
    playback.queue.replace((0..3).map(local).collect(), 1);
    let current_id = playback.current_queue_id();
    let revision = playback.queue.replacement_revision();

    assert!(playback.suspend_for_video().is_none());
    playback.finish_video_suspend(Some(23.5));
    playback.previous();
    assert_eq!(playback.current_queue_id(), current_id);
    playback.next();
    assert_eq!(playback.current_queue_id(), current_id);
    playback.play_queued(2);
    assert_eq!(playback.current_queue_id(), current_id);
    assert_eq!(playback.queued_selection_revision, 0);
    playback.play(vec![local(10)], 0);
    playback.play_shuffled(vec![local(11)]);
    assert_eq!(playback.queue.replacement_revision(), revision);
    assert_eq!(playback.current_queue_id(), current_id);
    assert_eq!(playback.resume_position, Some(23.5));
    assert!(playback.worker.is_none());
    assert!(playback.take_listening_events().is_empty());
}

#[cfg(feature = "capture")]
#[test]
fn synthetic_capture_never_starts_an_audio_worker() {
    let mut playback = Playback::new();
    playback.silent_capture_state(false);
    assert!(matches!(playback.status(), Status::Paused));
    assert!(playback.seekable());
    playback.seek(100.);
    playback.set_volume(0.7);
    playback.send(super::worker::Command::Devices);
    assert!(playback.worker.is_none());
    assert_eq!(playback.silent_volume_commands(), &[0.7]);
    assert_eq!(playback.volume(), 0.7);
}
