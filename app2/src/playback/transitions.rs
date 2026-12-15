use std::ffi::CStr;

use super::{QueueEntry, SourcePreference};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) enum ReplayGain {
    #[default]
    Off,
    Track,
    Album,
}

impl ReplayGain {
    pub(super) const fn mpv_option(self) -> &'static CStr {
        match self {
            Self::Off => c"no",
            Self::Track => c"track",
            Self::Album => c"album",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(crate) struct TransitionPreferences {
    pub(crate) replay_gain: ReplayGain,
    pub(crate) crossfade_secs: u8,
}

impl TransitionPreferences {
    pub(crate) const MAX_CROSSFADE: u8 = 12;

    pub(super) fn normalized(self) -> Self {
        Self {
            crossfade_secs: self.crossfade_secs.min(Self::MAX_CROSSFADE),
            ..self
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct TransitionPlan {
    pub(super) id: usize,
    pub(super) entry: QueueEntry,
    pub(super) preserve_boundary: bool,
    pub(super) repeated: bool,
    pub(super) source_preference: SourcePreference,
    pub(super) source_revision: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct TransitionHandoff {
    pub(super) entry_id: usize,
    pub(super) outgoing_position: f64,
    pub(super) outgoing_listened: std::time::Duration,
    pub(super) source_revision: u64,
}

pub(super) fn same_local_album(current: &QueueEntry, next: &QueueEntry) -> bool {
    let (
        Some(crate::playlist::Media::File(current_path)),
        Some(crate::playlist::Media::File(next_path)),
    ) = (&current.track.media, &next.track.media)
    else {
        return false;
    };
    match (&current.track.album_ref, &next.track.album_ref) {
        (Some(current), Some(next)) => current == next,
        _ => {
            current_path.parent() == next_path.parent()
                && current.track.album.as_ref().is_some_and(|album| {
                    !album.trim().is_empty() && Some(album) == next.track.album.as_ref()
                })
        }
    }
}
