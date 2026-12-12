use super::*;
use crate::{
    music::{
        self, ObjectKind,
        identity::{self, IdentitySubject},
        library::playlist_destinations::confirmation_key,
        likes::LikeIdentity,
        normalized,
    },
    playlist::PlaylistTrack,
    providers::playlist_edit::membership_id,
};
use std::collections::{HashMap, HashSet, hash_map::Entry};

pub(super) fn key(from: usize, id: &str) -> String {
    format!("{from}:{}", membership_id([SP, YA][from], id))
}

pub(super) struct Links {
    codes: HashMap<String, String>,
    conflicting_codes: HashSet<String>,
    canonical: HashMap<String, HashSet<String>>,
    preferred: HashMap<String, HashSet<String>>,
    mode: MatchMode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MatchMode {
    Manual,
    BackgroundLikes,
}

#[derive(PartialEq, Eq)]
enum RecordingEvidence {
    Conflict,
    MetadataOnly,
    Confirmed,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Evidence<'a> {
    canonical: Option<&'a HashSet<String>>,
    preferred: Option<&'a HashSet<String>>,
}

impl Links {
    pub fn load(engine: &Engine<'_>, mode: MatchMode) -> Result<Self> {
        let mut canonical = HashMap::new();
        let mut preferred = HashMap::new();
        for (a, b) in
            music::confirmed_music_pairs(&engine.store, &music::region(), ObjectKind::Track)
                .map_err(message)?
        {
            add_link(&mut canonical, a.provider, &a.id, b.provider, &b.id);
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
                add_link(&mut preferred, a, &id, b, &target);
            }
        }
        let mut codes = HashMap::new();
        let mut conflicting_codes = HashSet::new();
        for (index, id, code) in engine
            .journal
            .cached_recordings(&music::region())
            .map_err(message)?
        {
            let Some(code) = identity::normalize_isrc(&code) else {
                continue;
            };
            match codes.entry(key(index, &id)) {
                Entry::Vacant(entry) => {
                    entry.insert(code);
                }
                Entry::Occupied(mut entry) if entry.get() != &code => {
                    conflicting_codes.insert(entry.key().clone());
                    entry.insert(code);
                }
                Entry::Occupied(_) => {}
            }
        }
        Ok(Self {
            codes,
            conflicting_codes,
            canonical,
            preferred,
            mode,
        })
    }

    pub fn evidence(&self, source: &str) -> Evidence<'_> {
        Evidence {
            canonical: self.canonical.get(source),
            preferred: self.preferred.get(source),
        }
    }

    pub(super) fn accepts_recording(&self, from: usize, source: &Track, target: &Track) -> bool {
        match self.recording_evidence(from, source, target) {
            RecordingEvidence::Conflict => false,
            RecordingEvidence::MetadataOnly => self.mode == MatchMode::Manual,
            RecordingEvidence::Confirmed => true,
        }
    }

    pub(super) fn accepts_saved_recording(
        &self,
        from: usize,
        source: &Track,
        target: &Track,
    ) -> bool {
        self.mode == MatchMode::Manual
            || self.recording_evidence(from, source, target) != RecordingEvidence::Conflict
    }

    fn recording_evidence(&self, from: usize, source: &Track, target: &Track) -> RecordingEvidence {
        let source_key = key(from, &source.id);
        let target_key = key(1 - from, &target.id);
        if self.requires_confirmed_recording()
            && (self.conflicting_codes.contains(&source_key)
                || self.conflicting_codes.contains(&target_key))
        {
            return RecordingEvidence::Conflict;
        }
        let source_isrc = source.isrc.as_deref().and_then(identity::normalize_isrc);
        let target_isrc = target.isrc.as_deref().and_then(identity::normalize_isrc);
        let source_cached = self.codes.get(&source_key);
        let target_cached = self.codes.get(&target_key);
        let mut codes = [
            source_isrc.as_ref(),
            target_isrc.as_ref(),
            source_cached,
            target_cached,
        ]
        .into_iter()
        .flatten();
        if codes
            .next()
            .is_some_and(|first| codes.any(|value| value != first))
        {
            return RecordingEvidence::Conflict;
        }
        let mbids = source
            .mbid
            .as_deref()
            .and_then(identity::normalize_mbid)
            .zip(target.mbid.as_deref().and_then(identity::normalize_mbid));
        if mbids
            .as_ref()
            .is_some_and(|(source, target)| source != target)
        {
            return RecordingEvidence::Conflict;
        }
        let both_isrc = (source_isrc.is_some() || source_cached.is_some())
            && (target_isrc.is_some() || target_cached.is_some());
        if both_isrc
            || mbids.is_some()
            || self.canonical.get(&source_key).is_some_and(|ids| {
                ids.len() == 1 && ids.contains(&membership_id([SP, YA][1 - from], &target.id))
            })
        {
            RecordingEvidence::Confirmed
        } else {
            RecordingEvidence::MetadataOnly
        }
    }

    pub(super) fn requires_confirmed_recording(&self) -> bool {
        self.mode == MatchMode::BackgroundLikes
    }
}

fn add_link(
    links: &mut HashMap<String, HashSet<String>>,
    provider: ProviderId,
    id: &str,
    other: ProviderId,
    target: &str,
) {
    let from = usize::from(provider == YA);
    if [SP, YA][from] == provider && [YA, SP][from] == other {
        links
            .entry(key(from, id))
            .or_default()
            .insert(membership_id(other, target));
        links
            .entry(key(1 - from, target))
            .or_default()
            .insert(membership_id(provider, id));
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
    evidence: Evidence<'_>,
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
        let recording_id = id
            .split_once(':')
            .map_or(id.as_str(), |(recording, _)| recording);
        let known = evidence
            .canonical
            .is_some_and(|ids| ids.contains(recording_id));
        let right = subject(candidate);
        let canonical = identity::assess(&left, &right).link_created;
        if same_title
            && !credits.is_empty()
            && !other.is_empty()
            && !credits.iter().any(|name| other.contains(name))
            && !known
            && !canonical
        {
            continue;
        }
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
        let compatible = drift <= u64::from(music::sound::DURATION_TOLERANCE_SECS) * 1000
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
        let previously_preferred = same_title
            && same_artists
            && compatible
            && evidence
                .preferred
                .is_some_and(|ids| ids.contains(recording_id));
        let score = (
            confidence,
            same_title,
            same_artists,
            previously_preferred,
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
                && evidence
                    .canonical
                    .is_none_or(|ids| ids.len() == 1 && best.0 == 3) =>
        {
            Status::Exact
        }
        _ => Status::Ambiguous,
    };
    (status, hits.into_iter().map(|(_, track)| track).collect())
}

fn artists(track: &TransferTrack) -> Vec<String> {
    music::artist_names(&track.artists)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_identifier_conflict_prevents_an_automatic_choice() {
        let track = |id: &str| {
            Track::from(&TransferTrack {
                id: Some(id.into()),
                ..Default::default()
            })
        };
        let mut links = Links {
            canonical: HashMap::new(),
            preferred: HashMap::new(),
            conflicting_codes: HashSet::new(),
            codes: HashMap::from([
                (key(0, "s"), "USABC1234567".into()),
                (key(1, "42"), "USABC1234568".into()),
            ]),
            mode: MatchMode::Manual,
        };
        let source = track("s");
        let target = track("42:9");
        assert!(!links.accepts_recording(0, &source, &target));
        assert!(!links.accepts_recording(1, &target, &source));
        links.codes.insert(key(1, "42"), "USABC1234567".into());
        assert!(links.accepts_recording(0, &source, &target));
    }

    #[test]
    fn background_matching_requires_two_sides_to_confirm_the_same_recording() {
        let track = |id: &str| {
            Track::from(&TransferTrack {
                id: Some(id.into()),
                ..Default::default()
            })
        };
        let mut source = track("s");
        let mut target = track("42:9");
        let mut links = Links {
            canonical: HashMap::new(),
            preferred: HashMap::from([(key(0, "s"), HashSet::from(["42".into()]))]),
            codes: HashMap::new(),
            conflicting_codes: HashSet::new(),
            mode: MatchMode::BackgroundLikes,
        };
        assert!(!links.accepts_recording(0, &source, &target));
        source.isrc = Some("USABC1234567".into());
        assert!(!links.accepts_recording(0, &source, &target));
        links.codes.insert(key(1, "42"), "USABC1234567".into());
        assert!(links.accepts_recording(0, &source, &target));
        links.codes.insert(key(1, "42"), "USABC1234568".into());
        assert!(!links.accepts_recording(0, &source, &target));
        links.codes.clear();

        source.mbid = Some("106248da-2075-42ec-aec5-17b06965c022".into());
        target.mbid = source.mbid.clone();
        assert!(links.accepts_recording(0, &source, &target));
        target.mbid = Some("106248da-2075-42ec-aec5-17b06965c023".into());
        target.isrc = source.isrc.clone();
        assert!(!links.accepts_recording(0, &source, &target));
        target.isrc = None;
        target.mbid = None;

        links
            .canonical
            .insert(key(0, "s"), HashSet::from(["42".into()]));
        assert!(links.accepts_recording(0, &source, &target));
        links
            .canonical
            .get_mut(&key(0, "s"))
            .unwrap()
            .insert("43".into());
        assert!(!links.accepts_recording(0, &source, &target));
    }

    #[test]
    fn legacy_confirmation_orders_equivalent_candidates_without_choosing_for_the_user() {
        let track = |id: &str, title: &str| TransferTrack {
            id: Some(id.into()),
            title: title.into(),
            artists: vec!["Artist".into()],
            duration_ms: Some(142_000),
            explicit: Some(false),
            ..Default::default()
        };
        let preferred = HashSet::from(["old-choice".to_owned(), "sequel".to_owned()]);
        let candidates = [
            track("new", "Theme"),
            track("old-choice", "Theme"),
            track("sequel", "Theme (II)"),
        ];
        let (status, hits) = rank(
            &track("source", "Theme"),
            &candidates,
            Evidence {
                preferred: Some(&preferred),
                ..Default::default()
            },
        );
        assert_eq!(status, Status::Ambiguous);
        assert_eq!(
            hits.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["old-choice", "new"]
        );
    }
}
