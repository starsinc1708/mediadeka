use std::sync::atomic::AtomicBool;

use crate::{
    model::{PublicLink, valid_mbid},
    music::{
        identity::IdentityScheme,
        independent::{self, CatalogDetail, CatalogError, CatalogHit},
        likes::timestamp_ms,
    },
    storage::{Store, StoreError},
};

mod availability;
use super::native_matching::{EditionEvidence, EditionSlot};
pub(crate) use availability::{Availability, QualityProfile};
pub(crate) use availability::{LibraryEvidence, slots_available};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum WatchKind {
    Artist,
    ReleaseGroup,
    Edition,
}

impl WatchKind {
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::ReleaseGroup => "release-group",
            Self::Edition => "release",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "artist" => Some(Self::Artist),
            "release-group" => Some(Self::ReleaseGroup),
            "release" => Some(Self::Edition),
            _ => None,
        }
    }

    pub(crate) fn link(self, id: &str) -> Option<PublicLink> {
        if !valid_mbid(id) {
            return None;
        }
        let id = id.to_ascii_lowercase();
        Some(PublicLink {
            platform: "musicbrainz".into(),
            kind: if self == Self::Artist {
                crate::model::ObjectKind::Artist
            } else {
                crate::model::ObjectKind::Album
            },
            url: format!("https://musicbrainz.org/{}/{id}", self.tag()),
            id,
        })
    }

    pub(crate) fn from_link(link: &PublicLink) -> Option<Self> {
        [Self::Artist, Self::ReleaseGroup, Self::Edition]
            .into_iter()
            .find(|k| k.link(&link.id).as_ref() == Some(link))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WatchEntry {
    pub(crate) kind: WatchKind,
    pub(crate) mbid: String,
    pub(crate) title: String,
}

#[derive(Debug)]
pub(crate) struct WatchRelease {
    pub(crate) kind: WatchKind,
    pub(crate) mbid: String,
    pub(crate) title: String,
    pub(crate) date: Option<String>,
    pub(crate) availability: Availability,
    pub(crate) present: usize,
    pub(crate) total: Option<usize>,
    pub(crate) quality: String,
    pub(crate) quality_matches: usize,
    pub(crate) is_new: bool,
}

impl WatchRelease {
    pub(crate) fn unknown(
        kind: WatchKind,
        mbid: String,
        title: String,
        date: Option<String>,
        is_new: bool,
    ) -> Self {
        Self {
            kind,
            mbid,
            title,
            date,
            is_new,
            availability: Availability::Unverified,
            present: 0,
            total: None,
            quality: String::new(),
            quality_matches: 0,
        }
    }
}

pub(crate) struct Observation {
    pub(crate) kind: WatchKind,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) date: Option<String>,
}

fn observed(kind: WatchKind, hit: &CatalogHit) -> Option<Observation> {
    (kind.link(&hit.link.id).as_ref() == Some(&hit.link)).then(|| Observation {
        kind,
        id: hit.link.id.clone(),
        title: hit.title.clone(),
        date: hit.release_date.clone(),
    })
}

pub(crate) fn observations(kind: WatchKind, detail: &CatalogDetail) -> Vec<Observation> {
    match kind {
        WatchKind::Artist => detail
            .related
            .iter()
            .filter_map(|hit| observed(WatchKind::ReleaseGroup, hit))
            .collect(),
        WatchKind::ReleaseGroup => detail
            .related
            .iter()
            .filter_map(|hit| observed(WatchKind::Edition, hit))
            .collect(),
        WatchKind::Edition => observed(WatchKind::Edition, &detail.item)
            .into_iter()
            .collect(),
    }
}

pub(crate) fn edition_evidence(detail: &CatalogDetail) -> Option<EditionEvidence> {
    if detail.partial
        || WatchKind::Edition.link(&detail.item.link.id).as_ref() != Some(&detail.item.link)
    {
        return None;
    }
    let mut slots = Vec::new();
    let mut positions = std::collections::BTreeSet::new();
    for hit in detail
        .related
        .iter()
        .filter(|h| h.link.kind == crate::model::ObjectKind::Track)
    {
        let (disc_number, track_number) = hit.disc_track?;
        if disc_number == 0 || track_number == 0 || !positions.insert((disc_number, track_number)) {
            return None;
        }
        let identity = |scheme| {
            hit.identities
                .iter()
                .find(|(k, id)| *k == scheme && valid_mbid(id))
                .map(|(_, id)| id.to_ascii_lowercase())
        };
        slots.push(EditionSlot {
            title: hit.title.clone(),
            disc_number,
            track_number,
            release_track_mbid: identity(IdentityScheme::ReleaseTrackMbid),
            recording_mbid: identity(IdentityScheme::RecordingMbid),
        });
    }
    slots.sort_by_key(|s| (s.disc_number, s.track_number));
    (!slots.is_empty()).then(|| EditionEvidence {
        title: detail.item.title.clone(),
        artist: detail.item.artists.first().cloned().unwrap_or_default(),
        release_mbid: detail.item.link.id.clone(),
        slots,
    })
}

pub(crate) fn run_due(store: &Store, stop: &AtomicBool) -> Result<bool, StoreError> {
    if stop.load(std::sync::atomic::Ordering::Acquire) {
        return Ok(false);
    }
    let now = timestamp_ms();
    let Some(lease) = store.claim_native_watch(now)? else {
        return Ok(false);
    };
    let link = lease
        .kind
        .link(&lease.mbid)
        .ok_or(StoreError::InvalidData)?;
    let response = independent::refresh_native_catalog(store, &link, stop);
    if stop.load(std::sync::atomic::Ordering::Acquire)
        || matches!(response, Err(CatalogError::Cancelled))
    {
        store.cancel_native_watch(&lease, timestamp_ms())?;
        return Ok(false);
    }
    match response {
        Ok(snapshot) => {
            let complete = snapshot.next_offset.is_none()
                && !snapshot.refresh_incomplete
                && !snapshot.detail.partial;
            store.finish_native_watch(
                &lease,
                timestamp_ms(),
                &observations(lease.kind, &snapshot.detail),
                snapshot.next_offset,
                complete,
            )?;
        }
        Err(error) => {
            if let Some(snapshot) = store.native_catalog_snapshot(&link)? {
                store.seed_cached_native_watch(
                    &lease,
                    timestamp_ms(),
                    &observations(lease.kind, &snapshot.detail),
                )?;
            }
            let retry = match error {
                CatalogError::Temporary(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
                _ => 0,
            };
            store.retry_native_watch(&lease, timestamp_ms(), retry)?;
        }
    }
    Ok(true)
}
