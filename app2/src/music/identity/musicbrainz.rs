pub(crate) mod decision;
pub(crate) mod entity;

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use url::Url;

use super::{IdentityScheme, normalize_identity_value};
use crate::music::links::musicbrainz as transport;

use entity::Entity;

const PREFIX: &str = "https://musicbrainz.org/ws/2/";
const SEARCH_LIMIT: usize = 4;
const FOUND_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const SHORT_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_RECEIPT_BYTES: usize = 64 * 1024;
const MAX_BATCH_ENTRIES: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Query {
    scheme: IdentityScheme,
    value: String,
}

impl Query {
    pub(crate) fn new(scheme: IdentityScheme, value: &str) -> Option<Self> {
        if matches!(
            scheme,
            IdentityScheme::ReleaseTrackMbid | IdentityScheme::Upc
        ) {
            return None;
        }
        Some(Self {
            scheme,
            value: normalize_identity_value(scheme, value)?,
        })
    }

    fn url(&self) -> Result<Url, Failure> {
        let (kind, includes) = match self.scheme {
            IdentityScheme::ArtistMbid => ("artist", "aliases"),
            IdentityScheme::RecordingMbid => ("recording", "isrcs+artist-credits+aliases"),
            IdentityScheme::ReleaseMbid => (
                "release",
                "recordings+artist-credits+release-groups+aliases",
            ),
            IdentityScheme::ReleaseGroupMbid => ("release-group", "artist-credits+aliases"),
            IdentityScheme::Isrc => {
                return Url::parse_with_params(
                    &format!("{PREFIX}recording"),
                    [
                        ("query", format!("isrc:{}", self.value)),
                        ("limit", SEARCH_LIMIT.to_string()),
                        ("offset", "0".into()),
                        ("fmt", "json".into()),
                    ],
                )
                .map_err(|_| Failure::InvalidResponse);
            }
            IdentityScheme::ReleaseTrackMbid | IdentityScheme::Upc => {
                return Err(Failure::InvalidResponse);
            }
        };
        Url::parse_with_params(
            &format!("{PREFIX}{kind}/{}", self.value),
            [("inc", includes), ("fmt", "json")],
        )
        .map_err(|_| Failure::InvalidResponse)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Access {
    CacheOnly,
    UserRequested,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Failure {
    ContactRequired,
    NotAvailable,
    CacheMiss,
    RetryAfter(Duration),
    Cancelled,
    InvalidResponse,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Candidates {
    pub(crate) rows: Vec<Entity>,
    pub(crate) complete: bool,
}

impl Candidates {
    fn ttl(&self) -> Duration {
        if self.complete && self.rows.len() == 1 {
            FOUND_TTL
        } else {
            SHORT_TTL
        }
    }
}

#[derive(Default)]
pub(crate) struct LookupBatch {
    entries: VecDeque<(Query, Instant, Arc<Candidates>)>,
}

impl LookupBatch {
    pub(crate) fn lookup(
        &mut self,
        query: &Query,
        access: Access,
        cancelled: &AtomicBool,
    ) -> Result<Arc<Candidates>, Failure> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let now = Instant::now();
        self.entries.retain(|(_, until, _)| *until > now);
        if let Some((_, _, hit)) = self.entries.iter().find(|(key, _, _)| key == query) {
            return Ok(Arc::clone(hit));
        }
        if access == Access::CacheOnly {
            return Err(Failure::CacheMiss);
        }
        if !transport::contact_configured() {
            return Err(Failure::ContactRequired);
        }
        let candidates = match transport::lookup(&query.url()?, cancelled) {
            Ok(raw) => entity::parse(query, &raw)?,
            Err(transport::LookupError::Missing) => Candidates {
                rows: Vec::new(),
                complete: true,
            },
            Err(transport::LookupError::Cancelled) => return Err(Failure::Cancelled),
            Err(transport::LookupError::Unsupported) => return Err(Failure::NotAvailable),
            Err(transport::LookupError::Temporary(delay)) => {
                return Err(Failure::RetryAfter(delay));
            }
        };
        if cancelled.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let candidates = Arc::new(candidates);
        if serde_json::to_vec(candidates.as_ref())
            .is_ok_and(|bytes| bytes.len() <= MAX_RECEIPT_BYTES)
        {
            if self.entries.len() >= MAX_BATCH_ENTRIES {
                self.entries.pop_front();
            }
            self.entries.push_back((
                query.clone(),
                Instant::now() + candidates.ttl(),
                Arc::clone(&candidates),
            ));
        }
        Ok(candidates)
    }
}
