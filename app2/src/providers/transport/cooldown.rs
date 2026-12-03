use std::{
    collections::HashMap,
    fmt,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use ureq::{
    Body, SendBody,
    http::{HeaderMap, Request, Response, StatusCode, Uri, header::RETRY_AFTER, uri::Scheme},
    middleware::MiddlewareNext,
};

use crate::telemetry;

pub(in crate::providers) const DEFAULT_DELAY: Duration = Duration::from_secs(30);
const MIN_DELAY: Duration = Duration::from_secs(1);
const MAX_DELAY: Duration = Duration::from_secs(60 * 60);

static COOLDOWNS: LazyLock<Mutex<HashMap<Origin, Limit>>> = LazyLock::new(Mutex::default);

#[derive(Eq, Hash, PartialEq)]
struct Origin(Scheme, String, u16);

impl Origin {
    fn from_uri(uri: &Uri) -> Option<Self> {
        let scheme = uri.scheme()?.clone();
        let port = uri
            .port_u16()
            .unwrap_or(if scheme == Scheme::HTTPS { 443 } else { 80 });
        Some(Self(scheme, uri.host()?.to_ascii_lowercase(), port))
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
        self.delay.saturating_sub(self.observed.elapsed())
    }

    pub(super) fn rate_limit_deadline(self) -> Option<Instant> {
        (self.status == StatusCode::TOO_MANY_REQUESTS).then_some(self.observed + self.delay)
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

pub(crate) fn http_cooldown(
    request: Request<SendBody>,
    next: MiddlewareNext<'_>,
) -> Result<Response<Body>, ureq::Error> {
    let Some(origin) = Origin::from_uri(request.uri()) else {
        return next.handle(request);
    };
    if let Some(limit) = COOLDOWNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&origin)
        .filter(|limit| !limit.remaining().is_zero())
    {
        telemetry::cooldown_blocked();
        return Err(ureq::Error::Other(Box::new(*limit)));
    }
    let mut response = next.handle(request)?;
    if let Some(limit) = Limit::from_response(&response) {
        telemetry::rate_limited();
        let mut active = COOLDOWNS.lock().unwrap_or_else(PoisonError::into_inner);
        active.retain(|_, limit| !limit.remaining().is_zero());
        let current = active.entry(origin).or_insert(limit);
        if limit.remaining() > current.remaining() {
            *current = limit;
        }
        response.extensions_mut().insert(limit);
    }
    Ok(response)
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
    let delay = headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| parse_retry_after(value, now));
    if status == StatusCode::TOO_MANY_REQUESTS {
        Some(delay.unwrap_or(DEFAULT_DELAY).min(MAX_DELAY))
    } else {
        delay.map(|delay| delay.min(MAX_DELAY))
    }
}

fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let delay = if value.bytes().all(|byte| byte.is_ascii_digit()) {
        Duration::from_secs(value.parse().ok()?)
    } else {
        httpdate::parse_http_date(value)
            .ok()?
            .duration_since(now)
            .unwrap_or_default()
    };
    Some(delay.max(MIN_DELAY))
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
