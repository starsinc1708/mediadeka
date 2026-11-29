use std::collections::HashSet;

use crate::music::{ArtistDetails, MusicPage, ObjectKind, barcode, recording_title};
use crate::providers::{ProviderId, catalog};

pub(super) fn retain_existing(current: &mut MusicPage, previous: &MusicPage) {
    if current.reference != previous.reference {
        return;
    }
    match current.reference.kind {
        ObjectKind::Artist
            if catalog::can_extend_artist_releases(current.reference.provider)
                || current.reference.provider == ProviderId::Spotify =>
        {
            retain_discography(current, previous);
        }
        ObjectKind::Album => retain_tracks(current, previous),
        _ => {}
    }
    for track in &current.tracks {
        if let Some(count) = previous.track_play_counts.get(&track.id) {
            current
                .track_play_counts
                .entry(track.id.clone())
                .or_insert(*count);
        }
    }
}

pub(super) fn retain_discography(current: &mut MusicPage, previous: &MusicPage) {
    if current
        .artist_details
        .as_ref()
        .is_some_and(|details| details.releases_extended)
    {
        return;
    }
    let present: HashSet<_> = current
        .releases
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    let prior: Vec<_> = previous
        .releases
        .iter()
        .filter(|item| !present.contains(item.id.as_str()))
        .cloned()
        .collect();
    if prior.is_empty() {
        return;
    }
    let details = current
        .artist_details
        .get_or_insert_with(ArtistDetails::default);
    if catalog::can_extend_artist_releases(current.reference.provider) {
        details.release_preview_ids.get_or_insert_with(|| {
            current
                .releases
                .iter()
                .map(|item| item.id.clone())
                .collect()
        });
    }
    if let Some(previous) = &previous.artist_details {
        for item in &prior {
            if let Some(metadata) = previous.release_metadata.get(&item.id) {
                details
                    .release_metadata
                    .insert(item.id.clone(), metadata.clone());
            }
            if let Some(single) = previous.release_is_single.get(&item.id) {
                details.release_is_single.insert(item.id.clone(), *single);
            }
        }
    }
    current.releases.extend(prior);
}

pub(super) fn artist_preview(page: &mut MusicPage) -> Vec<String> {
    if let Some(details) = &mut page.artist_details
        && let Some(ids) = details.release_preview_ids.take()
    {
        let present: HashSet<_> = ids.iter().map(String::as_str).collect();
        page.releases
            .retain(|item| present.contains(item.id.as_str()));
        details
            .release_metadata
            .retain(|id, _| present.contains(id.as_str()));
        details
            .release_is_single
            .retain(|id, _| present.contains(id.as_str()));
        return ids;
    }
    page.releases.iter().map(|item| item.id.clone()).collect()
}

fn retain_tracks(current: &mut MusicPage, previous: &MusicPage) {
    let Some(count) = current
        .release_details
        .as_ref()
        .and_then(|details| details.track_count)
    else {
        return;
    };
    if current.tracks.len() >= count
        || previous.tracks.len() != count
        || recording_title(current) != recording_title(previous)
        || current.year.zip(previous.year).is_some_and(|(a, b)| a != b)
        || current
            .release_details
            .as_ref()
            .zip(previous.release_details.as_ref())
            .is_some_and(|(a, b)| {
                a.kind.zip(b.kind).is_some_and(|(a, b)| a != b)
                    || a.musicbrainz_release_id
                        .as_deref()
                        .zip(b.musicbrainz_release_id.as_deref())
                        .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
            })
        || barcode(current.barcode.as_deref())
            .zip(barcode(previous.barcode.as_deref()))
            .is_some_and(|(a, b)| a != b)
    {
        return;
    }

    let mut fresh = current.tracks.iter().peekable();
    let tracks: Vec<_> = previous
        .tracks
        .iter()
        .map(|prior| {
            if fresh.peek().is_some_and(|track| track.id == prior.id) {
                fresh.next().unwrap().clone()
            } else {
                prior.clone()
            }
        })
        .collect();
    if fresh.next().is_none() {
        current.tracks = tracks;
    }
}
