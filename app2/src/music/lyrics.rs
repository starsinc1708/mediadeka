pub(crate) mod genius;
mod local;
mod lrc_red;
mod request;
mod ttml;

pub(crate) use crate::providers::lyrics::parse_lrc;
pub(crate) use lrc_red::available as lrc_red_available;
#[cfg(test)]
pub(crate) use request::load;
#[cfg(feature = "capture")]
pub(crate) use request::seed_lrclib_versions_for_capture;
pub(crate) use request::{load_async, prefetch, reload};

pub(crate) use crate::model::{
    Line, Lyrics, LyricsVersions, MAX_LINE_BYTES, MAX_TEXT_BYTES, Recording, Source, Timing, Word,
};
use crate::playback::QueueEntry;

impl Recording {
    pub(crate) fn from_entry(entry: &QueueEntry) -> Self {
        Self::from_track(&entry.track)
    }
}
