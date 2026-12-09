use std::{
    cell::Cell,
    collections::VecDeque,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use ureq::http::{HeaderMap, Uri, header::CONTENT_LENGTH};

use super::micros;

pub(crate) const RECORD_FOR: Duration = Duration::from_secs(15 * 60);
pub(crate) const RETAIN_FOR: Duration = Duration::from_secs(60 * 60);
const CAPACITY: usize = 4096;
static GENERATION: AtomicU64 = AtomicU64::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

thread_local! {
    static OPERATION: Cell<Option<OperationState>> = const { Cell::new(None) };
    static ACTION: Cell<Option<Action>> = const { Cell::new(None) };
}

struct Session {
    generation: u64,
    started: Instant,
    stopped: bool,
    dropped_events: u64,
    events: VecDeque<Event>,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Endpoint {
    provider: &'static str,
    transport: &'static str,
    operation: &'static str,
    endpoint: &'static str,
}

#[derive(Clone, Serialize)]
struct Event {
    kind: &'static str,
    elapsed_us: u64,
    correlation_id: u64,
    action_id: Option<u64>,
    flight_id: Option<u64>,
    duration_us: u64,
    #[serde(flatten)]
    endpoint: Endpoint,
    priority: Option<&'static str>,
    reason: &'static str,
    retry_count: u8,
    status: Option<u16>,
    error: Option<&'static str>,
    retry_after_us: Option<u64>,
    cooldown_us: Option<u64>,
    budget_wait_us: Option<u64>,
    response_bytes: Option<u64>,
}

#[derive(Serialize)]
struct Report {
    version: u8,
    recording: bool,
    dropped_events: u64,
    events: VecDeque<Event>,
}

fn session<T>(work: impl FnOnce(&mut Option<Session>) -> T) -> T {
    let mut session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(active) = &mut *session {
        let age = active.started.elapsed();
        if age >= RETAIN_FOR {
            *session = None;
        } else if age >= RECORD_FOR {
            active.stopped = true;
        }
    }
    if session.as_ref().is_none_or(|current| current.stopped) {
        GENERATION.store(0, Ordering::Relaxed);
    }
    work(&mut session)
}

pub(crate) fn start() {
    session(|session| {
        let generation = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        *session = Some(Session {
            generation,
            started: Instant::now(),
            stopped: false,
            dropped_events: 0,
            events: VecDeque::new(),
        });
        GENERATION.store(generation, Ordering::Relaxed);
    });
}

pub(crate) fn stop() {
    session(|session| {
        if let Some(session) = session {
            session.stopped = true;
        }
        GENERATION.store(0, Ordering::Relaxed);
    });
}

pub(crate) fn clear() {
    session(|session| {
        *session = None;
        GENERATION.store(0, Ordering::Relaxed);
    });
}

pub(crate) fn status() -> (bool, bool) {
    session(|session| {
        (
            session.as_ref().is_some_and(|session| !session.stopped),
            session.is_some(),
        )
    })
}

pub(crate) fn report() -> Option<Vec<u8>> {
    let report = session(|session| {
        let session = session.as_ref()?;
        Some(Report {
            version: 1,
            recording: !session.stopped,
            dropped_events: session.dropped_events,
            events: session.events.clone(),
        })
    })?;
    serde_json::to_vec_pretty(&report).ok()
}

const UNKNOWN: Endpoint = endpoint("unknown", "ureq", "other", "redacted");

#[derive(Clone, Copy)]
pub(crate) struct Action {
    generation: u64,
    id: u64,
    started: Instant,
    endpoint: Endpoint,
}

impl Action {
    #[cfg(test)]
    pub(crate) fn id(self) -> u64 {
        self.id
    }

    pub(crate) fn page(provider: super::ProviderId, operation: &'static str) -> Option<Self> {
        let generation = GENERATION.load(Ordering::Relaxed);
        (generation != 0).then(|| Self {
            generation,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            started: Instant::now(),
            endpoint: endpoint(provider_name(provider), "local", operation, "none"),
        })
    }

    pub(crate) fn content(self) {
        let mut trace = Trace::new(self.generation, self.endpoint, None, self.started);
        trace.event.action_id = Some(self.id);
        trace.event.reason = "catalog_open";
        trace.event.priority = Some("interactive");
        trace.record("content_available");
    }
}

pub(crate) fn spawn_with_action<'scope, 'env: 'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    let action = ACTION.get();
    scope.spawn(move || with_action(action, work))
}

pub(crate) fn with_action<T>(action: Option<Action>, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Action>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTION.set(self.0);
        }
    }
    let _restore = Restore(ACTION.replace(action));
    work()
}

pub(crate) fn provider_name(provider: super::ProviderId) -> &'static str {
    use super::ProviderId;
    match provider {
        ProviderId::Spotify => "spotify",
        ProviderId::YouTubeMusic => "youtube_music",
        ProviderId::YandexMusic => "yandex",
        ProviderId::SoundCloud => "soundcloud",
        ProviderId::Jellyfin => "jellyfin",
        ProviderId::OpenSubsonic => "opensubsonic",
    }
}

pub(crate) const fn spotify_web(operation: &'static str) -> Endpoint {
    endpoint("spotify", "spotify_web_api", operation, "redacted")
}

pub(crate) fn provider_endpoint(provider: super::ProviderId) -> Endpoint {
    endpoint(provider_name(provider), "ureq", "other", "redacted")
}

pub(crate) const fn yandex_likes() -> Endpoint {
    endpoint(
        "yandex",
        "local",
        "library_tracks",
        "/users/{id}/likes/tracks",
    )
}

const fn endpoint(
    provider: &'static str,
    transport: &'static str,
    operation: &'static str,
    endpoint: &'static str,
) -> Endpoint {
    Endpoint {
        provider,
        transport,
        operation,
        endpoint,
    }
}

pub(crate) fn pathfinder(operation: &'static str) -> Endpoint {
    endpoint("spotify", "pathfinder", operation, "/pathfinder/v2/query")
}

pub(crate) fn transport_operation(
    provider: &'static str,
    transport: &'static str,
    operation: &'static str,
) -> Option<Trace> {
    Trace::standalone(endpoint(provider, transport, operation, "redacted"))
}

fn spotify_endpoint(mut parts: std::str::Split<'_, char>) -> Endpoint {
    let (operation, path) = match (parts.next(), parts.next(), parts.next()) {
        (Some("search"), _, _) => ("search", "/v1/search"),
        (Some("albums"), Some(_), Some("tracks")) => ("album_tracks", "/v1/albums/{id}/tracks"),
        (Some("albums"), _, _) => ("album", "/v1/albums/{id}"),
        (Some("artists"), Some(_), Some("albums")) => ("artist_albums", "/v1/artists/{id}/albums"),
        (Some("artists"), _, _) => ("artist", "/v1/artists/{id}"),
        (Some("playlists"), Some(_), Some("tracks" | "items")) => {
            ("playlist_tracks", "/v1/playlists/{id}/items")
        }
        (Some("playlists"), _, _) => ("playlist", "/v1/playlists/{id}"),
        (Some("tracks"), None, _) => ("track_batch", "/v1/tracks"),
        (Some("tracks"), _, _) => ("track", "/v1/tracks/{id}"),
        (Some("me"), Some("tracks"), Some("contains")) => ("check_likes", "/v1/me/tracks/contains"),
        (Some("me"), Some("library"), Some("contains")) => {
            ("check_likes", "/v1/me/library/contains")
        }
        (Some("me"), Some("library"), None) => ("like_write", "/v1/me/library"),
        (Some("me"), Some("tracks"), _) => ("library_tracks", "/v1/me/tracks"),
        (Some("me"), Some("playlists"), _) => ("library_playlists", "/v1/me/playlists"),
        (Some("me"), None, _) => ("profile", "/v1/me"),
        _ => ("other", "redacted"),
    };
    endpoint("spotify", "spotify_web_api", operation, path)
}

fn yandex_endpoint(mut parts: std::str::Split<'_, char>) -> Endpoint {
    let (operation, path) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("search"), _, _, _) => ("search", "/search"),
        (Some("tracks"), Some(_), Some("lyrics"), _) => ("lyrics", "/tracks/{id}/lyrics"),
        (Some("tracks"), Some(_), Some("credits"), _) => ("credits", "/tracks/{id}/credits"),
        (Some("tracks"), None, _, _) => ("track_batch", "/tracks"),
        (Some("tracks"), Some(_), None, _) => ("track", "/tracks/{id}"),
        (Some("albums"), Some(_), Some("with-tracks"), _) => ("album", "/albums/{id}/with-tracks"),
        (Some("artists"), Some(_), Some("brief-info"), _) => ("artist", "/artists/{id}/brief-info"),
        (Some("artists"), Some(_), Some("direct-albums"), _) => {
            ("artist_albums", "/artists/{id}/direct-albums")
        }
        (Some("users"), Some(_), Some("likes"), Some("tracks")) => {
            ("library_tracks", "/users/{id}/likes/tracks")
        }
        (Some("users"), Some(_), Some("likes"), Some("playlists")) => {
            ("liked_playlists", "/users/{id}/likes/playlists")
        }
        (Some("users"), Some(_), Some("playlists"), Some("list")) => {
            ("library_playlists", "/users/{id}/playlists/list")
        }
        (Some("users"), Some(_), Some("playlists"), Some(_)) => {
            ("playlist", "/users/{id}/playlists/{id}")
        }
        (Some("landing3"), _, _, _) => ("home", "/landing3"),
        _ => ("other", "redacted"),
    };
    endpoint("yandex", "yandex_api", operation, path)
}

fn normalize(uri: &Uri) -> Endpoint {
    let host = uri.host().unwrap_or_default();
    let mut parts = uri.path().trim_start_matches('/').split('/');
    match host {
        "api.spotify.com" if parts.next() == Some("v1") => spotify_endpoint(parts),
        "accounts.spotify.com" if uri.path() == "/api/token" => {
            endpoint("spotify", "ureq", "oauth_token", "/api/token")
        }
        "api.music.yandex.net" => yandex_endpoint(parts),
        "lrclib.net" => endpoint("lrclib", "ureq", "lyrics", "redacted"),
        "lrc.red" => endpoint("lrc_red", "ureq", "lyrics", "redacted"),
        "api.genius.com" => endpoint("genius", "ureq", "lyrics_metadata", "redacted"),
        "open.spotify.com" | "open.spotifycdn.com" => {
            endpoint("spotify", "ureq", "pathfinder_discovery", "redacted")
        }
        "i.scdn.co" | "dailymix-images.scdn.co" => artwork("spotify"),
        "avatars.yandex.net" | "avatars.mds.yandex.net" => artwork("yandex"),
        _ => UNKNOWN,
    }
}

pub(crate) const fn artwork(provider: &'static str) -> Endpoint {
    endpoint(provider, "ureq_artwork", "artwork", "redacted")
}

#[derive(Clone, Copy)]
struct OperationState {
    generation: u64,
    id: u64,
    endpoint: Endpoint,
    priority: &'static str,
    retry_count: u8,
    budget_wait: Duration,
}

pub(crate) fn operation<T>(
    endpoint: Option<Endpoint>,
    priority: &'static str,
    work: impl FnOnce() -> T,
    outcome: impl FnOnce(&T) -> (Option<u16>, Option<&'static str>),
) -> T {
    let generation = GENERATION.load(Ordering::Relaxed);
    if generation == 0 {
        return work();
    }
    struct Restore(Option<OperationState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OPERATION.set(self.0);
        }
    }
    let state = OperationState {
        generation,
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        endpoint: endpoint.unwrap_or(UNKNOWN),
        priority,
        retry_count: 0,
        budget_wait: Duration::ZERO,
    };
    let _restore = Restore(OPERATION.replace(Some(state)));
    let started = Instant::now();
    let result = work();
    let state = OPERATION.get().unwrap_or(state);
    let (status, error) = outcome(&result);
    let mut event = Trace::new(generation, state.endpoint, Some(state), started);
    event.event.status = status;
    event.event.error = error;
    event.event.budget_wait_us = Some(micros(state.budget_wait));
    event.record("operation");
    result
}

pub(crate) fn retry_count(count: u8) {
    if GENERATION.load(Ordering::Relaxed) != 0 {
        OPERATION.update(|state| {
            state.map(|state| OperationState {
                retry_count: count,
                ..state
            })
        });
    }
}

pub(crate) fn budget_wait(wait: Duration) {
    if GENERATION.load(Ordering::Relaxed) != 0 {
        OPERATION.update(|state| {
            state.map(|state| OperationState {
                budget_wait: state.budget_wait + wait,
                ..state
            })
        });
    }
}

pub(crate) struct Trace {
    generation: u64,
    started: Instant,
    event: Event,
}

pub(crate) struct PendingHttp(Option<Trace>);

impl PendingHttp {
    pub(crate) fn new(parent: Option<&Trace>, retry_count: u8) -> Self {
        Self(parent.map(|parent| {
            let mut trace = Trace::new(
                parent.generation,
                parent.event.endpoint,
                None,
                Instant::now(),
            );
            trace.event.correlation_id = parent.event.correlation_id;
            trace.event.action_id = parent.event.action_id;
            trace.event.priority = parent.event.priority;
            trace.event.retry_count = retry_count;
            trace.event.reason = parent.event.reason;
            trace
        }))
    }

    pub(crate) fn finish(mut self) -> Option<Trace> {
        self.0.take()
    }
}

impl Drop for PendingHttp {
    fn drop(&mut self) {
        if let Some(mut trace) = self.0.take() {
            trace.event.error = Some("cancelled_or_timed_out");
            trace.record("http_incomplete");
        }
    }
}

impl Trace {
    fn new(
        generation: u64,
        endpoint: Endpoint,
        parent: Option<OperationState>,
        started: Instant,
    ) -> Self {
        let action = ACTION
            .get()
            .filter(|action| action.generation == generation);
        Self {
            generation,
            started,
            event: Event {
                kind: "",
                endpoint,
                elapsed_us: 0,
                correlation_id: parent.map_or_else(
                    || NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    |parent| parent.id,
                ),
                action_id: action.map(|action| action.id),
                flight_id: None,
                duration_us: 0,
                priority: parent
                    .map(|parent| parent.priority)
                    .or(action.map(|_| "interactive")),
                reason: if action.is_some() {
                    "catalog_open"
                } else if parent.is_some() {
                    "provider_request"
                } else {
                    "unspecified"
                },
                retry_count: parent.map_or(0, |parent| parent.retry_count),
                status: None,
                error: None,
                retry_after_us: None,
                cooldown_us: None,
                budget_wait_us: None,
                response_bytes: None,
            },
        }
    }

    pub(crate) fn http(uri: &Uri) -> Option<Self> {
        let generation = GENERATION.load(Ordering::Relaxed);
        if generation == 0 {
            return None;
        }
        let parent = OPERATION
            .get()
            .filter(|parent| parent.generation == generation);
        let mut endpoint = normalize(uri);
        if endpoint.operation == "other"
            && let Some(parent) = parent
        {
            endpoint = parent.endpoint;
        }
        if let Some(parent) = parent {
            OPERATION.set(Some(OperationState { endpoint, ..parent }));
        }
        Some(Self::new(generation, endpoint, parent, Instant::now()))
    }

    pub(crate) fn standalone(endpoint: Endpoint) -> Option<Self> {
        let generation = GENERATION.load(Ordering::Relaxed);
        (generation != 0).then(|| Self::new(generation, endpoint, None, Instant::now()))
    }

    pub(crate) fn http_response(
        mut self,
        status: u16,
        retry_after: Option<Duration>,
        bytes: Option<u64>,
    ) {
        self.event.status = Some(status);
        self.event.error = status_error(status);
        self.event.retry_after_us = retry_after.map(micros);
        self.event.response_bytes = bytes;
        self.record("http_response");
    }

    pub(crate) fn failed(mut self, category: &'static str) {
        self.event.error = Some(category);
        self.record("http_failed");
    }

    pub(crate) fn operation_result(mut self, retries: u8, error: Option<&'static str>) {
        self.event.retry_count = retries;
        self.event.error = error;
        self.record("operation");
    }

    pub(crate) fn cooldown(mut self, status: u16, remaining: Duration, quota_exceeded: bool) {
        self.event.status = Some(status);
        self.event.error = if quota_exceeded {
            Some("quota_exceeded")
        } else {
            status_error(status)
        };
        self.event.cooldown_us = Some(micros(remaining));
        self.record("cooldown");
    }

    pub(crate) fn quota_exceeded(mut self) {
        self.event.error = Some("quota_exceeded");
        self.event.status = Some(429);
        self.record("response_classified");
    }

    pub(crate) fn current(endpoint: Endpoint) -> Option<Self> {
        let generation = GENERATION.load(Ordering::Relaxed);
        (generation != 0).then(|| {
            let parent = OPERATION
                .get()
                .filter(|parent| parent.generation == generation);
            Self::new(generation, endpoint, parent, Instant::now())
        })
    }

    fn record(mut self, kind: &'static str) {
        self.event.kind = kind;
        self.event.duration_us = micros(self.started.elapsed());
        session(|session| {
            let Some(session) = session
                .as_mut()
                .filter(|session| !session.stopped && self.generation == session.generation)
            else {
                return;
            };
            self.event.elapsed_us = micros(self.started.saturating_duration_since(session.started));
            if session.events.len() == CAPACITY {
                session.events.pop_front();
                session.dropped_events += 1;
            }
            session.events.push_back(self.event);
        });
    }
}

pub(crate) fn status_error(status: u16) -> Option<&'static str> {
    match status {
        401 => Some("expired"),
        403 => Some("rejected"),
        429 => Some("rate_limited"),
        400..=499 => Some("http_client"),
        500..=599 => Some("http_server"),
        _ => None,
    }
}

pub(crate) fn catalog(kind: &'static str) {
    let endpoint = ACTION.get().map_or_else(
        || endpoint("multiple", "local", "catalog", "none"),
        |action| action.endpoint,
    );
    if let Some(trace) = Trace::standalone(endpoint) {
        trace.record(kind);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FlightId {
    generation: u64,
    id: u64,
}

impl FlightId {
    pub(crate) fn new() -> Option<Self> {
        let generation = GENERATION.load(Ordering::Relaxed);
        (generation != 0).then(|| Self {
            generation,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        })
    }

    pub(crate) fn event(self, endpoint: Option<Endpoint>, kind: &'static str) {
        let endpoint = endpoint.unwrap_or_else(|| {
            ACTION
                .get()
                .filter(|action| action.generation == self.generation)
                .map_or(UNKNOWN, |action| action.endpoint)
        });
        let mut trace = Trace::new(self.generation, endpoint, None, Instant::now());
        trace.event.flight_id = Some(self.id);
        trace.record(kind);
    }
}

pub(crate) fn content_length(headers: &HeaderMap) -> Option<u64> {
    headers.get(CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
}

pub(crate) fn provider_error(kind: crate::providers::ErrorKind) -> &'static str {
    use crate::providers::ErrorKind;
    match kind {
        ErrorKind::Network => "network",
        ErrorKind::RateLimited { .. } => "rate_limited",
        ErrorKind::Rejected => "rejected",
        ErrorKind::Expired => "expired",
        ErrorKind::Revoked => "revoked",
        ErrorKind::Cancelled => "cancelled",
        ErrorKind::InvalidInput => "invalid_input",
        ErrorKind::InvalidResponse => "invalid_response",
        ErrorKind::Unavailable => "unavailable",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) static DIAGNOSTICS_TEST: Mutex<()> = Mutex::new(());

    #[test]
    fn spotify_current_library_endpoints_distinguish_likes() {
        let endpoint = |uri: &str| normalize(&uri.parse().unwrap());
        let check = endpoint("https://api.spotify.com/v1/me/library/contains?uris=private");
        let update = endpoint("https://api.spotify.com/v1/me/library?uris=private");
        assert_eq!(
            (check.operation, check.endpoint),
            ("check_likes", "/v1/me/library/contains")
        );
        assert_eq!(
            (update.operation, update.endpoint),
            ("like_write", "/v1/me/library")
        );
    }

    #[test]
    fn pathfinder_retry_keeps_correlation_and_marks_unfinished_response() {
        let _test = DIAGNOSTICS_TEST
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        start();
        let query = Trace::standalone(pathfinder("getAlbum")).unwrap();
        let id = query.event.correlation_id;
        PendingHttp::new(Some(&query), 0)
            .finish()
            .unwrap()
            .http_response(200, None, None);
        drop(PendingHttp::new(Some(&query), 1));
        query.operation_result(1, Some("timeout"));
        stop();
        let json = report().unwrap();
        clear();
        let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let events: Vec<_> = json["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["correlation_id"] == id)
            .collect();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["kind"], "http_response");
        assert_eq!(events[1]["kind"], "http_incomplete");
        assert_eq!(events[2]["retry_count"], 1);
    }

    #[test]
    fn session_generation_bounds_and_redacts_the_export() {
        let _test = DIAGNOSTICS_TEST
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        start();
        let uri =
            "https://api.music.yandex.net/users/private-account/likes/tracks?access_token=secret"
                .parse()
                .unwrap();
        let old = Trace::http(&uri).unwrap();
        start();
        old.failed("network");
        for _ in 0..=CAPACITY {
            Trace::http(&uri)
                .unwrap()
                .http_response(429, Some(Duration::from_secs(8)), None);
        }
        stop();
        assert!(Trace::http(&uri).is_none());
        let report = String::from_utf8(report().unwrap()).unwrap();
        assert!(!report.contains("private-account") && !report.contains("secret"));
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["events"].as_array().unwrap().len(), CAPACITY);
        assert!(report["dropped_events"].as_u64().unwrap() >= 1);
        assert!(report["events"].as_array().unwrap().iter().any(|event| {
            event["endpoint"] == "/users/{id}/likes/tracks" && event["status"] == 429
        }));
        clear();
        assert!(super::report().is_none());
    }
}
