use std::{
    io::BufReader,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;
use ureq::http::HeaderValue;
use url::Url;

use crate::{
    music::independent::{CatalogError, CatalogResult},
    providers::{self, Service},
};

const MIN_INTERVAL: Duration = Duration::from_millis(2200);
const BACKOFF: Duration = Duration::from_secs(60);
static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);
const UA: &str = concat!(
    "Mediadeka/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/starsinc1708/mediadeka)"
);

pub(super) fn token() -> Option<String> {
    std::env::var("MEDIADEKA_DISCOGS_TOKEN")
        .ok()
        .filter(|token| {
            !token.is_empty()
                && token.len() <= 256
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

pub(super) fn json(url: &Url, token: Option<&str>, stop: &AtomicBool) -> CatalogResult<Value> {
    if url.origin().ascii_serialization() != super::ORIGIN
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(CatalogError::Unavailable);
    }
    let agent = super::super::http::client();
    providers::with_service_budget(Service::PublicLinks, Some(stop), || {
        pace(stop)?;
        let mut req = agent
            .get(url.as_str())
            .header("User-Agent", UA)
            .header("Accept", "application/json");
        if let Some(token) = token {
            let mut auth = HeaderValue::try_from(format!("Discogs token={token}"))
                .map_err(|_| CatalogError::CredentialRequired)?;
            auth.set_sensitive(true);
            req = req.header("Authorization", auth);
        }
        let mut response = req.call().map_err(|_| CatalogError::Temporary(BACKOFF))?;
        if stop.load(Ordering::Relaxed) {
            return Err(CatalogError::Cancelled);
        }
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(CatalogError::CredentialRequired),
            404 => return Err(CatalogError::Missing),
            408 | 425 | 429 | 500..=599 => {
                let retry = providers::retry_delay(
                    response.status(),
                    response.headers(),
                    SystemTime::now(),
                )
                .unwrap_or(BACKOFF);
                return Err(CatalogError::Temporary(retry));
            }
            _ => return Err(CatalogError::Unavailable),
        }
        let body = crate::telemetry::api_body(
            response
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .reader(),
        );
        let data =
            serde_json::from_reader(BufReader::new(body)).map_err(|_| CatalogError::Unavailable)?;
        if stop.load(Ordering::Relaxed) {
            Err(CatalogError::Cancelled)
        } else {
            Ok(data)
        }
    })
    .map_err(|_| {
        if stop.load(Ordering::Relaxed) {
            CatalogError::Cancelled
        } else {
            CatalogError::Temporary(BACKOFF)
        }
    })?
}

fn pace(stop: &AtomicBool) -> CatalogResult<()> {
    let deadline = Instant::now() + MIN_INTERVAL * 2;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(CatalogError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(CatalogError::Temporary(MIN_INTERVAL));
        }
        let wait = {
            let mut last = LAST_REQUEST
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let remaining = last.map_or(Duration::ZERO, |start| {
                MIN_INTERVAL.saturating_sub(now.saturating_duration_since(start))
            });
            if remaining.is_zero() {
                *last = Some(now);
                return Ok(());
            }
            remaining
        };
        thread::sleep(wait.min(Duration::from_millis(50)));
    }
}
