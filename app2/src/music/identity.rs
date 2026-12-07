use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    model::{MusicPage, normalized, qualified_track_title, valid_mbid},
    playlist::PlaylistTrack,
};

use super::{CatalogId, ObjectKind, artist_names, barcode, isrc};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdentityScheme {
    ArtistMbid,
    RecordingMbid,
    ReleaseMbid,
    ReleaseGroupMbid,
    ReleaseTrackMbid,
    Isrc,
    Upc,
}

impl IdentityScheme {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ArtistMbid => "musicbrainz_artist",
            Self::RecordingMbid => "musicbrainz_recording",
            Self::ReleaseMbid => "musicbrainz_release",
            Self::ReleaseGroupMbid => "musicbrainz_release_group",
            Self::ReleaseTrackMbid => "musicbrainz_track",
            Self::Isrc => "isrc",
            Self::Upc => "upc",
        }
    }

    pub(crate) const fn subject_kind(self) -> IdentitySubjectKind {
        match self {
            Self::ArtistMbid => IdentitySubjectKind::Artist,
            Self::RecordingMbid | Self::ReleaseTrackMbid | Self::Isrc => IdentitySubjectKind::Track,
            Self::ReleaseMbid | Self::ReleaseGroupMbid | Self::Upc => IdentitySubjectKind::Album,
        }
    }

    pub(crate) const fn is_mbid(self) -> bool {
        !matches!(self, Self::Isrc | Self::Upc)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdentitySubjectKind {
    Artist,
    Album,
    Track,
}

impl IdentitySubjectKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Track => "track",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdentityProvenance {
    ProviderField,
    ProviderLink,
    MusicBrainz,
    FileTag,
    User,
    Fingerprint,
}

impl IdentityProvenance {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderField => "provider_field",
            Self::ProviderLink => "provider_link",
            Self::MusicBrainz => "musicbrainz",
            Self::FileTag => "file_tag",
            Self::User => "user",
            Self::Fingerprint => "fingerprint",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdentityConfidence {
    Decisive,
    Strong,
    Supporting,
    Candidate,
}

impl IdentityConfidence {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Decisive => "decisive",
            Self::Strong => "strong",
            Self::Supporting => "supporting",
            Self::Candidate => "candidate",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IdentityState {
    Candidate,
    Confirmed,
    Rejected,
    Conflict,
    Ambiguous,
}

impl IdentityState {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Confirmed => "confirmed",
            Self::Rejected => "rejected",
            Self::Conflict => "conflict",
            Self::Ambiguous => "ambiguous",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct IdentityClaim {
    pub subject: CatalogId,
    pub scheme: IdentityScheme,
    pub value: String,
    pub normalized: String,
    pub source: String,
    pub provenance: IdentityProvenance,
    pub confidence: IdentityConfidence,
    pub state: IdentityState,
    pub profile_scope: Option<String>,
    pub observed_at: u64,
}

impl IdentityClaim {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        subject: CatalogId,
        scheme: IdentityScheme,
        value: &str,
        source: &str,
        provenance: IdentityProvenance,
        confidence: IdentityConfidence,
        state: IdentityState,
        profile_scope: Option<String>,
        observed_at: u64,
    ) -> Option<Self> {
        let normalized = normalize_identity_value(scheme, value)?;
        let source = source.trim();
        if source.is_empty() || source.len() > 128 || source.chars().any(char::is_control) {
            return None;
        }
        if profile_scope
            .as_deref()
            .is_some_and(|scope| scope.len() > 2_048 || scope.chars().any(char::is_control))
        {
            return None;
        }
        Some(Self {
            subject,
            scheme,
            value: value.to_owned(),
            normalized,
            source: source.to_owned(),
            provenance,
            confidence,
            state,
            profile_scope,
            observed_at,
        })
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct RecordingIdentity {
    pub recording_mbid: Option<String>,
    pub isrc: Vec<String>,
    pub release_track_mbid: Option<String>,
    pub ambiguous: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ReleaseIdentity {
    pub release_mbid: Option<String>,
    pub release_group_mbid: Option<String>,
    pub profile_scope: Option<String>,
    pub ambiguous: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum IdentityMatch {
    Same,
    Different,
    Ambiguous,
    NotChecked,
}

impl IdentityMatch {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Different => "different",
            Self::Ambiguous => "ambiguous",
            Self::NotChecked => "not_checked",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct IdentityAssessment {
    pub artist: IdentityMatch,
    pub recording: IdentityMatch,
    pub release: IdentityMatch,
    pub release_group: IdentityMatch,
    pub link_created: bool,
    pub state: IdentityState,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VersionMarker {
    Deluxe,
    Expanded,
    Live,
    Remaster,
    Clean,
    Explicit,
    Instrumental,
    Acoustic,
    Unplugged,
    RadioEdit,
    Edit,
    Remix,
    Mix,
    Extended,
    Demo,
    Mono,
    Stereo,
    ACappella,
    Karaoke,
    SpedUp,
    Nightcore,
    Cover,
    Tribute,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VersionRelation {
    Equal,
    Partial,
    Different,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct IdentityTrack {
    pub title: String,
    pub artist: String,
    pub duration: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct IdentityClaimInput {
    pub scheme: IdentityScheme,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct IdentitySubject {
    pub kind: IdentitySubjectKind,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_mbid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_mbid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_group_mbid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_track_mbid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<IdentityTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<IdentityClaimInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<f64>,
}

impl IdentitySubject {
    pub(crate) fn from_page(page: &MusicPage) -> Option<Self> {
        let kind = match page.reference.kind {
            ObjectKind::Artist => IdentitySubjectKind::Artist,
            ObjectKind::Album => IdentitySubjectKind::Album,
            ObjectKind::Track => IdentitySubjectKind::Track,
            _ => return None,
        };
        let mut claims = Vec::new();
        if let Some(release) = page
            .release_details
            .as_ref()
            .and_then(|details| details.musicbrainz_release_id.as_deref())
        {
            claims.push(IdentityClaimInput {
                scheme: IdentityScheme::ReleaseMbid,
                value: release.to_owned(),
            });
        }
        if let Some(details) = &page.artist_details {
            for value in &details.identity_ids {
                claims.push(IdentityClaimInput {
                    scheme: IdentityScheme::ArtistMbid,
                    value: value.clone(),
                });
            }
        }
        if let Some(value) = page
            .url
            .as_deref()
            .and_then(crate::model::musicbrainz_artist_from_url)
        {
            claims.push(IdentityClaimInput {
                scheme: IdentityScheme::ArtistMbid,
                value,
            });
        }
        Some(Self {
            kind,
            title: page.title.clone(),
            artists: page.artists.clone(),
            duration: page.duration.map(|duration| duration / 1_000),
            version: page.version.clone(),
            isrc: page.isrc.clone(),
            barcode: page.barcode.clone(),
            recording_mbid: None,
            release_mbid: None,
            release_group_mbid: None,
            release_track_mbid: None,
            track_count: page
                .release_details
                .as_ref()
                .and_then(|details| details.track_count),
            tracks: page
                .tracks
                .iter()
                .map(|track| IdentityTrack {
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    duration: track.duration,
                })
                .collect(),
            claims,
            profile_scope: None,
            fingerprint: None,
        })
    }

    pub(crate) fn from_track(track: &PlaylistTrack) -> Self {
        Self {
            kind: IdentitySubjectKind::Track,
            title: track.title.clone(),
            artists: if track.artists.is_empty() {
                vec![track.artist.clone()]
            } else {
                track.artists.clone()
            },
            duration: track.duration,
            version: None,
            isrc: None,
            barcode: None,
            recording_mbid: None,
            release_mbid: None,
            release_group_mbid: None,
            release_track_mbid: None,
            track_count: None,
            tracks: Vec::new(),
            claims: Vec::new(),
            profile_scope: None,
            fingerprint: None,
        }
    }

    fn recording_title(&self) -> String {
        normalized(&qualified_track_title(&self.title, self.version.as_deref()))
    }

    fn artist_set(&self) -> Vec<String> {
        artist_names(&self.artists)
    }
}

pub(crate) fn normalize_mbid(value: &str) -> Option<String> {
    let normalized = value.trim().to_ascii_lowercase();
    valid_mbid(&normalized).then_some(normalized)
}

pub(crate) fn normalize_isrc(value: &str) -> Option<String> {
    isrc(Some(value))
}

pub(crate) fn normalize_upc(value: &str) -> Option<String> {
    barcode(Some(value)).map(str::to_owned)
}

pub(crate) fn normalize_identity_value(scheme: IdentityScheme, value: &str) -> Option<String> {
    match scheme {
        IdentityScheme::Isrc => normalize_isrc(value),
        IdentityScheme::Upc => normalize_upc(value),
        IdentityScheme::ArtistMbid
        | IdentityScheme::RecordingMbid
        | IdentityScheme::ReleaseMbid
        | IdentityScheme::ReleaseGroupMbid
        | IdentityScheme::ReleaseTrackMbid => normalize_mbid(value),
    }
}

pub(crate) fn version_markers(value: &str) -> BTreeSet<VersionMarker> {
    let words: Vec<_> = normalized(value)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut markers = BTreeSet::new();
    let mut index = 0;
    while index < words.len() {
        let pair = words
            .get(index)
            .zip(words.get(index + 1))
            .map(|(first, second)| format!("{first} {second}"));
        if let Some(marker) = pair.as_deref().and_then(marker_for_phrase) {
            markers.insert(marker);
            index += 2;
            continue;
        }
        if let Some(marker) = marker_for_word(&words[index]) {
            markers.insert(marker);
        }
        index += 1;
    }
    markers
}

fn marker_for_phrase(value: &str) -> Option<VersionMarker> {
    match value {
        "radio edit" | "радио версия" | "radio version" => {
            Some(VersionMarker::RadioEdit)
        }
        "expanded edition" | "расширенная версия" | "расширенное издание" => {
            Some(VersionMarker::Expanded)
        }
        "a cappella" | "а капелла" => Some(VersionMarker::ACappella),
        "sped up" | "ускоренная версия" => Some(VersionMarker::SpedUp),
        "чистая версия" | "clean version" => Some(VersionMarker::Clean),
        _ => None,
    }
}

fn marker_for_word(value: &str) -> Option<VersionMarker> {
    match value {
        "deluxe" | "делюкс" => Some(VersionMarker::Deluxe),
        "expanded" | "расширенное" => Some(VersionMarker::Expanded),
        "live" | "живой" | "концерт" | "концертная" | "концертный" => {
            Some(VersionMarker::Live)
        }
        "remaster" | "remastered" | "ремастер" | "ремастированная" => {
            Some(VersionMarker::Remaster)
        }
        "clean" | "чистая" => Some(VersionMarker::Clean),
        "explicit" | "нецензурная" => Some(VersionMarker::Explicit),
        "instrumental" | "инструментал" | "инструментальная" => {
            Some(VersionMarker::Instrumental)
        }
        "acoustic" | "акустика" | "акустическая" => {
            Some(VersionMarker::Acoustic)
        }
        "unplugged" => Some(VersionMarker::Unplugged),
        "edit" => Some(VersionMarker::Edit),
        "remix" | "ремикс" => Some(VersionMarker::Remix),
        "mix" | "микс" => Some(VersionMarker::Mix),
        "extended" | "расширенная" => Some(VersionMarker::Extended),
        "demo" | "демо" => Some(VersionMarker::Demo),
        "mono" | "моно" => Some(VersionMarker::Mono),
        "stereo" | "стерео" => Some(VersionMarker::Stereo),
        "karaoke" | "караоке" => Some(VersionMarker::Karaoke),
        "nightcore" => Some(VersionMarker::Nightcore),
        "cover" | "кавер" => Some(VersionMarker::Cover),
        "tribute" | "трибьют" => Some(VersionMarker::Tribute),
        _ => None,
    }
}

pub(crate) fn version_relation(left: &IdentitySubject, right: &IdentitySubject) -> VersionRelation {
    let left = version_markers(&qualified_track_title(&left.title, left.version.as_deref()));
    let right = version_markers(&qualified_track_title(
        &right.title,
        right.version.as_deref(),
    ));
    match (left.is_empty(), right.is_empty()) {
        (true, true) => VersionRelation::Unknown,
        (true, false) | (false, true) => VersionRelation::Partial,
        (false, false) if left == right => VersionRelation::Equal,
        _ => VersionRelation::Different,
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ClaimSet {
    artist_mbids: BTreeSet<String>,
    recording_mbids: BTreeSet<String>,
    release_mbids: BTreeSet<String>,
    release_group_mbids: BTreeSet<String>,
    release_track_mbids: BTreeSet<String>,
    isrcs: BTreeSet<String>,
    upcs: BTreeSet<String>,
}

impl ClaimSet {
    fn from_subject(subject: &IdentitySubject) -> Self {
        let mut set = Self::default();
        set.insert(
            IdentityScheme::RecordingMbid,
            subject.recording_mbid.as_deref(),
        );
        set.insert(IdentityScheme::ReleaseMbid, subject.release_mbid.as_deref());
        set.insert(
            IdentityScheme::ReleaseGroupMbid,
            subject.release_group_mbid.as_deref(),
        );
        set.insert(
            IdentityScheme::ReleaseTrackMbid,
            subject.release_track_mbid.as_deref(),
        );
        set.insert(IdentityScheme::Isrc, subject.isrc.as_deref());
        set.insert(IdentityScheme::Upc, subject.barcode.as_deref());
        for claim in &subject.claims {
            set.insert(claim.scheme, Some(&claim.value));
        }
        set
    }

    fn insert(&mut self, scheme: IdentityScheme, value: Option<&str>) {
        let Some(normalized) = value.and_then(|value| normalize_identity_value(scheme, value))
        else {
            return;
        };
        match scheme {
            IdentityScheme::ArtistMbid => {
                self.artist_mbids.insert(normalized);
            }
            IdentityScheme::RecordingMbid => {
                self.recording_mbids.insert(normalized);
            }
            IdentityScheme::ReleaseMbid => {
                self.release_mbids.insert(normalized);
            }
            IdentityScheme::ReleaseGroupMbid => {
                self.release_group_mbids.insert(normalized);
            }
            IdentityScheme::ReleaseTrackMbid => {
                self.release_track_mbids.insert(normalized);
            }
            IdentityScheme::Isrc => {
                self.isrcs.insert(normalized);
            }
            IdentityScheme::Upc => {
                self.upcs.insert(normalized);
            }
        }
    }

    fn intersects(left: &BTreeSet<String>, right: &BTreeSet<String>) -> bool {
        !left.is_empty() && !right.is_empty() && left.intersection(right).next().is_some()
    }
}

fn binding_profiles_compatible(left: &IdentitySubject, right: &IdentitySubject) -> bool {
    match (&left.profile_scope, &right.profile_scope) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

fn recording_metadata_match(left: &IdentitySubject, right: &IdentitySubject) -> bool {
    let left_artists = left.artist_set();
    let right_artists = right.artist_set();
    !left.recording_title().is_empty()
        && left.recording_title() == right.recording_title()
        && !left_artists.is_empty()
        && left_artists == right_artists
}

fn durations_match(left: Option<u32>, right: Option<u32>, tolerance: u32) -> Option<bool> {
    left.zip(right)
        .map(|(left, right)| left.abs_diff(right) <= tolerance)
}

fn isrc_evidence(
    left: &IdentitySubject,
    right: &IdentitySubject,
    claims: &ClaimSet,
    relation: VersionRelation,
) -> (IdentityMatch, bool) {
    if !ClaimSet::intersects(&claims.isrcs, &ClaimSet::from_subject(right).isrcs) {
        return (IdentityMatch::Different, false);
    }
    if relation == VersionRelation::Different || relation == VersionRelation::Partial {
        return (
            IdentityMatch::Different,
            relation == VersionRelation::Different,
        );
    }
    if !recording_metadata_match(left, right) {
        return (IdentityMatch::Different, false);
    }
    match durations_match(left.duration, right.duration, 2) {
        Some(true) => (IdentityMatch::Same, false),
        Some(false) => (IdentityMatch::Different, false),
        None => (IdentityMatch::NotChecked, false),
    }
}

fn recording_match(left: &IdentitySubject, right: &IdentitySubject) -> (IdentityMatch, bool) {
    let left_claims = ClaimSet::from_subject(left);
    let right_claims = ClaimSet::from_subject(right);
    let relation = version_relation(left, right);
    if left_claims.recording_mbids.len() > 1 || right_claims.recording_mbids.len() > 1 {
        return (IdentityMatch::Ambiguous, false);
    }
    match (
        left_claims.recording_mbids.iter().next(),
        right_claims.recording_mbids.iter().next(),
    ) {
        (Some(left_mbid), Some(right_mbid)) if left_mbid == right_mbid => {
            if !left_claims.isrcs.is_empty()
                && !right_claims.isrcs.is_empty()
                && left_claims.isrcs.is_disjoint(&right_claims.isrcs)
            {
                return (IdentityMatch::Same, true);
            }
            match relation {
                VersionRelation::Equal | VersionRelation::Unknown => (IdentityMatch::Same, false),
                VersionRelation::Partial => (IdentityMatch::NotChecked, false),
                VersionRelation::Different => (IdentityMatch::Different, true),
            }
        }
        (Some(_), Some(_)) => {
            if ClaimSet::intersects(&left_claims.isrcs, &right_claims.isrcs) {
                (IdentityMatch::Different, true)
            } else {
                (IdentityMatch::Different, false)
            }
        }
        (Some(_), None) | (None, Some(_)) => {
            if ClaimSet::intersects(&left_claims.isrcs, &right_claims.isrcs) {
                isrc_evidence(left, right, &left_claims, relation)
            } else {
                (IdentityMatch::NotChecked, false)
            }
        }
        (None, None) => {
            if left_claims.isrcs.is_empty() && right_claims.isrcs.is_empty() {
                (IdentityMatch::NotChecked, false)
            } else if !ClaimSet::intersects(&left_claims.isrcs, &right_claims.isrcs) {
                (IdentityMatch::Different, false)
            } else {
                isrc_evidence(left, right, &left_claims, relation)
            }
        }
    }
}

fn track_count(subject: &IdentitySubject) -> Option<usize> {
    subject
        .track_count
        .or_else(|| (!subject.tracks.is_empty()).then_some(subject.tracks.len()))
}

fn tracklists_match(left: &IdentitySubject, right: &IdentitySubject) -> bool {
    !left.tracks.is_empty()
        && left.tracks.len() == right.tracks.len()
        && left.tracks.iter().zip(&right.tracks).all(|(left, right)| {
            normalized(&left.title) == normalized(&right.title)
                && normalized(&left.artist) == normalized(&right.artist)
                && durations_match(left.duration, right.duration, 3).is_some_and(|matches| matches)
        })
}

fn upc_evidence(
    left: &IdentitySubject,
    right: &IdentitySubject,
    claims: &ClaimSet,
) -> IdentityMatch {
    if !ClaimSet::intersects(&claims.upcs, &ClaimSet::from_subject(right).upcs) {
        return IdentityMatch::Different;
    }
    if track_count(left)
        .zip(track_count(right))
        .is_some_and(|(left, right)| left != right)
    {
        return IdentityMatch::Different;
    }
    if !left.tracks.is_empty() && !right.tracks.is_empty() {
        return if tracklists_match(left, right) {
            IdentityMatch::Same
        } else {
            IdentityMatch::Different
        };
    }
    IdentityMatch::NotChecked
}

fn release_match(
    left: &IdentitySubject,
    right: &IdentitySubject,
    release_group: IdentityMatch,
    relation: VersionRelation,
) -> (IdentityMatch, bool) {
    let left_claims = ClaimSet::from_subject(left);
    let right_claims = ClaimSet::from_subject(right);
    if left_claims.release_mbids.len() > 1 || right_claims.release_mbids.len() > 1 {
        return (IdentityMatch::Ambiguous, false);
    }
    let result = match (
        left_claims.release_mbids.iter().next(),
        right_claims.release_mbids.iter().next(),
    ) {
        (Some(left_mbid), Some(right_mbid)) if left_mbid == right_mbid => {
            let counts_conflict = track_count(left)
                .zip(track_count(right))
                .is_some_and(|(left, right)| left != right);
            let barcodes_conflict = left_claims
                .upcs
                .iter()
                .next()
                .zip(right_claims.upcs.iter().next())
                .is_some_and(|(left, right)| left != right);
            if counts_conflict || barcodes_conflict {
                (IdentityMatch::Different, true)
            } else {
                (IdentityMatch::Same, false)
            }
        }
        (Some(_), Some(_)) => (IdentityMatch::Different, false),
        (Some(_), None) | (None, Some(_)) => {
            if left_claims.upcs.is_empty() || right_claims.upcs.is_empty() {
                (IdentityMatch::NotChecked, false)
            } else {
                (upc_evidence(left, right, &left_claims), false)
            }
        }
        (None, None) => {
            if left_claims.upcs.is_empty() || right_claims.upcs.is_empty() {
                if release_group == IdentityMatch::Same
                    && matches!(
                        relation,
                        VersionRelation::Different | VersionRelation::Partial
                    )
                {
                    (IdentityMatch::Different, false)
                } else {
                    (IdentityMatch::NotChecked, false)
                }
            } else {
                (upc_evidence(left, right, &left_claims), false)
            }
        }
    };
    result
}

fn release_group_match(left: &IdentitySubject, right: &IdentitySubject) -> IdentityMatch {
    let left = ClaimSet::from_subject(left);
    let right = ClaimSet::from_subject(right);
    if left.release_group_mbids.len() > 1 || right.release_group_mbids.len() > 1 {
        return IdentityMatch::Ambiguous;
    }
    match (
        left.release_group_mbids.iter().next(),
        right.release_group_mbids.iter().next(),
    ) {
        (Some(left), Some(right)) if left == right => IdentityMatch::Same,
        (Some(_), Some(_)) => IdentityMatch::Different,
        _ => IdentityMatch::NotChecked,
    }
}

fn artist_match(left: &IdentitySubject, right: &IdentitySubject) -> IdentityMatch {
    let left = ClaimSet::from_subject(left);
    let right = ClaimSet::from_subject(right);
    if left.artist_mbids.len() > 1 || right.artist_mbids.len() > 1 {
        return IdentityMatch::Ambiguous;
    }
    match (
        left.artist_mbids.iter().next(),
        right.artist_mbids.iter().next(),
    ) {
        (Some(left), Some(right)) if left == right => IdentityMatch::Same,
        (Some(_), Some(_)) => IdentityMatch::Ambiguous,
        _ => IdentityMatch::NotChecked,
    }
}

pub(crate) fn assess(left: &IdentitySubject, right: &IdentitySubject) -> IdentityAssessment {
    if left.kind != right.kind {
        return IdentityAssessment {
            artist: IdentityMatch::NotChecked,
            recording: IdentityMatch::NotChecked,
            release: IdentityMatch::NotChecked,
            release_group: IdentityMatch::NotChecked,
            link_created: false,
            state: IdentityState::Candidate,
        };
    }
    let relation = version_relation(left, right);
    let artist = if left.kind == IdentitySubjectKind::Artist {
        artist_match(left, right)
    } else {
        IdentityMatch::NotChecked
    };
    let release_group = release_group_match(left, right);
    let (recording, recording_conflict) = if left.kind == IdentitySubjectKind::Track {
        recording_match(left, right)
    } else {
        (IdentityMatch::NotChecked, false)
    };
    let (release, release_conflict) = if left.kind == IdentitySubjectKind::Album {
        release_match(left, right, release_group, relation)
    } else {
        (IdentityMatch::NotChecked, false)
    };
    let profile_binding = binding_profiles_compatible(left, right);
    let ambiguous = artist == IdentityMatch::Ambiguous
        || recording == IdentityMatch::Ambiguous
        || release == IdentityMatch::Ambiguous
        || release_group == IdentityMatch::Ambiguous;
    let conflict = recording_conflict || release_conflict;
    let link_created = !ambiguous
        && !conflict
        && profile_binding
        && (artist == IdentityMatch::Same
            || recording == IdentityMatch::Same
            || release == IdentityMatch::Same);
    let state = if ambiguous {
        IdentityState::Ambiguous
    } else if conflict {
        IdentityState::Conflict
    } else if artist == IdentityMatch::Same
        || recording == IdentityMatch::Same
        || release == IdentityMatch::Same
        || release_group == IdentityMatch::Same
    {
        IdentityState::Confirmed
    } else {
        IdentityState::Candidate
    };
    IdentityAssessment {
        artist,
        recording,
        release,
        release_group,
        link_created,
        state,
    }
}

pub(crate) fn claims_from_page(
    page: &MusicPage,
    subject: &CatalogId,
    source: &str,
    observed_at: u64,
) -> Vec<IdentityClaim> {
    let Some(kind) = IdentitySubject::from_page(page).map(|subject| subject.kind) else {
        return Vec::new();
    };
    let mut claims = Vec::new();
    let mut push = |scheme: IdentityScheme,
                    value: &str,
                    provenance: IdentityProvenance,
                    confidence: IdentityConfidence| {
        if scheme.subject_kind() != kind {
            return;
        }
        if let Some(claim) = IdentityClaim::new(
            subject.clone(),
            scheme,
            value,
            source,
            provenance,
            confidence,
            IdentityState::Candidate,
            None,
            observed_at,
        ) {
            claims.push(claim);
        }
    };
    if let Some(value) = page.isrc.as_deref() {
        push(
            IdentityScheme::Isrc,
            value,
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
        );
    }
    if let Some(value) = page.barcode.as_deref() {
        push(
            IdentityScheme::Upc,
            value,
            IdentityProvenance::ProviderField,
            IdentityConfidence::Supporting,
        );
    }
    if let Some(value) = page
        .release_details
        .as_ref()
        .and_then(|details| details.musicbrainz_release_id.as_deref())
    {
        push(
            IdentityScheme::ReleaseMbid,
            value,
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
        );
    }
    if let Some(details) = &page.artist_details {
        for value in &details.identity_ids {
            push(
                IdentityScheme::ArtistMbid,
                value,
                IdentityProvenance::ProviderField,
                IdentityConfidence::Decisive,
            );
        }
    }
    if let Some(value) = page
        .url
        .as_deref()
        .and_then(crate::model::musicbrainz_artist_from_url)
    {
        push(
            IdentityScheme::ArtistMbid,
            &value,
            IdentityProvenance::ProviderLink,
            IdentityConfidence::Decisive,
        );
    }
    claims
}

pub(crate) fn recording_identity(claims: &[IdentityClaim]) -> RecordingIdentity {
    let mut identity = RecordingIdentity::default();
    for claim in claims
        .iter()
        .filter(|claim| claim.state != IdentityState::Rejected)
    {
        match claim.scheme {
            IdentityScheme::RecordingMbid => {
                if identity.recording_mbid.is_none() {
                    identity.recording_mbid = Some(claim.normalized.clone());
                } else if identity.recording_mbid.as_deref() != Some(&claim.normalized) {
                    identity.ambiguous = true;
                }
            }
            IdentityScheme::ReleaseTrackMbid => {
                if identity.release_track_mbid.is_none() {
                    identity.release_track_mbid = Some(claim.normalized.clone());
                }
            }
            IdentityScheme::Isrc => {
                if !identity.isrc.contains(&claim.normalized) {
                    identity.isrc.push(claim.normalized.clone());
                }
            }
            _ => {}
        }
    }
    identity.isrc.sort_unstable();
    if identity.ambiguous {
        identity.recording_mbid = None;
    }
    identity
}

pub(crate) fn release_identity(claims: &[IdentityClaim]) -> ReleaseIdentity {
    let mut identity = ReleaseIdentity::default();
    let mut releases = BTreeSet::new();
    for claim in claims
        .iter()
        .filter(|claim| claim.state != IdentityState::Rejected)
    {
        match claim.scheme {
            IdentityScheme::ReleaseMbid => {
                releases.insert(claim.normalized.clone());
            }
            IdentityScheme::ReleaseGroupMbid => {
                if identity.release_group_mbid.is_none() {
                    identity.release_group_mbid = Some(claim.normalized.clone());
                }
            }
            _ => {}
        }
        if identity.profile_scope.is_none() {
            identity.profile_scope = claim.profile_scope.clone();
        }
    }
    identity.ambiguous = releases.len() > 1;
    identity.release_mbid = if releases.len() == 1 {
        releases.into_iter().next()
    } else {
        None
    };
    identity
}
