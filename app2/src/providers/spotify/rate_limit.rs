use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime},
};

use ureq::{
    Body,
    http::{HeaderMap, Response, StatusCode},
};

use crate::{
    providers::{ErrorKind, LoginPrompt, ProviderError, transport},
    telemetry::diagnostics,
};

use super::PROVIDER;

use transport::{current_priority, display_delay, retry_delay, with_budget};

const CODE_RETRY_WINDOW: Duration = Duration::from_secs(60);
const ERROR_BODY_LIMIT: u64 = 64 * 1024;

pub(super) static ACCOUNTS: Cooldown = Cooldown::new();
pub(super) static FEED: Cooldown = Cooldown::new();
pub(super) static LIBRARY: Cooldown = Cooldown::new();
static NATIVE: Mutex<BTreeMap<String, Arc<Cooldown>>> = Mutex::new(BTreeMap::new());

pub(super) fn native(profile: &str) -> Arc<Cooldown> {
    let mut profiles = NATIVE.lock().unwrap_or_else(PoisonError::into_inner);
    profiles.retain(|_, cooldown| Arc::strong_count(cooldown) > 1 || cooldown.active().is_some());
    profiles
        .entry(profile.to_owned())
        .or_insert_with(|| Arc::new(Cooldown::new()))
        .clone()
}

pub(crate) fn native_cooldown(profile: &str) -> Option<(Duration, bool)> {
    let profiles = NATIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let limit = profiles.get(profile)?.active()?;
    (limit.status == StatusCode::TOO_MANY_REQUESTS)
        .then(|| (limit.remaining(), limit.quota_exceeded))
}

pub(crate) fn restore_native_cooldown(profile: &str, delay: Duration, quota_exceeded: bool) {
    if !delay.is_zero() {
        native(profile).merge(Limit {
            step: Step::Library,
            status: StatusCode::TOO_MANY_REQUESTS,
            observed: Instant::now(),
            delay,
            quota_exceeded,
        });
    }
}

#[derive(Clone, Copy)]
pub(super) enum Step {
    ExchangeCode,
    RefreshToken,
    Feed,
    Library,
    LikeWrite,
}

impl Step {
    fn diagnostic_endpoint(self) -> diagnostics::Endpoint {
        diagnostics::spotify_web(match self {
            Self::ExchangeCode => "oauth_exchange",
            Self::RefreshToken => "oauth_refresh",
            Self::Feed => "feed",
            Self::Library => "library",
            Self::LikeWrite => "like_write",
        })
    }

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
pub(super) struct Limit {
    step: Step,
    status: StatusCode,
    observed: Instant,
    delay: Duration,
    quota_exceeded: bool,
}

impl Limit {
    fn from_headers(
        step: Step,
        status: StatusCode,
        headers: &HeaderMap,
        quota_exceeded: bool,
    ) -> Option<Self> {
        Some(Self {
            step,
            status,
            observed: Instant::now(),
            delay: retry_delay(status, headers, SystemTime::now())?,
            quota_exceeded,
        })
    }

    fn remaining(&self) -> Duration {
        self.delay.saturating_sub(self.observed.elapsed())
    }

    fn error(&self) -> ProviderError {
        if self.quota_exceeded {
            return ProviderError::new(
                ErrorKind::Network,
                format!("{} (QUOTA_EXCEEDED)", self.step.limit_message(self.status)),
            );
        }
        self.step.error(self.status, self.remaining())
    }

    fn native_error(&self) -> ProviderError {
        let mut error = self.error();
        if self.quota_exceeded {
            error.kind = ErrorKind::QuotaExceeded;
        } else if self.status == StatusCode::TOO_MANY_REQUESTS
            && let Some(retry_at) = self.observed.checked_add(self.delay)
        {
            error.kind = ErrorKind::RateLimited { retry_at };
        }
        error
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

    fn observe(
        &self,
        step: Step,
        status: StatusCode,
        headers: &HeaderMap,
        quota_exceeded: bool,
    ) -> Option<Limit> {
        let limit = Limit::from_headers(step, status, headers, quota_exceeded)?;
        Some(self.merge(limit))
    }

    fn merge(&self, mut candidate: Limit) -> Limit {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(current) = slot.as_mut()
            && current.remaining() > candidate.remaining()
        {
            current.quota_exceeded |= candidate.quota_exceeded;
            return *current;
        }
        candidate.quota_exceeded |= slot
            .as_ref()
            .is_some_and(|limit| limit.quota_exceeded && !limit.remaining().is_zero());
        *slot = Some(candidate);
        candidate
    }

    pub(super) fn check_native(&self) -> Result<(), ProviderError> {
        if let Some(limit) = self.active() {
            return Err(limit.native_error());
        }
        Ok(())
    }

    pub(super) fn record_native_headers(
        &self,
        step: Step,
        status: StatusCode,
        headers: &HeaderMap,
    ) -> Option<Limit> {
        let limit = Limit::from_headers(step, status, headers, false)?;
        self.merge(limit);
        Some(limit)
    }

    pub(super) fn finish_native_limit(&self, mut limit: Limit, quota: bool) -> ProviderError {
        if quota {
            limit.quota_exceeded = true;
            if !limit.remaining().is_zero() {
                self.merge(limit);
            }
            return limit.native_error();
        }
        self.active().unwrap_or(limit).native_error()
    }

    pub(super) fn check(&self) -> Result<(), ProviderError> {
        if let Some(limit) = self.active() {
            return Err(limit.error());
        }
        Ok(())
    }

    pub(super) fn check_diagnostic(
        &self,
        endpoint: diagnostics::Endpoint,
    ) -> Result<(), ProviderError> {
        if let Some(limit) = self.active() {
            if let Some(trace) = diagnostics::Trace::current(endpoint) {
                trace.cooldown(
                    limit.status.as_u16(),
                    limit.remaining(),
                    limit.quota_exceeded,
                );
            }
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
        self.observe(step, status, headers, false)
            .map(|limit| limit.error())
    }

    pub(super) fn call_retryable(
        &self,
        step: Step,
        cancelled: &AtomicBool,
        request: impl Fn() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, ProviderError> {
        let priority = match current_priority() {
            transport::Priority::Interactive => "interactive",
            transport::Priority::Background => "background",
        };
        diagnostics::operation(
            Some(step.diagnostic_endpoint()),
            priority,
            || self.call_retryable_inner(step, cancelled, request),
            |outcome| match outcome {
                Ok(response) => {
                    let status = response.status().as_u16();
                    (Some(status), diagnostics::status_error(status))
                }
                Err(error) => (None, Some(diagnostics::provider_error(error.kind))),
            },
        )
    }

    fn call_retryable_inner(
        &self,
        step: Step,
        cancelled: &AtomicBool,
        request: impl Fn() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, ProviderError> {
        let mut attempt: u8 = 1;
        loop {
            diagnostics::retry_count(attempt - 1);
            match self.attempt(step, Some(cancelled), &request)? {
                Attempt::Response(response) => {
                    let status = response.status();
                    if attempt < transport::RETRY_ATTEMPTS
                        && transport::retryable_status(status.as_u16())
                        && let Some(delay) =
                            transport::response_delay(status, response.headers(), attempt)
                    {
                        drop(response);
                        transport::wait_for(Some(cancelled), delay)?;
                        attempt += 1;
                        continue;
                    }
                    return Ok(response);
                }
                Attempt::Limited(limit) => {
                    if limit.quota_exceeded {
                        return Err(limit.error());
                    }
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
            if let Some(trace) = diagnostics::Trace::current(step.diagnostic_endpoint()) {
                trace.cooldown(
                    limit.status.as_u16(),
                    limit.remaining(),
                    limit.quota_exceeded,
                );
            }
            return Ok(Attempt::Limited(limit));
        }
        let mut response = match with_budget(PROVIDER, current_priority(), cancelled, request)? {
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
                        quota_exceeded: false,
                    }));
                }
                return Err(transport::network(PROVIDER, error));
            }
        };
        if response.status() != StatusCode::TOO_MANY_REQUESTS {
            return Ok(Attempt::Response(response));
        }
        let quota_exceeded =
            matches!(step, Step::Library | Step::LikeWrite) && quota_exceeded(&mut response);
        if quota_exceeded
            && let Some(trace) = diagnostics::Trace::current(step.diagnostic_endpoint())
        {
            trace.quota_exceeded();
        }
        Ok(
            match self.observe(step, response.status(), response.headers(), quota_exceeded) {
                Some(limit) => Attempt::Limited(limit),
                None => Attempt::Response(response),
            },
        )
    }
}

pub(in crate::providers) fn quota_exceeded(response: &mut Response<Body>) -> bool {
    let reader = crate::telemetry::api_body(
        response
            .body_mut()
            .with_config()
            .limit(ERROR_BODY_LIMIT)
            .reader(),
    );
    serde_json::from_reader::<_, serde_json::Value>(reader)
        .is_ok_and(|body| body["error"]["reason"].as_str() == Some("QUOTA_EXCEEDED"))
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
    fn collection_shares_retry_deadline_across_read_and_write() {
        let limit = Cooldown::new();
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, "63".parse().unwrap());
        limit
            .limited(Step::Library, StatusCode::TOO_MANY_REQUESTS, &headers)
            .unwrap();
        let ErrorKind::RateLimited { retry_at } = limit.check_native().unwrap_err().kind else {
            panic!()
        };
        assert!(retry_at.saturating_duration_since(Instant::now()) >= Duration::from_secs(60));
        assert_eq!(
            limit.check_native().unwrap_err().kind,
            ErrorKind::RateLimited { retry_at }
        );
    }

    #[test]
    fn native_headers_block_before_body_and_quota_does_not_extend_deadline() {
        let cooldown = Cooldown::new();
        let response = reply(StatusCode::TOO_MANY_REQUESTS, "63");
        let limit = cooldown
            .record_native_headers(Step::Library, response.status(), response.headers())
            .unwrap();
        let ErrorKind::RateLimited { retry_at } = cooldown.check_native().unwrap_err().kind else {
            panic!("expected a timed limit before the quota body was read");
        };
        assert_eq!(limit.observed + limit.delay, retry_at);
        let error = cooldown.finish_native_limit(limit, true);
        assert_eq!(error.kind, ErrorKind::QuotaExceeded);
        assert_eq!(
            cooldown.check_native().unwrap_err().kind,
            ErrorKind::QuotaExceeded
        );
        let stored = cooldown.active().unwrap();
        assert_eq!(stored.observed + stored.delay, retry_at);
    }

    #[test]
    fn restored_native_limit_stays_on_its_spotify_profile() {
        const PROFILE: &str = "native-cooldown-persisted-profile";
        const OTHER: &str = "native-cooldown-other-profile";
        restore_native_cooldown(PROFILE, Duration::from_secs(60), true);
        let first = native(PROFILE);
        assert!(Arc::ptr_eq(&first, &native(PROFILE)));
        assert_eq!(
            first.check_native().unwrap_err().kind,
            ErrorKind::QuotaExceeded
        );
        restore_native_cooldown(PROFILE, Duration::from_secs(1), false);
        let (remaining, quota) = native_cooldown(PROFILE).unwrap();
        assert!(remaining > Duration::from_secs(55));
        assert!(quota);
        assert!(native(OTHER).check_native().is_ok());
        assert!(native_cooldown(OTHER).is_none());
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

    fn quota_reply() -> Response<Body> {
        let mut response = reply(StatusCode::TOO_MANY_REQUESTS, "1");
        *response.body_mut() = Body::builder().data(
            br#"{"error":{"status":429,"message":"Too many requests","reason":"QUOTA_EXCEEDED"}}"#
                .to_vec(),
        );
        response
    }

    #[test]
    fn quota_exceeded_library_read_is_not_retried() {
        let cooldown = Cooldown::new();
        let requests = Cell::new(0);
        let error = cooldown
            .call_retryable(Step::Library, &AtomicBool::new(false), || {
                requests.set(requests.get() + 1);
                Ok(quota_reply())
            })
            .unwrap_err();
        assert_eq!(requests.get(), 1);
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("QUOTA_EXCEEDED"));
    }

    #[test]
    fn quota_exceeded_like_is_not_scheduled_as_a_timed_rate_limit() {
        let cooldown = Cooldown::new();
        let requests = Cell::new(0);
        let error = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                requests.set(requests.get() + 1);
                Ok(quota_reply())
            })
            .unwrap_err();
        assert_eq!(requests.get(), 1);
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("QUOTA_EXCEEDED"));
        let blocked = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                panic!("a quota response must remain classified during its cooldown")
            })
            .unwrap_err();
        assert_eq!(blocked.kind, ErrorKind::Network);
        assert!(blocked.message.contains("QUOTA_EXCEEDED"));
    }

    #[test]
    fn ordinary_and_unreadable_429_bodies_keep_the_timed_rate_limit() {
        for body in [
            r#"{"error":{"reason":"OTHER_REASON"}}"#.to_owned(),
            r#"{"error":{"reason":"quota_exceeded"}}"#.to_owned(),
            "invalid-json".to_owned(),
            format!(
                "{}{}",
                " ".repeat(ERROR_BODY_LIMIT as usize),
                r#"{"error":{"reason":"QUOTA_EXCEEDED"}}"#
            ),
        ] {
            let cooldown = Cooldown::new();
            let error = cooldown
                .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                    let mut response = reply(StatusCode::TOO_MANY_REQUESTS, "90");
                    *response.body_mut() = Body::builder().data(body.as_bytes().to_vec());
                    Ok(response)
                })
                .unwrap_err();
            assert!(matches!(error.kind, ErrorKind::RateLimited { .. }));
            assert!(!error.message.contains("QUOTA_EXCEEDED"));
        }
    }

    #[test]
    fn quota_without_retry_after_uses_local_cooldown_without_claiming_a_reset_time() {
        let cooldown = Cooldown::new();
        let error = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                let mut response = quota_reply();
                response.headers_mut().remove(RETRY_AFTER);
                Ok(response)
            })
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("QUOTA_EXCEEDED"));
        let limit = cooldown.active().unwrap();
        assert_eq!(limit.delay, DEFAULT_DELAY);
        assert!(!error.message.contains(&display_delay(DEFAULT_DELAY)));
        cooldown.0.lock().unwrap().as_mut().unwrap().observed = Instant::now() - DEFAULT_DELAY;
        let response = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                Ok(reply(StatusCode::NO_CONTENT, "0"))
            })
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    #[test]
    fn quota_response_over_http_blocks_a_following_like_without_another_wire_request() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            thread,
        };

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!(
            "http://{}/v1/me/library/contains",
            listener.local_addr().unwrap()
        );
        let server_listener = listener.try_clone().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = server_listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut stream = BufReader::new(stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(stream.read_line(&mut headers).unwrap(), 0);
            }
            let body = r#"{"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}"#;
            write!(
                stream.get_mut(),
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let cooldown = Cooldown::new();
        let agent = transport::agent();
        let error = cooldown
            .call_retryable(Step::Library, &AtomicBool::new(false), || {
                agent.get(&url).call()
            })
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("QUOTA_EXCEEDED"));
        server.join().unwrap();
        let blocked = cooldown
            .call_retryable(Step::LikeWrite, &AtomicBool::new(false), || {
                panic!("quota must block the next library operation before HTTP")
            })
            .unwrap_err();
        assert_eq!(blocked.kind, ErrorKind::Network);
        assert!(blocked.message.contains("QUOTA_EXCEEDED"));
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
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
