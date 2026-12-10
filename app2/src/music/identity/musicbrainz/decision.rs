use std::collections::BTreeSet;

use super::{
    Candidates,
    entity::{Alias, Entity, ReleasePosition},
};
use crate::{
    model::{ObjectKind, ObjectRef, normalized},
    music::{
        CatalogId,
        identity::{
            IdentityClaim, IdentityConfidence, IdentityMatch, IdentityProvenance, IdentityScheme,
            IdentityState, IdentitySubject, IdentitySubjectKind, VersionRelation, assess,
            normalize_identity_value, version_relation,
        },
    },
};

pub(crate) struct Review<'a> {
    catalog: CatalogId,
    origin: ObjectRef,
    profile: Option<String>,
    pub(crate) state: IdentityState,
    pub(crate) reason: ReviewReason,
    pub(crate) choices: Vec<Choice<'a>>,
}

pub(crate) struct Choice<'a> {
    pub(crate) entity: &'a Entity,
    pub(crate) state: IdentityState,
    pub(crate) confidence: IdentityConfidence,
    pub(crate) evidence: Evidence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReviewReason {
    Incomplete,
    NoResults,
    Single,
    AllRejected,
    ConflictingEvidence,
    MultipleCandidates,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Evidence {
    ExactMbid,
    IsrcWithMetadata,
    BarcodeWithTracklist,
    UserRejected,
    ConflictingIdentifiers,
    DifferentVersion,
    IncompleteVersion,
    DifferentDuration,
    DifferentMetadata,
    DifferentIdentity,
    AmbiguousIdentity,
    InsufficientEvidence,
}

pub(crate) struct Confirmation {
    pub(crate) origin: ObjectRef,
    pub(crate) profile: Option<String>,
    pub(crate) catalog: CatalogId,
    pub(crate) claims: Vec<IdentityClaim>,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) release_positions: Vec<ReleasePosition>,
}

pub(crate) fn review<'a>(
    catalog: &CatalogId,
    origin: &ObjectRef,
    profile: Option<&str>,
    source: &IdentitySubject,
    candidates: &'a Candidates,
) -> Option<Review<'a>> {
    let kind = match origin.kind {
        ObjectKind::Track => IdentitySubjectKind::Track,
        ObjectKind::Album => IdentitySubjectKind::Album,
        ObjectKind::Artist => IdentitySubjectKind::Artist,
        _ => return None,
    };
    if kind != source.kind
        || !origin.is_valid()
        || profile.is_some_and(|p| {
            p.trim().is_empty() || p.len() > 2048 || p.chars().any(char::is_control)
        })
        || origin.provider.is_profile_scoped() && profile.is_none()
        || source
            .profile_scope
            .as_deref()
            .is_some_and(|p| Some(p) != profile)
        || origin.provider.is_profile_scoped() && source.profile_scope.as_deref() != profile
    {
        return None;
    }
    let expected = match kind {
        IdentitySubjectKind::Artist => IdentityScheme::ArtistMbid,
        IdentitySubjectKind::Album => IdentityScheme::ReleaseMbid,
        IdentitySubjectKind::Track => IdentityScheme::RecordingMbid,
    };
    let mut seen = BTreeSet::new();
    let mut choices = Vec::new();
    for row in &candidates.rows {
        let canonical = normalize_identity_value(row.scheme, &row.mbid)?;
        let observed = identifiers(&row.subject, expected);
        if row.scheme != expected
            || row.subject.kind != source.kind
            || canonical != row.mbid
            || observed.len() != 1
            || !observed.contains(&canonical)
            || !seen.insert(canonical)
        {
            return None;
        }
        let (state, evidence) = classify(source, row);
        let confidence = match (state, evidence) {
            (IdentityState::Confirmed, Evidence::ExactMbid) => IdentityConfidence::Decisive,
            (IdentityState::Confirmed, _) => IdentityConfidence::Strong,
            _ => IdentityConfidence::Candidate,
        };
        choices.push(Choice {
            entity: row,
            state,
            confidence,
            evidence,
        });
    }
    let (state, reason) = match choices.as_slice() {
        _ if !candidates.complete => (IdentityState::Ambiguous, ReviewReason::Incomplete),
        [] => (IdentityState::Rejected, ReviewReason::NoResults),
        [only] => (only.state, ReviewReason::Single),
        _ if choices
            .iter()
            .all(|choice| choice.state == IdentityState::Rejected) =>
        {
            (IdentityState::Rejected, ReviewReason::AllRejected)
        }
        _ if choices.iter().all(|choice| {
            matches!(
                choice.state,
                IdentityState::Conflict | IdentityState::Rejected
            )
        }) =>
        {
            (IdentityState::Conflict, ReviewReason::ConflictingEvidence)
        }
        _ => (IdentityState::Ambiguous, ReviewReason::MultipleCandidates),
    };
    Some(Review {
        catalog: catalog.clone(),
        origin: origin.clone(),
        profile: profile.map(str::to_owned),
        state,
        reason,
        choices,
    })
}

fn identifiers(source: &IdentitySubject, scheme: IdentityScheme) -> BTreeSet<String> {
    source
        .claims
        .iter()
        .filter(|claim| claim.scheme == scheme && claim.state != IdentityState::Rejected)
        .filter_map(|claim| normalize_identity_value(claim.scheme, &claim.value))
        .chain(
            match scheme {
                IdentityScheme::RecordingMbid => source.recording_mbid.as_deref(),
                IdentityScheme::ReleaseMbid => source.release_mbid.as_deref(),
                _ => None,
            }
            .and_then(|value| normalize_identity_value(scheme, value)),
        )
        .collect()
}

fn classify(source: &IdentitySubject, row: &Entity) -> (IdentityState, Evidence) {
    use IdentityState::{Ambiguous, Candidate, Confirmed, Conflict, Rejected};
    let entity = &row.subject;
    let known_values = identifiers(source, row.scheme);
    if source.claims.iter().any(|claim| {
        claim.scheme == row.scheme
            && claim.state == Rejected
            && normalize_identity_value(claim.scheme, &claim.value).as_ref() == Some(&row.mbid)
    }) {
        return (Rejected, Evidence::UserRejected);
    }
    if known_values.len() > 1
        || source.claims.iter().any(|claim| {
            claim.scheme.subject_kind() == source.kind
                && matches!(claim.state, Conflict | Ambiguous)
        })
        || !known_values.is_empty() && !known_values.contains(&row.mbid)
    {
        return (Conflict, Evidence::ConflictingIdentifiers);
    }
    let relation = version_relation(source, entity);
    if relation == VersionRelation::Different {
        return (Conflict, Evidence::DifferentVersion);
    }
    if relation == VersionRelation::Partial {
        return (Rejected, Evidence::IncompleteVersion);
    }
    if relation == VersionRelation::Equal
        && source.kind != IdentitySubjectKind::Artist
        && source.recording_title() != entity.recording_title()
    {
        return (Conflict, Evidence::DifferentMetadata);
    }
    if source.kind == IdentitySubjectKind::Track
        && source
            .duration
            .zip(entity.duration)
            .is_some_and(|(a, b)| a > 0 && b > 0 && a.abs_diff(b) > 2)
    {
        return (Rejected, Evidence::DifferentDuration);
    }
    if source.kind == IdentitySubjectKind::Track
        && known_values.contains(&row.mbid)
        && !source.artists.is_empty()
        && !entity.artists.is_empty()
        && source.artist_set() != entity.artist_set()
        && !source.title.trim().is_empty()
        && normalized(&source.title) != normalized(&entity.title)
        && !row
            .aliases
            .iter()
            .any(|alias| normalized(&alias.value) == normalized(&source.title))
    {
        return (Conflict, Evidence::DifferentMetadata);
    }
    let decision = assess(source, entity);
    let primary = match source.kind {
        IdentitySubjectKind::Track => decision.recording,
        IdentitySubjectKind::Album => decision.release,
        IdentitySubjectKind::Artist => decision.artist,
    };
    if decision.state == Conflict {
        return (Conflict, Evidence::DifferentIdentity);
    }
    if decision.state == Ambiguous {
        return (Ambiguous, Evidence::AmbiguousIdentity);
    }
    if primary == IdentityMatch::Different {
        return (Rejected, Evidence::DifferentIdentity);
    }
    if decision.link_created {
        let evidence = if known_values.contains(&row.mbid) {
            Evidence::ExactMbid
        } else if source.kind == IdentitySubjectKind::Track {
            Evidence::IsrcWithMetadata
        } else {
            Evidence::BarcodeWithTracklist
        };
        return (Confirmed, evidence);
    }
    if source.kind == IdentitySubjectKind::Track {
        if !source.artists.is_empty()
            && !entity.artists.is_empty()
            && source.artist_set() != entity.artist_set()
        {
            return (Rejected, Evidence::DifferentMetadata);
        }
        if !source.title.trim().is_empty()
            && normalized(&source.title) != normalized(&entity.title)
            && !row
                .aliases
                .iter()
                .any(|alias| normalized(&alias.value) == normalized(&source.title))
        {
            return (Rejected, Evidence::DifferentMetadata);
        }
    }
    (Candidate, Evidence::InsufficientEvidence)
}

impl Review<'_> {
    pub(crate) fn automatic(&self, observed_at_ms: u64) -> Option<Confirmation> {
        let [only] = self.choices.as_slice() else {
            return None;
        };
        (self.state == IdentityState::Confirmed)
            .then(|| self.receipt(only, false, observed_at_ms))
            .flatten()
    }

    pub(crate) fn choose(
        &self,
        origin: &ObjectRef,
        profile: Option<&str>,
        catalog: &CatalogId,
        mbid: &str,
        observed_at_ms: u64,
    ) -> Option<Confirmation> {
        if origin != &self.origin || profile != self.profile.as_deref() || catalog != &self.catalog
        {
            return None;
        }
        let choice = self
            .choices
            .iter()
            .find(|row| row.entity.mbid.eq_ignore_ascii_case(mbid))?;
        if !matches!(
            choice.state,
            IdentityState::Candidate | IdentityState::Confirmed
        ) {
            return None;
        }
        self.receipt(choice, true, observed_at_ms)
    }

    fn receipt(&self, choice: &Choice<'_>, manual: bool, timestamp: u64) -> Option<Confirmation> {
        let row = choice.entity;
        let source = format!("{}:{}", row.scheme.as_str(), row.mbid);
        let claim = |scheme, value: &str, provenance, confidence, state| {
            IdentityClaim::new(
                self.catalog.clone(),
                scheme,
                value,
                &source,
                provenance,
                confidence,
                state,
                self.profile.clone(),
                timestamp,
            )
        };
        let mut claims = vec![claim(
            row.scheme,
            &row.mbid,
            if manual {
                IdentityProvenance::User
            } else {
                IdentityProvenance::MusicBrainz
            },
            if manual {
                IdentityConfidence::Strong
            } else {
                choice.confidence
            },
            IdentityState::Confirmed,
        )?];
        let mut related = |scheme, value: &str| {
            if let Some(claim) = claim(
                scheme,
                value,
                IdentityProvenance::MusicBrainz,
                IdentityConfidence::Supporting,
                IdentityState::Candidate,
            ) {
                claims.push(claim);
            }
        };
        for other in &row.subject.claims {
            if other.scheme != row.scheme {
                related(other.scheme, &other.value);
            }
        }
        if let Some(group) = &row.subject.release_group_mbid {
            related(IdentityScheme::ReleaseGroupMbid, group);
        }
        if let Some(barcode) = &row.subject.barcode {
            related(IdentityScheme::Upc, barcode);
        }
        Some(Confirmation {
            origin: self.origin.clone(),
            profile: self.profile.clone(),
            catalog: self.catalog.clone(),
            claims,
            aliases: row.aliases.clone(),
            release_positions: row.positions.clone(),
        })
    }
}
