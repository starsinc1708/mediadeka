use crate::playback::Status;

pub(super) fn heading(
    status: &Status,
    matches_current: bool,
    follows_current: bool,
) -> &'static str {
    if !(matches_current && follows_current) {
        return crate::tr!("track.selected");
    }
    match status {
        Status::Idle => crate::tr!("track.selected"),
        Status::Loading => crate::tr!("player.audio-loading"),
        Status::Playing => crate::tr!("player.now-playing"),
        Status::Paused => crate::tr!("player.current-paused"),
        Status::Failed(_) => crate::tr!("player.playback-unavailable"),
    }
}

pub(super) fn source_for_subject<T>(
    status: &Status,
    matches_current: bool,
    observed: Option<T>,
) -> Option<T> {
    if matches_current && matches!(status, Status::Playing | Status::Paused | Status::Loading) {
        observed
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_track_presents_only_its_observed_audio_when_transport_has_not_ended() {
        let observed = Some("decoded FLAC");
        for status in [Status::Idle, Status::Failed("fixture".into())] {
            assert_ne!(
                heading(&status, true, true),
                crate::tr!("player.now-playing")
            );
            assert_eq!(source_for_subject(&status, true, observed), None);
        }
        assert_eq!(
            heading(&Status::Loading, true, true),
            crate::tr!("player.audio-loading")
        );
        assert_eq!(
            source_for_subject(&Status::Loading, true, None::<&str>),
            None
        );
        assert_eq!(
            source_for_subject(&Status::Loading, true, observed),
            observed
        );
        assert_eq!(
            heading(&Status::Paused, true, true),
            crate::tr!("player.current-paused")
        );
        assert_eq!(
            source_for_subject(&Status::Paused, true, observed),
            observed
        );
        assert_eq!(
            heading(&Status::Playing, true, true),
            crate::tr!("player.now-playing")
        );
        assert_eq!(
            source_for_subject(&Status::Playing, true, observed),
            observed
        );
        assert_eq!(
            heading(&Status::Playing, false, false),
            crate::tr!("track.selected")
        );
        assert_eq!(source_for_subject(&Status::Playing, false, observed), None);
    }
}
