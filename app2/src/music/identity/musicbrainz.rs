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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        model::{ObjectKind, ObjectRef},
        music::{
            CatalogId,
            identity::{IdentityConfidence, IdentityProvenance, IdentityState},
        },
        providers::ProviderId,
    };

    const MBID: &str = "11111111-1111-4111-8111-111111111111";

    fn response() -> serde_json::Value {
        json!({
            "id": MBID,
            "title": "Sample Recording",
            "length": 180_000,
            "isrcs": ["USABC2400123"],
            "aliases": [{"name": "Sample Recording (Localized)", "locale": "en"}],
        })
    }

    #[test]
    fn typed_lookup_respects_cache_only_cancellation_and_exact_response_identity() {
        let cancelled = AtomicBool::new(false);
        let mut batch = LookupBatch::default();
        let query = Query::new(IdentityScheme::RecordingMbid, MBID).unwrap();

        assert!(matches!(
            batch.lookup(&query, Access::CacheOnly, &cancelled),
            Err(Failure::CacheMiss)
        ));
        let fixture = response();
        let parsed = Arc::new(entity::parse(&query, &fixture).unwrap());
        batch.entries.push_back((
            query.clone(),
            Instant::now() + parsed.ttl(),
            Arc::clone(&parsed),
        ));
        let hit = batch.lookup(&query, Access::CacheOnly, &cancelled).unwrap();
        assert!(Arc::ptr_eq(&parsed, &hit));

        cancelled.store(true, Ordering::Relaxed);
        assert!(matches!(
            batch.lookup(&query, Access::UserRequested, &cancelled),
            Err(Failure::Cancelled)
        ));
        let mut wrong = fixture;
        wrong["id"] = json!("22222222-2222-4222-8222-222222222222");
        assert!(matches!(
            entity::parse(&query, &wrong),
            Err(Failure::InvalidResponse)
        ));
    }

    #[test]
    fn recording_review_blocks_manual_confirmation_for_a_conflicting_isrc() {
        let query = Query::new(IdentityScheme::RecordingMbid, MBID).unwrap();
        let mut fixture = response();
        fixture["artist-credit"] = json!([{"name": "Sample Artist"}]);
        let candidates = entity::parse(&query, &fixture).unwrap();
        let mut source = candidates.rows[0].subject.clone();
        source.recording_mbid = None;
        source.claims.clear();
        source.isrc = Some("GBABC2400123".into());
        let origin = ObjectRef::native(
            ProviderId::Spotify,
            ObjectKind::Track,
            "1234567890123456789012".into(),
        )
        .unwrap();
        let catalog = CatalogId::parse("00112233445566778899aabbccddeeff").unwrap();
        let review = decision::review(&catalog, &origin, None, &source, &candidates).unwrap();
        assert_eq!(review.state, IdentityState::Conflict);
        assert!(review.automatic(42).is_none());
        assert!(review.choose(&origin, None, &catalog, MBID, 42).is_none());

        source.isrc = None;
        let review = decision::review(&catalog, &origin, None, &source, &candidates).unwrap();
        assert_eq!(review.state, IdentityState::Candidate);
        assert!(review.automatic(42).is_none());
        assert!(review.choose(&origin, None, &catalog, MBID, 42).is_some());

        source.isrc = Some("us-abc-24-00123".into());
        let review = decision::review(&catalog, &origin, None, &source, &candidates).unwrap();
        assert_eq!(review.state, IdentityState::Confirmed);
        assert_eq!(
            review.choices[0].evidence,
            decision::Evidence::IsrcWithMetadata
        );
        assert!(review.automatic(42).is_some());
    }

    #[test]
    fn review_issues_confirmation_only_with_matching_profile_and_evidence() {
        let query = Query::new(IdentityScheme::RecordingMbid, MBID).unwrap();
        let mut candidates = entity::parse(&query, &response()).unwrap();
        let mut subject = candidates.rows[0].subject.clone();
        let profile = "server#profile";
        subject.profile_scope = Some(profile.into());
        let origin = ObjectRef::native(
            ProviderId::OpenSubsonic,
            ObjectKind::Track,
            "track-42".into(),
        )
        .unwrap();
        let catalog = CatalogId::parse("00112233445566778899aabbccddeeff").unwrap();

        let review =
            decision::review(&catalog, &origin, Some(profile), &subject, &candidates).unwrap();
        assert_eq!(review.reason, decision::ReviewReason::Single);
        assert_eq!(review.choices[0].evidence, decision::Evidence::ExactMbid);
        assert!(
            review
                .choose(&origin, Some("server#other"), &catalog, MBID, 42)
                .is_none()
        );
        let automatic = review.automatic(42).unwrap();
        assert_eq!(automatic.profile.as_deref(), Some(profile));
        assert_eq!(automatic.origin, origin);
        assert_eq!(automatic.catalog, catalog);
        assert_eq!(
            automatic.claims[0].provenance,
            IdentityProvenance::MusicBrainz
        );
        assert_eq!(automatic.claims[0].confidence, IdentityConfidence::Decisive);
        assert_eq!(automatic.claims[1].state, IdentityState::Candidate);
        assert_eq!(automatic.aliases[0].locale.as_deref(), Some("en"));
        assert!(automatic.release_positions.is_empty());

        candidates.complete = false;
        let review =
            decision::review(&catalog, &origin, Some(profile), &subject, &candidates).unwrap();
        assert_eq!(review.reason, decision::ReviewReason::Incomplete);
        assert!(review.automatic(42).is_none());
        let manual = review
            .choose(&origin, Some(profile), &catalog, MBID, 42)
            .unwrap();
        assert_eq!(manual.claims[0].provenance, IdentityProvenance::User);
    }
}
