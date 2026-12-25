use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{music::identity::normalize_mbid, storage::native_metadata::NativeTrackMetadata};

#[derive(Debug)]
pub(crate) struct EditionEvidence {
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) release_mbid: String,
    pub(crate) slots: Vec<EditionSlot>,
}

#[derive(Clone, Debug)]
pub(crate) struct EditionSlot {
    pub(crate) title: String,
    pub(crate) disc_number: u32,
    pub(crate) track_number: u32,
    pub(crate) release_track_mbid: Option<String>,
    pub(crate) recording_mbid: Option<String>,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub(crate) struct EditionMatch {
    pub(crate) confirmed: Vec<(usize, i64)>,
    pub(crate) ambiguous: Vec<i64>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Verdict {
    Confirmed(usize),
    Unconfirmed,
    Unrelated,
}

struct Slots<'a> {
    release: String,
    slots: &'a [EditionSlot],
    tracks: HashMap<String, Vec<usize>>,
    recordings: HashMap<String, Vec<usize>>,
    positions: HashMap<(u32, u32), usize>,
}

impl<'a> Slots<'a> {
    fn new(edition: &'a EditionEvidence) -> Option<Self> {
        let mut this = Self {
            release: normalize_mbid(&edition.release_mbid)?,
            slots: &edition.slots,
            tracks: HashMap::new(),
            recordings: HashMap::new(),
            positions: HashMap::new(),
        };
        for (i, slot) in edition.slots.iter().enumerate() {
            if let Some(id) = slot.release_track_mbid.as_deref().and_then(normalize_mbid) {
                this.tracks.entry(id).or_default().push(i);
            }
            if let Some(id) = slot.recording_mbid.as_deref().and_then(normalize_mbid) {
                this.recordings.entry(id).or_default().push(i);
            }
            *this
                .positions
                .entry((slot.disc_number, slot.track_number))
                .or_default() += 1;
        }
        Some(this)
    }

    fn classify(&self, file: &NativeTrackMetadata) -> Verdict {
        let exact_release = file
            .release_mbid
            .as_ref()
            .is_some_and(|id| id == &self.release);
        if file.release_mbid.is_some() && !exact_release {
            return Verdict::Unrelated;
        }
        let tracks = file
            .release_track_mbid
            .as_ref()
            .and_then(|id| self.tracks.get(id));
        let recordings = file
            .recording_mbid
            .as_ref()
            .and_then(|id| self.recordings.get(id));
        if !exact_release && tracks.is_none() && recordings.is_none() {
            return Verdict::Unrelated;
        }
        if file.identity_conflict || (!exact_release && tracks.is_none()) {
            return Verdict::Unconfirmed;
        }
        let indexes = if file.release_track_mbid.is_some() {
            tracks
        } else {
            recordings
        };
        let Some(indexes) = indexes else {
            return Verdict::Unconfirmed;
        };
        if file.release_track_mbid.is_some() && indexes.len() != 1 {
            return Verdict::Unconfirmed;
        }
        let mut eligible = indexes.iter().copied().filter(|&index| {
            let slot = &self.slots[index];
            slot.disc_number > 0
                && slot.track_number > 0
                && self.positions.get(&(slot.disc_number, slot.track_number)) == Some(&1)
                && file.disc_number.is_none_or(|n| n == slot.disc_number)
                && file.track_number.is_none_or(|n| n == slot.track_number)
                && file.recording_mbid.as_ref().is_none_or(|id| {
                    slot.recording_mbid
                        .as_deref()
                        .and_then(normalize_mbid)
                        .as_ref()
                        == Some(id)
                })
        });
        match (eligible.next(), eligible.next()) {
            (Some(index), None) => Verdict::Confirmed(index),
            _ => Verdict::Unconfirmed,
        }
    }
}

pub(crate) fn match_edition(
    edition: &EditionEvidence,
    files: &[(i64, NativeTrackMetadata)],
) -> EditionMatch {
    let Some(slots) = Slots::new(edition) else {
        return EditionMatch::default();
    };
    let mut decisions = BTreeMap::new();
    for (id, metadata) in files {
        let next = slots.classify(metadata);
        decisions
            .entry(*id)
            .and_modify(|previous| {
                if *previous != next {
                    *previous = Verdict::Unconfirmed;
                }
            })
            .or_insert(next);
    }
    for id in named::complete_candidates(edition, files) {
        if let Some(decision @ Verdict::Unrelated) = decisions.get_mut(&id) {
            *decision = Verdict::Unconfirmed;
        }
    }
    let mut confirmed = BTreeSet::new();
    let mut ambiguous = Vec::new();
    for (id, verdict) in decisions {
        match verdict {
            Verdict::Confirmed(i) => {
                confirmed.insert((i, id));
            }
            Verdict::Unconfirmed => ambiguous.push(id),
            Verdict::Unrelated => {}
        }
    }
    EditionMatch {
        confirmed: confirmed.into_iter().collect(),
        ambiguous,
    }
}

mod named;

#[cfg(test)]
mod tests;
