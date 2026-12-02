use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use windows::Media::SystemMediaTransportControlsButton;

use super::{
    PUBLISH_RETRIES, PUBLISH_RETRY_DELAY, SeekTarget, Session, Timeline, apply_snapshots,
    button_command, snapshot_runtime, ticks, ticks_to_duration,
};
use crate::media_session::{MediaCommand, MediaSnapshot, MediaState, from_seconds};

#[cfg(feature = "capture")]
mod native;

fn snapshot(state: MediaState, position: f64, duration: Option<f64>) -> MediaSnapshot {
    MediaSnapshot {
        generation: 7,
        title: "Ночной маршрут".into(),
        artist: "Проверка".into(),
        album: Some("Приёмка".into()),
        artwork: None,
        state,
        position: from_seconds(position),
        duration: duration.map(from_seconds),
        seekable: true,
        can_next: true,
        can_previous: false,
    }
}

#[test]
fn buttons_map_to_player_commands() {
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Play),
        Some(MediaCommand::Play)
    );
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Pause),
        Some(MediaCommand::Pause)
    );
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Next),
        Some(MediaCommand::Next)
    );
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Previous),
        Some(MediaCommand::Previous)
    );
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Stop),
        Some(MediaCommand::Pause)
    );
    assert_eq!(
        button_command(SystemMediaTransportControlsButton::Record),
        None
    );
}

#[test]
fn timeline_reacts_to_jumps_states_and_the_one_second_cadence() {
    let start = Instant::now();
    let mut timeline = Timeline::default();
    let mut playing = snapshot(MediaState::Playing, 5., Some(180.));
    let mut wrote = |now, snapshot: &MediaSnapshot| {
        let mut wrote = false;
        assert!(timeline.publish(now, snapshot, || {
            wrote = true;
            true
        }));
        wrote
    };

    assert!(wrote(start, &playing));
    assert!(!wrote(start + Duration::from_millis(200), &playing));

    playing.position = from_seconds(5.5);
    assert!(!wrote(start + Duration::from_millis(300), &playing));

    playing.position = from_seconds(9.);
    assert!(wrote(start + Duration::from_millis(400), &playing));

    playing.state = MediaState::Paused;
    assert!(wrote(start + Duration::from_millis(500), &playing));
    assert!(!wrote(start + Duration::from_millis(600), &playing));
    assert!(wrote(start + Duration::from_millis(1_600), &playing));
}

#[test]
fn ticks_round_trip_through_the_panel_time_span() {
    let duration = Duration::from_millis(3_725);
    assert_eq!(ticks_to_duration(ticks(duration)), duration);
    assert_eq!(ticks(Duration::ZERO), 0);
    assert_eq!(ticks_to_duration(-10), Duration::ZERO);
}

#[test]
fn seek_from_the_previous_panel_track_cannot_move_the_current_track() {
    let panel = SeekTarget::default();
    let callback = panel.clone();
    let mut track = snapshot(MediaState::Paused, 5., Some(180.));
    panel.publish(Some(track.generation));
    let seek = MediaCommand::Seek {
        generation: callback.generation().unwrap(),
        position: Duration::from_secs(60),
    };
    assert!(seek.applies_to(track.generation));

    track.generation += 1;
    track.title = "Следующий трек".into();
    assert_ne!(callback.generation(), Some(track.generation));
    assert!(!seek.applies_to(track.generation));
    for command in [
        MediaCommand::Play,
        MediaCommand::Pause,
        MediaCommand::Next,
        MediaCommand::Previous,
    ] {
        assert!(command.applies_to(track.generation));
    }

    panel.publish(None);
    assert_eq!(callback.generation(), None);
    panel.publish(Some(track.generation));
    let current_seek = MediaCommand::Seek {
        generation: callback.generation().unwrap(),
        position: Duration::from_secs(45),
    };
    assert!(current_seek.applies_to(track.generation));
}

#[test]
fn delayed_panel_applies_the_latest_snapshot_and_skips_pending_updates_on_shutdown() {
    let (snapshots, pending) = async_channel::bounded(1);
    let (worker_finished, finished) = async_channel::bounded(1);
    let session = Session {
        snapshots,
        finished,
    };
    let timeout = Duration::from_secs(5);
    let (observed, applied) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _finished = worker_finished;
        snapshot_runtime()
            .unwrap()
            .block_on(apply_snapshots(pending, |snapshot| {
                observed
                    .send(snapshot.map(|value| value.generation))
                    .unwrap();
                resume.recv_timeout(timeout).unwrap();
                true
            }));
    });

    let mut track = snapshot(MediaState::Paused, 5., Some(180.));
    let first = track.generation;
    session.update(Some(track.clone()));
    assert_eq!(applied.recv_timeout(timeout).unwrap(), Some(first));

    track.generation += 1;
    session.update(Some(track.clone()));
    track.generation += 1;
    session.update(Some(track.clone()));
    release.send(()).unwrap();
    assert_eq!(
        applied.recv_timeout(timeout).unwrap(),
        Some(track.generation)
    );

    session.update(None);
    release.send(()).unwrap();
    assert_eq!(applied.recv_timeout(timeout).unwrap(), None);

    session.update(Some(track));
    let stopped = session.shutdown();
    assert!(!stopped.is_closed());
    release.send(()).unwrap();
    assert_eq!(
        applied.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    worker.join().unwrap();
    assert!(stopped.is_closed());
}

#[test]
fn unchanged_paused_snapshot_retries_failed_writes_and_commits_on_success() {
    snapshot_runtime().unwrap().block_on(async {
        let (snapshots, pending) = async_channel::bounded(1);
        let (published, observed) = async_channel::unbounded();
        let track = snapshot(MediaState::Paused, 5., Some(180.));
        let generation = track.generation;
        let mut timeline = Timeline::default();
        let mut metadata_writes = 0;
        let mut timeline_writes = 0;
        let now = Instant::now();
        let worker = tokio::spawn(apply_snapshots(pending, move |snapshot| {
            let snapshot = snapshot.unwrap();
            if metadata_writes < 2 {
                metadata_writes += 1;
            }
            let success = metadata_writes == 2
                && timeline.publish(now, snapshot, || {
                    timeline_writes += 1;
                    timeline_writes == 2
                });
            published
                .try_send((
                    snapshot.generation,
                    metadata_writes,
                    timeline_writes,
                    success,
                ))
                .unwrap();
            success
        }));
        snapshots.try_send(Some(track)).unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(observed.recv().await.unwrap(), (generation, 1, 0, false));
            assert_eq!(observed.recv().await.unwrap(), (generation, 2, 1, false));
            assert_eq!(observed.recv().await.unwrap(), (generation, 2, 2, true));
            snapshots.close();
            worker.await.unwrap();
        })
        .await
        .unwrap();
    });
}

#[test]
fn newer_generation_and_clear_supersede_retry_and_permanent_failure_stops() {
    snapshot_runtime().unwrap().block_on(async {
        let (snapshots, pending) = async_channel::bounded(1);
        let (attempted, observed) = async_channel::unbounded();
        let enqueue = snapshots.clone();
        let first = snapshot(MediaState::Paused, 5., Some(180.));
        let first_generation = first.generation;
        let mut second = first.clone();
        second.generation += 1;
        let mut permanent_failure = second.clone();
        permanent_failure.generation += 1;
        let worker = tokio::spawn(apply_snapshots(pending, move |snapshot| {
            let generation = snapshot.map(|snapshot| snapshot.generation);
            attempted.try_send(generation).unwrap();
            match generation {
                Some(value) if value == first_generation => {
                    enqueue.try_send(Some(second.clone())).unwrap();
                    false
                }
                Some(value) if value == second.generation => {
                    enqueue.try_send(None).unwrap();
                    false
                }
                _ => generation.is_none(),
            }
        }));
        snapshots.try_send(Some(first)).unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(observed.recv().await.unwrap(), Some(first_generation));
            assert_eq!(observed.recv().await.unwrap(), Some(first_generation + 1));
            assert_eq!(observed.recv().await.unwrap(), None);

            let generation = permanent_failure.generation;
            snapshots.try_send(Some(permanent_failure)).unwrap();
            for _ in 0..=PUBLISH_RETRIES {
                assert_eq!(observed.recv().await.unwrap(), Some(generation));
            }
            assert!(
                tokio::time::timeout(PUBLISH_RETRY_DELAY * 2, observed.recv())
                    .await
                    .is_err()
            );
            snapshots.close();
            worker.await.unwrap();
        })
        .await
        .unwrap();
    });
}
