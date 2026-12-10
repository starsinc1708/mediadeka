use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

use ureq::{Body, http::Response};

use crate::{
    providers::{ErrorKind, ProviderError, ProviderId},
    telemetry,
};

use super::{
    budget::{self, Budget, check_deadline, current_priority},
    cooldown::limit_from_error,
    network_named, retry_delay,
};

pub(crate) const ATTEMPTS: u8 = 3;
const BASE_DELAY: Duration = Duration::from_millis(300);
const MAX_BACKOFF: Duration = Duration::from_secs(8);
pub(crate) const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);
const RETRY_AFTER_JITTER_MS: u64 = 250;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Idempotency {
    Idempotent,
    NonIdempotent,
}

pub(crate) fn retryable(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 504)
}

fn transient(error: &ureq::Error) -> bool {
    matches!(
        error,
        ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::ConnectionFailed
            | ureq::Error::HostNotFound
    )
}

pub(crate) fn backoff(attempt: u8) -> Duration {
    let factor = 1_u32 << attempt.saturating_sub(1).min(5);
    BASE_DELAY.saturating_mul(factor).min(MAX_BACKOFF)
}

pub(crate) fn send(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    send_provider_until(provider, cancelled, idempotency, None, request)
}

pub(super) fn send_provider_until(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Option<Instant>,
    mut request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    send_checked_until(
        budget::provider(provider),
        provider.display_name(),
        Some(telemetry::diagnostics::provider_endpoint(provider)),
        cancelled,
        idempotency,
        deadline,
        || Ok(request()),
    )
}

pub(crate) fn send_with(
    budget: &'static Budget,
    label: &'static str,
    endpoint: Option<telemetry::diagnostics::Endpoint>,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    send_until(
        budget,
        label,
        endpoint,
        cancelled,
        idempotency,
        None,
        request,
    )
}

pub(crate) fn send_until(
    budget: &'static Budget,
    label: &'static str,
    endpoint: Option<telemetry::diagnostics::Endpoint>,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Option<Instant>,
    mut request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    send_checked_until(
        budget,
        label,
        endpoint,
        cancelled,
        idempotency,
        deadline,
        || Ok(request()),
    )
}

pub(super) fn send_checked_until(
    budget: &'static Budget,
    label: &'static str,
    endpoint: Option<telemetry::diagnostics::Endpoint>,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Option<Instant>,
    request: impl FnMut() -> Result<Result<Response<Body>, ureq::Error>, ProviderError>,
) -> Result<Response<Body>, ProviderError> {
    let priority = match current_priority() {
        budget::Priority::Interactive => "interactive",
        budget::Priority::Background => "background",
    };
    telemetry::diagnostics::operation(
        endpoint,
        priority,
        || send_attempts(budget, label, cancelled, idempotency, deadline, request),
        |outcome| match outcome {
            Ok(response) => {
                let status = response.status().as_u16();
                (Some(status), telemetry::diagnostics::status_error(status))
            }
            Err(error) => (
                None,
                Some(telemetry::diagnostics::provider_error(error.kind)),
            ),
        },
    )
}

fn send_attempts(
    budget: &'static Budget,
    label: &'static str,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Option<Instant>,
    mut request: impl FnMut() -> Result<Result<Response<Body>, ureq::Error>, ProviderError>,
) -> Result<Response<Body>, ProviderError> {
    let idempotent = idempotency == Idempotency::Idempotent;
    let mut attempt = 1;
    loop {
        telemetry::diagnostics::retry_count(attempt - 1);
        let outcome = {
            let _budget = budget.acquire_until(current_priority(), cancelled, deadline)?;
            check_deadline(deadline)?;
            request()?
        };
        let response = match outcome {
            Ok(response) => response,
            Err(error) => {
                if let Some(limit) = limit_from_error(&error) {
                    let remaining = limit.remaining();
                    if idempotent
                        && attempt < ATTEMPTS
                        && !remaining.is_zero()
                        && remaining <= MAX_RETRY_AFTER
                    {
                        let delay = remaining + jitter(RETRY_AFTER_JITTER_MS);
                        if deadline.is_some_and(|deadline| Instant::now() + delay >= deadline) {
                            return Err(network_named(label, error));
                        }
                        wait(cancelled, delay)?;
                        attempt += 1;
                        continue;
                    }
                }
                if idempotent && attempt < ATTEMPTS && transient(&error) {
                    let delay = backoff(attempt) + jitter(BASE_DELAY.as_millis() as u64);
                    if deadline.is_some_and(|deadline| Instant::now() + delay >= deadline) {
                        return Err(network_named(label, error));
                    }
                    wait(cancelled, delay)?;
                    telemetry::provider_retry(delay);
                    attempt += 1;
                    continue;
                }
                return Err(network_named(label, error));
            }
        };
        let status = response.status().as_u16();
        let retry_after = retry_delay(response.status(), response.headers(), SystemTime::now());
        let retry = retryable(status) || (status == 503 && retry_after.is_some());
        if !idempotent || attempt >= ATTEMPTS || !retry {
            return Ok(response);
        }
        let delay = match retry_after {
            Some(delay) if delay > MAX_RETRY_AFTER => return Ok(response),
            Some(delay) => delay + jitter(RETRY_AFTER_JITTER_MS),
            None => backoff(attempt) + jitter(BASE_DELAY.as_millis() as u64),
        };
        if deadline.is_some_and(|deadline| Instant::now() + delay >= deadline) {
            return Ok(response);
        }
        drop(response);
        wait(cancelled, delay)?;
        telemetry::provider_retry(delay);
        attempt += 1;
    }
}

pub(crate) fn response_delay(
    status: ureq::http::StatusCode,
    headers: &ureq::http::HeaderMap,
    attempt: u8,
) -> Option<Duration> {
    match retry_delay(status, headers, SystemTime::now()) {
        Some(delay) if delay > MAX_RETRY_AFTER => None,
        Some(delay) => Some(delay + jitter(RETRY_AFTER_JITTER_MS)),
        None => Some(backoff(attempt) + jitter(BASE_DELAY.as_millis() as u64)),
    }
}

pub(crate) fn wait_for(
    cancelled: Option<&AtomicBool>,
    duration: Duration,
) -> Result<(), ProviderError> {
    wait(cancelled, duration)
}

fn jitter(max_ms: u64) -> Duration {
    let mut random = [0_u8; 2];
    if getrandom::fill(&mut random).is_err() {
        return Duration::ZERO;
    }
    Duration::from_millis(u64::from(u16::from_le_bytes(random)) % max_ms.max(1))
}

fn wait(cancelled: Option<&AtomicBool>, duration: Duration) -> Result<(), ProviderError> {
    let deadline = Instant::now() + duration;
    loop {
        if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(ProviderError::new(
                ErrorKind::Cancelled,
                crate::tr!("provider.request-cancelled"),
            ));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{atomic::Ordering, mpsc},
    };

    use super::*;

    fn replies(
        listener: &TcpListener,
        plan: Vec<(&'static str, Option<&'static str>, &'static str)>,
    ) -> thread::JoinHandle<()> {
        let listener = listener.try_clone().unwrap();
        thread::spawn(move || {
            for (status, retry_after, body) in plan {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut connection = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    assert_ne!(connection.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                }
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
            }
        })
    }

    fn reply(
        listener: &TcpListener,
        status: &'static str,
        retry_after: Option<&'static str>,
        body: &'static str,
    ) -> thread::JoinHandle<()> {
        replies(listener, vec![(status, retry_after, body)])
    }

    fn url(listener: &TcpListener) -> String {
        format!("http://{}/retry", listener.local_addr().unwrap())
    }

    fn client() -> ureq::Agent {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent()
    }

    #[test]
    fn a_retry_after_response_is_retried_once_for_an_idempotent_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let server = replies(
            &listener,
            vec![
                ("429 Too Many Requests", Some("1"), "{}"),
                ("200 OK", None, "{}"),
            ],
        );
        let requests = std::cell::Cell::new(0_u32);
        let started = Instant::now();
        let response = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::Idempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(requests.get(), 2);
        assert!(started.elapsed() >= Duration::from_secs(1));
        server.join().unwrap();
    }

    #[test]
    fn a_non_idempotent_request_never_repeats() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let first = reply(&listener, "429 Too Many Requests", Some("1"), "{}");
        let requests = std::cell::Cell::new(0_u32);
        let response = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::NonIdempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 429);
        assert_eq!(requests.get(), 1);
        first.join().unwrap();
    }

    #[test]
    fn a_closed_connection_is_retried_for_an_idempotent_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let probe = listener.try_clone().unwrap();
        let server = thread::spawn(move || {
            let (first, _) = probe.accept().unwrap();
            drop(first);
            let (second, _) = probe.accept().unwrap();
            second
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut connection = BufReader::new(second);
            loop {
                let mut line = String::new();
                assert_ne!(connection.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            connection
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
        });
        let requests = std::cell::Cell::new(0_u32);
        let started = Instant::now();
        let response = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::Idempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(requests.get(), 2);
        assert!(started.elapsed() >= BASE_DELAY);
        server.join().unwrap();
    }

    #[test]
    fn a_closed_connection_is_not_retried_for_a_non_idempotent_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let probe = listener.try_clone().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = probe.accept().unwrap();
            drop(stream);
        });
        let requests = std::cell::Cell::new(0_u32);
        let error = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::NonIdempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Network);
        assert_eq!(requests.get(), 1);
        server.join().unwrap();
    }

    #[test]
    fn a_server_error_stops_after_the_attempt_limit() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let server = replies(
            &listener,
            vec![("500 Internal Server Error", None, "{}"); usize::from(ATTEMPTS)],
        );
        let requests = std::cell::Cell::new(0_u32);
        let response = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::Idempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 500);
        assert_eq!(requests.get(), u32::from(ATTEMPTS));
        server.join().unwrap();
    }

    #[test]
    fn an_expired_deadline_does_not_send_a_request() {
        let error = super::super::request_until(
            ProviderId::YandexMusic,
            None,
            Idempotency::Idempotent,
            Instant::now(),
            || panic!("an expired request must not be sent"),
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Network);
        assert!(error.message.contains("Истекло время"));
    }

    #[test]
    fn a_deadline_bounds_the_wait_for_a_busy_budget_without_sending() {
        let budget = budget::service(budget::Service::LastFm);
        let held = budget.acquire(budget::Priority::Interactive, None).unwrap();
        let (finished, result) = mpsc::channel();
        thread::scope(|scope| {
            let waiter = scope.spawn(move || {
                let deadline = Instant::now() + Duration::from_millis(30);
                let error = send_until(
                    budget,
                    "Last.fm",
                    None,
                    None,
                    Idempotency::Idempotent,
                    Some(deadline),
                    || panic!("an expired waiter must not send a request"),
                )
                .unwrap_err();
                finished.send(error).unwrap();
            });
            let denied = result.recv_timeout(Duration::from_secs(3));
            drop(held);
            waiter.join().unwrap();
            let error = denied.expect("the request must finish while the slot is still held");
            assert_eq!(error.kind, ErrorKind::Network);
            assert!(error.message.contains("Истекло время"));
        });
    }

    #[test]
    fn a_deadline_prevents_a_retry_that_would_overrun_the_call_budget() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let first = reply(&listener, "429 Too Many Requests", Some("5"), "{}");
        let requests = std::cell::Cell::new(0_u32);
        let deadline = Instant::now() + Duration::from_secs(4);
        let response = send_until(
            budget::provider(ProviderId::YandexMusic),
            "Yandex Music",
            None,
            None,
            Idempotency::Idempotent,
            Some(deadline),
            || {
                assert_eq!(requests.replace(requests.get() + 1), 0);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 429);
        assert_eq!(requests.get(), 1);
        first.join().unwrap();
    }

    #[test]
    fn a_long_retry_after_is_reported_without_waiting() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let first = reply(&listener, "429 Too Many Requests", Some("120"), "{}");
        let requests = std::cell::Cell::new(0_u32);
        let started = Instant::now();
        let response = send(
            ProviderId::YandexMusic,
            None,
            Idempotency::Idempotent,
            || {
                requests.set(requests.get() + 1);
                client().get(url(&listener)).call()
            },
        )
        .unwrap();
        assert_eq!(response.status().as_u16(), 429);
        assert_eq!(requests.get(), 1);
        assert!(started.elapsed() < Duration::from_secs(2));
        first.join().unwrap();
    }

    #[test]
    fn cancellation_stops_a_pending_retry() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let first = reply(&listener, "429 Too Many Requests", Some("1"), "{}");
        let cancelled = AtomicBool::new(false);
        let requests = std::cell::Cell::new(0_u32);
        let error = send(
            ProviderId::YandexMusic,
            Some(&cancelled),
            Idempotency::Idempotent,
            || {
                let count = requests.get() + 1;
                requests.set(count);
                if count == 1 {
                    cancelled.store(true, Ordering::Relaxed);
                }
                client().get(url(&listener)).call()
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert_eq!(requests.get(), 1);
        first.join().unwrap();
    }

    #[test]
    fn the_retry_budget_is_bounded_and_grows() {
        assert_eq!(backoff(1), Duration::from_millis(300));
        assert_eq!(backoff(2), Duration::from_millis(600));
        assert_eq!(backoff(3), Duration::from_millis(1_200));
        assert!(backoff(u8::MAX) <= MAX_BACKOFF);
        assert!(retryable(429));
        assert!(!retryable(503));
        assert!(retryable(500));
        assert!(retryable(502));
        assert!(retryable(504));
        assert!(!retryable(401));
        assert!(!retryable(403));
    }

    #[test]
    fn the_jitter_stays_below_the_requested_bound() {
        for _ in 0..32 {
            assert!(jitter(250) < Duration::from_millis(250));
        }
        assert!(jitter(0).is_zero());
    }

    #[allow(dead_code)]
    fn accept(listener: &TcpListener) -> std::net::TcpStream {
        listener.accept().unwrap().0
    }

    #[allow(dead_code)]
    fn read_to_end(stream: &mut std::net::TcpStream) -> Vec<u8> {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        bytes
    }
}
