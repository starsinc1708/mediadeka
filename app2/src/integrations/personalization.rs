#![allow(dead_code)]

use std::{sync::atomic::AtomicBool, time::Duration};

use serde::{Deserialize, Serialize};

use crate::model::ProviderId;

use super::Service;

pub(crate) const OUTBOX_CAPACITY: usize = 10_000;

pub(crate) const OUTBOX_MIGRATION: &str = include_str!("listenbrainz_outbox.sql");

const BACKOFF_SECONDS: [i64; 5] = [30, 120, 600, 3_600, 21_600];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Consent {
    pub disclosure: u16,
    pub scrobble: bool,
    pub now_playing: bool,
    pub remote_reads: bool,
    pub publish_history: bool,
    pub experimental: bool,
}

impl Consent {
    pub(crate) fn restricted_to(self, requested: Self) -> Self {
        Self {
            disclosure: self.disclosure.max(requested.disclosure),
            scrobble: self.scrobble && requested.scrobble,
            now_playing: self.now_playing && requested.now_playing,
            remote_reads: self.remote_reads && requested.remote_reads,
            publish_history: self.publish_history && requested.publish_history,
            experimental: self.experimental && requested.experimental,
        }
    }

    pub(crate) fn sends_any(self) -> bool {
        self.scrobble || self.now_playing
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Report {
    NowPlaying,
    Scrobble,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ListenKey {
    pub generation: u64,
    pub started_at: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Listen {
    pub key: ListenKey,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration: Duration,
    pub listened_at: i64,
    pub recording_mbid: Option<String>,
    pub music_service: Option<ProviderId>,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Feedback {
    Love,
    Hate,
    BadRecommendation,
}

impl Feedback {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Love => "love",
            Self::Hate => "hate",
            Self::BadRecommendation => "bad_recommendation",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArtistType {
    Top,
    Similar,
    Raw,
}

impl ArtistType {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Similar => "similar",
            Self::Raw => "raw",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Range {
    Week,
    Month,
    Year,
    AllTime,
}

impl Range {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
            Self::AllTime => "all_time",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RemoteListen {
    pub recording_mbid: Option<String>,
    pub listened_at: i64,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PlayingNow {
    pub recording_mbid: Option<String>,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StatsSnapshot {
    pub range: Range,
    pub updated_at: Option<i64>,
    pub rows: Vec<StatsRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct StatsRow {
    pub mbid: Option<String>,
    pub name: String,
    pub count: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RecordingMetadata {
    pub mbid: String,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
    pub duration_ms: Option<u64>,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Capabilities {
    pub scrobble: bool,
    pub now_playing: bool,
    pub feedback: bool,
    pub lookup: bool,
    pub stats: bool,
    pub metadata: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Error {
    Network,
    RateLimited { retry_at: Option<i64> },
    Rejected,
    Revoked,
    InvalidResponse,
    Unsupported,
    ConsentRequired,
    NotConnected,
    Full,
    Cancelled,
    Status(u16),
}

#[allow(dead_code)]
pub(crate) trait Personalization: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn submit(&self, report: Report, listen: &Listen, cancelled: &AtomicBool) -> Result<(), Error>;
    fn feedback(
        &self,
        recording_mbid: &str,
        value: Feedback,
        cancelled: &AtomicBool,
    ) -> Result<(), Error>;
    fn lookup(
        &self,
        user: &str,
        after: Option<i64>,
        count: u16,
        cancelled: &AtomicBool,
    ) -> Result<Option<Vec<RemoteListen>>, Error>;
    fn stats(
        &self,
        user: &str,
        range: Range,
        cancelled: &AtomicBool,
    ) -> Result<Option<StatsSnapshot>, Error>;
    fn metadata(
        &self,
        recordings: &[String],
        cancelled: &AtomicBool,
    ) -> Result<Vec<RecordingMetadata>, Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutboxKind {
    Scrobble,
    Feedback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutboxState {
    Pending,
    Blocked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OutboxEntry {
    pub id: u64,
    pub service: Service,
    pub kind: OutboxKind,
    pub dedupe_key: String,
    pub payload: String,
    pub state: OutboxState,
    pub attempts: u32,
    pub next_at: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct Outbox {
    entries: Vec<OutboxEntry>,
    next_id: u64,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Outbox {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn entries(&self) -> &[OutboxEntry] {
        &self.entries
    }

    pub(crate) fn enqueue(
        &mut self,
        service: Service,
        kind: OutboxKind,
        dedupe_key: impl Into<String>,
        payload: impl Into<String>,
        consent: Consent,
        created_at: i64,
    ) -> Result<bool, Error> {
        let dedupe_key = dedupe_key.into();
        let payload = payload.into();
        if dedupe_key.is_empty() || payload.is_empty() {
            return Err(Error::Rejected);
        }
        if kind == OutboxKind::Scrobble && !consent.scrobble {
            return Err(Error::ConsentRequired);
        }
        if self.entries.iter().any(|entry| {
            entry.service == service && entry.kind == kind && entry.dedupe_key == dedupe_key
        }) {
            return Ok(false);
        }
        if self.entries.len() >= OUTBOX_CAPACITY {
            return Err(Error::Full);
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.entries.push(OutboxEntry {
            id,
            service,
            kind,
            dedupe_key,
            payload,
            state: OutboxState::Pending,
            attempts: 0,
            next_at: created_at,
            created_at,
        });
        Ok(true)
    }

    pub(crate) fn due(&self, now: i64) -> impl Iterator<Item = &OutboxEntry> {
        self.entries
            .iter()
            .filter(move |entry| entry.state == OutboxState::Pending && entry.next_at <= now)
    }

    pub(crate) fn complete(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    pub(crate) fn retry(&mut self, id: u64, now: i64, retry_at: Option<i64>) -> Option<i64> {
        let entry = self.entries.iter_mut().find(|entry| entry.id == id)?;
        entry.attempts = entry.attempts.saturating_add(1);
        entry.next_at = retry_at.map_or_else(
            || now.saturating_add(backoff(entry.attempts)),
            |at| at.max(now.saturating_add(1)),
        );
        Some(entry.next_at)
    }

    pub(crate) fn block(&mut self, id: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        entry.state = OutboxState::Blocked;
        true
    }

    pub(crate) fn unblock(&mut self, service: Service) -> usize {
        let mut released = 0;
        for entry in &mut self.entries {
            if entry.service == service && entry.state == OutboxState::Blocked {
                entry.state = OutboxState::Pending;
                entry.next_at = 0;
                released += 1;
            }
        }
        released
    }

    pub(crate) fn remove_service(&mut self, service: Service) -> usize {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.service != service);
        before - self.entries.len()
    }

    #[allow(dead_code)]
    pub(crate) fn clear(&mut self) -> usize {
        let before = self.entries.len();
        self.entries.clear();
        before
    }
}

pub(crate) fn backoff(attempts: u32) -> i64 {
    let index = usize::try_from(attempts.saturating_sub(1))
        .unwrap_or(usize::MAX)
        .min(BACKOFF_SECONDS.len() - 1);
    BACKOFF_SECONDS[index]
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::integrations::Preferences;

    fn listen() -> Listen {
        Listen {
            key: ListenKey {
                generation: 7,
                started_at: 1_700_000_000,
            },
            artist: "Artist".into(),
            title: "Track".into(),
            album: Some("Album".into()),
            duration: Duration::from_secs(240),
            listened_at: 1_700_000_000,
            recording_mbid: Some("69b3e5a4-0000-0000-0000-000000000000".into()),
            music_service: Some(ProviderId::YandexMusic),
        }
    }

    #[test]
    fn legacy_preferences_migrate_only_scrobble_and_keep_now_playing_off() {
        let legacy = Preferences {
            listenbrainz_enabled: true,
            ..Preferences::default()
        };
        let consent = legacy.consent(Service::ListenBrainz);
        assert!(consent.scrobble);
        assert!(!consent.now_playing);
        assert_eq!(consent.disclosure, 0);

        let explicit = Preferences {
            listenbrainz_enabled: true,
            lastfm_enabled: true,
            listenbrainz: Consent {
                disclosure: 1,
                ..Consent::default()
            },
            lastfm: Consent {
                disclosure: 1,
                ..Consent::default()
            },
            ..Preferences::default()
        };
        assert!(!explicit.consent(Service::ListenBrainz).scrobble);
        assert!(!explicit.consent(Service::LastFm).scrobble);
    }

    #[test]
    fn legacy_lastfm_keeps_now_playing_while_listenbrainz_does_not() {
        let preferences = Preferences {
            lastfm_enabled: true,
            listenbrainz_enabled: true,
            ..Preferences::default()
        };
        let lastfm = preferences.consent(Service::LastFm);
        assert!(lastfm.scrobble);
        assert!(lastfm.now_playing);
        let listenbrainz = preferences.consent(Service::ListenBrainz);
        assert!(listenbrainz.scrobble);
        assert!(!listenbrainz.now_playing);
    }

    #[test]
    fn preferences_json_without_consent_fields_still_reads() {
        let preferences: Preferences =
            serde_json::from_str(r#"{"lastfm_enabled":true,"listenbrainz_enabled":true}"#).unwrap();
        assert!(!preferences.listenbrainz.scrobble);
        assert!(preferences.consent(Service::LastFm).scrobble);
        assert!(preferences.consent(Service::ListenBrainz).scrobble);
        assert_eq!(
            serde_json::to_value(&preferences).unwrap()["listenbrainz"]["disclosure"],
            serde_json::json!(0)
        );
    }

    #[test]
    fn enqueue_requires_consent_and_deduplicates_scrobbles() {
        let mut outbox = Outbox::new();
        assert_eq!(
            outbox.enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "7-1700000000",
                "payload",
                Consent::default(),
                10,
            ),
            Err(Error::ConsentRequired)
        );
        let consent = Consent {
            disclosure: 1,
            scrobble: true,
            ..Consent::default()
        };
        assert_eq!(
            outbox.enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "7-1700000000",
                "payload",
                consent,
                10,
            ),
            Ok(true)
        );
        assert_eq!(
            outbox.enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "7-1700000000",
                "different payload",
                consent,
                11,
            ),
            Ok(false)
        );
        assert_eq!(outbox.len(), 1);
        assert_eq!(outbox.entries()[0].next_at, 10);
        assert_eq!(outbox.due(9).count(), 0);
        assert_eq!(outbox.due(10).count(), 1);
    }

    #[test]
    fn feedback_is_explicit_and_does_not_require_scrobble_consent() {
        let mut outbox = Outbox::new();
        assert_eq!(
            outbox.enqueue(
                Service::ListenBrainz,
                OutboxKind::Feedback,
                "mbid-love",
                "payload",
                Consent::default(),
                10,
            ),
            Ok(true)
        );
    }

    #[test]
    fn retry_backoff_blocks_and_reauthorization_release_existing_rows() {
        let mut outbox = Outbox::new();
        let consent = Consent {
            disclosure: 1,
            scrobble: true,
            ..Consent::default()
        };
        outbox
            .enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "a",
                "payload",
                consent,
                100,
            )
            .unwrap();
        outbox
            .enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "b",
                "payload",
                consent,
                100,
            )
            .unwrap();
        let id = outbox.entries()[0].id;
        assert_eq!(outbox.retry(id, 100, None), Some(130));
        assert_eq!(outbox.entries()[0].attempts, 1);
        assert_eq!(outbox.retry(id, 130, None), Some(250));
        assert_eq!(outbox.entries()[0].attempts, 2);
        assert_eq!(outbox.retry(id, 250, Some(1_000)), Some(1_000));
        assert_eq!(outbox.due(999).count(), 1);
        assert_eq!(outbox.due(1_000).count(), 2);
        assert!(outbox.block(id));
        assert_eq!(outbox.due(10_000).count(), 1);
        assert_eq!(outbox.unblock(Service::ListenBrainz), 1);
        assert_eq!(outbox.due(10_000).count(), 2);
    }

    #[test]
    fn completion_and_service_removal_drop_only_the_selected_rows() {
        let mut outbox = Outbox::new();
        let consent = Consent {
            disclosure: 1,
            scrobble: true,
            ..Consent::default()
        };
        outbox
            .enqueue(
                Service::ListenBrainz,
                OutboxKind::Scrobble,
                "a",
                "payload",
                consent,
                0,
            )
            .unwrap();
        outbox
            .enqueue(
                Service::LastFm,
                OutboxKind::Scrobble,
                "b",
                "payload",
                consent,
                0,
            )
            .unwrap();
        let id = outbox.entries()[0].id;
        assert!(outbox.complete(id));
        assert!(!outbox.complete(id));
        assert_eq!(outbox.remove_service(Service::LastFm), 1);
        assert!(outbox.is_empty());
    }

    #[test]
    fn proposed_sql_enforces_deduplication_and_states() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(OUTBOX_MIGRATION).unwrap();
        connection
            .execute(
                "INSERT INTO listening_outbox
                    (service, kind, dedupe_key, payload, state, created_at)
                 VALUES ('listenbrainz', 'scrobble', 'key', '{}', 'pending', 1)",
                [],
            )
            .unwrap();
        assert!(
            connection
                .execute(
                    "INSERT INTO listening_outbox
                        (service, kind, dedupe_key, payload, state, created_at)
                     VALUES ('listenbrainz', 'scrobble', 'key', '{}', 'pending', 2)",
                    [],
                )
                .is_err()
        );
        assert!(
            connection
                .execute(
                    "INSERT INTO listening_outbox
                        (service, kind, dedupe_key, payload, state, created_at)
                     VALUES ('spotify', 'scrobble', 'other', '{}', 'pending', 3)",
                    [],
                )
                .is_err()
        );
        assert!(
            connection
                .execute(
                    "INSERT INTO listening_outbox
                        (service, kind, dedupe_key, payload, state, created_at)
                     VALUES ('lastfm', 'scrobble', 'other', '{}', 'sent', 4)",
                    [],
                )
                .is_err()
        );
    }

    #[test]
    fn personalization_capabilities_and_unsupported_metadata_are_explicit() {
        let client = crate::integrations::listenbrainz::Client::at("http://127.0.0.1:1", None);
        let capabilities = Personalization::capabilities(&client);
        assert!(capabilities.scrobble);
        assert!(capabilities.now_playing);
        assert!(capabilities.feedback);
        assert!(capabilities.lookup);
        assert!(capabilities.stats);
        assert!(!capabilities.metadata);
        assert_eq!(
            Personalization::metadata(&client, &[], &AtomicBool::new(false)),
            Err(Error::Unsupported)
        );
    }

    #[test]
    fn editing_consent_marks_disclosure_and_preserves_legacy_scrobble() {
        let mut preferences = Preferences {
            listenbrainz_enabled: true,
            ..Preferences::default()
        };
        assert!(preferences.consent(Service::ListenBrainz).sends_any());
        preferences.consent_slot(Service::ListenBrainz).now_playing = true;
        let consent = preferences.consent(Service::ListenBrainz);
        assert!(consent.scrobble);
        assert!(consent.now_playing);
        assert!(consent.sends_any());
        assert_eq!(consent.disclosure, 1);
    }
}
