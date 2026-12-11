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

pub(super) fn source_for_subject<'a, T>(
    status: &Status,
    matches_current: bool,
    observed: Option<T>,
    audio_profile: Option<&'a str>,
) -> Option<(T, Option<&'a str>)> {
    if !matches_current {
        return None;
    }
    match status {
        Status::Playing | Status::Paused => {
            let profile = audio_profile.map(str::trim).filter(|name| !name.is_empty());
            observed.map(|source| (source, profile))
        }
        Status::Loading => observed.map(|source| (source, None)),
        Status::Idle | Status::Failed(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_track_presents_only_its_observed_audio_when_transport_has_not_ended() {
        let observed = Some("Provider stream");
        let profile = Some("Account B");
        for status in [Status::Idle, Status::Failed("fixture".into())] {
            assert_ne!(
                heading(&status, true, true),
                crate::tr!("player.now-playing")
            );
            assert_eq!(source_for_subject(&status, true, observed, profile), None);
        }
        assert_eq!(
            heading(&Status::Loading, true, true),
            crate::tr!("player.audio-loading")
        );
        assert_eq!(
            source_for_subject(&Status::Loading, true, None::<&str>, profile),
            None
        );
        assert_eq!(
            source_for_subject(&Status::Loading, true, observed, profile),
            Some(("Provider stream", None))
        );
        assert_eq!(
            heading(&Status::Paused, true, true),
            crate::tr!("player.current-paused")
        );
        assert_eq!(
            source_for_subject(&Status::Paused, true, observed, profile),
            Some(("Provider stream", profile))
        );
        assert_eq!(
            heading(&Status::Playing, true, true),
            crate::tr!("player.now-playing")
        );
        assert_eq!(
            source_for_subject(&Status::Playing, true, observed, profile),
            Some(("Provider stream", profile))
        );
        assert_eq!(
            source_for_subject(&Status::Playing, true, Some("Local file"), None),
            Some(("Local file", None))
        );
        assert_eq!(
            source_for_subject(&Status::Playing, true, None::<&str>, profile),
            None
        );
        assert_eq!(
            source_for_subject(&Status::Paused, true, observed, Some(" ")),
            Some(("Provider stream", None))
        );
        assert_eq!(
            heading(&Status::Playing, false, false),
            crate::tr!("track.selected")
        );
        assert_eq!(
            source_for_subject(&Status::Playing, false, observed, profile),
            None
        );
    }
}
