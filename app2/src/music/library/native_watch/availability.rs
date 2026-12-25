use super::WatchRelease;
use crate::{
    acquisition::quality::selection::Encoding,
    music::library::native_matching::{EditionEvidence, match_edition},
    storage::{native_inventory::NativeInventoryFile, native_metadata::NativeTrackMetadata},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum QualityProfile {
    #[default]
    Any,
    Flac,
    Mp3,
}

impl QualityProfile {
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
        }
    }
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "any" => Some(Self::Any),
            "flac" => Some(Self::Flac),
            "mp3" => Some(Self::Mp3),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Available,
    Partial,
    Missing,
    Offline,
    Unverified,
    Ambiguous,
}

pub(crate) struct LibraryEvidence {
    files: HashMap<i64, NativeInventoryFile>,
    tagged: Vec<(i64, NativeTrackMetadata)>,
    by_id: HashMap<(u8, String), Vec<usize>>,
    scanned_online: bool,
    uncertain_root: bool,
}

impl LibraryEvidence {
    pub(crate) fn new(
        files: Vec<NativeInventoryFile>,
        tags: Vec<(String, NativeTrackMetadata)>,
        scanned_online: bool,
        uncertain_root: bool,
    ) -> Self {
        let paths: HashMap<_, _> = files.iter().map(|f| (f.path.clone(), f.file_id)).collect();
        let tagged: Vec<_> = tags
            .into_iter()
            .filter_map(|(path, t)| Some((*paths.get(&PathBuf::from(path))?, t)))
            .collect();
        let mut by_id: HashMap<(u8, String), Vec<usize>> = HashMap::new();
        for (index, (_, t)) in tagged.iter().enumerate() {
            if let Some(album) = &t.album {
                by_id
                    .entry((3, crate::model::normalized(album)))
                    .or_default()
                    .push(index);
            }
            for (k, v) in [
                (0, t.release_mbid.as_ref()),
                (1, t.release_track_mbid.as_ref()),
                (2, t.recording_mbid.as_ref()),
            ] {
                if let Some(id) = v {
                    by_id
                        .entry((k, id.to_ascii_lowercase()))
                        .or_default()
                        .push(index);
                }
            }
        }
        let identified: BTreeSet<_> = tagged
            .iter()
            .filter(|(_, tag)| {
                !tag.identity_conflict
                    && (tag.release_mbid.is_some()
                        || tag.release_track_mbid.is_some()
                        || tag.recording_mbid.is_some())
            })
            .map(|(id, _)| *id)
            .collect();
        let uncertain_root = uncertain_root
            || files.iter().any(|file| {
                file.root_online && file.available && !identified.contains(&file.file_id)
            });
        Self {
            files: files.into_iter().map(|f| (f.file_id, f)).collect(),
            tagged,
            by_id,
            scanned_online,
            uncertain_root,
        }
    }

    fn candidates(&self, edition: &EditionEvidence) -> Vec<(i64, NativeTrackMetadata)> {
        let mut rows = BTreeSet::new();
        let mut append = |kind: u8, id: &String| {
            if let Some(hits) = self.by_id.get(&(kind, id.to_ascii_lowercase())) {
                rows.extend(hits.iter().copied())
            }
        };
        if !edition.title.is_empty() {
            append(3, &crate::model::normalized(&edition.title));
        }
        append(0, &edition.release_mbid);
        for slot in &edition.slots {
            if let Some(id) = &slot.release_track_mbid {
                append(1, id)
            }
            if let Some(id) = &slot.recording_mbid {
                append(2, id)
            }
        }
        rows.into_iter().map(|i| self.tagged[i].clone()).collect()
    }
}

fn format_evidence(tag: &NativeTrackMetadata) -> Option<QualityProfile> {
    let codec = tag.codec.as_deref()?;
    match (codec, Encoding::from_decode(codec)) {
        ("flac", Encoding::Lossless) => Some(QualityProfile::Flac),
        ("mp3", Encoding::Lossy) => Some(QualityProfile::Mp3),
        _ => None,
    }
}

type QualityRank = (bool, bool, u32, u32, u32, std::cmp::Reverse<i64>);

pub(crate) fn slots_available(
    row: &mut WatchRelease,
    edition: &EditionEvidence,
    library: &LibraryEvidence,
    quality: QualityProfile,
) -> Vec<PathBuf> {
    let candidates = library.candidates(edition);
    let matched = match_edition(edition, &candidates);
    let tags: HashMap<_, _> = candidates.iter().map(|(id, t)| (*id, t)).collect();
    let mut online = BTreeMap::<usize, (QualityRank, PathBuf)>::new();
    let mut flac = BTreeSet::new();
    let mut mp3 = BTreeSet::new();
    let mut quality_slots = BTreeSet::new();
    let mut offline = false;
    let mut known_missing = false;
    for (slot, id) in matched.confirmed {
        let Some(file) = library.files.get(&id) else {
            continue;
        };
        if !file.root_online {
            offline = true;
            continue;
        }
        if !file.available {
            known_missing = true;
            continue;
        }
        let Some(tag) = tags.get(&id) else { continue };
        let format = format_evidence(tag);
        if format == Some(QualityProfile::Flac) {
            flac.insert(slot);
        }
        if format == Some(QualityProfile::Mp3) {
            mp3.insert(slot);
        }
        let satisfies = quality == QualityProfile::Any || Some(quality) == format;
        if satisfies {
            quality_slots.insert(slot);
        }
        let rank = (
            satisfies,
            format == Some(QualityProfile::Flac),
            u32::from(tag.bit_depth.unwrap_or(0)),
            tag.sample_rate_hz.unwrap_or(0),
            tag.bitrate_kbps.unwrap_or(0),
            std::cmp::Reverse(id),
        );
        if online.get(&slot).is_none_or(|(old, _)| rank > *old) {
            online.insert(slot, (rank, file.path.clone()));
        }
    }
    let total = edition.slots.len();
    row.present = online.len();
    row.total = Some(total);
    row.quality_matches = quality_slots.len();
    row.quality = match (flac.len(), mp3.len()) {
        (0, 0) => String::new(),
        (f, 0) => format!("FLAC {f}"),
        (0, m) => format!("MP3 {m}"),
        (f, m) => format!("FLAC {f} · MP3 {m}"),
    };
    row.availability = if total > 0 && online.len() == total {
        Availability::Available
    } else if !online.is_empty() {
        Availability::Partial
    } else if offline {
        Availability::Offline
    } else if !matched.ambiguous.is_empty() {
        Availability::Ambiguous
    } else if known_missing || (library.scanned_online && !library.uncertain_root) {
        Availability::Missing
    } else {
        Availability::Unverified
    };
    online.into_values().map(|(_, path)| path).collect()
}
