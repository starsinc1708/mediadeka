use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::Notify;

use crate::{
    providers::{ErrorKind, ProviderError, ProviderId},
    telemetry::{self, CatalogRead, diagnostics::FlightId},
};

type ReadResult<T> = Result<T, ProviderError>;
const CANCELLATION_POLL: Duration = Duration::from_millis(40);

struct Flight<K, T, P> {
    key: K,
    diagnostics: Option<FlightId>,
    state: Mutex<FlightState<T, P>>,
    completed: Condvar,
    ready: Notify,
}

struct FlightState<T, P> {
    result: Option<ReadResult<T>>,
    progress: Vec<P>,
}

pub(crate) struct SharedReads<K, T, P = ()> {
    pending: Mutex<Vec<Arc<Flight<K, T, P>>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<K: Clone + Eq, T: Clone, P: Clone> SharedReads<K, T, P> {
    pub(crate) const fn new() -> Self {
        Self {
            pending: Mutex::new(Vec::new()),
        }
    }

    fn join(&self, key: &K) -> (Arc<Flight<K, T, P>>, bool) {
        let mut pending = lock(&self.pending);
        if let Some(flight) = pending.iter().find(|flight| &flight.key == key) {
            return (Arc::clone(flight), false);
        }
        let flight = Arc::new(Flight {
            key: key.clone(),
            diagnostics: FlightId::new(),
            state: Mutex::new(FlightState {
                result: None,
                progress: Vec::new(),
            }),
            completed: Condvar::new(),
            ready: Notify::new(),
        });
        pending.push(Arc::clone(&flight));
        (flight, true)
    }

    pub(crate) fn read_with_progress(
        &self,
        key: &K,
        cancelled: &AtomicBool,
        notify: impl Fn(&P),
        load: impl FnOnce(&dyn Fn(P)) -> ReadResult<T>,
    ) -> ReadResult<T> {
        loop {
            check_cancelled(cancelled)?;
            let (flight, leader) = self.join(key);
            if leader {
                if let Some(trace) = flight.diagnostics {
                    trace.event(None, "flight_leader");
                }
                let _active = telemetry::CatalogFlight::start();
                let leader = Leader {
                    reads: self,
                    flight,
                    completed: false,
                };
                let result = load(&|progress| {
                    if check_cancelled(cancelled).is_ok() {
                        lock(&leader.flight.state).progress.push(progress.clone());
                        leader.flight.completed.notify_all();
                        notify(&progress);
                    }
                })
                .and_then(|value| {
                    check_cancelled(cancelled)?;
                    Ok(value)
                });
                leader.complete(result.clone());
                return result;
            }

            telemetry::joined_read();
            if let Some(trace) = flight.diagnostics {
                trace.event(None, "flight_follower");
            }
            let mut delivered = 0;
            loop {
                check_cancelled(cancelled)?;
                let state = lock(&flight.state);
                if state.result.as_ref().is_some_and(|result| {
                    result
                        .as_ref()
                        .is_err_and(|error| error.kind == ErrorKind::Cancelled)
                }) {
                    break;
                }
                if let Some(progress) = state.progress.get(delivered).cloned() {
                    delivered += 1;
                    drop(state);
                    check_cancelled(cancelled)?;
                    notify(&progress);
                } else if let Some(result) = state.result.as_ref() {
                    if let Some(trace) = flight.diagnostics {
                        trace.event(None, "flight_shared_result");
                    }
                    return result.clone();
                } else {
                    let (_state, _) = flight
                        .completed
                        .wait_timeout(state, CANCELLATION_POLL)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            // If the leading caller changed route, an interested waiter can retry.
        }
    }
}

impl<K: Clone + Eq, T: Clone> SharedReads<K, T> {
    pub(crate) fn read(
        &self,
        key: &K,
        cancelled: &AtomicBool,
        load: impl FnOnce() -> ReadResult<T>,
    ) -> ReadResult<T> {
        self.read_with_progress(key, cancelled, |_| {}, |_| load())
    }

    pub(crate) async fn read_async<F: Future<Output = ReadResult<T>>>(
        &self,
        key: &K,
        cancelled: &AtomicBool,
        load: impl FnOnce() -> F,
    ) -> ReadResult<T> {
        loop {
            check_cancelled(cancelled)?;
            let (flight, leader) = self.join(key);
            if leader {
                if let Some(trace) = flight.diagnostics {
                    trace.event(None, "flight_leader");
                }
                let _active = telemetry::CatalogFlight::start();
                let leader = Leader {
                    reads: self,
                    flight,
                    completed: false,
                };
                let result = load().await.and_then(|value| {
                    check_cancelled(cancelled)?;
                    Ok(value)
                });
                leader.complete(result.clone());
                return result;
            }

            telemetry::joined_read();
            if let Some(trace) = flight.diagnostics {
                trace.event(None, "flight_follower");
            }
            loop {
                let ready = flight.ready.notified();
                check_cancelled(cancelled)?;
                let result = lock(&flight.state).result.clone();
                match result {
                    Some(Err(error)) if error.kind == ErrorKind::Cancelled => break,
                    Some(result) => {
                        if let Some(trace) = flight.diagnostics {
                            trace.event(None, "flight_shared_result");
                        }
                        return result;
                    }
                    None => {
                        let handle =
                            crate::runtime::async_handle().ok_or_else(|| ProviderError {
                                kind: ErrorKind::Unavailable,
                                message: "Недоступен планировщик ожидания каталога.".into(),
                            })?;
                        let wait = {
                            let _entered = handle.enter();
                            tokio::time::timeout(CANCELLATION_POLL, ready)
                        };
                        let _ = wait.await;
                    }
                }
            }
        }
    }
}

struct Leader<'a, K, T, P> {
    reads: &'a SharedReads<K, T, P>,
    flight: Arc<Flight<K, T, P>>,
    completed: bool,
}

impl<K, T, P> Leader<'_, K, T, P> {
    fn complete(mut self, result: ReadResult<T>) {
        self.publish(result);
    }

    fn publish(&mut self, result: ReadResult<T>) {
        let cancelled = result
            .as_ref()
            .is_err_and(|error| error.kind == ErrorKind::Cancelled);
        let abandoned = {
            let mut pending = lock(&self.reads.pending);
            let mut state = lock(&self.flight.state);
            pending.retain(|flight| !Arc::ptr_eq(flight, &self.flight));
            let abandoned = if cancelled {
                std::mem::take(&mut state.progress)
            } else {
                Vec::new()
            };
            state.result = Some(result);
            abandoned
        };
        self.completed = true;
        self.flight.completed.notify_all();
        self.flight.ready.notify_waiters();
        drop(abandoned);
    }
}

impl<K, T, P> Drop for Leader<'_, K, T, P> {
    fn drop(&mut self) {
        if !self.completed {
            self.publish(Err(cancelled_error()));
        }
    }
}

pub(crate) fn check_cancelled(cancelled: &AtomicBool) -> Result<(), ProviderError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(cancelled_error())
    } else {
        Ok(())
    }
}

pub(crate) fn trace_source<T>(
    provider: ProviderId,
    cancelled: &AtomicBool,
    load: impl FnOnce() -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    check_cancelled(cancelled)?;
    let started = Instant::now();
    let result = load();
    let status = match &result {
        _ if cancelled.load(Ordering::Relaxed) => CatalogRead::Cancelled,
        Err(error) if error.kind == ErrorKind::Cancelled => CatalogRead::Cancelled,
        Err(_) => CatalogRead::Failed,
        Ok(_) => CatalogRead::Completed,
    };
    telemetry::catalog_source_read(provider, started.elapsed(), status);
    check_cancelled(cancelled)?;
    result
}

fn cancelled_error() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Cancelled,
        message: "Загрузка прервана.".into(),
    }
}

pub(crate) fn cache_cleared() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Unavailable,
        message: "Снимки каталога очищены. Повторите загрузку страницы.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::sync_channel, thread, time::Instant};

    #[test]
    fn concurrent_catalog_reads_share_one_load_and_isolate_stores() {
        let reads = &SharedReads::new();
        let key = "pending-test-store";
        let flag = AtomicBool::new(false);
        let (started, running) = sync_channel(0);
        let (release, wait) = sync_channel(0);
        thread::scope(|scope| {
            let flag = &flag;
            let first = scope.spawn(move || {
                reads.read(&key, flag, || {
                    started.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(3)).unwrap();
                    Ok(Arc::new("Shared"))
                })
            });
            running.recv_timeout(Duration::from_secs(3)).unwrap();
            let second = scope.spawn(|| {
                reads.read(&key, flag, || {
                    panic!("a concurrent read started another load")
                })
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if lock(&reads.pending)
                    .iter()
                    .any(|flight| flight.key == key && Arc::strong_count(flight) > 2)
                {
                    break;
                }
                assert!(Instant::now() < deadline, "the second caller did not join");
                thread::yield_now();
            }
            let isolated = reads
                .read(&"other-pending-test-store", flag, || Ok(Arc::new("Other")))
                .unwrap();
            release.send(()).unwrap();
            assert!(Arc::ptr_eq(
                &first.join().unwrap().unwrap(),
                &second.join().unwrap().unwrap()
            ));
            assert_eq!(*isolated, "Other");
        });
    }

    #[test]
    fn cancelled_async_follower_leaves_the_other_readers_running() {
        let run = async {
            let reads = SharedReads::new();
            let key = "genius-details";
            let live = AtomicBool::new(false);
            let cancelled = AtomicBool::new(false);
            let (release, hold) = tokio::sync::oneshot::channel::<()>();
            let leader = reads.read_async(&key, &live, || async {
                hold.await.unwrap();
                Ok(17)
            });
            let leaving = reads.read_async(&key, &cancelled, || async { panic!("duplicate load") });
            let staying = reads.read_async(&key, &live, || async { panic!("duplicate load") });
            tokio::pin!(leader, leaving, staying);
            {
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                assert!(leader.as_mut().poll(&mut cx).is_pending());
                assert!(leaving.as_mut().poll(&mut cx).is_pending());
                assert!(staying.as_mut().poll(&mut cx).is_pending());
            }
            cancelled.store(true, Ordering::Relaxed);
            let error = leaving.await.unwrap_err();
            assert_eq!(error.kind, ErrorKind::Cancelled);
            release.send(()).unwrap();
            assert_eq!(leader.await.unwrap(), 17);
            assert_eq!(staying.await.unwrap(), 17);
        };
        let bounded = {
            let _entered = crate::runtime::async_handle().unwrap().enter();
            tokio::time::timeout(Duration::from_secs(2), run)
        };
        crate::runtime::wait(bounded).expect("cancelled follower waited for upstream");
    }

    #[test]
    fn joining_catalog_read_replays_received_pages_before_completion() {
        let reads = &SharedReads::<_, _, usize>::new();
        let flag = &AtomicBool::new(false);
        let (first_page, ready) = sync_channel(0);
        let (release, hold) = sync_channel(0);
        let (pages, observed) = sync_channel(2);
        thread::scope(|scope| {
            let leader = scope.spawn(move || {
                reads.read_with_progress(
                    &"playlist",
                    flag,
                    |_| {},
                    |publish| {
                        publish(200);
                        first_page.send(()).unwrap();
                        hold.recv_timeout(Duration::from_secs(3)).unwrap();
                        publish(400);
                        Ok(420)
                    },
                )
            });
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            let follower = scope.spawn(move || {
                reads.read_with_progress(
                    &"playlist",
                    flag,
                    |page| pages.send(*page).unwrap(),
                    |_| panic!("joining a paginated read started another load"),
                )
            });
            assert_eq!(observed.recv_timeout(Duration::from_secs(3)).unwrap(), 200);
            release.send(()).unwrap();
            assert_eq!(observed.recv_timeout(Duration::from_secs(3)).unwrap(), 400);
            assert_eq!(leader.join().unwrap().unwrap(), 420);
            assert_eq!(follower.join().unwrap().unwrap(), 420);
        });
    }
}
