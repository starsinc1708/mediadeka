use std::collections::{BTreeSet, HashMap};

use super::EditionEvidence;
use crate::{model::normalized, storage::native_metadata::NativeTrackMetadata};

pub(super) fn complete_candidates(
    edition: &EditionEvidence,
    files: &[(i64, NativeTrackMetadata)],
) -> BTreeSet<i64> {
    let count = edition.slots.len();
    let album = normalized(&edition.title);
    let artist = normalized(&edition.artist);
    if count < 2 || album.is_empty() || artist.is_empty() {
        return BTreeSet::new();
    }
    let only_disc_one = edition.slots.iter().all(|slot| slot.disc_number == 1);
    let mut expected = HashMap::with_capacity(count);
    for (i, slot) in edition.slots.iter().enumerate() {
        let title = normalized(&slot.title);
        if title.is_empty()
            || slot.disc_number == 0
            || slot.track_number == 0
            || expected
                .insert((slot.disc_number, slot.track_number), (i, title))
                .is_some()
        {
            return BTreeSet::new();
        }
    }
    let mut assignments = HashMap::new();
    for (id, file) in files {
        if file.identity_conflict
            || file.release_track_mbid.is_some()
            || file.release_mbid.is_some()
            || file.recording_mbid.is_some()
        {
            continue;
        }
        let Some(track) = file.track_number else {
            continue;
        };
        let Some(disc) = file.disc_number.or(only_disc_one.then_some(1)) else {
            continue;
        };
        let Some((i, title)) = expected.get(&(disc, track)) else {
            continue;
        };
        if file
            .album
            .as_deref()
            .is_none_or(|name| normalized(name) != album)
            || file
                .album_artist
                .as_deref()
                .or(file.artist.as_deref())
                .is_none_or(|name| normalized(name) != artist)
            || file
                .title
                .as_deref()
                .is_none_or(|name| normalized(name) != *title)
        {
            continue;
        }
        assignments
            .entry(*id)
            .and_modify(|previous| {
                if *previous != Some(*i) {
                    *previous = None;
                }
            })
            .or_insert(Some(*i));
    }
    if assignments
        .values()
        .flatten()
        .collect::<BTreeSet<_>>()
        .len()
        != count
    {
        return BTreeSet::new();
    }
    assignments
        .into_iter()
        .filter_map(|(id, slot)| slot.map(|_| id))
        .collect()
}
