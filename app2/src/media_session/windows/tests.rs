use std::time::{Duration, Instant};

use windows::Media::SystemMediaTransportControlsButton;

use super::{Timeline, button_command, ticks, ticks_to_duration};
use crate::media_session::{MediaCommand, MediaSnapshot, MediaState, from_seconds};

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
