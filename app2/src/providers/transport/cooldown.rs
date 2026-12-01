use std::{
    collections::HashMap,
    fmt,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use ureq::{
    Body, SendBody,
    http::{Request, Response, StatusCode, Uri, header::RETRY_AFTER, uri::Scheme},
    middleware::{Middleware, MiddlewareNext},
};

pub(in crate::providers) const DEFAULT_DELAY: Duration = Duration::from_secs(30);
pub(in crate::providers) const MIN_DELAY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Cooldowns(Mutex<HashMap<Origin, Limit>>);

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
        if !matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        ) {
            return None;
        }
        let delay = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| parse_retry_after(value, SystemTime::now()));
        let delay = if status == StatusCode::TOO_MANY_REQUESTS {
            delay.unwrap_or(DEFAULT_DELAY)
        } else {
            delay?
        };
        Some(Self {
            status,
            observed: Instant::now(),
            delay,
        })
    }

    fn remaining(self) -> Duration {
        self.delay.saturating_sub(self.observed.elapsed())
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "HTTP {}. Повторите через {}.",
            self.status.as_u16(),
            display_delay(self.remaining())
        )
    }
}

impl std::error::Error for Limit {}

impl Middleware for Cooldowns {
    fn handle(
        &self,
        request: Request<SendBody>,
        next: MiddlewareNext<'_>,
    ) -> Result<Response<Body>, ureq::Error> {
        let Some(origin) = Origin::from_uri(request.uri()) else {
            return next.handle(request);
        };
        if let Some(limit) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&origin)
            .filter(|limit| !limit.remaining().is_zero())
        {
            return Err(ureq::Error::Other(Box::new(*limit)));
        }
        let mut response = next.handle(request)?;
        if let Some(limit) = Limit::from_response(&response) {
            let mut active = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            active.retain(|_, limit| !limit.remaining().is_zero());
            let current = active.entry(origin).or_insert(limit);
            if limit.remaining() > current.remaining() {
                *current = limit;
            }
            response.extensions_mut().insert(limit);
        }
        Ok(response)
    }
}

pub(in crate::providers) fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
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
    Some(delay.max(MIN_DELAY))
}

pub(in crate::providers) fn display_delay(duration: Duration) -> String {
    let seconds = duration
        .as_secs()
        .saturating_add(u64::from(duration.subsec_nanos() != 0));
    match seconds {
        0..60 => format!("{seconds} с"),
        60..3600 => format!("{} мин.", seconds.div_ceil(60)),
        3600..86400 => format!("{} ч", seconds.div_ceil(3600)),
        _ => format!("{} дн.", seconds.div_ceil(86400)),
    }
}
