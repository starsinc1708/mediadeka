#![allow(dead_code)]

use std::{
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use ureq::{
    Body,
    http::{
        HeaderMap, Response, StatusCode,
        header::{AUTHORIZATION, RETRY_AFTER},
    },
};
use url::form_urlencoded;

use crate::providers::{
    self, ErrorKind, Idempotency, Service as TransportService, http_agent, request_external,
};

use super::personalization::{
    ArtistType, Capabilities, Error, Feedback, Listen, Personalization, PlayingNow, Range,
    RecordingMetadata, RemoteListen, Report, StatsRow, StatsSnapshot,
};

pub(crate) const API: &str = "https://api.listenbrainz.org";
pub(crate) const USER_AGENT: &str = concat!(
    "Mediadeka/",
    env!("CARGO_PKG_VERSION"),
    " ( https://github.com/starsinc1708/mediadeka )"
);
pub(crate) const MAX_IMPORT_BATCH: usize = 1_000;
const CLIENT: &str = "Mediadeka";
const RESPONSE_LIMIT: u64 = 8 * 1024 * 1024;
const DEFAULT_STATS_COUNT: u16 = 100;

#[derive(Clone)]
pub(crate) struct Client {
    token: Option<String>,
    api: String,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Client")
            .field("token", &self.token.as_ref().map(|_| "[redacted]"))
            .field("api", &self.api)
            .finish()
    }
}

impl Client {
    #[allow(dead_code)]
    pub(crate) fn new(token: Option<String>) -> Self {
        Self {
            token,
            api: API.into(),
        }
    }

    pub(crate) fn at(api: &str, token: Option<String>) -> Self {
        Self {
            token,
            api: api.trim_end_matches('/').into(),
        }
    }

    pub(crate) fn validate_token(
        &self,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Validation, Error> {
        let value = self.get_json("/1/validate-token", &[], true, cancelled)?;
        serde_json::from_value(value).map_err(|_| Error::InvalidResponse)
    }

    pub(crate) fn submit(
        &self,
        report: Report,
        listens: &[Listen],
        cancelled: Option<&AtomicBool>,
    ) -> Result<(), Error> {
        let [listen] = listens else {
            return Err(Error::Rejected);
        };
        let (listen_type, timed) = match report {
            Report::NowPlaying => ("playing_now", false),
            Report::Scrobble => ("single", true),
        };
        self.post_json(
            "/1/submit-listens",
            &json!({
                "listen_type": listen_type,
                "payload": [listen_json(listen, timed)],
            }),
            cancelled,
        )
        .map(|_| ())
    }

    pub(crate) fn submit_frozen(
        &self,
        item: Value,
        historical: bool,
        cancelled: &AtomicBool,
    ) -> Result<(), Error> {
        if item
            .get("listened_at")
            .and_then(Value::as_i64)
            .is_none_or(|at| at <= 0)
            || item
                .pointer("/track_metadata/artist_name")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || item
                .pointer("/track_metadata/track_name")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            return Err(Error::Rejected);
        }
        let kind = if historical { "import" } else { "single" };
        self.post_json(
            "/1/submit-listens",
            &json!({ "listen_type": kind, "payload": [item] }),
            Some(cancelled),
        )
        .map(|_| ())
    }

    pub(crate) fn import(
        &self,
        listens: &[Listen],
        cancelled: Option<&AtomicBool>,
    ) -> Result<usize, Error> {
        if self.token.is_none() {
            return Err(Error::NotConnected);
        }
        let mut sent = 0;
        for batch in listens.chunks(MAX_IMPORT_BATCH) {
            if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(Error::Cancelled);
            }
            let payload = batch
                .iter()
                .map(|listen| listen_json(listen, true))
                .collect::<Vec<_>>();
            self.post_json(
                "/1/submit-listens",
                &json!({ "listen_type": "import", "payload": payload }),
                cancelled,
            )?;
            sent += batch.len();
        }
        Ok(sent)
    }

    #[allow(dead_code)]
    pub(crate) fn latest_import(
        &self,
        user: &str,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<i64>, Error> {
        let user = user.trim();
        if user.is_empty() {
            return Err(Error::Rejected);
        }
        let value = self.get_json(
            "/1/latest-import",
            &[("user_name", user.to_owned())],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        Ok(value.get("latest_import").and_then(Value::as_i64))
    }

    #[allow(dead_code)]
    pub(crate) fn set_latest_import(
        &self,
        timestamp: i64,
        cancelled: Option<&AtomicBool>,
    ) -> Result<(), Error> {
        self.post_json("/1/latest-import", &json!({ "ts": timestamp }), cancelled)
            .map(|_| ())
    }

    pub(crate) fn lookup(
        &self,
        user: &str,
        after: Option<i64>,
        count: u16,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<Vec<RemoteListen>>, Error> {
        let user = user_segment(user)?;
        let mut query = vec![("count", count.clamp(1, 1_000).to_string())];
        if let Some(after) = after {
            query.push(("min_ts", after.to_string()));
        }
        let value = self.get_json(&format!("/1/user/{user}/listens"), &query, false, cancelled)?;
        if value.is_null() {
            return Ok(None);
        }
        let listens = value
            .pointer("/payload/listens")
            .and_then(Value::as_array)
            .ok_or(Error::InvalidResponse)?;
        let page: Vec<_> = listens.iter().filter_map(remote_listen).collect();
        if !listens.is_empty() && page.is_empty() {
            return Err(Error::InvalidResponse);
        }
        Ok(Some(page))
    }

    #[allow(dead_code)]
    pub(crate) fn playing_now(
        &self,
        user: &str,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<PlayingNow>, Error> {
        let user = user_segment(user)?;
        let value = self.get_json(
            &format!("/1/user/{user}/playing-now"),
            &[],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        let listens = value
            .pointer("/payload/listens")
            .and_then(Value::as_array)
            .ok_or(Error::InvalidResponse)?;
        Ok(listens.first().and_then(playing_now_item))
    }

    #[allow(dead_code)]
    pub(crate) fn listen_count(
        &self,
        user: &str,
        cancelled: Option<&AtomicBool>,
    ) -> Result<u64, Error> {
        let user = user_segment(user)?;
        let value = self.get_json(
            &format!("/1/user/{user}/listen-count"),
            &[],
            false,
            cancelled,
        )?;
        value
            .pointer("/payload/count")
            .and_then(Value::as_u64)
            .ok_or(Error::InvalidResponse)
    }

    pub(crate) fn stats(
        &self,
        user: &str,
        range: Range,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<StatsSnapshot>, Error> {
        let user = user_segment(user)?;
        let value = self.get_json(
            &format!("/1/stats/user/{user}/recordings"),
            &[
                ("range", range.id().to_owned()),
                ("count", DEFAULT_STATS_COUNT.to_string()),
            ],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        let payload = value.get("payload").ok_or(Error::InvalidResponse)?;
        let rows = payload
            .get("recordings")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().filter_map(stats_row).collect())
            .unwrap_or_default();
        Ok(Some(StatsSnapshot {
            range,
            updated_at: payload.get("last_updated").and_then(Value::as_i64),
            rows,
        }))
    }

    pub(crate) fn cf_recommendations(
        &self,
        user: &str,
        artist_type: ArtistType,
        count: u16,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<Vec<(String, f64)>>, Error> {
        let user = user_segment(user)?;
        let value = self.get_json(
            &format!("/1/cf/recommendation/user/{user}/recording"),
            &[
                ("artist_type", artist_type.id().to_owned()),
                ("count", count.clamp(1, 1_000).to_string()),
            ],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        let entries = value
            .pointer("/payload/mbids")
            .and_then(Value::as_array)
            .ok_or(Error::InvalidResponse)?;
        Ok(Some(
            entries
                .iter()
                .filter_map(|entry| {
                    let mbid = entry.get("recording_mbid")?.as_str()?.to_owned();
                    let score = entry
                        .get("score")
                        .and_then(Value::as_f64)
                        .unwrap_or_default();
                    Some((mbid, score))
                })
                .collect(),
        ))
    }

    pub(crate) fn radio_by_artist(
        &self,
        artist_mbid: &str,
        mode: &str,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<Vec<RadioTrack>>, Error> {
        let artist = user_segment(artist_mbid)?;
        let value = self.get_json(
            &format!("/1/lb-radio/artist/{artist}"),
            &[
                ("mode", mode.to_owned()),
                ("max_similar_artists", "10".into()),
                ("max_recordings_per_artist", "3".into()),
                ("pop_begin", "0".into()),
                ("pop_end", "100".into()),
            ],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        let entries = value
            .get(artist_mbid)
            .and_then(Value::as_array)
            .or_else(|| value.as_array())
            .ok_or(Error::InvalidResponse)?;
        Ok(Some(
            entries
                .iter()
                .filter_map(|entry| {
                    Some(RadioTrack {
                        recording_mbid: entry.get("recording_mbid")?.as_str()?.to_owned(),
                        similar_artist_mbid: entry
                            .get("similar_artist_mbid")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        similar_artist_name: entry
                            .get("similar_artist_name")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        total_listen_count: entry.get("total_listen_count").and_then(Value::as_u64),
                    })
                })
                .collect(),
        ))
    }

    pub(crate) fn radio_by_tag(
        &self,
        tag: &str,
        count: u16,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<Vec<RadioTag>>, Error> {
        let value = self.get_json(
            "/1/lb-radio/tags",
            &[
                ("tag", tag.to_owned()),
                ("operator", "OR".into()),
                ("pop_begin", "0".into()),
                ("pop_end", "100".into()),
                ("count", count.clamp(1, 1_000).to_string()),
            ],
            false,
            cancelled,
        )?;
        if value.is_null() {
            return Ok(None);
        }
        let entries = value.as_array().ok_or(Error::InvalidResponse)?;
        Ok(Some(
            entries
                .iter()
                .filter_map(|entry| {
                    Some(RadioTag {
                        recording_mbid: entry.get("recording_mbid")?.as_str()?.to_owned(),
                        percent: entry.get("percent").and_then(Value::as_f64),
                        source: entry
                            .get("source")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        tag_count: entry.get("tag_count").and_then(Value::as_u64),
                    })
                })
                .collect(),
        ))
    }

    pub(crate) fn feedback(
        &self,
        recording_mbid: &str,
        value: Feedback,
        cancelled: Option<&AtomicBool>,
    ) -> Result<(), Error> {
        self.post_json(
            "/1/recommendation/feedback/submit",
            &json!({ "recording_mbid": recording_mbid, "rating": value.id() }),
            cancelled,
        )
        .map(|_| ())
    }

    pub(crate) fn recording_feedback(
        &self,
        recording_mbid: &str,
        score: i8,
        cancelled: Option<&AtomicBool>,
    ) -> Result<(), Error> {
        if !matches!(score, -1 | 1) {
            return Err(Error::Rejected);
        }
        self.post_json(
            "/1/feedback/recording-feedback",
            &json!({ "recording_mbid": recording_mbid, "score": score }),
            cancelled,
        )
        .map(|_| ())
    }

    fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
        required_token: bool,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Value, Error> {
        if required_token && self.token.is_none() {
            return Err(Error::NotConnected);
        }
        let url = self.url(path, query);
        let token = if required_token {
            self.token.as_deref()
        } else {
            None
        };
        let mut response = request_external(
            TransportService::ListenBrainz,
            "ListenBrainz",
            cancelled,
            Idempotency::Idempotent,
            || {
                let mut request = http_agent().get(&url).header("User-Agent", USER_AGENT);
                if let Some(token) = token {
                    request = request.header(AUTHORIZATION, format!("Token {token}"));
                }
                request.call()
            },
        )
        .map_err(transport_error)?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        if !response.status().is_success() {
            return Err(status_error(&response));
        }
        read_json(&mut response)
    }

    fn post_json(
        &self,
        path: &str,
        body: &Value,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Value, Error> {
        let Some(token) = self.token.as_deref() else {
            return Err(Error::NotConnected);
        };
        let url = self.url(path, &[]);
        let mut response = request_external(
            TransportService::ListenBrainz,
            "ListenBrainz",
            cancelled,
            Idempotency::NonIdempotent,
            || {
                http_agent()
                    .post(&url)
                    .header("User-Agent", USER_AGENT)
                    .header(AUTHORIZATION, format!("Token {token}"))
                    .send_json(body)
            },
        )
        .map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(status_error(&response));
        }
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        read_json(&mut response)
    }

    fn url(&self, path: &str, query: &[(&str, String)]) -> String {
        let mut url = format!("{}{}", self.api, path);
        if !query.is_empty() {
            url.push('?');
            let mut pairs = form_urlencoded::Serializer::new(String::new());
            for (name, value) in query {
                pairs.append_pair(name, value);
            }
            url.push_str(&pairs.finish());
        }
        url
    }
}

impl Personalization for Client {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            scrobble: true,
            now_playing: true,
            feedback: true,
            lookup: true,
            stats: true,
            metadata: false,
        }
    }

    fn submit(&self, report: Report, listen: &Listen, cancelled: &AtomicBool) -> Result<(), Error> {
        Client::submit(self, report, std::slice::from_ref(listen), Some(cancelled))
    }

    fn feedback(
        &self,
        recording_mbid: &str,
        value: Feedback,
        cancelled: &AtomicBool,
    ) -> Result<(), Error> {
        Client::feedback(self, recording_mbid, value, Some(cancelled))
    }

    fn lookup(
        &self,
        user: &str,
        after: Option<i64>,
        count: u16,
        cancelled: &AtomicBool,
    ) -> Result<Option<Vec<RemoteListen>>, Error> {
        Client::lookup(self, user, after, count, Some(cancelled))
    }

    fn stats(
        &self,
        user: &str,
        range: Range,
        cancelled: &AtomicBool,
    ) -> Result<Option<StatsSnapshot>, Error> {
        Client::stats(self, user, range, Some(cancelled))
    }

    fn metadata(
        &self,
        _recordings: &[String],
        _cancelled: &AtomicBool,
    ) -> Result<Vec<RecordingMetadata>, Error> {
        Err(Error::Unsupported)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(crate) struct Validation {
    pub valid: bool,
    pub user_name: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RadioTrack {
    pub recording_mbid: String,
    pub similar_artist_mbid: Option<String>,
    pub similar_artist_name: Option<String>,
    pub total_listen_count: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RadioTag {
    pub recording_mbid: String,
    pub percent: Option<f64>,
    pub source: Option<String>,
    pub tag_count: Option<u64>,
}

pub(crate) fn listen_json(listen: &Listen, timed: bool) -> Value {
    let mut additional = Map::new();
    additional.insert("media_player".into(), json!(CLIENT));
    additional.insert("submission_client".into(), json!(CLIENT));
    additional.insert(
        "duration_ms".into(),
        json!(u64::try_from(listen.duration.as_millis()).unwrap_or(u64::MAX)),
    );
    if let Some(mbid) = &listen.recording_mbid {
        additional.insert("recording_mbid".into(), json!(mbid));
    }
    if let Some(provider) = listen.music_service {
        additional.insert("music_service".into(), json!(provider.as_str()));
    }
    let mut metadata = Map::new();
    metadata.insert("artist_name".into(), json!(listen.artist.as_str()));
    metadata.insert("track_name".into(), json!(listen.title.as_str()));
    if let Some(album) = listen.album.as_deref().filter(|album| !album.is_empty()) {
        metadata.insert("release_name".into(), json!(album));
    }
    metadata.insert("additional_info".into(), Value::Object(additional));
    let mut item = Map::new();
    if timed {
        item.insert("listened_at".into(), json!(listen.listened_at));
    }
    item.insert("track_metadata".into(), Value::Object(metadata));
    Value::Object(item)
}

fn remote_listen(value: &Value) -> Option<RemoteListen> {
    let listened_at = value
        .get("listened_at")
        .and_then(Value::as_i64)
        .filter(|timestamp| *timestamp > 0)?;
    let (artist, title, recording_mbid, release) = metadata_fields(value)?;
    Some(RemoteListen {
        recording_mbid,
        listened_at,
        artist,
        title,
        release,
    })
}

fn playing_now_item(value: &Value) -> Option<PlayingNow> {
    let (artist, title, recording_mbid, release) = metadata_fields(value)?;
    Some(PlayingNow {
        recording_mbid,
        artist,
        title,
        release,
    })
}

fn metadata_fields(value: &Value) -> Option<(String, String, Option<String>, Option<String>)> {
    let metadata = value.get("track_metadata")?;
    let artist = metadata.get("artist_name")?.as_str()?.trim();
    let title = metadata.get("track_name")?.as_str()?.trim();
    if artist.is_empty() || title.is_empty() {
        return None;
    }
    let recording_mbid = metadata
        .get("recording_mbid")
        .and_then(Value::as_str)
        .or_else(|| {
            metadata
                .pointer("/additional_info/recording_mbid")
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let release = metadata
        .get("release_name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some((artist.to_owned(), title.to_owned(), recording_mbid, release))
}

fn stats_row(value: &Value) -> Option<StatsRow> {
    let name = value
        .get("recording_name")
        .or_else(|| value.get("track_name"))
        .and_then(Value::as_str)?
        .trim();
    if name.is_empty() {
        return None;
    }
    Some(StatsRow {
        mbid: value
            .get("recording_mbid")
            .or_else(|| value.get("artist_mbid"))
            .or_else(|| value.get("release_mbid"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        name: name.to_owned(),
        count: value
            .get("listen_count")
            .or_else(|| value.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or_default(),
    })
}

fn user_segment(user: &str) -> Result<String, Error> {
    let user = user.trim();
    if user.is_empty() {
        return Err(Error::Rejected);
    }
    Ok(form_urlencoded::byte_serialize(user.as_bytes())
        .collect::<String>()
        .replace('+', "%20"))
}

fn transport_error(error: providers::ProviderError) -> Error {
    match error.kind {
        ErrorKind::Cancelled => Error::Cancelled,
        ErrorKind::Network | ErrorKind::Unavailable => Error::Network,
        ErrorKind::RateLimited { retry_at } => {
            let delay = retry_at.saturating_duration_since(std::time::Instant::now());
            Error::RateLimited {
                retry_at: Some(
                    now_seconds().saturating_add(delay.as_secs().saturating_add(1) as i64),
                ),
            }
        }
        ErrorKind::Expired | ErrorKind::Revoked => Error::Revoked,
        _ => Error::InvalidResponse,
    }
}

fn status_error(response: &Response<Body>) -> Error {
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Error::Revoked,
        StatusCode::BAD_REQUEST => Error::Rejected,
        StatusCode::TOO_MANY_REQUESTS => Error::RateLimited {
            retry_at: retry_at(response.headers()),
        },
        status => Error::Status(status.as_u16()),
    }
}

fn retry_at(headers: &HeaderMap) -> Option<i64> {
    let now = now_seconds();
    [
        headers.get("x-ratelimit-reset-in"),
        headers.get(RETRY_AFTER),
    ]
    .into_iter()
    .flatten()
    .filter_map(|header| {
        let value = header.to_str().ok()?.trim();
        if let Ok(seconds) = value.parse::<u64>() {
            return Some(now.saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX)));
        }
        let date = httpdate::parse_http_date(value)
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?;
        Some(i64::try_from(date.as_secs()).unwrap_or(i64::MAX).max(now))
    })
    .max()
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .try_into()
        .unwrap_or(i64::MAX)
}

fn read_json(response: &mut Response<Body>) -> Result<Value, Error> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|_| Error::InvalidResponse)?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        io::{BufRead, BufReader, Read, Write},
        net::{Ipv4Addr, TcpListener},
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use super::*;
    use crate::{
        integrations::personalization::{ListenKey, StatsRow},
        model::ProviderId,
    };

    const SERVER_DEADLINE: Duration = Duration::from_secs(15);

    #[derive(Clone)]
    struct Reply {
        status: u16,
        headers: Vec<(&'static str, &'static str)>,
        body: &'static str,
    }

    fn reply(status: u16, body: &'static str) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body,
        }
    }

    fn reply_with(
        status: u16,
        headers: Vec<(&'static str, &'static str)>,
        body: &'static str,
    ) -> Reply {
        Reply {
            status,
            headers,
            body,
        }
    }

    struct Request {
        line: String,
        headers: BTreeMap<String, String>,
        body: Vec<u8>,
    }

    impl Request {
        fn json(&self) -> Value {
            serde_json::from_slice(&self.body).unwrap()
        }
    }

    fn server(replies: Vec<Reply>) -> (String, JoinHandle<Vec<Request>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let deadline = Instant::now() + SERVER_DEADLINE;
                    let mut connection = loop {
                        match listener.accept() {
                            Ok((connection, _)) => break connection,
                            Err(error)
                                if error.kind() == std::io::ErrorKind::WouldBlock
                                    && Instant::now() < deadline =>
                            {
                                thread::sleep(Duration::from_millis(5));
                            }
                            Err(error) => panic!("fixture did not receive its request: {error}"),
                        }
                    };
                    connection.set_nonblocking(false).unwrap();
                    connection
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let request = read_request(&mut connection);
                    write!(
                        connection,
                        "HTTP/1.1 {} Fixture\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n",
                        reply.status,
                        reply.body.len()
                    )
                    .unwrap();
                    for (name, value) in reply.headers {
                        write!(connection, "{name}: {value}\r\n").unwrap();
                    }
                    write!(connection, "\r\n{}", reply.body).unwrap();
                    request
                })
                .collect()
        });
        (endpoint, worker)
    }

    fn read_request(connection: &mut std::net::TcpStream) -> Request {
        let mut reader = BufReader::new(connection);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = BTreeMap::new();
        loop {
            let mut header = String::new();
            assert_ne!(reader.read_line(&mut header).unwrap(), 0);
            if header == "\r\n" {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        let size = headers
            .get("content-length")
            .map_or(0, |length| length.parse().unwrap());
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        Request {
            line: line.trim_end().to_owned(),
            headers,
            body,
        }
    }

    fn listen(listened_at: i64) -> Listen {
        Listen {
            key: ListenKey {
                generation: 9,
                started_at: listened_at,
            },
            artist: "Artist".into(),
            title: "Track".into(),
            album: Some("Album".into()),
            duration: Duration::from_secs(240),
            listened_at,
            recording_mbid: Some("69b3e5a4-0000-0000-0000-000000000000".into()),
            music_service: Some(ProviderId::YandexMusic),
        }
    }

    #[test]
    fn validation_sends_explicit_user_agent_and_token() {
        let (endpoint, server) =
            server(vec![reply(200, r#"{"valid":true,"user_name":"listener"}"#)]);
        let client = Client::at(&endpoint, Some("token".into()));
        let validation = client.validate_token(None).unwrap();
        assert!(validation.valid);
        assert_eq!(validation.user_name.as_deref(), Some("listener"));
        let requests = server.join().unwrap();
        assert_eq!(requests[0].line, "GET /1/validate-token HTTP/1.1");
        assert_eq!(requests[0].headers["user-agent"], USER_AGENT);
        assert_eq!(requests[0].headers["authorization"], "Token token");
    }

    #[test]
    fn now_playing_omits_the_timestamp_and_scrobble_keeps_it() {
        let (endpoint, server) = server(vec![
            reply(200, r#"{"status":"ok"}"#),
            reply(200, r#"{"status":"ok"}"#),
        ]);
        let client = Client::at(&endpoint, Some("token".into()));
        client
            .submit(Report::NowPlaying, &[listen(1_700_000_000)], None)
            .unwrap();
        client
            .submit(Report::Scrobble, &[listen(1_700_000_000)], None)
            .unwrap();
        let requests = server.join().unwrap();
        for request in &requests {
            assert_eq!(request.line, "POST /1/submit-listens HTTP/1.1");
            assert_eq!(request.headers["user-agent"], USER_AGENT);
            assert_eq!(request.headers["authorization"], "Token token");
        }
        let now = requests[0].json();
        let single = requests[1].json();
        assert_eq!(now["listen_type"], "playing_now");
        assert!(now["payload"][0].get("listened_at").is_none());
        assert_eq!(
            now["payload"][0]["track_metadata"]["additional_info"]["recording_mbid"],
            "69b3e5a4-0000-0000-0000-000000000000"
        );
        assert_eq!(
            now["payload"][0]["track_metadata"]["additional_info"]["music_service"],
            "yandex-music"
        );
        assert_eq!(single["listen_type"], "single");
        assert_eq!(single["payload"][0]["listened_at"], 1_700_000_000_i64);
    }

    #[test]
    fn import_splits_payloads_and_keeps_every_timestamp() {
        let (endpoint, server) = server(vec![
            reply(200, r#"{"status":"ok"}"#),
            reply(200, r#"{"status":"ok"}"#),
        ]);
        let client = Client::at(&endpoint, Some("token".into()));
        let listens = (0..=MAX_IMPORT_BATCH)
            .map(|index| listen(1_700_000_000 + index as i64))
            .collect::<Vec<_>>();
        assert_eq!(client.import(&listens, None).unwrap(), listens.len());
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].json()["listen_type"], "import");
        assert_eq!(
            requests[0].json()["payload"].as_array().unwrap().len(),
            MAX_IMPORT_BATCH
        );
        assert_eq!(requests[1].json()["payload"].as_array().unwrap().len(), 1);
        assert_eq!(
            requests[1].json()["payload"][0]["listened_at"],
            1_700_000_000_i64 + MAX_IMPORT_BATCH as i64
        );
    }

    #[test]
    fn authentication_failure_is_reported_as_revoked() {
        let (endpoint, server) = server(vec![reply(401, r#"{"error":"bad token"}"#)]);
        let client = Client::at(&endpoint, Some("token".into()));
        assert_eq!(
            client.submit(Report::Scrobble, &[listen(1)], None),
            Err(Error::Revoked)
        );
        server.join().unwrap();
    }

    #[test]
    fn rate_limit_uses_the_reset_header_without_waiting() {
        let (endpoint, server) = server(vec![reply_with(
            429,
            vec![("X-RateLimit-Reset-In", "7")],
            r#"{}"#,
        )]);
        let client = Client::at(&endpoint, Some("token".into()));
        let before = now_seconds();
        let error = client
            .submit(Report::Scrobble, &[listen(1)], None)
            .unwrap_err();
        let Error::RateLimited { retry_at } = error else {
            panic!("expected a rate limit");
        };
        let retry_at = retry_at.expect("the reset header must produce a deadline");
        assert!(retry_at >= before + 7);
        assert!(retry_at <= now_seconds() + 8);
        server.join().unwrap();
    }

    #[test]
    fn history_lookup_reads_a_page_and_encodes_the_user() {
        let (endpoint, server) = server(vec![reply(
            200,
            r#"{"payload":{"count":2,"listens":[{"listened_at":1700000000,"recording_msid":"msid","track_metadata":{"artist_name":"Artist","track_name":"Track","release_name":"Album","additional_info":{"recording_mbid":"mbid"}}},{"recording_msid":"no-time","track_metadata":{"artist_name":"No","track_name":"Timestamp"}}]}}"#,
        )]);
        let client = Client::at(&endpoint, Some("token".into()));
        let listens = client
            .lookup("user name", Some(42), 2, None)
            .unwrap()
            .unwrap();
        assert_eq!(listens.len(), 1);
        assert_eq!(listens[0].artist, "Artist");
        assert_eq!(listens[0].title, "Track");
        assert_eq!(listens[0].release.as_deref(), Some("Album"));
        assert_eq!(listens[0].recording_mbid.as_deref(), Some("mbid"));
        let requests = server.join().unwrap();
        assert_eq!(
            requests[0].line,
            "GET /1/user/user%20name/listens?count=2&min_ts=42 HTTP/1.1"
        );
        assert_eq!(requests[0].headers["user-agent"], USER_AGENT);
        assert!(!requests[0].headers.contains_key("authorization"));
    }

    #[test]
    fn stats_distinguish_not_computed_from_empty_data() {
        let (endpoint, server) = server(vec![
            Reply {
                status: 204,
                headers: Vec::new(),
                body: "",
            },
            reply(
                200,
                r#"{"payload":{"range":"all_time","last_updated":1700000000,"recordings":[{"recording_mbid":"mbid","recording_name":"Track","listen_count":12},{"artist_mbid":"artist","artist_name":"Artist","listen_count":3}]}}"#,
            ),
        ]);
        let client = Client::at(&endpoint, None);
        assert_eq!(client.stats("listener", Range::Week, None), Ok(None));
        let snapshot = client
            .stats("listener", Range::AllTime, None)
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.range, Range::AllTime);
        assert_eq!(snapshot.updated_at, Some(1_700_000_000));
        assert_eq!(
            snapshot.rows,
            [StatsRow {
                mbid: Some("mbid".into()),
                name: "Track".into(),
                count: 12,
            }]
        );
        server.join().unwrap();
    }

    #[test]
    fn recommendations_and_radio_keep_only_known_identifiers() {
        let (endpoint, server) = server(vec![
            reply(
                200,
                r#"{"payload":{"model_id":"m","last_updated":1,"mbids":[{"recording_mbid":"first","score":0.9},{"recording_mbid":"second"}]}}"#,
            ),
            reply(
                200,
                r#"{"artist-mbid":[{"recording_mbid":"rec","similar_artist_mbid":"artist","similar_artist_name":"Name","total_listen_count":3}]}"#,
            ),
            reply(
                200,
                r#"[{"recording_mbid":"tagged","percent":80,"source":"tag","tag_count":4}]"#,
            ),
        ]);
        let client = Client::at(&endpoint, None);
        let recommendations = client
            .cf_recommendations("listener", ArtistType::Top, 2, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            recommendations,
            [("first".to_owned(), 0.9), ("second".to_owned(), 0.0)]
        );
        let radio = client
            .radio_by_artist("artist-mbid", "easy", None)
            .unwrap()
            .unwrap();
        assert_eq!(radio.len(), 1);
        assert_eq!(radio[0].recording_mbid, "rec");
        assert_eq!(radio[0].similar_artist_name.as_deref(), Some("Name"));
        let tags = client.radio_by_tag("rock", 3, None).unwrap().unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].percent, Some(80.0));
        server.join().unwrap();
    }

    #[test]
    fn feedback_is_a_write_with_the_selected_rating() {
        let (endpoint, server) = server(vec![reply(200, r#"{}"#), reply(200, r#"{}"#)]);
        let client = Client::at(&endpoint, Some("token".into()));
        client.feedback("mbid", Feedback::Love, None).unwrap();
        client.recording_feedback("mbid", 1, None).unwrap();
        let requests = server.join().unwrap();
        assert_eq!(
            requests[0].line,
            "POST /1/recommendation/feedback/submit HTTP/1.1"
        );
        assert_eq!(requests[0].json()["rating"], "love");
        assert_eq!(
            requests[1].line,
            "POST /1/feedback/recording-feedback HTTP/1.1"
        );
        assert_eq!(requests[1].json()["score"], 1);
    }

    #[test]
    fn cancellation_is_reported_before_any_wire_request() {
        let client = Client::at("http://127.0.0.1:1", Some("token".into()));
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            Personalization::lookup(&client, "listener", None, 1, &cancelled),
            Err(Error::Cancelled)
        );
    }

    #[test]
    fn not_computed_is_not_an_empty_taste() {
        let (endpoint, server) = server(vec![
            Reply {
                status: 204,
                headers: Vec::new(),
                body: "",
            };
            4
        ]);
        let client = Client::at(&endpoint, Some("token".into()));
        assert_eq!(
            client.cf_recommendations("listener", ArtistType::Top, 2, None),
            Ok(None)
        );
        assert_eq!(
            client.radio_by_artist("artist-mbid", "easy", None),
            Ok(None)
        );
        assert_eq!(client.radio_by_tag("rock", 3, None), Ok(None));
        assert_eq!(client.lookup("listener", None, 100, None), Ok(None));
        let requests = server.join().unwrap();
        for request in requests {
            assert!(!request.headers.contains_key("authorization"));
        }
    }

    #[test]
    fn empty_public_page_is_valid_data_not_an_error() {
        let (endpoint, server) =
            server(vec![reply(200, r#"{"payload":{"count":0,"listens":[]}}"#)]);
        let client = Client::at(&endpoint, None);
        assert_eq!(
            client.lookup("listener", None, 100, None),
            Ok(Some(Vec::new()))
        );
        server.join().unwrap();
    }

    #[test]
    fn http_errors_are_typed() {
        let (endpoint, server) = server(vec![
            reply(403, r#"{"error":"forbidden"}"#),
            reply(400, r#"{"error":"bad request"}"#),
            reply(503, r#"{"error":"unavailable"}"#),
        ]);
        let client = Client::at(&endpoint, Some("token".into()));
        for expected in [Error::Revoked, Error::Rejected, Error::Status(503)] {
            assert_eq!(
                client.submit(Report::Scrobble, &[listen(1)], None),
                Err(expected)
            );
        }
        server.join().unwrap();
    }

    #[test]
    fn retry_after_accepts_seconds_and_http_date() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "7".parse().unwrap());
        let before = now_seconds();
        let seconds = retry_at(&headers).unwrap();
        assert!(seconds >= before + 7);
        assert!(seconds <= now_seconds() + 8);

        let date = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(10));
        headers.insert(RETRY_AFTER, date.parse().unwrap());
        let before = now_seconds();
        let dated = retry_at(&headers).unwrap();
        assert!(dated >= before + 9);
        assert!(dated <= now_seconds() + 11);
    }

    #[test]
    fn latest_import_and_listen_count_use_public_reads() {
        let (endpoint, server) = server(vec![
            reply(
                200,
                r#"{"musicbrainz_id":"listener","latest_import":1700000000}"#,
            ),
            reply(200, r#"{"payload":{"count":42}}"#),
            reply(200, r#"{}"#),
        ]);
        let client = Client::at(&endpoint, Some("token".into()));
        assert_eq!(
            client.latest_import("listener", None),
            Ok(Some(1_700_000_000))
        );
        assert_eq!(client.listen_count("listener", None), Ok(42));
        client.set_latest_import(1_700_000_001, None).unwrap();
        let requests = server.join().unwrap();
        assert_eq!(
            requests[0].line,
            "GET /1/latest-import?user_name=listener HTTP/1.1"
        );
        assert!(!requests[0].headers.contains_key("authorization"));
        assert_eq!(
            requests[1].line,
            "GET /1/user/listener/listen-count HTTP/1.1"
        );
        assert!(!requests[1].headers.contains_key("authorization"));
        assert_eq!(requests[2].line, "POST /1/latest-import HTTP/1.1");
        assert_eq!(requests[2].headers["authorization"], "Token token");
        assert_eq!(requests[2].json()["ts"], 1_700_000_001_i64);
    }

    #[test]
    fn playing_now_returns_metadata_without_a_timestamp() {
        let (endpoint, server) = server(vec![reply(
            200,
            r#"{"payload":{"count":1,"playing_now":true,"listens":[{"track_metadata":{"artist_name":"Artist","track_name":"Track","additional_info":{"recording_mbid":"mbid"}}}]}}"#,
        )]);
        let client = Client::at(&endpoint, None);
        let playing = client.playing_now("listener", None).unwrap().unwrap();
        assert_eq!(playing.artist, "Artist");
        assert_eq!(playing.title, "Track");
        assert_eq!(playing.recording_mbid.as_deref(), Some("mbid"));
        let requests = server.join().unwrap();
        assert!(!requests[0].headers.contains_key("authorization"));
    }

    #[test]
    fn import_requires_a_connection_and_honours_cancellation() {
        let listens = [listen(1)];
        let client = Client::at("http://127.0.0.1:1", None);
        assert_eq!(client.import(&listens, None), Err(Error::NotConnected));

        let client = Client::at("http://127.0.0.1:1", Some("token".into()));
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            client.import(&listens, Some(&cancelled)),
            Err(Error::Cancelled)
        );
    }

    #[test]
    fn submissions_accept_exactly_one_listen() {
        let client = Client::at("http://127.0.0.1:1", Some("token".into()));
        for report in [Report::NowPlaying, Report::Scrobble] {
            assert_eq!(
                client.submit(report, &[listen(1), listen(2)], None),
                Err(Error::Rejected)
            );
            assert_eq!(client.submit(report, &[], None), Err(Error::Rejected));
        }
    }

    #[test]
    fn debug_redacts_the_token() {
        let client = Client::at("http://127.0.0.1:1", Some("secret-token".into()));
        let debug = format!("{client:?}");
        assert!(!debug.contains("secret-token"));
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn a_missing_token_is_not_connected_not_revoked() {
        let client = Client::at("http://127.0.0.1:1", None);
        assert_eq!(client.validate_token(None), Err(Error::NotConnected));
        assert_eq!(
            client.submit(Report::Scrobble, &[listen(1)], None),
            Err(Error::NotConnected)
        );
        assert_eq!(client.set_latest_import(1, None), Err(Error::NotConnected));
    }

    #[test]
    fn capabilities_describe_the_implemented_surface() {
        let client = Client::at("http://127.0.0.1:1", None);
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
}
