use super::*;
use crate::{
    music::{
        self, ObjectKind,
        identity::{self, IdentitySubject},
        normalized,
    },
    playlist::PlaylistTrack,
    providers::playlist_edit::membership_id,
};
use std::collections::{HashMap, HashSet};

pub(super) fn key(from: usize, id: &str) -> String {
    format!("{from}:{}", membership_id([SP, YA][from], id))
}

pub(super) struct Links(HashMap<String, HashSet<String>>);

impl Links {
    pub fn load(engine: &Engine<'_>) -> Result<Self> {
        let mut pairs = HashMap::<String, HashSet<String>>::new();
        let mut add = |provider, id: &str, other, target: &str| {
            let from = usize::from(provider == YA);
            if [SP, YA][from] == provider && [YA, SP][from] == other {
                pairs
                    .entry(key(from, id))
                    .or_default()
                    .insert(target.to_owned());
                pairs
                    .entry(key(1 - from, target))
                    .or_default()
                    .insert(id.to_owned());
            }
        };
        for (a, b) in
            music::confirmed_music_pairs(&engine.store, &music::region(), ObjectKind::Track)
                .map_err(message)?
        {
            add(a.provider, &a.id, b.provider, &b.id);
        }
        Ok(Self(pairs))
    }

    pub fn confirmed(&self, source: &str) -> Option<&HashSet<String>> {
        self.0.get(source)
    }
}

fn subject(track: &TransferTrack) -> IdentitySubject {
    let mut result = IdentitySubject::from_track(
        &PlaylistTrack {
            id: String::new(),
            title: track.title.clone(),
            artist: track.artists.join(", "),
            artists: track.artists.clone(),
            artist_credits: vec![],
            album: track.album.clone(),
            album_ref: None,
            artwork: None,
            added: None,
            duration: track.duration_ms.and_then(|ms| (ms / 1000).try_into().ok()),
            media: None,
        },
        None,
    );
    result.isrc = track.isrc.clone();
    result.recording_mbid = track.mbid.clone();
    result
}

pub(super) fn rank(
    source: &TransferTrack,
    candidates: &[TransferTrack],
    confirmed: Option<&HashSet<String>>,
) -> (Status, Vec<Track>) {
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    let left = subject(source);
    let title = normalized(&source.title);
    let family = recording_title(&source.title);
    let versions = identity::version_markers(&source.title);
    let credits = artists(source);
    let album = source.album.as_deref().map(normalized);
    for candidate in candidates {
        let Some(id) = candidate.id.as_ref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let other_title = normalized(&candidate.title);
        let same_title = !title.is_empty() && title == other_title;
        let other = artists(candidate);
        let same_artists = !credits.is_empty() && credits == other;
        let known = confirmed.is_some_and(|ids| ids.contains(id));
        let right = subject(candidate);
        let canonical = identity::assess(&left, &right).link_created;
        if !same_title
            && !known
            && !canonical
            && (!same_artists || family.is_empty() || family != recording_title(&candidate.title))
        {
            continue;
        }
        if other_title.is_empty() || !seen.insert(id) {
            continue;
        }
        let drift = source
            .duration_ms
            .zip(candidate.duration_ms)
            .filter(|(left, right)| *left > 0 && *right > 0)
            .map_or(u64::MAX, |(left, right)| left.abs_diff(right));
        let compatible = drift <= 2000
            && source.explicit.is_some()
            && source.explicit == candidate.explicit
            && versions == identity::version_markers(&candidate.title)
            && !conflicts(&left.isrc, &right.isrc, identity::normalize_isrc)
            && !conflicts(
                &left.recording_mbid,
                &right.recording_mbid,
                identity::normalize_mbid,
            );
        let confidence = if compatible && same_title && same_artists {
            if known {
                3
            } else if canonical {
                2
            } else {
                1
            }
        } else {
            0
        };
        let same_album = album
            .as_ref()
            .filter(|value| !value.is_empty())
            .is_some_and(|album| {
                candidate
                    .album
                    .as_deref()
                    .is_some_and(|value| normalized(value) == *album)
            });
        let score = (
            confidence,
            same_title,
            same_artists,
            same_album,
            std::cmp::Reverse(drift),
        );
        hits.push((score, Track::from(candidate)));
    }
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let status = match hits.as_slice() {
        [] => Status::Missing,
        [(best, _), rest @ ..]
            if best.0 > 0
                && rest.first().is_none_or(|(next, _)| next.0 < best.0)
                && confirmed.is_none_or(|ids| ids.len() == 1 && best.0 == 3) =>
        {
            Status::Exact
        }
        _ => Status::Ambiguous,
    };
    (status, hits.into_iter().map(|(_, track)| track).collect())
}

fn artists(track: &TransferTrack) -> Vec<String> {
    let mut names = track
        .artists
        .iter()
        .map(|name| normalized(name))
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn recording_title(title: &str) -> String {
    let title = title.trim();
    let suffix = title
        .strip_suffix(')')
        .and_then(|value| value.rsplit_once('('))
        .or_else(|| {
            title
                .strip_suffix(']')
                .and_then(|value| value.rsplit_once('['))
        })
        .or_else(|| title.rsplit_once(" - "));
    if let Some((base, label)) = suffix
        && !identity::version_markers(label).is_empty()
    {
        return normalized(base);
    }
    normalized(title)
}

fn conflicts(
    a: &Option<String>,
    b: &Option<String>,
    normalize: fn(&str) -> Option<String>,
) -> bool {
    a.as_deref()
        .and_then(normalize)
        .zip(b.as_deref().and_then(normalize))
        .is_some_and(|(a, b)| a != b)
}

pub(super) fn available(tracks: &[TransferTrack], to: usize) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for id in tracks.iter().filter_map(|t| t.id.as_deref()) {
        *counts.entry(key(to, id)).or_default() += 1;
    }
    counts
}

pub(super) fn take(counts: &mut HashMap<String, usize>, to: usize, id: &str) -> bool {
    if let Some(count) = counts.get_mut(&key(to, id))
        && *count > 0
    {
        *count -= 1;
        return true;
    }
    false
}
