use std::{
    collections::HashMap,
    fmt,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use sha2::{Digest, Sha256};
use ureq::{
    Body, SendBody,
    http::{HeaderMap, Request, Response, StatusCode, Uri, header::RETRY_AFTER},
    middleware::MiddlewareNext,
};

use crate::telemetry;

pub(in crate::providers) const DEFAULT_DELAY: Duration = Duration::from_secs(30);
const MIN_DELAY: Duration = Duration::from_secs(1);
const MAX_ORIGINS: usize = 256;
const OVERFLOW_BUCKETS: usize = 64;

static COOLDOWNS: LazyLock<Mutex<Cooldowns>> = LazyLock::new(|| Mutex::new(Cooldowns::new()));

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Origin([u8; 32]);

impl Origin {
    fn from_uri(uri: &Uri) -> Option<Self> {
        let secure = match uri.scheme_str()? {
            "http" => false,
            "https" => true,
            _ => return None,
        };
        let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let mut digest = Sha256::new();
        digest.update([u8::from(secure)]);
        digest.update(port.to_be_bytes());
        for byte in uri.host()?.bytes() {
            digest.update([byte.to_ascii_lowercase()]);
        }
        Some(Self(digest.finalize().into()))
    }

    fn bucket(self) -> usize {
        usize::from(self.0[0]) % OVERFLOW_BUCKETS
    }
}

struct Cooldowns {
    origins: HashMap<Origin, Limit>,
    overflow: [Option<Limit>; OVERFLOW_BUCKETS],
}

impl Cooldowns {
    fn new() -> Self {
        Self {
            origins: HashMap::new(),
            overflow: [None; OVERFLOW_BUCKETS],
        }
    }

    fn active(&self, origin: Origin, now: Instant) -> Option<Limit> {
        self.origins
            .get(&origin)
            .copied()
            .filter(|limit| !limit.remaining_at(now).is_zero())
            .or_else(|| {
                self.overflow[origin.bucket()].filter(|limit| !limit.remaining_at(now).is_zero())
            })
    }

    fn observe(&mut self, origin: Origin, limit: Limit, now: Instant) {
        self.origins
            .retain(|_, entry| !entry.remaining_at(now).is_zero());
        let remaining = limit.remaining_at(now);
        if let Some(current) = self.origins.get_mut(&origin) {
            if remaining > current.remaining_at(now) {
                *current = limit;
            }
            return;
        }
        let bucket = &mut self.overflow[origin.bucket()];
        let in_overflow = bucket.is_some_and(|current| !current.remaining_at(now).is_zero());
        if !in_overflow && self.origins.len() < MAX_ORIGINS {
            self.origins.insert(origin, limit);
        } else if bucket.is_none_or(|current| remaining > current.remaining_at(now)) {
            *bucket = Some(limit);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    status: StatusCode,
    observed: Instant,
    delay: Duration,
}

impl Limit {
    fn from_response(response: &Response<Body>) -> Option<Self> {
        let status = response.status();
        let delay = retry_delay(status, response.headers(), SystemTime::now())?;
        Some(Self {
            status,
            observed: Instant::now(),
            delay,
        })
    }

    pub(super) fn remaining(self) -> Duration {
        self.remaining_at(Instant::now())
    }

    fn remaining_at(self, now: Instant) -> Duration {
        self.delay
            .saturating_sub(now.saturating_duration_since(self.observed))
    }

    pub(super) fn rate_limit_deadline(self) -> Option<Instant> {
        if self.status == StatusCode::TOO_MANY_REQUESTS {
            self.observed.checked_add(self.delay)
        } else {
            None
        }
    }
}

pub(crate) fn limit_from_error(error: &ureq::Error) -> Option<Limit> {
    let ureq::Error::Other(error) = error else {
        return None;
    };
    error.downcast_ref::<Limit>().copied()
}

impl fmt::Display for Limit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&crate::trf!(
            "provider.http-retry-after",
            status = self.status.as_u16(),
            delay = display_delay(self.remaining())
        ))
    }
}

impl std::error::Error for Limit {}

pub(in crate::providers) fn restore_rate_limit(uri: &Uri, delay: Duration) {
    let Some(origin) = Origin::from_uri(uri) else {
        return;
    };
    let now = Instant::now();
    COOLDOWNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .observe(
            origin,
            Limit {
                observed: now,
                delay,
                status: StatusCode::TOO_MANY_REQUESTS,
            },
            now,
        );
}

pub(in crate::providers) fn rate_limit_remaining(uri: &Uri) -> Option<Duration> {
    let origin = Origin::from_uri(uri)?;
    let limit = COOLDOWNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active(origin, Instant::now())?;
    (limit.status == StatusCode::TOO_MANY_REQUESTS).then(|| limit.remaining())
}

pub(crate) fn http_cooldown(
    request: Request<SendBody>,
    next: MiddlewareNext<'_>,
) -> Result<Response<Body>, ureq::Error> {
    http_cooldown_for(request, next, None)
}

pub(crate) fn http_cooldown_for(
    request: Request<SendBody>,
    next: MiddlewareNext<'_>,
    caller: Option<telemetry::diagnostics::Endpoint>,
) -> Result<Response<Body>, ureq::Error> {
    let trace = telemetry::diagnostics::Trace::request(request.uri(), request.headers(), caller);
    let Some(origin) = Origin::from_uri(request.uri()) else {
        return next.handle(request);
    };
    if let Some(limit) = COOLDOWNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active(origin, Instant::now())
    {
        telemetry::cooldown_blocked();
        if let Some(trace) = trace {
            trace.cooldown(limit.status.as_u16(), limit.remaining(), false);
        }
        return Err(ureq::Error::Other(Box::new(limit)));
    }
    let mut result = next.handle(request);
    if let Ok(response) = &mut result
        && let Some(limit) = Limit::from_response(response)
    {
        telemetry::rate_limited();
        COOLDOWNS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(origin, limit, Instant::now());
        response.extensions_mut().insert(limit);
    }
    telemetry::diagnostics::observed(trace, &mut result);
    result
}

pub(crate) fn retry_delay(
    status: StatusCode,
    headers: &HeaderMap,
    now: SystemTime,
) -> Option<Duration> {
    if !matches!(
        status,
        StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_EARLY
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::INTERNAL_SERVER_ERROR
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    ) {
        return None;
    }
    let delay = header_retry_after(headers, now).map(|delay| delay.max(MIN_DELAY));
    if status == StatusCode::TOO_MANY_REQUESTS {
        Some(delay.unwrap_or(DEFAULT_DELAY))
    } else {
        delay
    }
}

pub(crate) fn header_retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()
        .and_then(|value| parse_retry_after(value, now))
}

fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let delay = if value.bytes().all(|byte| byte.is_ascii_digit()) {
        Duration::from_secs(value.parse().unwrap_or(u64::MAX))
    } else {
        httpdate::parse_http_date(value)
            .ok()?
            .duration_since(now)
            .unwrap_or_default()
    };
    Some(delay)
}

pub(in crate::providers) fn display_delay(duration: Duration) -> String {
    let seconds = duration
        .as_secs()
        .saturating_add(u64::from(duration.subsec_nanos() != 0));
    match seconds {
        0..60 => crate::trf!("provider.delay.seconds", seconds),
        60..3600 => crate::trf!("provider.delay.minutes", minutes = seconds.div_ceil(60)),
        3600..86400 => crate::trf!("provider.delay.hours", hours = seconds.div_ceil(3600)),
        _ => crate::trf!("provider.delay.days", days = seconds.div_ceil(86400)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(slot: usize) -> Origin {
        let mut bytes = [0; 32];
        bytes[..4].copy_from_slice(&(slot as u32).to_le_bytes());
        Origin(bytes)
    }

    fn limit(observed: Instant, seconds: u64) -> Limit {
        Limit {
            status: StatusCode::TOO_MANY_REQUESTS,
            observed,
            delay: Duration::from_secs(seconds),
        }
    }

    #[test]
    fn bounds_keys_without_releasing_an_active_overflow_deadline() {
        let start = Instant::now();
        let mut cooldowns = Cooldowns::new();
        for index in 0..MAX_ORIGINS {
            cooldowns.observe(origin(index), limit(start, 5), start);
        }
        let first = origin(MAX_ORIGINS);
        let same_bucket = origin(MAX_ORIGINS + OVERFLOW_BUCKETS);
        cooldowns.observe(first, limit(start, 30), start);
        cooldowns.observe(same_bucket, limit(start, 50), start);
        cooldowns.observe(first, limit(start, 20), start);
        assert_eq!(cooldowns.origins.len(), MAX_ORIGINS);
        assert_eq!(
            cooldowns.active(first, start).unwrap().delay,
            Duration::from_secs(50)
        );
        assert_eq!(
            cooldowns.active(origin(0), start).unwrap().delay,
            Duration::from_secs(5)
        );

        let later = start + Duration::from_secs(6);
        cooldowns.observe(first, limit(later, 10), later);
        assert!(!cooldowns.origins.contains_key(&first));
        assert_eq!(
            cooldowns.active(first, later).unwrap().remaining_at(later),
            Duration::from_secs(44)
        );
        assert!(
            cooldowns
                .active(first, start + Duration::from_secs(50))
                .is_none()
        );
        cooldowns.observe(
            first,
            limit(start + Duration::from_secs(51), 5),
            start + Duration::from_secs(51),
        );
        assert!(cooldowns.origins.contains_key(&first));
    }

    #[test]
    fn fingerprints_the_http_origin_with_default_ports_and_ascii_host_case() {
        let key = |uri: &str| Origin::from_uri(&uri.parse().unwrap()).unwrap();
        assert!(key("https://Example.test/path") == key("https://example.test:443/other"));
        assert!(key("https://example.test") != key("https://example.test:81"));
        assert!(key("http://example.test:443") != key("https://example.test:443"));
        assert_eq!(std::mem::size_of::<Origin>(), 32);
    }

    #[test]
    fn a_deadline_beyond_the_platform_instant_range_stays_active() {
        let start = Instant::now();
        let limit = limit(start, u64::MAX);
        assert!(limit.rate_limit_deadline().is_none());
        assert!(
            !limit
                .remaining_at(start + Duration::from_secs(7200))
                .is_zero()
        );
    }
}
