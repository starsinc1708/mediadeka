use std::{
    sync::{Mutex, PoisonError, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime},
};

use ureq::{
    Body,
    http::{HeaderMap, Response, StatusCode},
};

use crate::providers::{ErrorKind, LoginPrompt, ProviderError, transport};

use super::PROVIDER;

use transport::{current_priority, display_delay, retry_delay, with_budget};

const CODE_RETRY_WINDOW: Duration = Duration::from_secs(60);

pub(super) static ACCOUNTS: Cooldown = Cooldown::new();
pub(super) static FEED: Cooldown = Cooldown::new();
pub(super) static LIBRARY: Cooldown = Cooldown::new();

#[derive(Clone, Copy)]
pub(super) enum Step {
    ExchangeCode,
    RefreshToken,
    Feed,
    Library,
    LikeWrite,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Self::ExchangeCode => crate::tr!("provider.spotify.code-exchange"),
            Self::RefreshToken => crate::tr!("provider.spotify.session-refresh"),
            Self::Feed => crate::tr!("provider.spotify.loading-feed"),
            Self::Library => crate::tr!("provider.spotify.library-request"),
            Self::LikeWrite => crate::tr!("provider.spotify.changing-like"),
        }
    }

    fn retry_window(self) -> Duration {
        match self {
            Self::ExchangeCode => CODE_RETRY_WINDOW,
            _ => transport::LOGIN_TIMEOUT,
        }
    }

    fn limit_message(self, status: StatusCode) -> String {
        crate::trf!(
            "provider.spotify.rate-limited",
            operation = self.label(),
            status = status.as_u16()
        )
    }

    fn error(self, status: StatusCode, remaining: Duration) -> ProviderError {
        ProviderError::new(
            ErrorKind::Network,
            crate::trf!(
                "provider.spotify.retry-after",
                reason = self.limit_message(status),
                delay = display_delay(remaining)
            ),
        )
    }

    fn waiting(self, remaining: Duration) -> LoginPrompt {
        LoginPrompt::Waiting {
            message: crate::trf!(
                "provider.spotify.waiting-retry",
                reason = self.limit_message(StatusCode::TOO_MANY_REQUESTS),
                delay = display_delay(remaining)
            ),
        }
    }
}

pub(super) struct LoginRetry<'a> {
    pub cancelled: &'a AtomicBool,
    pub prompt: &'a dyn Fn(LoginPrompt),
}

pub(super) struct Cooldown(Mutex<Option<Limit>>);

#[derive(Clone, Copy)]
struct Limit {
    step: Step,
    status: StatusCode,
    observed: Instant,
    delay: Duration,
}

impl Limit {
    fn remaining(&self) -> Duration {
        self.delay.saturating_sub(self.observed.elapsed())
    }

    fn error(&self) -> ProviderError {
        self.step.error(self.status, self.remaining())
    }
}

enum Attempt {
    Response(Response<Body>),
    Limited(Limit),
}

impl Cooldown {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn active(&self) -> Option<Limit> {
        let current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let limit = current.as_ref()?;
        (!limit.remaining().is_zero()).then_some(*limit)
    }

    fn observe(&self, step: Step, status: StatusCode, headers: &HeaderMap) -> Option<Limit> {
        let delay = retry_delay(status, headers, SystemTime::now())?;
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if current
            .as_ref()
            .is_none_or(|limit| delay >= limit.remaining())
        {
            *current = Some(Limit {
                step,
                status,
                observed: Instant::now(),
                delay,
            });
        }
        *current
    }

    pub(super) fn check(&self) -> Result<(), ProviderError> {
        if let Some(limit) = self.active() {
            return Err(limit.error());
        }
        Ok(())
    }

    pub(super) fn limited(
        &self,
        step: Step,
        status: StatusCode,
        headers: &HeaderMap,
    ) -> Option<ProviderError> {
        self.observe(step, status, headers)
            .map(|limit| limit.error())
    }

    pub(super) fn call_retryable(
        &self,
        step: Step,
        cancelled: &AtomicBool,
        request: impl Fn() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, ProviderError> {
        let mut attempt: u8 = 1;
        loop {
            match self.attempt(step, Some(cancelled), &request)? {
                Attempt::Response(response) => {
                    let status = response.status();
                    if attempt < transport::RETRY_ATTEMPTS
                        && transport::retryable_status(status.as_u16())
                        && let Some(delay) =
                            transport::response_delay(status, response.headers(), attempt)
                    {
                        transport::wait_for(Some(cancelled), delay)?;
                        attempt += 1;
                        continue;
                    }
                    return Ok(response);
                }
                Attempt::Limited(limit) => {
                    if matches!(step, Step::LikeWrite)
                        && limit.status == StatusCode::TOO_MANY_REQUESTS
                    {
                        let mut error = limit.error();
                        if let Some(retry_at) = limit.observed.checked_add(limit.delay) {
                            error.kind = ErrorKind::RateLimited { retry_at };
                        }
                        return Err(error);
                    }
                    let remaining = limit.remaining();
                    if attempt < transport::RETRY_ATTEMPTS
                        && limit.status == StatusCode::TOO_MANY_REQUESTS
                        && !remaining.is_zero()
                        && remaining <= transport::MAX_RETRY_AFTER
                    {
                        transport::wait_for(
                            Some(cancelled),
                            remaining + Duration::from_millis(50),
                        )?;
                        attempt += 1;
                        continue;
                    }
                    return Err(limit.error());
                }
            }
        }
    }

    pub(super) fn call(
        &self,
        step: Step,
        retry: Option<&LoginRetry<'_>>,
        request: impl Fn() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, ProviderError> {
        let limit = match self.attempt(step, retry.map(|retry| retry.cancelled), &request)? {
            Attempt::Response(response) => return Ok(response),
            Attempt::Limited(limit) => limit,
        };
        let remaining = limit.remaining();
        let Some(retry) = retry.filter(|_| {
            limit.status == StatusCode::TOO_MANY_REQUESTS && remaining <= step.retry_window()
        }) else {
            return Err(limit.error());
        };

        (retry.prompt)(limit.step.waiting(remaining));
        transport::wait(
            retry.cancelled,
            remaining,
            Instant::now() + remaining + Duration::from_secs(2),
        )?;
        match self.attempt(step, Some(retry.cancelled), &request)? {
            Attempt::Response(response) => Ok(response),
            Attempt::Limited(limit) => Err(limit.error()),
        }
    }

    fn attempt(
        &self,
        step: Step,
        cancelled: Option<&AtomicBool>,
        request: &impl Fn() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Attempt, ProviderError> {
        if let Some(limit) = self.active() {
            return Ok(Attempt::Limited(limit));
        }
        let response = match with_budget(PROVIDER, current_priority(), cancelled, request)? {
            Ok(response) => response,
            Err(error) => {
                if matches!(step, Step::LikeWrite)
                    && let Some(retry_at) = transport::request_rate_limit(&error)
                {
                    let observed = Instant::now();
                    return Ok(Attempt::Limited(Limit {
                        step,
                        status: StatusCode::TOO_MANY_REQUESTS,
                        observed,
                        delay: retry_at.saturating_duration_since(observed),
                    }));
                }
                return Err(transport::network(PROVIDER, error));
            }
        };
        if response.status() != StatusCode::TOO_MANY_REQUESTS {
            return Ok(Attempt::Response(response));
        }
        Ok(
            match self.observe(step, response.status(), response.headers()) {
                Some(limit) => Attempt::Limited(limit),
                None => Attempt::Response(response),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, sync::atomic::Ordering};

    use ureq::http::header::RETRY_AFTER;

    use super::*;
    use transport::DEFAULT_DELAY;

    fn reply(status: StatusCode, delay: &str) -> Response<Body> {
        Response::builder()
            .status(status)
            .header(RETRY_AFTER, delay)
            .body(Body::builder().data(Vec::new()))
            .unwrap()
    }

    #[test]
    fn feed_records_retry_after_and_refuses_requests_during_cooldown() {
        let feed = Cooldown::new();
        let accounts = Cooldown::new();
        let response = reply(StatusCode::TOO_MANY_REQUESTS, "90");
        let error = feed
            .limited(Step::Feed, response.status(), response.headers())
            .unwrap();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("2 мин."));
        assert_eq!(feed.check().unwrap_err(), error);
        assert!(accounts.check().is_ok());
    }

    #[test]
    fn feed_honors_service_unavailable_only_with_a_valid_retry_after() {
        let feed = Cooldown::new();
        let response = reply(StatusCode::SERVICE_UNAVAILABLE, "invalid");
        assert!(
            feed.limited(Step::Feed, response.status(), response.headers())
                .is_none()
        );
        assert!(feed.check().is_ok());
        let response = reply(StatusCode::SERVICE_UNAVAILABLE, "120");
        let error = feed
            .limited(Step::Feed, response.status(), response.headers())
            .unwrap();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("HTTP 503"));
        assert!(error.message.contains("2 мин."));
        assert_eq!(feed.check().unwrap_err(), error);
    }

    #[test]
    fn reads_retry_after_seconds_and_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(784_111_700);
        let in_45_seconds = httpdate::fmt_http_date(now + Duration::from_secs(45));
        let read = |value: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert(RETRY_AFTER, value.parse().unwrap());
            }
            retry_delay(StatusCode::TOO_MANY_REQUESTS, &headers, now).unwrap()
        };
        assert_eq!(read(Some(" 17 ")), Duration::from_secs(17));
        assert_eq!(read(Some(&in_45_seconds)), Duration::from_secs(45));
        assert_eq!(read(Some("0")), Duration::from_secs(1));
        assert_eq!(read(Some("invalid")), DEFAULT_DELAY);
        assert_eq!(
            read(Some("18446744073709551616")),
            Duration::from_secs(u64::MAX)
        );
        assert_eq!(read(None), DEFAULT_DELAY);
    }

    #[test]
    fn oauth_exchange_is_not_replayed_after_a_service_error() {
        let cooldown = Cooldown::new();
        let requests = Cell::new(0);
        let response = cooldown
            .call(
                Step::ExchangeCode,
                Some(&LoginRetry {
                    cancelled: &AtomicBool::new(false),
                    prompt: &|_| panic!("503 cannot confirm whether the exchange ran"),
                }),
                || {
                    requests.set(requests.get() + 1);
                    Ok(reply(StatusCode::SERVICE_UNAVAILABLE, "1"))
                },
            )
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn exchange_retries_the_same_request_once_after_server_delay() {
        let cooldown = Cooldown::new();
        let requests = Cell::new(0);
        let waits = Cell::new(0);
        let first_request = Cell::new(None::<Instant>);
        let response = cooldown
            .call(
                Step::ExchangeCode,
                Some(&LoginRetry {
                    cancelled: &AtomicBool::new(false),
                    prompt: &|status| {
                        let LoginPrompt::Waiting { message } = status else {
                            panic!("expected wait")
                        };
                        assert!(message.contains(crate::tr!("provider.spotify.code-exchange")));
                        waits.set(waits.get() + 1);
                    },
                }),
                || {
                    requests.set(requests.get() + 1);
                    if let Some(first) = first_request.get() {
                        assert!(first.elapsed() >= Duration::from_secs(1));
                        Ok(reply(StatusCode::OK, "0"))
                    } else {
                        first_request.set(Some(Instant::now()));
                        Ok(reply(StatusCode::TOO_MANY_REQUESTS, "1"))
                    }
                },
            )
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(requests.get(), 2);
        assert_eq!(waits.get(), 1);
    }

    #[test]
    fn long_limit_reports_the_step_and_blocks_immediate_reentry() {
        let cooldown = Cooldown::new();
        let error = cooldown
            .call(
                Step::ExchangeCode,
                Some(&LoginRetry {
                    cancelled: &AtomicBool::new(false),
                    prompt: &|_| panic!("too long to retry the authorization code"),
                }),
                || Ok(reply(StatusCode::TOO_MANY_REQUESTS, "3600")),
            )
            .unwrap_err();
        assert!(
            error
                .message
                .contains(crate::tr!("provider.spotify.code-exchange"))
        );
        assert!(error.message.contains("1 ч"));
        assert_eq!(cooldown.check().unwrap_err().kind, ErrorKind::Network);
        let blocked = cooldown
            .call(Step::RefreshToken, None, || {
                panic!("request sent during active cooldown");
            })
            .unwrap_err();
        assert!(
            blocked
                .message
                .contains(crate::tr!("provider.spotify.code-exchange"))
        );
    }

    #[test]
    fn cancellation_during_pause_skips_the_retry() {
        let cooldown = Cooldown::new();
        let flag = AtomicBool::new(false);
        let requests = Cell::new(0);
        let error = cooldown
            .call(
                Step::ExchangeCode,
                Some(&LoginRetry {
                    cancelled: &flag,
                    prompt: &|_| flag.store(true, Ordering::Relaxed),
                }),
                || {
                    requests.set(requests.get() + 1);
                    Ok(reply(StatusCode::TOO_MANY_REQUESTS, "1"))
                },
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn a_like_write_defers_to_the_deadline_of_a_limited_library_read() {
        let cooldown = Cooldown::new();
        let before = Instant::now();
        let limited = reply(StatusCode::TOO_MANY_REQUESTS, "51");
        cooldown
            .limited(Step::Library, limited.status(), limited.headers())
            .unwrap();
        let error = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                panic!("a write reached Spotify before Retry-After elapsed")
            })
            .unwrap_err();
        assert!(
            matches!(error.kind, ErrorKind::RateLimited { retry_at } if retry_at >= before + Duration::from_secs(51))
        );
    }

    #[test]
    fn a_second_429_sets_a_new_cooldown_without_another_automatic_request() {
        let cooldown = Cooldown::new();
        let requests = Cell::new(0);
        let error = cooldown
            .call(
                Step::ExchangeCode,
                Some(&LoginRetry {
                    cancelled: &AtomicBool::new(false),
                    prompt: &|_| {},
                }),
                || {
                    let count = requests.get() + 1;
                    requests.set(count);
                    let delay = if count == 1 { "1" } else { "120" };
                    Ok(reply(StatusCode::TOO_MANY_REQUESTS, delay))
                },
            )
            .unwrap_err();
        assert!(error.message.contains("2 мин."));
        assert_eq!(requests.get(), 2);
        assert!(cooldown.check().is_err());
    }
}
