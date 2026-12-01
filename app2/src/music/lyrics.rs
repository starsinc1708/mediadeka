pub(crate) mod genius;
mod local;
mod request;
mod ttml;

pub(crate) use crate::providers::lyrics::{
    MAX_CACHE_AGE, parse_lrc, response_max_age, search_spelling, search_terms,
};
#[cfg(feature = "capture")]
pub(crate) use request::seed_lrclib_versions_for_capture;
pub(crate) use request::{load, prefetch, reload};

pub(crate) use crate::model::{
    Line, Lookup, Lyrics, LyricsVersions, MAX_LINE_BYTES, MAX_TEXT_BYTES, Recording, Source,
    Timing, Word,
};
use crate::playback::QueueEntry;

impl Recording {
    pub(crate) fn from_entry(entry: &QueueEntry) -> Self {
        Self::from_track(&entry.track)
    }
}
