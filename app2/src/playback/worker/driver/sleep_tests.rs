use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{Driver, SleepTimer, Status};

#[test]
fn sleep_deadline_cancels_an_opening_track_without_emitting_end() {
    let now = Instant::now();
    let mut driver = Driver::default();
    let cancelled = Arc::new(AtomicBool::new(false));
    driver.cancelled = Some(Arc::clone(&cancelled));
    driver.opening = Some(now);
    driver.frame.status = Status::Loading;
    driver.frame.position = 14.5;
    driver.set_sleep_timer(Some(SleepTimer::Deadline {
        at: now,
        minutes: 15,
    }));

    assert_eq!(driver.next_poll_wait(now), Some(Duration::ZERO));
    driver.poll_sleep_deadline(now);

    assert_eq!(driver.frame.status, Status::Idle);
    assert_eq!(driver.frame.position, 14.5);
    assert!(driver.frame.sleep_halted);
    assert!(!driver.frame.completed);
    assert!(driver.frame.sleep_timer.is_none());
    assert!(driver.opening.is_none());
    assert!(cancelled.load(Ordering::Acquire));
}

#[test]
fn sleep_at_eof_keeps_the_completion_and_consumes_only_the_armed_generation() {
    let mut driver = Driver::default();
    driver.frame.status = Status::Playing;
    driver.frame.duration = Some(42.);
    driver.set_sleep_timer(Some(SleepTimer::TrackEnd { generation: 1 }));
    assert!(!driver.end_sleep_armed());

    driver.set_sleep_timer(Some(SleepTimer::TrackEnd { generation: 0 }));
    assert!(driver.end_sleep_armed());
    driver.finish();

    assert_eq!(driver.frame.status, Status::Idle);
    assert_eq!(driver.frame.position, 42.);
    assert!(driver.frame.completed);
    assert!(driver.frame.sleep_halted);
    assert!(driver.frame.sleep_timer.is_none());
}

#[test]
fn arming_sleep_rejects_an_older_eof_and_keeps_the_queue_stopped() {
    use std::sync::mpsc;

    use super::super::{Command, Frame, Message, PollChange, Worker};
    use crate::{
        playback::{Playback, Repeat, tests::entry},
        playlist::Media,
    };

    let (commands, requests) = mpsc::channel();
    let (frames, playback_frames) = async_channel::bounded(1);
    let mut playback = Playback {
        worker: Some(Worker {
            commands,
            frames: playback_frames,
            signals: Arc::default(),
            stopped: mpsc::channel().1,
        }),
        frame: Frame {
            status: Status::Playing,
            ..Frame::default()
        },
        repeat: Repeat::One,
        ..Playback::default()
    };
    let track = |index| {
        entry(
            index,
            Some(Media::File(format!("track-{index}.wav").into())),
        )
    };
    playback.queue.replace(vec![track(0), track(1)], 0);
    assert_eq!(playback.current().map(|track| track.index), Some(0));

    playback.sleep_at_track_end();
    assert!(matches!(
        requests.try_recv(),
        Ok(Message::Request {
            sequence: 1,
            command: Command::SetSleepTimer(Some(SleepTimer::TrackEnd { generation: 0 })),
            ..
        })
    ));

    assert!(
        frames
            .try_send(Frame {
                completed: true,
                ..Frame::default()
            })
            .is_ok()
    );
    assert!(matches!(playback.poll(), PollChange::None));
    assert_eq!(playback.status(), &Status::Playing);

    assert!(
        frames
            .try_send(Frame {
                sequence: 1,
                completed: true,
                sleep_halted: true,
                ..Frame::default()
            })
            .is_ok()
    );
    assert!(matches!(playback.poll(), PollChange::Transport));
    assert_eq!(playback.status(), &Status::Idle);
    assert_eq!(playback.current().map(|track| track.index), Some(0));
    assert!(playback.has_queued_next());
    assert!(playback.sleep_timer().is_none());

    playback.repeat = Repeat::Off;
    assert!(playback.continuation_point().is_none());
    playback.append_continuation(vec![track(2)]);
    assert_eq!(playback.current().map(|track| track.index), Some(0));
    assert_eq!(playback.generation(), 0);
}

#[test]
fn expired_deadline_rejects_stale_automatic_load_and_allows_manual_play() {
    use std::sync::mpsc;

    use super::super::{Command, Frame, Message, PollChange, Worker};
    use crate::{
        playback::{Playback, Repeat, tests::entry},
        playlist::Media,
    };

    let directory = tempfile::tempdir().unwrap();
    for (repeat, deferred) in [
        (Repeat::Off, false),
        (Repeat::One, false),
        (Repeat::Off, true),
    ] {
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
                ..Frame::default()
            },
            repeat,
            ..Playback::default()
        };
        let track = |index| entry(index, Some(Media::File(directory.path().to_path_buf())));
        let mut entries = vec![track(0)];
        if !deferred {
            entries.push(track(1));
        }
        playback.queue.replace(entries, 0);

        let now = Instant::now();
        let mut driver = Driver::default();
        driver.frame.status = Status::Playing;
        driver.frame.duration = Some(42.);
        driver.set_sleep_timer(Some(SleepTimer::Deadline {
            at: now + Duration::from_secs(60),
            minutes: 15,
        }));
        driver.finish();
        assert!(driver.frame.completed && !driver.frame.sleep_halted);
        assert!(output.try_send(driver.frame.clone()).is_ok());
        assert_eq!(playback.poll(), PollChange::Transport);
        if deferred {
            let point = playback.continuation_point().unwrap();
            playback.continue_after(point, vec![track(1)]);
        }
        let (sequence, generation, automatic_load) = requests
            .try_iter()
            .find_map(|message| match message {
                Message::Request {
                    sequence,
                    generation,
                    command:
                        command @ Command::Load {
                            automatic: true, ..
                        },
                } => Some((sequence, generation, command)),
                _ => None,
            })
            .expect("stale frame requests an automatic load");
        driver.frame.sleep_timer = Some(SleepTimer::Deadline {
            at: now,
            minutes: 15,
        });
        driver.frame.sequence = sequence;
        driver.frame.generation = generation;
        let sender = mpsc::channel().0;
        driver.handle(automatic_load, &sender);

        assert!(driver.frame.sleep_blocked_load && driver.frame.sleep_halted);
        assert!(driver.frame.completed);
        assert_eq!(driver.frame.position, 42.);
        assert!(driver.pending.is_none() && driver.opening.is_none());
        assert!(output.try_send(driver.frame.clone()).is_ok());
        assert_eq!(playback.poll(), PollChange::Transport);
        assert_eq!(playback.current().map(|track| track.index), Some(0));
        assert!(playback.has_queued_next());
        assert!(playback.continuation_point().is_none());
        assert!(!requests.try_iter().any(|message| matches!(
            message,
            Message::Request {
                command: Command::Load { .. },
                ..
            }
        )));

        playback.toggle_pause();
        let manual_load = requests
            .try_iter()
            .find_map(|message| match message {
                Message::Request {
                    command:
                        command @ Command::Load {
                            automatic: false, ..
                        },
                    ..
                } => Some(command),
                _ => None,
            })
            .expect("explicit Play can retry the original track");
        driver.handle(manual_load, &sender);
        assert!(!driver.frame.sleep_blocked_load && !driver.frame.sleep_halted);
        assert!(!driver.frame.completed);
        assert_eq!(driver.frame.position, 0.);
    }
}
