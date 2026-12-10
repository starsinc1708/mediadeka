use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use super::{Candidates, Failure, Query, SEARCH_LIMIT};
use crate::{
    model::ReleaseKind,
    music::identity::{
        IdentityClaimInput, IdentityScheme, IdentityState, IdentitySubject, IdentityTrack,
        normalize_identity_value, normalize_isrc, normalize_mbid,
    },
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Alias {
    pub(crate) value: String,
    pub(crate) locale: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ReleasePosition {
    pub(crate) medium: u32,
    pub(crate) position: u32,
    pub(crate) track_mbid: String,
    pub(crate) recording_mbid: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Entity {
    pub(crate) scheme: IdentityScheme,
    pub(crate) mbid: String,
    pub(crate) subject: IdentitySubject,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) positions: Vec<ReleasePosition>,
}

pub(super) fn parse(query: &Query, raw: &Value) -> Result<Candidates, Failure> {
    if query.scheme != IdentityScheme::Isrc {
        let entity = parse_entity(query.scheme, raw)?;
        if entity.mbid != query.value {
            return Err(Failure::InvalidResponse);
        }
        return Ok(Candidates {
            rows: vec![entity],
            complete: true,
        });
    }
    let count = raw["count"].as_u64().ok_or(Failure::InvalidResponse)?;
    let records = raw["recordings"]
        .as_array()
        .ok_or(Failure::InvalidResponse)?;
    if raw["offset"].as_u64() != Some(0)
        || records.len() > SEARCH_LIMIT
        || count < records.len() as u64
    {
        return Err(Failure::InvalidResponse);
    }
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    for record in records {
        let entity = parse_entity(IdentityScheme::RecordingMbid, record)?;
        if !ids.insert(entity.mbid.clone()) {
            return Err(Failure::InvalidResponse);
        }
        rows.push(entity);
    }
    Ok(Candidates {
        complete: count == rows.len() as u64,
        rows,
    })
}

fn parse_entity(scheme: IdentityScheme, raw: &Value) -> Result<Entity, Failure> {
    let mbid = raw["id"]
        .as_str()
        .and_then(normalize_mbid)
        .ok_or(Failure::InvalidResponse)?;
    let title = if scheme == IdentityScheme::ArtistMbid {
        &raw["name"]
    } else {
        &raw["title"]
    };
    let title = string(title).ok_or(Failure::InvalidResponse)?;
    let mut subject = IdentitySubject {
        kind: scheme.subject_kind(),
        title,
        artists: credits(&raw["artist-credit"]),
        duration: seconds(&raw["length"]),
        version: string(&raw["disambiguation"]),
        isrc: None,
        barcode: None,
        recording_mbid: None,
        release_mbid: None,
        release_group_mbid: None,
        release_track_mbid: None,
        track_count: None,
        year: None,
        release_kind: None,
        tracks: Vec::new(),
        claims: Vec::new(),
        profile_scope: None,
        fingerprint: None,
    };
    let mut positions = Vec::new();
    match scheme {
        IdentityScheme::ArtistMbid => add(&mut subject, scheme, &mbid),
        IdentityScheme::RecordingMbid => {
            subject.recording_mbid = Some(mbid.clone());
            for value in raw["isrcs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(value) = normalize_isrc(value) {
                    add(&mut subject, IdentityScheme::Isrc, &value);
                }
            }
        }
        IdentityScheme::ReleaseGroupMbid => subject.release_group_mbid = Some(mbid.clone()),
        IdentityScheme::ReleaseMbid => {
            subject.release_mbid = Some(mbid.clone());
            subject.release_group_mbid =
                raw["release-group"]["id"].as_str().and_then(normalize_mbid);
            subject.barcode = string(&raw["barcode"]);
            subject.year = raw["date"]
                .as_str()
                .and_then(|date| date.get(..4)?.parse().ok());
            subject.release_kind = match raw["release-group"]["primary-type"].as_str() {
                Some("Album") => Some(ReleaseKind::Album),
                Some("Single") => Some(ReleaseKind::Single),
                Some("EP") => Some(ReleaseKind::Ep),
                _ => None,
            };
            (subject.tracks, positions) = release_tracks(&raw["media"])?;
            subject.track_count = Some(subject.tracks.len());
        }
        IdentityScheme::Isrc | IdentityScheme::Upc | IdentityScheme::ReleaseTrackMbid => {
            return Err(Failure::InvalidResponse);
        }
    }
    let mut aliases = Vec::new();
    let mut seen_aliases = BTreeSet::new();
    for alias in raw["aliases"].as_array().into_iter().flatten() {
        let Some(value) = string(&alias["name"]).filter(|value| value.len() <= 512) else {
            continue;
        };
        let row = Alias {
            value,
            locale: string(&alias["locale"]).filter(|value| value.len() <= 32),
        };
        if seen_aliases.insert((row.value.clone(), row.locale.clone())) {
            aliases.push(row);
        }
    }
    Ok(Entity {
        scheme,
        mbid,
        subject,
        aliases,
        positions,
    })
}

fn release_tracks(media: &Value) -> Result<(Vec<IdentityTrack>, Vec<ReleasePosition>), Failure> {
    let media = media
        .as_array()
        .filter(|rows| !rows.is_empty())
        .ok_or(Failure::InvalidResponse)?;
    let mut ordered = BTreeMap::new();
    let mut media_seen = BTreeSet::new();
    let mut track_ids = BTreeSet::new();
    for disc in media {
        let medium = positive(&disc["position"]).ok_or(Failure::InvalidResponse)?;
        let rows = disc["tracks"].as_array().ok_or(Failure::InvalidResponse)?;
        if !media_seen.insert(medium) || disc["track-count"].as_u64() != Some(rows.len() as u64) {
            return Err(Failure::InvalidResponse);
        }
        for row in rows {
            let position = positive(&row["position"]).ok_or(Failure::InvalidResponse)?;
            let id = row["id"]
                .as_str()
                .and_then(normalize_mbid)
                .ok_or(Failure::InvalidResponse)?;
            if !track_ids.insert(id.clone()) {
                return Err(Failure::InvalidResponse);
            }
            let artists = credits(&row["artist-credit"]);
            let track = IdentityTrack {
                id: Some(id.clone()),
                title: string(&row["title"]).ok_or(Failure::InvalidResponse)?,
                artist: artists.join(", "),
                artists,
                duration: seconds(&row["length"]),
            };
            let slot = ReleasePosition {
                medium,
                position,
                track_mbid: id,
                recording_mbid: row["recording"]["id"].as_str().and_then(normalize_mbid),
            };
            if ordered.insert((medium, position), (track, slot)).is_some() {
                return Err(Failure::InvalidResponse);
            }
        }
    }
    Ok(ordered.into_values().unzip())
}

fn add(subject: &mut IdentitySubject, scheme: IdentityScheme, value: &str) {
    if let Some(value) = normalize_identity_value(scheme, value)
        && !subject
            .claims
            .iter()
            .any(|claim| claim.scheme == scheme && claim.value == value)
    {
        subject.claims.push(IdentityClaimInput {
            scheme,
            value,
            state: IdentityState::Candidate,
        });
    }
}

fn credits(raw: &Value) -> Vec<String> {
    raw.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| string(&row["name"]).or_else(|| string(&row["artist"]["name"])))
        .collect()
}

fn seconds(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .and_then(|millis| (millis / 1000).try_into().ok())
        .filter(|value| *value > 0)
}

fn positive(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?)
        .ok()
        .filter(|value| *value > 0)
}

fn string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        .map(str::to_owned)
}
