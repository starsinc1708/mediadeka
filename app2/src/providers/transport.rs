mod budget;
mod cooldown;
mod flight;
mod retry;

use std::{
    io::{BufReader, Read},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::de::DeserializeOwned;
use serde_json::Value;
use ureq::{Agent, Body, http::Response};
use url::Url;

use crate::telemetry;

use super::{ErrorKind, ProviderError, ProviderId};
pub(crate) use budget::{
    Priority, Service, current_priority, playback_priority, transfer_priority, yield_to_playback,
};
#[cfg(test)]
pub(super) use cooldown::DEFAULT_DELAY;
use cooldown::Limit;
pub(crate) use cooldown::header_retry_after;
pub(crate) use cooldown::retry_delay;
pub(super) use cooldown::{display_delay, rate_limit_remaining, restore_rate_limit};
pub(crate) use cooldown::{http_cooldown, http_cooldown_for};
pub(crate) use flight::Flight;
pub(crate) use retry::{
    ATTEMPTS as RETRY_ATTEMPTS, Idempotency, MAX_RETRY_AFTER, response_delay,
    retryable as retryable_status, wait_for,
};

pub const HOME_LIMIT: usize = 24;
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const BODY_LIMIT: u64 = 8 * 1024 * 1024;
const JSON_BUFFER_LIMIT: u64 = BODY_LIMIT / 3;
const MAX_JSON_BUFFERS: usize = 8;
static JSON_BUFFERS: JsonBuffers = JsonBuffers(AtomicUsize::new(0));
const ARTWORK_WIDTH: u64 = 320;
const YOUTUBE_MIX_ART_QUERY_LIMIT: usize = 4096;
const SOUNDCLOUD_MIX_ART_QUERY_LIMIT: usize = 4096;
const SOUNDCLOUD_MIX_ART_HOST: &str = "al.sndcdn.com";

pub(crate) fn epoch_seconds() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

pub(crate) fn expiration_after(lifetime: Option<u64>) -> Option<u64> {
    lifetime
        .zip(epoch_seconds())
        .map(|(seconds, now)| now.saturating_add(seconds))
}

pub fn agent() -> Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(6)))
                .timeout_global(Some(Duration::from_secs(12)))
                .max_redirects(0)
                .http_status_as_error(false)
                .middleware(http_cooldown)
                .middleware(telemetry::api_request)
                .build()
                .new_agent()
        })
        .clone()
}

pub fn response_error(provider: ProviderId, status: u16) -> ProviderError {
    let kind = match status {
        401 => ErrorKind::Expired,
        403 => ErrorKind::Rejected,
        408 | 425 | 429 | 500..=599 => ErrorKind::Network,
        _ => ErrorKind::Unavailable,
    };
    ProviderError::new(
        kind,
        crate::trf!(
            "provider.http-error",
            status,
            service = provider.display_name()
        ),
    )
}

pub(super) fn http_error(provider: ProviderId, response: &Response<Body>) -> ProviderError {
    response_limit(provider.display_name(), response).map_or_else(
        || response_error(provider, response.status().as_u16()),
        |message| ProviderError::new(ErrorKind::Network, message),
    )
}

pub(crate) fn response_limit(name: &str, response: &Response<Body>) -> Option<String> {
    let limit = response.extensions().get::<Limit>()?;
    Some(crate::trf!("provider.http-limit", name, limit))
}

pub(crate) fn request_limit(name: &str, error: &ureq::Error) -> Option<String> {
    let limit = cooldown::limit_from_error(error)?;
    Some(crate::trf!("provider.http-limit", name, limit))
}

pub(super) fn response_rate_limit(response: &Response<Body>) -> Option<Instant> {
    response.extensions().get::<Limit>()?.rate_limit_deadline()
}

pub(super) fn request_rate_limit(error: &ureq::Error) -> Option<Instant> {
    cooldown::limit_from_error(error)?.rate_limit_deadline()
}

pub fn network(provider: ProviderId, error: ureq::Error) -> ProviderError {
    network_named(provider.display_name(), error)
}

pub(crate) fn network_named(name: &str, error: ureq::Error) -> ProviderError {
    if let Some(message) = request_limit(name, &error) {
        return ProviderError::new(ErrorKind::Network, message);
    }
    ProviderError::new(ErrorKind::Network, crate::trf!("provider.network", name))
}

pub(crate) fn fetch<T: DeserializeOwned>(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<T, ProviderError> {
    let response = retry::send(provider, cancelled, Idempotency::Idempotent, request)?;
    decode(provider, Ok(response))
}

pub(crate) fn with_service_budget<T>(
    service: Service,
    cancelled: Option<&AtomicBool>,
    work: impl FnOnce() -> T,
) -> Result<T, ProviderError> {
    let _guard = budget::service(service).acquire(current_priority(), cancelled)?;
    Ok(work())
}

pub(crate) fn fetch_once<T: DeserializeOwned>(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<T, ProviderError> {
    let response = retry::send(provider, cancelled, Idempotency::NonIdempotent, request)?;
    decode(provider, Ok(response))
}

pub(crate) fn request(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    retry::send(provider, cancelled, idempotency, request)
}

pub(crate) fn request_until(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Instant,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    retry::send_provider_until(provider, cancelled, idempotency, Some(deadline), request)
}

pub(super) fn request_checked(
    provider: ProviderId,
    cancelled: &AtomicBool,
    mut preflight: impl FnMut() -> Result<(), ProviderError>,
    mut request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    retry::send_checked_until(
        budget::provider(provider),
        provider.display_name(),
        Some(telemetry::diagnostics::provider_endpoint(provider)),
        Some(cancelled),
        Idempotency::Idempotent,
        None,
        || {
            preflight()?;
            check_cancelled(cancelled)?;
            Ok(request())
        },
    )
}

pub(crate) fn with_budget<T>(
    provider: ProviderId,
    priority: Priority,
    cancelled: Option<&AtomicBool>,
    work: impl FnOnce() -> T,
) -> Result<T, ProviderError> {
    let _guard = budget::provider(provider).acquire(priority, cancelled)?;
    Ok(work())
}

fn external_endpoint(service: Service) -> telemetry::diagnostics::Endpoint {
    let (source, operation) = match service {
        Service::Genius => ("genius", "lyrics_metadata"),
        Service::Lrclib => ("lrclib", "lyrics"),
        Service::LrcRed => ("lrc_red", "lyrics"),
        Service::LastFm => ("lastfm", "scrobble_api"),
        Service::ListenBrainz => ("listenbrainz", "listenbrainz_api"),
        Service::PublicLinks => ("third_party", "public_metadata"),
    };
    telemetry::diagnostics::caller(source, "ureq", operation)
}

pub(crate) fn catalog_get(
    host: &str,
    cancelled: &AtomicBool,
    deadline: Instant,
    mut request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    let Some(budget) = budget::catalog(host) else {
        check_cancelled(cancelled)?;
        return request().map_err(|error| network_named("HTTP", error));
    };
    retry::send_until(
        budget,
        "HTTP",
        Some(external_endpoint(Service::PublicLinks)),
        Some(cancelled),
        Idempotency::Idempotent,
        Some(deadline),
        request,
    )
}

pub(crate) fn request_external(
    service: Service,
    label: &'static str,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    retry::send_with(
        budget::service(service),
        label,
        Some(external_endpoint(service)),
        cancelled,
        idempotency,
        request,
    )
}

pub(crate) fn request_external_until(
    service: Service,
    label: &'static str,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Instant,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    retry::send_until(
        budget::service(service),
        label,
        Some(external_endpoint(service)),
        cancelled,
        idempotency,
        Some(deadline),
        request,
    )
}

pub(crate) fn decode<T: DeserializeOwned>(
    provider: ProviderId,
    response: Result<Response<Body>, ureq::Error>,
) -> Result<T, ProviderError> {
    let mut response = response.map_err(|error| network(provider, error))?;
    if !response.status().is_success() {
        return Err(http_error(provider, &response));
    }
    decode_body(provider, &mut response)
}

pub fn decode_body<T: DeserializeOwned>(
    provider: ProviderId,
    response: &mut Response<Body>,
) -> Result<T, ProviderError> {
    let length = response.body().content_length();
    let reader = telemetry::api_body(response.body_mut().with_config().limit(BODY_LIMIT).reader());
    read_json(reader, length, &JSON_BUFFERS).map_err(|_| invalid_response(provider))
}

struct JsonBuffers(AtomicUsize);

struct JsonBuffer<'a>(&'a AtomicUsize);

impl JsonBuffers {
    fn try_acquire(&self) -> Option<JsonBuffer<'_>> {
        let mut active = self.0.load(Ordering::Relaxed);
        while active < MAX_JSON_BUFFERS {
            match self.0.compare_exchange_weak(
                active,
                active + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(JsonBuffer(&self.0)),
                Err(current) => active = current,
            }
        }
        None
    }
}

impl Drop for JsonBuffer<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn read_json<T: DeserializeOwned>(
    mut reader: impl Read,
    length: Option<u64>,
    buffers: &JsonBuffers,
) -> serde_json::Result<T> {
    if let Some(size) = length.filter(|size| *size <= JSON_BUFFER_LIMIT)
        && let Some(_buffer) = buffers.try_acquire()
    {
        let mut bytes = vec![0; size as usize];
        reader
            .read_exact(&mut bytes)
            .map_err(serde_json::Error::io)?;
        if reader.read(&mut [0]).map_err(serde_json::Error::io)? != 0 {
            return Err(serde_json::Error::io(
                std::io::ErrorKind::InvalidData.into(),
            ));
        }
        serde_json::from_slice(&bytes)
    } else {
        serde_json::from_reader(BufReader::new(reader))
    }
}

pub fn invalid_response(provider: ProviderId) -> ProviderError {
    ProviderError::new(
        ErrorKind::InvalidResponse,
        crate::trf!(
            "provider.invalid-response",
            service = provider.display_name()
        ),
    )
}

pub fn check_cancelled(cancelled: &AtomicBool) -> Result<(), ProviderError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(ProviderError::new(
            ErrorKind::Cancelled,
            crate::tr!("provider.cancelled"),
        ));
    }
    Ok(())
}

pub fn wait(
    cancelled: &AtomicBool,
    duration: Duration,
    deadline: Instant,
) -> Result<(), ProviderError> {
    let end = deadline.min(Instant::now() + duration);
    loop {
        check_cancelled(cancelled)?;
        let now = Instant::now();
        if now >= deadline {
            return Err(ProviderError::new(
                ErrorKind::Expired,
                crate::tr!("provider.sign-in-timeout"),
            ));
        }
        if now >= end {
            return Ok(());
        }
        thread::sleep((end - now).min(Duration::from_millis(100)));
    }
}

pub fn random() -> Result<String, ProviderError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| {
        ProviderError::new(
            ErrorKind::Unavailable,
            crate::tr!("provider.sign-in-prepare-error"),
        )
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn field(value: &Value, name: &str) -> Option<String> {
    value[name]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub fn https_url(value: &str, host: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then(|| url.into())
}

pub fn artwork_url(provider: ProviderId, value: &str) -> Option<String> {
    let mut url = parse_artwork_url(value)?;
    url.set_fragment(None);
    if provider == ProviderId::YouTubeMusic && is_youtube_mix_art(&url) {
        return Some(url.into());
    }
    if provider == ProviderId::SoundCloud && url.host_str() == Some(SOUNDCLOUD_MIX_ART_HOST) {
        return is_soundcloud_mix_art(&url).then(|| url.into());
    }
    // The mix image uses a query to identify its artwork. CDN images use their path.
    url.set_query(None);
    artwork_source(provider, &url).then(|| url.into())
}

pub(crate) fn is_public_artwork_url(value: &str) -> bool {
    artwork_provider(value).is_some()
}

pub(crate) fn artwork_provider(value: &str) -> Option<ProviderId> {
    let url = parse_artwork_url(value)?;
    ProviderId::ALL
        .into_iter()
        .find(|&provider| artwork_source(provider, &url))
}

pub(crate) fn soundcloud_card_artwork(value: &str) -> Option<String> {
    const CDN: &str = "https://i1.sndcdn.com/";
    let (name, extension) = value.strip_prefix(CDN)?.rsplit_once("-large.")?;
    if !matches!(extension, "jpg" | "png")
        || name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    Some(format!("{CDN}{name}-t500x500.{extension}"))
}

fn artwork_source(provider: ProviderId, url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if url.fragment().is_some() {
        return false;
    }
    if provider == ProviderId::SoundCloud && host == SOUNDCLOUD_MIX_ART_HOST {
        return is_soundcloud_mix_art(url);
    }
    if url.query().is_some() {
        return provider == ProviderId::YouTubeMusic && is_youtube_mix_art(url);
    }
    match provider {
        ProviderId::Spotify => host.ends_with(".scdn.co") || host.ends_with(".spotifycdn.com"),
        ProviderId::YouTubeMusic => {
            matches!(
                host,
                "i.ytimg.com"
                    | "lh3.googleusercontent.com"
                    | "yt3.googleusercontent.com"
                    | "yt3.ggpht.com"
            ) || (host == "www.gstatic.com"
                && (url.path().starts_with("/youtube/media/ytm/images/pbg/")
                    || url.path().starts_with("/music/listening_review/")))
        }
        ProviderId::YandexMusic => matches!(host, "avatars.yandex.net" | "avatars.mds.yandex.net"),
        ProviderId::SoundCloud => host.ends_with(".sndcdn.com"),
        ProviderId::Jellyfin | ProviderId::OpenSubsonic => false,
    }
}

fn is_youtube_mix_art(url: &Url) -> bool {
    if url.host_str() != Some("music.youtube.com") || url.path() != "/image/mixart" {
        return false;
    }
    url.query()
        .and_then(|query| query.strip_prefix("r="))
        .is_some_and(|key| {
            !key.is_empty()
                && key.len() <= YOUTUBE_MIX_ART_QUERY_LIMIT
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

fn is_soundcloud_mix_art(url: &Url) -> bool {
    let Some(name) = url.path().strip_prefix("/labs-") else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".jpg") else {
        return false;
    };
    !stem.is_empty()
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && url
            .query()
            .and_then(|query| query.strip_prefix("q="))
            .is_some_and(|key| {
                !key.is_empty()
                    && key.len() <= SOUNDCLOUD_MIX_ART_QUERY_LIMIT
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            })
}

fn parse_artwork_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() != "/")
        .then_some(url)
}

pub fn artwork_from_images(provider: ProviderId, images: &Value) -> Option<String> {
    images
        .as_array()?
        .iter()
        .filter_map(|image| {
            let url = artwork_url(provider, image["url"].as_str()?)?;
            let distance = image["width"]
                .as_u64()
                .map_or(u64::MAX, |width| width.abs_diff(ARTWORK_WIDTH));
            Some((url, distance))
        })
        .min_by_key(|(_, distance)| *distance)
        .map(|(url, _)| url)
}

pub fn valid_token(token: &str, max: usize) -> bool {
    !token.is_empty()
        && token.len() <= max
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~+/=".contains(&byte))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, Write},
        net::TcpListener,
    };

    use super::*;
    use serde_json::json;

    #[test]
    fn provider_agent_reuses_a_connection_across_calls() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/catalog", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // Fail a second connection immediately instead of waiting for the client timeout.
            drop(listener);
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut connection = BufReader::new(stream);
            for _ in 0..2 {
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(connection.read_line(&mut headers).unwrap(), 0);
                }
                assert!(headers.starts_with("GET /catalog HTTP/1.1"));
                connection
                    .get_mut()
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                    .unwrap();
            }
        });
        for _ in 0..2 {
            let value: Value = decode(ProviderId::Jellyfin, agent().get(&url).call()).unwrap();
            assert_eq!(value, json!({}));
        }
        server.join().unwrap();
    }

    fn serve_once(
        listener: &TcpListener,
        request_line: &'static str,
        status: &'static str,
        retry_after: Option<&'static str>,
        body: &'static str,
    ) -> thread::JoinHandle<()> {
        let listener = listener.try_clone().unwrap();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut connection = BufReader::new(stream);
            let mut line = String::new();
            connection.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), request_line);
            let mut length = 0;
            loop {
                line.clear();
                assert_ne!(connection.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            connection.read_exact(&mut vec![0; length]).unwrap();
            let connection = connection.get_mut();
            write!(
                connection,
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n",
                body.len()
            )
            .unwrap();
            if let Some(delay) = retry_after {
                write!(connection, "Retry-After: {delay}\r\n").unwrap();
            }
            write!(connection, "\r\n{body}").unwrap();
        })
    }

    #[test]
    fn jellyfin_cooldown_blocks_a_second_wire_request_without_replaying_login() {
        use crate::providers::{Credentials, jellyfin};

        let limited = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let healthy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let limited_url = format!("http://{}", limited.local_addr().unwrap());
        let healthy_url = format!("http://{}", healthy.local_addr().unwrap());
        let first = serve_once(
            &limited,
            "POST /Users/AuthenticateByName HTTP/1.1",
            "429 Too Many Requests",
            Some("90"),
            "{}",
        );
        let error = jellyfin::sign_in(&limited_url, "fixture", "fixture")
            .err()
            .unwrap();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("HTTP 429"));
        assert!(error.message.contains("2 мин."));
        first.join().unwrap();

        let credentials = |server: String| Credentials::Jellyfin {
            server,
            device: "fixture".into(),
            access_token: "fixture".into(),
        };
        let blocked = jellyfin::restore(&mut credentials(limited_url), &AtomicBool::new(false))
            .err()
            .unwrap();
        assert_eq!(blocked, error);
        limited.set_nonblocking(true).unwrap();
        assert_eq!(
            limited.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );

        let second = serve_once(
            &healthy,
            "GET /Users/Me HTTP/1.1",
            "200 OK",
            None,
            r#"{"Id":"8ed05ea26d2b495cbec7c81244f2dc7d","Name":"Listener"}"#,
        );
        let session =
            jellyfin::restore(&mut credentials(healthy_url), &AtomicBool::new(false)).unwrap();
        assert_eq!(session.profile.name, "Listener");
        second.join().unwrap();
    }

    #[test]
    fn cooldown_recovers_after_retry_after_and_does_not_infer_it_from_plain_503() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/catalog", listener.local_addr().unwrap());
        let read = || decode::<Value>(ProviderId::YandexMusic, agent().get(&url).call());
        let first = serve_once(
            &listener,
            "GET /catalog HTTP/1.1",
            "503 Service Unavailable",
            None,
            "{}",
        );
        let unavailable = read().unwrap_err();
        assert_eq!(unavailable.kind, ErrorKind::Network);
        assert!(!unavailable.message.contains("Повторите через"));
        first.join().unwrap();

        let second = serve_once(
            &listener,
            "GET /catalog HTTP/1.1",
            "503 Service Unavailable",
            Some("0"),
            "{}",
        );
        let limited = read().unwrap_err();
        assert!(limited.message.contains("HTTP 503"));
        assert!(limited.message.contains("1 с"));
        second.join().unwrap();
        assert_eq!(read().unwrap_err(), limited);

        thread::sleep(Duration::from_secs(1));
        let third = serve_once(&listener, "GET /catalog HTTP/1.1", "200 OK", None, "{}");
        assert_eq!(read().unwrap(), json!({}));
        third.join().unwrap();
    }

    #[test]
    fn diagnostics_distinguish_http_response_cooldown_and_cancellation() {
        use crate::telemetry::diagnostics;

        let _test = diagnostics::tests::DIAGNOSTICS_TEST.lock().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!(
            "http://{}/tracks/private-track?q=private-search",
            listener.local_addr().unwrap()
        );
        let first = serve_once(
            &listener,
            "GET /tracks/private-track?q=private-search HTTP/1.1",
            "429 Too Many Requests",
            Some("83"),
            "{}",
        );
        diagnostics::start();
        let action = diagnostics::Action::page(ProviderId::YandexMusic, "album").unwrap();
        let cancelled = AtomicBool::new(false);
        let read = || {
            request(
                ProviderId::YandexMusic,
                Some(&cancelled),
                Idempotency::Idempotent,
                || {
                    agent()
                        .get(&url)
                        .header("Authorization", "Bearer private-token")
                        .call()
                },
            )
        };
        diagnostics::with_action(Some(action), || {
            assert_eq!(read().unwrap().status(), 429);
            first.join().unwrap();
            assert!(read().is_err());
            cancelled.store(true, Ordering::Relaxed);
            assert_eq!(read().unwrap_err().kind, ErrorKind::Cancelled);
        });
        diagnostics::stop();
        let report = diagnostics::report().unwrap();
        diagnostics::clear();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let report = std::str::from_utf8(&report).unwrap();
        assert!(!report.contains("private-"));
        let report: Value = serde_json::from_str(report).unwrap();
        let events: Vec<_> = report["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["action_id"] == action.id())
            .collect();
        assert_eq!(
            events
                .iter()
                .filter(|event| event["kind"] == "http_response")
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event["kind"] == "cooldown")
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event["kind"] == "operation")
                .count(),
            3
        );
        assert!(
            events
                .iter()
                .any(|event| event["retry_after_us"] == 83_000_000)
        );
        assert!(events.iter().any(|event| event["error"] == "cancelled"));
        assert_eq!(events[0]["correlation_id"], events[1]["correlation_id"]);
    }

    #[test]
    fn full_json_buffer_budget_preserves_streaming_results() {
        let buffers = JsonBuffers(AtomicUsize::new(0));
        let input = br#"{"catalog":[1,2,3]}"#;
        let size = input.len() as u64;
        let buffered = read_json::<Value>(&input[..], Some(size), &buffers).unwrap();
        let mut held = (0..MAX_JSON_BUFFERS)
            .map(|_| buffers.try_acquire().unwrap())
            .collect::<Vec<_>>();
        assert!(buffers.try_acquire().is_none());
        let streaming = read_json::<Value>(&input[..], Some(size), &buffers).unwrap();
        assert_eq!(streaming, buffered);
        drop(held.pop());
        assert!(buffers.try_acquire().is_some());
        assert!(read_json::<Value>(&input[..], Some(size - 1), &buffers).is_err());
    }

    #[test]
    fn retry_after_preserves_long_deadlines_for_supported_errors() {
        use ureq::http::{HeaderMap, StatusCode, header::RETRY_AFTER};

        let now = SystemTime::now();
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "7200".parse().unwrap());
        for status in [
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::REQUEST_TIMEOUT,
        ] {
            assert_eq!(
                retry_delay(status, &headers, now),
                Some(Duration::from_secs(7200))
            );
        }
        headers.insert(RETRY_AFTER, "99999999999999999999999999".parse().unwrap());
        assert_eq!(
            retry_delay(StatusCode::TOO_MANY_REQUESTS, &headers, now),
            Some(Duration::from_secs(u64::MAX))
        );
        let empty = HeaderMap::new();
        assert_eq!(
            retry_delay(StatusCode::INTERNAL_SERVER_ERROR, &empty, now),
            None
        );
        assert_eq!(
            retry_delay(StatusCode::TOO_MANY_REQUESTS, &empty, now),
            Some(DEFAULT_DELAY)
        );
    }

    #[test]
    fn soundcloud_enlarges_static_card_thumbnails_only() {
        for extension in ["jpg", "png"] {
            let thumbnail = format!("https://i1.sndcdn.com/artworks-abc-large.{extension}");
            let larger = format!("https://i1.sndcdn.com/artworks-abc-t500x500.{extension}");
            assert_eq!(
                soundcloud_card_artwork(&thumbnail).as_deref(),
                Some(larger.as_str())
            );
            assert!(is_public_artwork_url(&larger));
            assert!(soundcloud_card_artwork(&larger).is_none());
        }
        for url in [
            "https://al.sndcdn.com/labs-abcd1234-0-t500x500.jpg?q=YWJj",
            "https://i1.sndcdn.com/artworks-abc-original.jpg",
            "https://i1.sndcdn.com/artworks-abc-large.jpg?size=10",
            "https://i1.sndcdn.com/unknown/path-large.jpg",
            "https://i1.sndcdn.com.example.org/artworks-abc-large.jpg",
        ] {
            assert!(soundcloud_card_artwork(url).is_none(), "{url}");
        }
    }

    #[test]
    fn soundcloud_mix_art_keeps_only_the_cdn_image_directive() {
        const MIX: &str = "https://al.sndcdn.com/labs-abcd1234-0-t500x500.jpg?q=YWJj";
        let provider = ProviderId::SoundCloud;
        assert_eq!(
            artwork_url(provider, &format!("{MIX}#section")).as_deref(),
            Some(MIX)
        );
        assert!(is_public_artwork_url(MIX));
        for invalid in [
            "https://al.sndcdn.com/labs-abcd1234-0-t500x500.jpg",
            "https://al.sndcdn.com/labs-abcd1234-0-t500x500.jpg?q=YWJj&other=value",
            "https://al.sndcdn.com/profile.jpg?q=YWJj",
            "https://al.sndcdn.com/labs-test/image.jpg?q=YWJj",
            "https://al.sndcdn.com.example.org/labs-abcd1234-0-t500x500.jpg?q=YWJj",
        ] {
            assert!(artwork_url(provider, invalid).is_none(), "{invalid}");
            assert!(!is_public_artwork_url(invalid), "{invalid}");
        }
    }

    #[test]
    fn artwork_keeps_only_public_cdn_addresses() {
        const COVER: &str = "https://i.scdn.co/image/cover";
        let provider = ProviderId::Spotify;
        let images = json!([
            {"url": "https://i.scdn.co/image/big", "width": 640},
            {"url": "https://i.scdn.co/image/cover?access_token=test#private", "width": 300},
            {"url": "https://i.scdn.co.example.com/image/wrong-host", "width": 320},
        ]);
        assert_eq!(
            artwork_from_images(provider, &images).as_deref(),
            Some(COVER)
        );
        assert!(is_public_artwork_url(COVER));
        assert!(!is_public_artwork_url(
            "https://i.scdn.co/image/cover?access_token=test"
        ));
        assert!(!is_public_artwork_url(
            "https://user:pass@i.scdn.co/image/cover"
        ));
        assert!(!is_public_artwork_url("http://i.scdn.co/image/cover"));
        assert!(artwork_url(ProviderId::Jellyfin, COVER).is_none());
    }

    #[test]
    fn youtube_mix_and_playlist_images_keep_only_their_required_parts() {
        const MIX: &str = "https://music.youtube.com/image/mixart?r=cover-_01";
        const LIKED: &str =
            "https://www.gstatic.com/youtube/media/ytm/images/pbg/liked-songs-delhi-192.png";
        const RECAP: &str = "https://www.gstatic.com/music/listening_review/recap.png";
        let provider = ProviderId::YouTubeMusic;
        for cover in [MIX, LIKED, RECAP] {
            assert_eq!(artwork_url(provider, cover).as_deref(), Some(cover));
            assert!(is_public_artwork_url(cover));
            assert_eq!(artwork_provider(cover), Some(provider));
        }
        assert_eq!(
            artwork_url(provider, &format!("{LIKED}?tracking=sample#example")).as_deref(),
            Some(LIKED),
        );
        for unsupported in [
            "https://music.youtube.com/image/mixart",
            "https://music.youtube.com/image/mixart?r=",
            "https://music.youtube.com/image/mixart?r=cover&r=another",
            "https://music.youtube.com/image/mixart?r=cover&session=example",
            "https://music.youtube.com/image/mixart?r=https%3A%2F%2Fexample.com",
            "https://music.youtube.com/image/mixart/other?r=cover",
            "https://music.youtube.com/api/mixart?r=cover",
            "https://music.youtube.com.example.com/image/mixart?r=cover",
            "https://www.gstatic.com/not-music/cover.png",
        ] {
            assert!(
                artwork_url(provider, unsupported).is_none(),
                "{unsupported}"
            );
            assert!(!is_public_artwork_url(unsupported), "{unsupported}");
        }
    }
}
