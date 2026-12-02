use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use windows::Media::SystemMediaTransportControlsButton;

use super::{Session, Timeline, apply_snapshots, button_command, ticks, ticks_to_duration};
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

    assert!(timeline.should_update(start, &playing));
    assert!(!timeline.should_update(start + Duration::from_millis(200), &playing));

    playing.position = from_seconds(5.5);
    assert!(!timeline.should_update(start + Duration::from_millis(300), &playing));

    playing.position = from_seconds(9.);
    assert!(timeline.should_update(start + Duration::from_millis(400), &playing));

    playing.state = MediaState::Paused;
    assert!(timeline.should_update(start + Duration::from_millis(500), &playing));
    assert!(!timeline.should_update(start + Duration::from_millis(600), &playing));
    assert!(timeline.should_update(start + Duration::from_millis(1_600), &playing));
}

#[test]
fn ticks_round_trip_through_the_panel_time_span() {
    let duration = Duration::from_millis(3_725);
    assert_eq!(ticks_to_duration(ticks(duration)), duration);
    assert_eq!(ticks(Duration::ZERO), 0);
    assert_eq!(ticks_to_duration(-10), Duration::ZERO);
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
        apply_snapshots(pending, |snapshot| {
            observed
                .send(snapshot.map(|value| value.generation))
                .unwrap();
            resume.recv_timeout(timeout).unwrap();
        });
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
