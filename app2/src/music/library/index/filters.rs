use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType},
    iff::wav::{WavFile, WavFormat},
    probe::Probe,
};

use crate::{
    music::{artist::edition_title_markers, identity::VersionMarker},
    playlist::Media,
};

use super::{Entry, EntryAction, LibraryIndex, LibraryRow};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrackFilters {
    pub quality: Option<TrackEncoding>,
    pub version: Option<TrackVersion>,
    pub added: Option<TrackAdded>,
}

impl TrackFilters {
    pub(crate) fn count(self) -> usize {
        usize::from(self.quality.is_some())
            + usize::from(self.version.is_some())
            + usize::from(self.added.is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackEncoding {
    Lossless,
    Lossy,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackVersion {
    Live,
    Remaster,
    Remix,
    Acoustic,
    Unmarked,
}

impl TrackVersion {
    fn matches(self, title: &str) -> bool {
        let markers = edition_title_markers(title);
        match self {
            Self::Live => markers.contains(&VersionMarker::Live),
            Self::Remaster => markers.contains(&VersionMarker::Remaster),
            Self::Remix => markers.contains(&VersionMarker::Remix),
            Self::Acoustic => {
                markers.contains(&VersionMarker::Acoustic)
                    || markers.contains(&VersionMarker::Unplugged)
            }
            Self::Unmarked => markers.is_empty(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackAdded {
    Recent,
    Year,
    Unknown,
}

impl TrackAdded {
    fn matches(self, added: Option<i64>, today: i64) -> bool {
        const DAY: i64 = 86_400;
        match self {
            Self::Recent => added.is_some_and(|added| added >= today - 30 * DAY),
            Self::Year => added.is_some_and(|added| added >= today - 365 * DAY),
            Self::Unknown => added.is_none(),
        }
    }
}

pub(crate) type TrackEncodings = HashMap<PathBuf, TrackEncoding>;

pub(crate) fn inspect_track_encodings(
    batches: &[Arc<[Entry]>],
    cancelled: &AtomicBool,
) -> TrackEncodings {
    let mut encodings = HashMap::new();
    for entry in batches.iter().flat_map(|batch| batch.iter()) {
        if cancelled.load(Ordering::Acquire) {
            break;
        }
        let EntryAction::Track(_, track) = &entry.action else {
            continue;
        };
        if let Some(Media::File(path)) = &track.media
            && !encodings.contains_key(path)
        {
            encodings.insert(
                path.clone(),
                inspect_encoding(path).unwrap_or(TrackEncoding::Unknown),
            );
        }
    }
    encodings
}

fn inspect_encoding(path: &Path) -> Option<TrackEncoding> {
    if !path.is_file() {
        return None;
    }
    let reader = BufReader::new(File::open(path).ok()?);
    let probe = Probe::new(reader).guess_file_type().ok()?;
    match probe.file_type()? {
        FileType::Flac | FileType::Ape => Some(TrackEncoding::Lossless),
        FileType::Wav => {
            let options = ParseOptions::new().read_tags(false).read_cover_art(false);
            let wav = WavFile::read_from(&mut probe.into_inner(), options).ok()?;
            matches!(
                wav.properties().format(),
                WavFormat::PCM | WavFormat::IEEE_FLOAT
            )
            .then_some(TrackEncoding::Lossless)
        }
        FileType::Mpeg
        | FileType::Aac
        | FileType::Opus
        | FileType::Vorbis
        | FileType::Speex
        | FileType::Mpc => Some(TrackEncoding::Lossy),
        _ => None,
    }
}

impl LibraryIndex {
    pub(crate) fn filter_tracks(
        &mut self,
        filters: TrackFilters,
        encodings: Option<&TrackEncodings>,
        scopes: &[super::Scope],
    ) {
        if filters.count() == 0 {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        let today = now - now.rem_euclid(86_400);
        self.rows
            .retain(|row| matches(row, filters, encodings, scopes, today));
    }
}

fn matches(
    row: &LibraryRow,
    filters: TrackFilters,
    encodings: Option<&TrackEncodings>,
    scopes: &[super::Scope],
    today: i64,
) -> bool {
    filters
        .added
        .is_none_or(|filter| filter.matches(row.added, today))
        && row.entries().any(|entry| {
            if !scopes.is_empty() && !scopes.contains(&entry.key.0) {
                return false;
            }
            let EntryAction::Track(_, track) = &entry.action else {
                return false;
            };
            let encoding = match &track.media {
                Some(Media::File(path)) => encodings
                    .and_then(|encodings| encodings.get(path))
                    .copied()
                    .unwrap_or(TrackEncoding::Unknown),
                _ => TrackEncoding::Unknown,
            };
            filters.quality.is_none_or(|quality| quality == encoding)
                && filters
                    .version
                    .is_none_or(|version| version.matches(&track.title))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        music::library::{MatchLinks, Scope},
        playlist::{PlaylistKey, PlaylistTrack},
    };

    fn row(id: &str, title: &str, added: Option<i64>, path: Option<&str>) -> Entry {
        let track: PlaylistTrack = serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "artist": "Artist",
            "media": path.map(|path| serde_json::json!({"File": path})),
        }))
        .unwrap();
        let mut entry = Entry::track(Scope::Local, PlaylistKey::Local(1), track, false);
        entry.added = added;
        entry
    }

    #[test]
    fn library_filters_recognize_pcm_from_the_wave_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("track.wav");
        let mut bytes = b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0".to_vec();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(inspect_encoding(&path), Some(TrackEncoding::Lossless));
        bytes[20] = 7;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(inspect_encoding(&path), None);
    }

    #[test]
    fn library_filters_check_track_evidence_and_exclude_missing_dates() {
        let today = 100 * 86_400;
        let batch: Arc<[Entry]> = Arc::from([
            row(
                "live-flac",
                "Song (Live)",
                Some(today - 29 * 86_400),
                Some("recording.flac"),
            ),
            row(
                "live-unknown",
                "Song (Live)",
                Some(today),
                Some("unreadable.flac"),
            ),
            row("no-date", "Song (Live)", None, Some("recording.flac")),
            row(
                "title-only",
                "Live And Learn",
                Some(today),
                Some("recording.flac"),
            ),
        ]);
        let index = LibraryIndex::build([batch], &MatchLinks::default());
        let filters = TrackFilters {
            quality: Some(TrackEncoding::Lossless),
            version: Some(TrackVersion::Live),
            added: Some(TrackAdded::Recent),
        };
        let encodings = HashMap::from([(PathBuf::from("recording.flac"), TrackEncoding::Lossless)]);
        let matched = index
            .rows
            .iter()
            .filter(|row| matches(row, filters, Some(&encodings), &[], today))
            .map(|row| row.entries().next().unwrap().key.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            matched,
            [super::super::EntryKey(
                Scope::Local,
                super::super::EntryId::Source("live-flac".into())
            )]
        );
    }
}
