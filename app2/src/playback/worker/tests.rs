use super::super::{ExternalPlayback, OutputMode, Playback, PlaybackMode};
use super::{Command, Frame, Message, Status, Worker, mpsc};

fn playback_with_disconnected_worker() -> Playback {
    let (commands, _requests) = mpsc::channel();
    let (_output, frames) = async_channel::bounded(1);
    Playback {
        worker: Some(Worker {
            commands,
            frames,
            signals: Default::default(),
            stopped: mpsc::channel().1,
        }),
        frame: Frame {
            status: Status::Loading,
            volume: 0.35,
            ..Frame::default()
        },
        sequence: 1,
        ..Playback::default()
    }
}

fn next_command(requests: &mpsc::Receiver<Message>) -> Command {
    match requests
        .recv_timeout(std::time::Duration::from_millis(1_000))
        .expect("expected a worker request")
    {
        Message::Request { command, .. } => command,
        _ => panic!("expected a request message"),
    }
}

fn playback_with_open_worker(volume: f64) -> (Playback, mpsc::Receiver<Message>) {
    let (commands, requests) = mpsc::channel();
    let (_output, frames) = async_channel::bounded(1);
    let playback = Playback {
        worker: Some(Worker {
            commands,
            frames,
            signals: Default::default(),
            stopped: mpsc::channel().1,
        }),
        frame: Frame {
            volume,
            ..Frame::default()
        },
        ..Playback::default()
    };
    (playback, requests)
}

#[test]
fn preparation_commands_follow_repeat_shuffle_and_the_configured_window() {
    let (mut playback, requests) = playback_with_open_worker(1.);
    let make = |index| {
        super::super::tests::entry(
            index,
            Some(crate::playlist::Media::File(
                format!("track-{index}.wav").into(),
            )),
        )
    };
    let next_window = || loop {
        if let Command::Prefetch { entries, .. } = next_command(&requests) {
            break entries
                .into_iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>();
        }
    };

    playback.play((0..4).map(make).collect(), 3);
    assert!(next_window().is_empty());
    playback.cycle_repeat();
    assert_eq!(next_window(), [0, 1]);
    playback.set_playback_preferences(super::super::PlaybackPreferences {
        prefetch_count: 1,
        ..Default::default()
    });
    assert_eq!(next_window(), [0]);
    playback.cycle_repeat();
    assert!(next_window().is_empty());

    playback.cycle_repeat();
    assert!(next_window().is_empty());
    playback.play_shuffled((4..8).map(make).collect());
    assert_eq!(next_window(), [playback.queued(1).unwrap().1.index]);
    playback.frame.preparation_revision = playback.preparation_revision();
    playback.frame.preparation = vec![super::super::UpcomingPreparation {
        entry: playback.queued(1).unwrap().1.clone(),
        status: super::super::PreparationStatus::SourceReady,
    }]
    .into();
    assert_eq!(playback.preparation().len(), 1);
    let id = playback.queued(1).unwrap().0;
    assert!(playback.remove_upcoming(playback.queue_revision(), id, 1));
    assert!(playback.preparation().is_empty());
    assert_eq!(next_window(), [playback.queued(1).unwrap().1.index]);
    playback.set_playback_preferences(super::super::PlaybackPreferences {
        prefetch_count: 0,
        ..Default::default()
    });
    assert!(next_window().is_empty());
}

#[test]
fn leaving_bit_perfect_restores_volume_after_the_mode_switch() {
    let (mut playback, requests) = playback_with_open_worker(0.4);
    playback.apply_output_mode(OutputMode::BitPerfect);
    assert!(matches!(
        next_command(&requests),
        Command::OutputMode(OutputMode::BitPerfect)
    ));
    playback.apply_output_mode(OutputMode::Shared);
    assert!(matches!(
        next_command(&requests),
        Command::OutputMode(OutputMode::Shared)
    ));
    assert!(matches!(
        next_command(&requests),
        Command::Volume(volume) if (volume - 0.4).abs() < 1e-9
    ));
}

#[test]
fn bit_perfect_saves_the_requested_volume_instead_of_the_stale_frame() {
    let (mut playback, requests) = playback_with_open_worker(0.35);
    playback.set_volume(0.7);
    playback.apply_output_mode(OutputMode::BitPerfect);
    playback.apply_output_mode(OutputMode::Shared);
    let mut restored = None;
    while let Ok(message) = requests.try_recv() {
        if let Message::Request {
            command: Command::Volume(volume),
            ..
        } = message
        {
            restored = Some(volume);
        }
    }
    assert_eq!(restored, Some(0.7));
}

#[test]
fn external_playback_ignores_bit_perfect_volume_restore() {
    let (mut playback, requests) = playback_with_open_worker(0.5);
    playback.frame.mode = Some(PlaybackMode::External(ExternalPlayback::Delegated));
    playback.apply_output_mode(OutputMode::BitPerfect);
    playback.apply_output_mode(OutputMode::Shared);
    let mut volumes = Vec::new();
    while let Ok(message) = requests.try_recv() {
        if let Message::Request {
            command: Command::Volume(volume),
            ..
        } = message
        {
            volumes.push(volume);
        }
    }
    assert!(volumes.is_empty(), "{volumes:?}");
}

#[test]
fn mode_switch_in_an_empty_player_keeps_the_engine_stopped() {
    let mut playback = Playback::default();
    playback.frame.volume = 0.6;
    playback.apply_output_mode(OutputMode::BitPerfect);
    assert!(playback.worker.is_none());
    playback.apply_output_mode(OutputMode::Shared);
    assert!(playback.worker.is_none());
    assert!((playback.frame.volume - 0.6).abs() < 1e-9);
}

fn assert_recoverable_failure(playback: &Playback) {
    assert_eq!(
        playback.status(),
        &Status::Failed("Движок воспроизведения завершился.".into())
    );
    assert!(playback.worker.is_none());
    assert!(!playback.needs_poll());
    assert!(!playback.soloist_setup_required());
    assert!((playback.volume() - 0.35).abs() < 0.001);
}

#[test]
fn closed_command_channel_finishes_pending_load() {
    let mut playback = playback_with_disconnected_worker();
    playback.set_volume(0.5);
    assert_recoverable_failure(&playback);
}

#[test]
fn closed_event_channel_finishes_pending_load() {
    let mut playback = playback_with_disconnected_worker();
    assert_eq!(playback.poll(), super::PollChange::Transport);
    assert_recoverable_failure(&playback);
}

#[test]
fn steady_position_and_background_acknowledgements_do_not_change_transport() {
    use super::PollChange;

    let frame = Frame {
        status: Status::Playing,
        ..Frame::default()
    };
    let mut next = frame.clone();
    next.position = 2.5;
    next.sequence += 1;
    next.cache_revision += 1;
    assert_eq!(frame.change(&next), PollChange::Position);

    next.position = frame.position;
    assert_eq!(frame.change(&next), PollChange::None);

    next.status = Status::Paused;
    assert_eq!(frame.change(&next), PollChange::Transport);
}

#[test]
fn uncensored_indicator_only_matches_the_active_confirmed_generation() {
    use super::{PollChange, SoundSource};

    let mut playback = Playback::new();
    playback.generation = 3;
    playback.frame.generation = 3;
    playback.frame.status = Status::Loading;
    playback.frame.uncensored = true;
    assert!(!playback.is_uncensored());

    playback.frame.source = Some(SoundSource::LocalFile);
    let without_confirmation = Frame {
        uncensored: false,
        ..playback.frame.clone()
    };
    assert_eq!(
        without_confirmation.change(&playback.frame),
        PollChange::Transport
    );
    assert!(playback.is_uncensored());

    playback.frame.status = Status::Paused;
    playback.set_prefer_uncensored(false);
    assert!(playback.is_uncensored());

    playback.frame.status = Status::Idle;
    assert!(!playback.is_uncensored());

    playback.frame.status = Status::Playing;
    playback.generation = 4;
    assert!(!playback.is_uncensored());
}

#[test]
fn one_time_automatic_retry_changes_only_the_failed_strict_source_preference() {
    use super::super::{SourcePreference, SourcePriority, SourceStart, tests::entry};
    use crate::{playlist::Media, providers::ProviderId};

    for paused in [true, false] {
        let (mut playback, requests) = playback_with_open_worker(0.5);
        let first = entry(0, Some(Media::File("first.flac".into())));
        let chosen = entry(1, Some(Media::File("chosen.flac".into())));
        playback
            .queue
            .replace(vec![first.clone(), chosen.clone()], 1);
        playback.source_priority = SourcePriority::StrictProvider(ProviderId::Jellyfin);
        playback.source_profile = Some("configured-profile".into());
        playback.start_current_with(
            19.5,
            None,
            crate::playback::ListeningLaunch::Ordinary,
            SourceStart {
                preference: SourcePreference::StrictProfile(
                    ProviderId::Jellyfin,
                    Some("failed-profile".into()),
                ),
                paused,
            },
        );
        assert!(matches!(
            next_command(&requests),
            Command::Load { source_start, .. }
                if source_start.paused == paused
                    && source_start.preference == SourcePreference::StrictProfile(
                        ProviderId::Jellyfin,
                        Some("failed-profile".into()),
                    )
        ));
        while requests.try_recv().is_ok() {}
        playback.frame.generation = playback.generation();
        playback.frame.status = Status::Failed("offline".into());

        let revision = playback.queue_revision();
        playback.retry_audio_automatically_once();

        assert!(matches!(
            next_command(&requests),
            Command::Load { entry, position: 19.5, source_start, .. }
                if *entry == chosen
                    && source_start.preference == SourcePreference::Automatic
                    && source_start.paused == paused
        ));
        assert_eq!(playback.current_index(), Some(1));
        assert_eq!(playback.queue_revision(), revision);
        assert!(playback.entries().eq([&first, &chosen]));
        assert_eq!(playback.position(), 19.5);
        assert_eq!(
            playback.profile_source_preference(),
            SourcePreference::StrictProfile(
                ProviderId::Jellyfin,
                Some("configured-profile".into()),
            )
        );
    }
}

#[test]
fn setup_retry_loads_the_same_queue_occurrence_at_its_last_position() {
    use super::{Command, Message, QueueEntry};
    use crate::playlist::{Media, PlaylistKey, PlaylistTrack};
    use crate::providers::ProviderId;

    let mut playback = playback_with_disconnected_worker();
    let (commands, requests) = mpsc::channel();
    playback.worker.as_mut().unwrap().commands = commands;
    let track_id = "0On1SxfkvTOfzvjVgFLK7V";
    let entry = QueueEntry {
        playlist: PlaylistKey::Source {
            provider: ProviderId::Spotify,
            profile: Some("playlist-account".into()),
            id: "playlist".into(),
        },
        playlist_revision: None,
        recommendations: Vec::new(),
        index: 3,
        track: PlaylistTrack {
            id: track_id.into(),
            title: "Track".into(),
            artist: String::new(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(80),
            media: Some(Media::Provider {
                provider: ProviderId::Spotify,
                id: track_id.into(),
            }),
        },
    };
    playback.queue.replace(vec![entry], 0);
    playback.frame.status = Status::Failed("Нужно сопряжение.".into());
    playback.frame.position = 42.5;
    playback.frame.soloist_setup_required = true;

    playback.toggle_pause();
    assert_eq!(playback.status(), &Status::Loading);
    assert!(!playback.soloist_setup_required());
    assert_eq!(playback.position(), 42.5);
    assert!(matches!(requests.try_recv(), Ok(Message::Request {
        command: Command::Load { entry, position: 42.5, .. }, ..
    }) if entry.index == 3 && entry.track.id == track_id));
}

fn transition_playback() -> (
    Playback,
    mpsc::Receiver<super::Message>,
    async_channel::Sender<Frame>,
) {
    use super::super::tests::entry;
    use super::{Arc, SoundSource};
    use crate::playlist::Media;

    let (commands, requests) = mpsc::channel();
    let (output, frames) = async_channel::bounded(1);
    let mut playback = Playback {
        worker: Some(Worker {
            commands,
            frames,
            signals: Arc::default(),
            stopped: mpsc::channel().1,
        }),
        frame: Frame {
            status: Status::Playing,
            source: Some(SoundSource::LocalFile),
            ..Frame::default()
        },
        ..Playback::default()
    };
    playback.queue.replace(
        (0..3)
            .map(|index| {
                entry(
                    index,
                    Some(Media::File(format!("track-{index}.flac").into())),
                )
            })
            .collect(),
        0,
    );
    playback.report_start();
    (playback, requests, output)
}

#[test]
fn video_stop_is_queued_after_adopting_the_transition() {
    use super::super::transitions::TransitionHandoff;
    use super::{Command, Duration, Message};

    let (mut playback, requests, output) = transition_playback();
    output
        .try_send(Frame {
            handoff: Some(TransitionHandoff {
                entry_id: playback.queue.at(1).unwrap().0,
                outgoing_position: 20.,
                outgoing_listened: Duration::from_secs(12),
                source_revision: 0,
            }),
            position: 3.5,
            ..Frame::default()
        })
        .unwrap();
    playback.poll();
    assert_eq!(playback.current().unwrap().index, 1);
    let _stopped = playback.suspend_for_video().unwrap();
    assert!(matches!(
        requests.try_recv(),
        Ok(Message::Request {
            generation: 1,
            command: Command::AdoptTransition,
            ..
        })
    ));
    assert!(matches!(
        requests.try_iter().last(),
        Some(Message::Request {
            generation: 1,
            command: Command::StopForVideo(_),
            ..
        })
    ));
}

#[test]
fn completed_handoff_reports_both_tracks_and_advances_after_adoption() {
    use super::super::{ListeningPhase, transitions::TransitionHandoff};
    use super::{Command, Duration, Message, PollChange, SoundSource};

    let (mut playback, requests, output) = transition_playback();
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 0);

    let finished = Frame {
        completed: true,
        position: 0.4,
        duration: Some(0.4),
        listened: Duration::from_millis(400),
        source: Some(SoundSource::LocalFile),
        ..Frame::default()
    };
    output
        .try_send(Frame {
            handoff: Some(TransitionHandoff {
                entry_id: playback.queue.at(1).unwrap().0,
                outgoing_position: 20.,
                outgoing_listened: Duration::from_secs(20),
                source_revision: 0,
            }),
            ..finished.clone()
        })
        .unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.current().unwrap().index, 1);
    let completion = playback.take_completed_listening().unwrap();
    assert!(matches!(completion.phase, ListeningPhase::Ended));
    assert_eq!((completion.generation, completion.position), (0, 20.));
    let started = playback.take_sound_started().unwrap();
    assert_eq!((started.generation, started.entry.index), (1, 1));
    assert!(playback.needs_poll());
    assert!(matches!(
        requests.try_recv(),
        Ok(Message::Request {
            generation: 1,
            command: Command::AdoptTransition,
            ..
        })
    ));

    output
        .try_send(Frame {
            generation: 1,
            sequence: playback.sequence,
            ..finished
        })
        .unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    let completion = playback.take_completed_listening().unwrap();
    assert_eq!((completion.generation, completion.position), (1, 0.4));
    assert_eq!(playback.current().unwrap().index, 2);
    assert!(requests.try_iter().any(|message| matches!(
        message,
        Message::Request {
            generation: 2,
            command: Command::Load { entry, .. },
            ..
        } if entry.index == 2
    )));
}

#[test]
fn deadline_halted_handoff_resumes_the_incoming_track_at_its_stopped_position() {
    use super::super::transitions::TransitionHandoff;
    use super::{Command, Duration, Message, PollChange, SoundSource};

    let (mut playback, requests, output) = transition_playback();
    output
        .try_send(Frame {
            handoff: Some(TransitionHandoff {
                entry_id: playback.queue.at(1).unwrap().0,
                outgoing_position: 20.,
                outgoing_listened: Duration::from_secs(20),
                source_revision: 0,
            }),
            position: 12.5,
            source: Some(SoundSource::LocalFile),
            sleep_halted: true,
            ..Frame::default()
        })
        .unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.current().unwrap().index, 1);
    assert!(playback.dormant());

    playback.toggle_pause();
    assert!(requests.try_iter().any(|message| matches!(
        message,
        Message::Request {
            command: Command::Load { entry, position: 12.5, automatic: false, .. },
            ..
        } if entry.index == 1
    )));
}

#[test]
fn blocked_repeat_all_disowns_removed_track_across_later_worker_frames() {
    use super::super::Repeat;
    use super::{Command, Duration, Message, PollChange, SoundSource, Status};

    let (mut playback, requests, output) = transition_playback();
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 0);
    playback.play_queued(2);
    playback.repeat = Repeat::All;
    let generation = playback.generation();
    let outgoing = Frame {
        generation,
        sequence: playback.sequence,
        source: Some(SoundSource::LocalFile),
        status: Status::Playing,
        position: 72.,
        duration: Some(73.),
        listened: Duration::from_secs(60),
        seek_revision: 3,
        ..Frame::default()
    };
    output.try_send(outgoing.clone()).unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.take_sound_started().unwrap().entry.index, 2);
    let finished = Frame {
        status: Status::Idle,
        position: 73.,
        completed: true,
        ..outgoing
    };
    output.try_send(finished.clone()).unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.take_completed_listening().unwrap().position, 73.);
    assert_eq!(playback.current().unwrap().index, 0);
    assert!(requests.try_iter().any(|message| matches!(
        message,
        Message::Request {
            command: Command::Load { entry, automatic: true, .. },
            ..
        } if entry.index == 0
    )));
    assert!(playback.clear_upcoming(playback.queue_revision()));
    assert!(!playback.has_queued_next());

    let blocked = Frame {
        generation: playback.generation(),
        sequence: playback.sequence,
        sleep_blocked_load: true,
        sleep_halted: true,
        ..finished
    };
    for (offset, volume, error) in [(0, 0.6, None), (1, 0.7, Some("Output confirmation failed"))] {
        output
            .try_send(Frame {
                sequence: blocked.sequence + offset,
                volume,
                error: error.map(str::to_owned),
                ..blocked.clone()
            })
            .unwrap();
        assert_eq!(playback.poll(), PollChange::Transport);
        assert_eq!(playback.current().unwrap().index, 0);
        assert_eq!(playback.status(), &Status::Idle);
        assert_eq!(playback.position(), 0.);
        assert_eq!(playback.duration(), None);
        assert_eq!(playback.sound_source(), None);
        assert_eq!(playback.frame.seek_revision, 0);
        assert_eq!(playback.frame.listened, Duration::ZERO);
        assert_eq!(playback.frame.error.as_deref(), error);
        assert!(!playback.frame.completed && playback.frame.sleep_halted);
        assert_eq!(playback.volume(), volume);
        assert!(playback.take_sound_started().is_none());
        assert!(playback.take_completed_listening().is_none());
    }

    playback.toggle_pause();
    assert!(requests.try_iter().any(|message| matches!(
        message,
        Message::Request {
            command: Command::Load { entry, position: 0., automatic: false, .. },
            ..
        } if entry.index == 0
    )));
}

#[test]
fn end_timer_follows_an_already_committed_handoff_and_stops_before_c() {
    use super::super::transitions::TransitionHandoff;
    use super::{Command, Duration, Message, PollChange, SleepTimer};

    let (mut playback, requests, output) = transition_playback();
    let completed = Frame {
        completed: true,
        ..Frame::default()
    };
    output
        .try_send(Frame {
            handoff: Some(TransitionHandoff {
                entry_id: playback.queue.at(1).unwrap().0,
                outgoing_position: 20.,
                outgoing_listened: Duration::from_secs(20),
                source_revision: 0,
            }),
            ..completed.clone()
        })
        .unwrap();
    playback.sleep_at_track_end();
    assert_eq!(
        playback.sleep_timer(),
        Some(SleepTimer::TrackEnd { generation: 0 })
    );
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.current().unwrap().index, 1);
    assert_eq!(
        playback.sleep_timer(),
        Some(SleepTimer::TrackEnd { generation: 1 })
    );

    let sequence = requests
        .try_iter()
        .find_map(|message| match message {
            Message::Request {
                sequence,
                generation: 1,
                command: Command::SetSleepTimer(Some(SleepTimer::TrackEnd { generation: 1 })),
            } => Some(sequence),
            _ => None,
        })
        .expect("timer rebind to confirmed track");
    output
        .try_send(Frame {
            generation: 1,
            sequence: sequence - 1,
            ..completed.clone()
        })
        .unwrap();
    assert_eq!(playback.poll(), PollChange::None);
    assert_eq!(playback.current().unwrap().index, 1);

    output
        .try_send(Frame {
            generation: 1,
            sequence,
            sleep_halted: true,
            ..completed
        })
        .unwrap();
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.current().unwrap().index, 1);
    assert!(playback.sleep_timer().is_none());
    assert!(!requests.try_iter().any(|message| matches!(
        message,
        Message::Request {
            command: Command::Load { .. },
            ..
        }
    )));
}

#[test]
fn explicit_selection_cancels_end_timer_even_with_an_old_handoff_queued() {
    use super::super::transitions::TransitionHandoff;
    use super::{Command, Duration, Message, PollChange};

    let (mut playback, requests, output) = transition_playback();
    playback.sleep_at_track_end();
    output
        .try_send(Frame {
            handoff: Some(TransitionHandoff {
                entry_id: playback.queue.at(1).unwrap().0,
                outgoing_position: 20.,
                outgoing_listened: Duration::from_secs(20),
                source_revision: 0,
            }),
            ..Frame::default()
        })
        .unwrap();
    playback.next();

    assert_eq!(playback.poll(), PollChange::None);
    assert_eq!(playback.current().unwrap().index, 1);
    assert!(playback.sleep_timer().is_none());
    let messages: Vec<_> = requests.try_iter().collect();
    assert!(messages.iter().any(|message| matches!(
        message,
        Message::Request {
            generation: 1,
            command: Command::Load { entry, .. },
            ..
        } if entry.index == 1
    )));
    assert!(messages.iter().all(|message| !matches!(
        message,
        Message::Request {
            generation: 1,
            command: Command::AdoptTransition | Command::SetSleepTimer(_),
            ..
        }
    )));
}

#[test]
fn shared_room_eof_and_stale_commands_leave_the_personal_queue_parked() {
    use super::{Command, Duration, Message, PollChange};

    let (mut playback, requests, output) = transition_playback();
    playback.frame.position = 14.5;
    let personal = playback.current().unwrap().clone();
    assert!(playback.begin_shared_room());
    assert!(matches!(
        requests.try_recv(),
        Ok(Message::Request {
            command: Command::StopRoom,
            ..
        })
    ));
    let generation = playback.generation();
    playback.shared_room.as_mut().unwrap().entry = Some(personal.clone());

    assert!(!playback.apply_shared_room(generation.wrapping_sub(1), 8, None, false, None));
    assert!(requests.try_recv().is_err());
    output
        .try_send(Frame {
            generation,
            sequence: playback.sequence,
            room_ready: true,
            room_timeline: Some(7),
            completed: true,
            position: 72.,
            ..Frame::default()
        })
        .unwrap();

    assert_eq!(playback.poll(), PollChange::Transport);
    let room = playback.shared_room_audio().unwrap();
    assert!(room.ready && room.ended);
    assert_eq!(room.timeline, Some(7));
    assert_eq!(room.position, Duration::from_secs(72));
    assert!(playback.continuation_point().is_none());
    assert!(requests.try_recv().is_err());
    assert_eq!(
        playback
            .queue_resume_update(None)
            .unwrap()
            .progress
            .position_ms,
        14_500
    );

    playback.end_shared_room();
    assert!(matches!(
        requests.try_recv(),
        Ok(Message::Request {
            command: Command::StopRoom,
            ..
        })
    ));
    assert_eq!(
        playback.current().map(|entry| entry.index),
        Some(personal.index)
    );
    assert_eq!(playback.entries().len(), 3);
    assert_eq!(playback.position(), 14.5);
    assert_eq!(playback.status(), &Status::Idle);
    assert!(!playback.apply_shared_room(generation, 8, None, false, None));
}
