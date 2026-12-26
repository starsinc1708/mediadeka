use std::{
    sync::{
        Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    model::{ProviderId, provider_index},
    providers::{ErrorKind, ProviderError},
    telemetry,
};

const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(20);
const CANCELLATION_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Priority {
    Interactive,
    Background,
}

thread_local! {
    static TRANSFER: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}
static PLAYBACK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn playback_priority() -> impl Drop {
    struct Active;
    impl Drop for Active {
        fn drop(&mut self) {
            PLAYBACK.fetch_sub(1, Ordering::Release);
        }
    }
    PLAYBACK.fetch_add(1, Ordering::AcqRel);
    Active
}

pub(crate) fn transfer_priority<T>(action: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TRANSFER.set(self.0);
        }
    }
    let _guard = Restore(TRANSFER.replace(true));
    action()
}

pub(crate) fn yield_to_playback(cancelled: &AtomicBool) -> Result<(), ProviderError> {
    let deadline = Instant::now() + ACQUIRE_TIMEOUT;
    while current_priority() == Priority::Background && PLAYBACK.load(Ordering::Acquire) > 0 {
        check_deadline(Some(deadline))?;
        check_cancelled(Some(cancelled))?;
        std::thread::sleep(CANCELLATION_POLL);
    }
    check_cancelled(Some(cancelled))
}

pub(crate) fn current_priority() -> Priority {
    if TRANSFER.get() || telemetry::prefetching() {
        Priority::Background
    } else {
        Priority::Interactive
    }
}

#[derive(Clone, Copy)]
struct Limits {
    concurrent: usize,
    background: usize,
    burst: f64,
    per_second: f64,
}

impl Limits {
    fn configured(mut self, id: &str) -> Self {
        if let Some(budget) = crate::providers::services::budget(id) {
            self.concurrent = self.concurrent.min(usize::from(budget.concurrent));
            self.per_second = self.per_second.min(f64::from(budget.per_second));
            self.burst = self.burst.min(self.per_second);
        }
        self
    }
}

pub(super) fn catalog(host: &str) -> Option<&'static Budget> {
    static MUSICBRAINZ: OnceLock<Budget> = OnceLock::new();
    static DEEZER: OnceLock<Budget> = OnceLock::new();
    static ITUNES: OnceLock<Budget> = OnceLock::new();
    let (slot, id, concurrent, rate) = match host {
        "musicbrainz.org" => (&MUSICBRAINZ, "musicbrainz", 1, 1.0),
        "api.deezer.com" => (&DEEZER, "deezer", 2, 4.0),
        "itunes.apple.com" => (&ITUNES, "itunes", 2, 2.0),
        _ => return None,
    };
    Some(slot.get_or_init(|| {
        Budget::new(
            Limits {
                concurrent,
                background: 0,
                burst: rate,
                per_second: rate,
            }
            .configured(id),
        )
    }))
}

struct State {
    in_flight: usize,
    background_in_flight: usize,
    tokens: f64,
    refilled: Instant,
}

pub(crate) struct Budget {
    limits: Limits,
    state: Mutex<State>,
    ready: Condvar,
}

#[must_use = "the request loses its budget slot when the guard is dropped"]
pub(crate) struct Guard {
    budget: &'static Budget,
    priority: Priority,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.budget.release(self.priority);
    }
}

impl Budget {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            state: Mutex::new(State {
                in_flight: 0,
                background_in_flight: 0,
                tokens: limits.burst,
                refilled: Instant::now(),
            }),
            ready: Condvar::new(),
        }
    }

    pub(crate) fn acquire(
        &'static self,
        priority: Priority,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Guard, ProviderError> {
        self.acquire_until(priority, cancelled, None)
    }

    pub(super) fn acquire_until(
        &'static self,
        priority: Priority,
        cancelled: Option<&AtomicBool>,
        request_deadline: Option<Instant>,
    ) -> Result<Guard, ProviderError> {
        let priority = if priority == Priority::Background && self.limits.background == 0 {
            Priority::Interactive
        } else {
            priority
        };
        let started = Instant::now();
        let deadline = started + ACQUIRE_TIMEOUT;
        let wait_until = request_deadline.map_or(deadline, |request| request.min(deadline));
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Err(error) =
                check_cancelled(cancelled).and_then(|()| check_deadline(request_deadline))
            {
                telemetry::diagnostics::budget_wait(started.elapsed());
                return Err(error);
            }
            self.refill(&mut state);
            let available = match priority {
                Priority::Interactive => state.in_flight < self.limits.concurrent,
                Priority::Background => {
                    (!TRANSFER.get() || PLAYBACK.load(Ordering::Acquire) == 0)
                        && state.background_in_flight < self.limits.background
                        && state.in_flight < self.limits.concurrent
                }
            };
            if available && state.tokens >= 1.0 {
                state.tokens -= 1.0;
                state.in_flight += 1;
                if priority == Priority::Background {
                    state.background_in_flight += 1;
                }
                let waited = started.elapsed();
                if waited > Duration::from_millis(1) {
                    telemetry::provider_budget_wait(waited);
                }
                return Ok(Guard {
                    budget: self,
                    priority,
                });
            }
            if Instant::now() >= deadline {
                telemetry::diagnostics::budget_wait(started.elapsed());
                return Err(ProviderError::new(
                    ErrorKind::Network,
                    crate::tr!("provider.busy"),
                ));
            }
            let wait = if available {
                let missing = 1.0 - state.tokens;
                Duration::from_secs_f64((missing / self.limits.per_second).clamp(0.01, 0.1))
            } else {
                CANCELLATION_POLL
            };
            let (next, _) = self
                .ready
                .wait_timeout(
                    state,
                    wait.min(wait_until.saturating_duration_since(Instant::now())),
                )
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
        }
    }

    fn refill(&self, state: &mut State) {
        let elapsed = state.refilled.elapsed().as_secs_f64();
        if elapsed <= 0.0 {
            return;
        }
        state.tokens = (state.tokens + elapsed * self.limits.per_second).min(self.limits.burst);
        state.refilled = Instant::now();
    }

    fn release(&self, priority: Priority) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.in_flight = state.in_flight.saturating_sub(1);
        if priority == Priority::Background {
            state.background_in_flight = state.background_in_flight.saturating_sub(1);
        }
        drop(state);
        self.ready.notify_all();
    }
}

fn check_cancelled(cancelled: Option<&AtomicBool>) -> Result<(), ProviderError> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(ProviderError::new(
            ErrorKind::Cancelled,
            crate::tr!("provider.request-cancelled"),
        ));
    }
    Ok(())
}

pub(super) fn check_deadline(deadline: Option<Instant>) -> Result<(), ProviderError> {
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(ProviderError::new(
            ErrorKind::Network,
            crate::tr!("provider.response-timeout"),
        ));
    }
    Ok(())
}

pub(crate) fn provider(provider: ProviderId) -> &'static Budget {
    static BUDGETS: OnceLock<[Budget; ProviderId::ALL.len()]> = OnceLock::new();
    &BUDGETS.get_or_init(|| {
        std::array::from_fn(|index| {
            let limits = match ProviderId::ALL[index] {
                ProviderId::Spotify => Limits {
                    concurrent: 4,
                    background: 1,
                    burst: 8.0,
                    per_second: 8.0,
                },
                ProviderId::YouTubeMusic => Limits {
                    concurrent: 4,
                    background: 1,
                    burst: 6.0,
                    per_second: 6.0,
                },
                ProviderId::YandexMusic => Limits {
                    concurrent: 4,
                    background: 1,
                    burst: 6.0,
                    per_second: 6.0,
                },
                ProviderId::SoundCloud => Limits {
                    concurrent: 3,
                    background: 1,
                    burst: 4.0,
                    per_second: 4.0,
                },
                ProviderId::Jellyfin | ProviderId::OpenSubsonic => Limits {
                    concurrent: 3,
                    background: 1,
                    burst: 8.0,
                    per_second: 8.0,
                },
            };
            Budget::new(limits.configured(ProviderId::ALL[index].as_str()))
        })
    })[provider_index(provider)]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Service {
    Genius,
    Lrclib,
    LastFm,
    ListenBrainz,
    PublicLinks,
    LrcRed,
}

impl Service {
    const ALL: [Self; 6] = [
        Self::Genius,
        Self::Lrclib,
        Self::LastFm,
        Self::ListenBrainz,
        Self::PublicLinks,
        Self::LrcRed,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Genius => 0,
            Self::Lrclib => 1,
            Self::LastFm => 2,
            Self::ListenBrainz => 3,
            Self::PublicLinks => 4,
            Self::LrcRed => 5,
        }
    }
}

fn service_limits(service: Service) -> Limits {
    match service {
        Service::Genius => Limits {
            concurrent: 1,
            background: 0,
            burst: 1.0,
            per_second: 1.0,
        },
        Service::Lrclib => Limits {
            concurrent: 2,
            background: 0,
            burst: 4.0,
            per_second: 4.0,
        },
        Service::LrcRed => Limits {
            concurrent: 1,
            background: 0,
            burst: 1.0,
            per_second: 1.0,
        },
        Service::LastFm => Limits {
            concurrent: 1,
            background: 0,
            burst: 1.0,
            per_second: 1.0,
        },
        Service::ListenBrainz => Limits {
            concurrent: 1,
            background: 0,
            burst: 1.0,
            per_second: 1.0,
        },
        Service::PublicLinks => Limits {
            concurrent: 4,
            background: 1,
            burst: 8.0,
            per_second: 8.0,
        },
    }
}

pub(crate) fn service(service: Service) -> &'static Budget {
    #[cfg(test)]
    {
        test_service(service)
    }
    #[cfg(not(test))]
    {
        global_service(service)
    }
}

#[cfg(not(test))]
fn global_service(service: Service) -> &'static Budget {
    static BUDGETS: OnceLock<[Budget; Service::ALL.len()]> = OnceLock::new();
    &BUDGETS.get_or_init(|| {
        std::array::from_fn(|index| Budget::new(service_limits(Service::ALL[index])))
    })[service.index()]
}

#[cfg(test)]
fn test_service(service: Service) -> &'static Budget {
    thread_local! {
        static BUDGETS: [&'static Budget; Service::ALL.len()] = std::array::from_fn(|index| {
            let budget: &'static Budget =
                Box::leak(Box::new(Budget::new(service_limits(Service::ALL[index]))));
            budget
        });
    }
    BUDGETS.with(|budgets| budgets[service.index()])
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Barrier, mpsc},
        thread,
    };

    use super::*;

    fn leak(limits: Limits) -> &'static Budget {
        Box::leak(Box::new(Budget::new(limits)))
    }

    fn limits(concurrent: usize, background: usize, per_second: f64) -> Limits {
        Limits {
            concurrent,
            background,
            burst: per_second,
            per_second,
        }
    }

    #[test]
    fn a_full_provider_waits_for_a_running_request_and_then_proceeds() {
        let budget = leak(limits(1, 0, 1_000.0));
        let first = budget.acquire(Priority::Interactive, None).unwrap();
        let (started, waiting) = mpsc::channel();
        let (release, waited) = mpsc::channel();
        let worker = thread::spawn(move || {
            started.send(()).unwrap();
            let _second = budget.acquire(Priority::Interactive, None).unwrap();
            waited.recv().unwrap();
        });
        waiting.recv().unwrap();
        thread::sleep(Duration::from_millis(80));
        drop(first);
        release.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn background_transfer_waits_for_playback_and_restores_priority() {
        let active = playback_priority();
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let cancel = &cancel;
            scope.spawn(move || {
                transfer_priority(|| {
                    assert_eq!(current_priority(), Priority::Background);
                    tx.send(()).unwrap();
                    yield_to_playback(cancel).unwrap();
                });
                assert_eq!(current_priority(), Priority::Interactive);
                tx.send(()).unwrap();
            });
            rx.recv().unwrap();
            assert!(rx.recv_timeout(Duration::from_millis(60)).is_err());
            drop(active);
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        });
    }

    #[test]
    fn providers_do_not_share_concurrency_budgets() {
        let a = leak(limits(1, 0, 1_000.0));
        let b = leak(limits(1, 0, 1_000.0));
        let first = a.acquire(Priority::Interactive, None).unwrap();
        assert!(b.acquire(Priority::Interactive, None).is_ok());
        drop(first);
        assert!(a.acquire(Priority::Interactive, None).is_ok());
    }

    #[test]
    fn service_budgets_are_isolated_between_test_threads() {
        let here = service(Service::LastFm) as *const Budget as usize;
        let there = thread::spawn(|| service(Service::LastFm) as *const Budget as usize)
            .join()
            .unwrap();
        assert_ne!(here, there);
    }

    #[test]
    fn background_requests_leave_a_slot_for_interactive_work() {
        let budget = leak(limits(2, 1, 1_000.0));
        let background = budget.acquire(Priority::Background, None).unwrap();
        let (started, waiting) = mpsc::channel();
        let worker = thread::spawn(move || {
            started.send(()).unwrap();
            let _second = budget.acquire(Priority::Background, None).unwrap();
        });
        waiting.recv().unwrap();
        thread::sleep(Duration::from_millis(80));
        assert!(
            budget.acquire(Priority::Interactive, None).is_ok(),
            "the interactive request must keep the second slot"
        );
        drop(background);
        worker.join().unwrap();
    }

    #[test]
    fn a_cancelled_waiter_does_not_take_a_slot() {
        let budget = leak(limits(1, 0, 1_000.0));
        let _first = budget.acquire(Priority::Interactive, None).unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let (started, waiting) = mpsc::channel();
        let worker = thread::spawn(move || {
            started.send(()).unwrap();
            budget.acquire(Priority::Interactive, Some(&flag))
        });
        waiting.recv().unwrap();
        cancelled.store(true, Ordering::Relaxed);
        let error = worker
            .join()
            .unwrap()
            .err()
            .expect("the cancelled waiter must not receive a slot");
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }

    #[test]
    fn a_service_without_a_background_lane_runs_background_work_interactively() {
        let budget = leak(limits(1, 0, 1_000.0));
        assert!(budget.acquire(Priority::Background, None).is_ok());
    }

    #[test]
    fn the_prefetch_body_marker_selects_the_background_lane() {
        assert_eq!(current_priority(), Priority::Interactive);
        telemetry::prefetch_body_bytes(|| assert_eq!(current_priority(), Priority::Background));
        assert_eq!(current_priority(), Priority::Interactive);
    }

    #[test]
    fn a_rate_limited_provider_delays_the_next_request() {
        let budget = leak(limits(8, 1, 5.0));
        let barrier = Arc::new(Barrier::new(6));
        let started = Instant::now();
        let workers: Vec<_> = (0..6)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    let _guard = budget.acquire(Priority::Interactive, None).unwrap();
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        assert!(
            started.elapsed() >= Duration::from_millis(120),
            "the sixth request must wait for another token"
        );
    }
}
