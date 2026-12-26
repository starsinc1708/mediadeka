mod network;

use std::{
    io::{BufReader, Read},
    ops::ControlFlow,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;
use ureq::{Agent, Body, http::Response};
use url::Url;

use super::{PublicLink, public_link};
use crate::{providers::retry_delay, telemetry};

const BODY_LIMIT: u64 = 8 * 1024 * 1024;
const RETRY_DELAY: Duration = Duration::from_secs(60);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_PUBLIC_REDIRECTS: usize = 2;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::music) enum LookupError {
    Missing,
    Unsupported,
    Temporary(Duration),
    Cancelled,
}

pub(super) type Result<T> = std::result::Result<T, LookupError>;

pub(super) fn client() -> Agent {
    static CLIENT: OnceLock<Agent> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let proxy = network::https_proxy();
            let invalid_proxy = proxy.is_err();
            Agent::config_builder()
                .https_only(true)
                .proxy(proxy.ok().flatten())
                .tls_config(network::tls())
                .timeout_connect(Some(Duration::from_secs(12)))
                .timeout_global(Some(Duration::from_secs(15)))
                .max_redirects(0)
                .max_redirects_will_error(false)
                .http_status_as_error(false)
                .middleware(
                    |req: ureq::http::Request<ureq::SendBody<'_>>,
                     next: ureq::middleware::MiddlewareNext<'_>| {
                        crate::providers::http_cooldown_for(
                            req,
                            next,
                            Some(crate::telemetry::diagnostics::caller(
                                "third_party",
                                "ureq_metadata",
                                "public_metadata",
                            )),
                        )
                    },
                )
                .middleware(
                    move |req: ureq::http::Request<ureq::SendBody<'_>>,
                          next: ureq::middleware::MiddlewareNext<'_>| {
                        if invalid_proxy {
                            Err(ureq::Error::InvalidProxyUrl)
                        } else {
                            next.handle(req)
                        }
                    },
                )
                .build()
                .new_agent()
        })
        .clone()
}

pub(super) fn json(agent: &Agent, url: &str, cancelled: &AtomicBool) -> Result<Value> {
    with_public_budget(cancelled, || {
        let mut response = checked(get(agent, url, "application/json", cancelled)?)?;
        let reader = body(&mut response);
        serde_json::from_reader(BufReader::new(reader))
            .map_err(|_| LookupError::Temporary(RETRY_DELAY))
    })
}

pub(super) enum MusicBrainzDocument {
    Json(Value),
    AccessDenied,
}

pub(super) fn musicbrainz_json(
    agent: &Agent,
    url: &Url,
    user_agent: &str,
    cancelled: &AtomicBool,
) -> Result<MusicBrainzDocument> {
    if url.scheme() != "https"
        || url.host_str() != Some("musicbrainz.org")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LookupError::Unsupported);
    }
    let response = get_as(
        agent,
        url.as_str(),
        "application/json",
        user_agent,
        cancelled,
    )?;
    let document = musicbrainz_document(response)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    Ok(document)
}

fn musicbrainz_document(response: Response<Body>) -> Result<MusicBrainzDocument> {
    let mut response = match response.status().as_u16() {
        200 => response,
        403 => return Ok(MusicBrainzDocument::AccessDenied),
        404 => return Err(LookupError::Missing),
        408 | 425 | 429 | 500..=599 => checked(response)?,
        _ => return Err(LookupError::Unsupported),
    };
    serde_json::from_reader(BufReader::new(body(&mut response)))
        .map(MusicBrainzDocument::Json)
        .map_err(|_| LookupError::Temporary(RETRY_DELAY))
}

pub(super) fn html<T>(
    agent: &Agent,
    link: &PublicLink,
    cancelled: &AtomicBool,
    parse: impl FnOnce(&str) -> Result<T>,
) -> Result<T> {
    let url = Url::parse(&link.url).map_err(|_| LookupError::Unsupported)?;
    let mut request = (url, parse);
    for _ in 0..=MAX_PUBLIC_REDIRECTS {
        let (url, parse) = request;
        match with_public_budget(cancelled, || {
            let response = get(agent, url.as_str(), "text/html", cancelled)?;
            if response.status().is_redirection() {
                let next = response
                    .headers()
                    .get("Location")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|location| checked_redirect(&url, location, link))
                    .ok_or(LookupError::Missing)?;
                return Ok(ControlFlow::Continue((next, parse)));
            }
            let mut response = checked(response)?;
            let mut text = String::new();
            body(&mut response)
                .read_to_string(&mut text)
                .map_err(|_| LookupError::Temporary(RETRY_DELAY))?;
            Ok(ControlFlow::Break(parse(&text)?))
        })? {
            ControlFlow::Continue(next) => request = next,
            ControlFlow::Break(value) => return Ok(value),
        }
    }
    Err(LookupError::Missing)
}

pub(super) fn with_public_budget<T>(
    cancelled: &AtomicBool,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    crate::providers::with_service_budget(
        crate::providers::Service::PublicLinks,
        Some(cancelled),
        work,
    )
    .map_err(lookup_error)?
}

fn lookup_error(error: crate::providers::ProviderError) -> LookupError {
    if error.kind == crate::providers::ErrorKind::Cancelled {
        LookupError::Cancelled
    } else {
        LookupError::Temporary(RETRY_DELAY)
    }
}

fn checked_redirect(from: &Url, location: &str, link: &PublicLink) -> Option<Url> {
    let destination = from.join(location).ok()?;
    let same_storefront = link.platform != "apple-music"
        || from.path_segments()?.next()? == destination.path_segments()?.next()?;
    (from.origin() == destination.origin()
        && same_storefront
        && public_link(destination.as_str()).is_some_and(|target| link.same_address(&target)))
    .then_some(destination)
}

fn body(response: &mut Response<Body>) -> impl Read + '_ {
    telemetry::api_body(response.body_mut().with_config().limit(BODY_LIMIT).reader())
}

fn get(agent: &Agent, url: &str, accept: &str, cancelled: &AtomicBool) -> Result<Response<Body>> {
    get_as(
        agent,
        url,
        accept,
        concat!("Mediadeka/", env!("CARGO_PKG_VERSION")),
        cancelled,
    )
}

fn get_as(
    agent: &Agent,
    url: &str,
    accept: &str,
    user_agent: &str,
    cancelled: &AtomicBool,
) -> Result<Response<Body>> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    let parsed = Url::parse(url).map_err(|_| LookupError::Unsupported)?;
    let host = parsed.host_str().ok_or(LookupError::Unsupported)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let response = crate::providers::catalog_get(host, cancelled, deadline, || {
        agent
            .get(url)
            .header("Accept", accept)
            .header("User-Agent", user_agent)
            .config()
            .timeout_global(Some(
                deadline
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1)),
            ))
            .build()
            .call()
    })
    .map_err(lookup_error)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    #[cfg(test)]
    if matches!(response.status().as_u16(), 429 | 503) {
        eprintln!(
            "Public music metadata HTTP {} [{}]",
            response.status().as_u16(),
            Url::parse(url)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default()
        );
    }
    Ok(response)
}

fn checked(response: Response<Body>) -> Result<Response<Body>> {
    if response.status().is_success() {
        return Ok(response);
    }
    match response.status().as_u16() {
        400 | 401 | 403 | 405 | 415 | 422 => Err(LookupError::Unsupported),
        429 | 503 => Err(LookupError::Temporary(
            retry_delay(response.status(), response.headers(), SystemTime::now())
                .unwrap_or(RETRY_DELAY)
                .clamp(Duration::from_secs(1), MAX_RETRY_DELAY),
        )),
        408 | 425 | 500..=599 => Err(LookupError::Temporary(RETRY_DELAY)),
        _ => Err(LookupError::Missing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_catalog_is_not_a_missing_record_and_retry_after_survives_dispatch() {
        let stop = AtomicBool::new(false);
        for (status, expected) in [
            (401u16, LookupError::Unsupported),
            (429, LookupError::Temporary(Duration::from_secs(91))),
            (503, LookupError::Temporary(Duration::from_secs(91))),
        ] {
            let mut attempts = 0;
            let response = crate::providers::catalog_get(
                "api.deezer.com",
                &stop,
                Instant::now() + Duration::from_secs(3),
                || {
                    attempts += 1;
                    Ok(Response::builder()
                        .status(status)
                        .header("Retry-After", "91")
                        .body(Body::builder().data(Vec::new()))
                        .unwrap())
                },
            )
            .unwrap();
            assert_eq!(checked(response).err(), Some(expected));
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn musicbrainz_distinguishes_denial_missing_and_throttling() {
        let reply = |status: u16| {
            Response::builder()
                .status(status)
                .header("Retry-After", "90")
                .body(Body::builder().data(Vec::new()))
                .unwrap()
        };
        assert!(matches!(
            musicbrainz_document(reply(403)),
            Ok(MusicBrainzDocument::AccessDenied)
        ));
        assert!(matches!(
            musicbrainz_document(reply(404)),
            Err(LookupError::Missing)
        ));
        assert!(
            matches!(musicbrainz_document(reply(503)), Err(LookupError::Temporary(d)) if d == Duration::from_secs(90))
        );
    }

    #[test]
    fn catalog_redirects_must_keep_the_same_recording_and_storefront() {
        let link = public_link("https://music.apple.com/us/album/12?i=34").unwrap();
        let url = Url::parse(&link.url).unwrap();
        assert!(checked_redirect(&url, "/us/album/slug/12?i=34", &link).is_some());
        assert!(checked_redirect(&url, "/us/album/slug/12?i=56", &link).is_none());
        assert!(checked_redirect(&url, "/gb/album/slug/12?i=34", &link).is_none());
        assert!(checked_redirect(&url, "https://evil.invalid/us/album/12?i=34", &link).is_none());
    }
}
