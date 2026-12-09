use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, atomic::AtomicBool, atomic::Ordering},
    time::Duration,
};

use crate::{
    providers::{ErrorKind, ProviderError},
    telemetry::diagnostics::{Endpoint, FlightId},
};

const POLL: Duration = Duration::from_millis(40);

struct Slot<K, V> {
    key: K,
    diagnostics: Option<FlightId>,
    state: Mutex<Option<Result<V, ProviderError>>>,
    finished: Condvar,
}

pub(crate) struct Flight<K, V> {
    pending: Mutex<Vec<Arc<Slot<K, V>>>>,
    endpoint: Option<Endpoint>,
}

impl<K, V> Flight<K, V> {
    #[cfg(test)]
    pub(crate) const fn new() -> Self {
        Self {
            pending: Mutex::new(Vec::new()),
            endpoint: None,
        }
    }

    pub(crate) const fn named(endpoint: Endpoint) -> Self {
        Self {
            pending: Mutex::new(Vec::new()),
            endpoint: Some(endpoint),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Cancelled,
        message: crate::tr!("provider.request-cancelled").into(),
    }
}

impl<K: Clone + Eq, V: Clone> Flight<K, V> {
    pub(crate) fn run(
        &self,
        key: &K,
        cancelled_flag: Option<&AtomicBool>,
        load: impl FnOnce() -> Result<V, ProviderError>,
    ) -> Result<V, ProviderError> {
        let mut load = Some(load);
        let mut retried = false;
        loop {
            check_cancelled(cancelled_flag)?;
            let (slot, leader) = {
                let mut pending = lock(&self.pending);
                if let Some(slot) = pending.iter().find(|slot| &slot.key == key) {
                    (Arc::clone(slot), false)
                } else {
                    let slot = Arc::new(Slot {
                        key: key.clone(),
                        diagnostics: FlightId::new(),
                        state: Mutex::new(None),
                        finished: Condvar::new(),
                    });
                    pending.push(Arc::clone(&slot));
                    (slot, true)
                }
            };
            if leader {
                if let Some(trace) = slot.diagnostics {
                    trace.event(self.endpoint, "flight_leader");
                }
                return run_leader(self, slot, load.take().expect("one leader load"));
            }
            if let Some(trace) = slot.diagnostics {
                trace.event(self.endpoint, "flight_follower");
            }
            loop {
                check_cancelled(cancelled_flag)?;
                let state = lock(&slot.state);
                if let Some(result) = state.as_ref() {
                    if !retried
                        && result
                            .as_ref()
                            .is_err_and(|error| error.kind == ErrorKind::Cancelled)
                    {
                        break;
                    }
                    if let Some(trace) = slot.diagnostics {
                        trace.event(self.endpoint, "flight_shared_result");
                    }
                    return result.clone();
                }
                let (_state, _) = slot
                    .finished
                    .wait_timeout(state, POLL)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            retried = true;
        }
    }
}

fn run_leader<K: Clone + Eq, V: Clone>(
    flight: &Flight<K, V>,
    slot: Arc<Slot<K, V>>,
    load: impl FnOnce() -> Result<V, ProviderError>,
) -> Result<V, ProviderError> {
    let leader = Leader {
        flight,
        slot,
        completed: false,
    };
    let result = load();
    leader.finish(result)
}

struct Leader<'a, K, V> {
    flight: &'a Flight<K, V>,
    slot: Arc<Slot<K, V>>,
    completed: bool,
}

impl<K, V: Clone> Leader<'_, K, V> {
    fn finish(mut self, result: Result<V, ProviderError>) -> Result<V, ProviderError> {
        self.publish(|| result.clone());
        result
    }
}

impl<K, V> Leader<'_, K, V> {
    fn publish(&mut self, result: impl FnOnce() -> Result<V, ProviderError>) {
        lock(&self.flight.pending).retain(|slot| !Arc::ptr_eq(slot, &self.slot));
        let result = result();
        *lock(&self.slot.state) = Some(result);
        self.completed = true;
        self.slot.finished.notify_all();
    }
}

impl<K, V> Drop for Leader<'_, K, V> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        self.publish(|| Err(cancelled()));
    }
}

fn check_cancelled(flag: Option<&AtomicBool>) -> Result<(), ProviderError> {
    if flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(cancelled());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, thread};

    use super::*;

    #[test]
    fn concurrent_callers_share_one_load() {
        let flight = Flight::new();
        let key = "fixture";
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        thread::scope(|scope| {
            let flight = &flight;
            let leader = scope.spawn(move || {
                flight.run(&key, None, move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                    Ok(7)
                })
            });
            ready.recv().unwrap();
            let (loaded, second_load) = mpsc::channel();
            let follower = scope.spawn(move || {
                flight.run(&key, None, move || {
                    loaded.send(()).unwrap();
                    Ok(0)
                })
            });
            thread::sleep(Duration::from_millis(60));
            release.send(()).unwrap();
            assert_eq!(leader.join().unwrap().unwrap(), 7);
            assert_eq!(follower.join().unwrap().unwrap(), 7);
            assert!(second_load.try_recv().is_err());
        });
    }

    #[test]
    fn a_completed_flight_allows_a_new_load() {
        let flight = Flight::new();
        assert_eq!(flight.run(&"key", None, || Ok(1)).unwrap(), 1);
        assert_eq!(flight.run(&"key", None, || Ok(2)).unwrap(), 2);
    }

    #[test]
    fn a_cancelled_slot_is_unregistered_before_publication() {
        let flight = Flight::<_, u8>::new();
        let slot = Arc::new(Slot {
            key: "key",
            diagnostics: None,
            state: Mutex::new(None),
            finished: Condvar::new(),
        });
        lock(&flight.pending).push(Arc::clone(&slot));
        let mut leader = Leader {
            flight: &flight,
            slot: Arc::clone(&slot),
            completed: false,
        };
        let (publishing, ready) = mpsc::sync_channel(0);
        let (permit, resume) = mpsc::sync_channel(0);
        thread::scope(|scope| {
            let finishing = scope.spawn(move || {
                leader.publish(|| {
                    publishing.send(()).unwrap();
                    resume.recv().unwrap();
                    Err(cancelled())
                });
            });
            ready.recv().unwrap();
            let unregistered = flight
                .pending
                .try_lock()
                .is_ok_and(|pending| pending.is_empty());
            let unpublished = slot.state.try_lock().is_ok_and(|state| state.is_none());
            permit.send(()).unwrap();
            finishing.join().unwrap();
            assert!(unregistered && unpublished);
            assert_eq!(
                lock(&slot.state)
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap_err()
                    .kind,
                ErrorKind::Cancelled
            );
            assert_eq!(flight.run(&"key", None, || Ok(9)).unwrap(), 9);
        });
    }

    #[test]
    fn a_waiter_retries_when_the_leader_was_cancelled_but_the_waiter_was_not() {
        let flight = Flight::new();
        let key = "leader-cancel";
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        thread::scope(|scope| {
            let flight = &flight;
            let leader = scope.spawn(move || {
                flight.run(&key, None, move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                    Err(cancelled())
                })
            });
            ready.recv().unwrap();
            let waiter = scope.spawn(move || flight.run(&key, None, || Ok(9)));
            thread::sleep(Duration::from_millis(60));
            release.send(()).unwrap();
            assert_eq!(
                leader.join().unwrap().unwrap_err().kind,
                ErrorKind::Cancelled
            );
            assert_eq!(waiter.join().unwrap().unwrap(), 9);
        });
    }

    #[test]
    fn cancelled_waiters_leave_the_flight() {
        let flight = Flight::new();
        let key = "cancel";
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        thread::scope(|scope| {
            let flight = &flight;
            scope.spawn(move || {
                flight.run(&key, None, move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                    Ok(1)
                })
            });
            ready.recv().unwrap();
            let flag = AtomicBool::new(true);
            let error = flight
                .run(&key, Some(&flag), || panic!("cancelled wait"))
                .unwrap_err();
            assert_eq!(error.kind, ErrorKind::Cancelled);
            release.send(()).unwrap();
        });
    }
}
