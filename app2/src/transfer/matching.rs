use super::*;
use crate::{
    music::{
        self, CatalogId, ObjectKind,
        identity::{self, IdentitySubject},
        library::playlist_destinations::confirmation_key,
        likes::LikeIdentity,
        normalized,
    },
    playlist::PlaylistTrack,
    providers::playlist_edit::membership_id,
};
use std::collections::{HashMap, HashSet};

pub(super) fn key(from: usize, id: &str) -> String {
    format!("{from}:{}", membership_id([SP, YA][from], id))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Link {
    pub catalog: CatalogId,
    pub source: Track,
    pub target: Track,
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
        let active = |identity: &LikeIdentity| {
            let (provider, _, id) = confirmation_key(identity);
            let account = engine
                .accounts
                .iter()
                .find(|a| Some(a.provider) == provider)?;
            identity
                .profile
                .as_ref()
                .is_none_or(|p| p == &account.profile.id)
                .then_some((account.provider, id))
        };
        for (a, b) in engine.store.confirmed_track_pairs().map_err(message)? {
            if let (Some((a, id)), Some((b, target))) = (active(&a), active(&b)) {
                add(a, &id, b, &target);
            }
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
    let artists = |t: &TransferTrack| {
        let mut names: Vec<_> = t
            .artists
            .iter()
            .map(|name| normalized(name))
            .filter(|name| !name.is_empty())
            .collect();
        names.sort();
        names
    };
    let credits = artists(source);
    for candidate in candidates {
        let Some(id) = candidate
            .id
            .as_ref()
            .filter(|id| !id.is_empty() && seen.insert(*id))
        else {
            continue;
        };
        let right = subject(candidate);
        let canonical = identity::assess(&left, &right).link_created;
        let known = confirmed.is_some_and(|ids| ids.contains(id));
        let title = normalized(&source.title);
        let same_title = !title.is_empty() && title == normalized(&candidate.title);
        let other = artists(candidate);
        if !canonical && !known && !same_title && !credits.iter().any(|a| other.contains(a)) {
            continue;
        }
        let compatible = source
            .duration_ms
            .zip(candidate.duration_ms)
            .is_some_and(|(a, b)| a > 0 && b > 0 && a.abs_diff(b) <= 2000)
            && source.explicit.is_some()
            && source.explicit == candidate.explicit
            && identity::version_markers(&source.title)
                == identity::version_markers(&candidate.title)
            && !conflicts(&left.isrc, &right.isrc, identity::normalize_isrc)
            && !conflicts(
                &left.recording_mbid,
                &right.recording_mbid,
                identity::normalize_mbid,
            );
        let score = if compatible && same_title && !credits.is_empty() && credits == other {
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
        hits.push((score, Track::from(candidate)));
    }
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let status = match hits.as_slice() {
        [] => Status::Missing,
        [(best, _), rest @ ..]
            if *best > 0
                && rest.first().is_none_or(|(next, _)| next < best)
                && confirmed.is_none_or(|ids| ids.len() == 1 && *best == 3) =>
        {
            Status::Exact
        }
        _ => Status::Ambiguous,
    };
    (status, hits.into_iter().map(|(_, track)| track).collect())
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
