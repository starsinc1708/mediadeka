use std::time::Duration;

use super::{MediaSnapshot, MediaState, from_seconds};
use crate::playback::Status;

#[test]
fn player_states_keep_their_meaning_in_the_panel() {
    assert_eq!(MediaState::from(&Status::Playing), MediaState::Playing);
    assert_eq!(MediaState::from(&Status::Paused), MediaState::Paused);
    assert_eq!(MediaState::from(&Status::Loading), MediaState::Loading);
    assert_eq!(MediaState::from(&Status::Idle), MediaState::Stopped);
    assert_eq!(
        MediaState::from(&Status::Failed("нет звука".into())),
        MediaState::Stopped
    );
}

#[test]
fn invalid_seconds_become_zero() {
    assert_eq!(from_seconds(f64::NAN), Duration::ZERO);
    assert_eq!(from_seconds(f64::INFINITY), Duration::ZERO);
    assert_eq!(from_seconds(-3.), Duration::ZERO);
    assert_eq!(from_seconds(0.), Duration::ZERO);
    assert_eq!(from_seconds(90.5), Duration::from_millis(90_500));
}

#[test]
fn panels_accept_artwork_only_from_public_provider_hosts() {
    assert_eq!(
        MediaSnapshot::artwork_url(Some(
            "https://avatars.yandex.net/get-music-content/1234/cover.jpeg"
        )),
        Some("https://avatars.yandex.net/get-music-content/1234/cover.jpeg".into())
    );
    assert_eq!(
        MediaSnapshot::artwork_url(Some(
            "https://i1.sndcdn.com/artworks-000000000001-abcdef-t500x500.jpg"
        )),
        Some("https://i1.sndcdn.com/artworks-000000000001-abcdef-t500x500.jpg".into())
    );
    assert_eq!(
        MediaSnapshot::artwork_url(Some("https://example.com/cover.jpg")),
        None
    );
    assert_eq!(
        MediaSnapshot::artwork_url(Some("file:///C:/Music/cover.png")),
        None
    );
    assert_eq!(MediaSnapshot::artwork_url(None), None);
}
