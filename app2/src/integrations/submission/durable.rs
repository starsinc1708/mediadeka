use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::{
    super::{
        personalization::Error,
        scrobble::{
            ListenBrainzAccount, Play,
            listenbrainz::{error_message, listen},
        },
    },
    Delivery, Kind, Service, SharedConsent,
};
use crate::storage::Store;

pub(crate) struct Claim {
    pub id: i64,
    pub lease: i64,
    pub attempts: u32,
    pub historical: bool,
    pub payload: String,
}

struct Session {
    account: ListenBrainzAccount,
    stop: Arc<AtomicBool>,
    permit: Arc<AtomicBool>,
    deliveries: async_channel::Sender<Delivery>,
}

impl Session {
    fn notify(&self, result: Result<(), String>) {
        let _ = self.deliveries.try_send(Delivery {
            service: Service::ListenBrainz,
            permit: self.permit.clone(),
            result,
        });
    }

    fn send(&self, store: &Store, claim: &Claim) -> Result<Result<(), Error>, String> {
        if self.stop.load(Ordering::Acquire) || !self.permit.load(Ordering::Acquire) {
            return Ok(Err(Error::Cancelled));
        }
        let Ok(item) = serde_json::from_str(&claim.payload) else {
            return Ok(Err(Error::Rejected));
        };
        if !store
            .may_send_listenbrainz_claim(&self.account.revision, claim, now())
            .map_err(|error| error.to_string())?
            || self.stop.load(Ordering::Acquire)
            || !self.permit.load(Ordering::Acquire)
        {
            return Ok(Err(Error::Cancelled));
        }
        Ok(self
            .account
            .client()
            .submit_frozen(item, claim.historical, &self.stop))
    }

    fn drain_one(&self, store: &Store) -> Result<bool, String> {
        let revision = &self.account.revision;
        let Some(claim) = store
            .claim_listenbrainz(revision, now())
            .map_err(|e| e.to_string())?
        else {
            return Ok(false);
        };
        let result = match self.send(store, &claim) {
            Ok(result) => result,
            Err(error) => {
                let _ = store.finish_listenbrainz(revision, &claim, now(), &Err(Error::Cancelled));
                return Err(error);
            }
        };
        store
            .finish_listenbrainz(revision, &claim, now(), &result)
            .map_err(|e| e.to_string())?;
        let again = result.is_ok() || matches!(result, Err(Error::Rejected));
        if !matches!(result, Err(Error::Cancelled)) {
            self.notify(result.map_err(error_message));
        }
        Ok(again)
    }
}

struct Persisting {
    started: SystemTime,
    state: Arc<AtomicU8>,
    submitted: Instant,
}

pub(super) struct Worker {
    session: Arc<Session>,
    wake: mpsc::SyncSender<()>,
    persisting: Option<Persisting>,
}

impl Worker {
    pub(super) fn start(
        account: ListenBrainzAccount,
        permit: Arc<AtomicBool>,
        deliveries: async_channel::Sender<Delivery>,
    ) -> Result<Self, String> {
        let (wake, receiver) = mpsc::sync_channel(1);
        let session = Arc::new(Session {
            account,
            permit,
            deliveries,
            stop: Arc::new(AtomicBool::new(false)),
        });
        let task = session.clone();
        thread::Builder::new()
            .name("mediadeka-listenbrainz-outbox".into())
            .spawn(move || {
                while !task.stop.load(Ordering::Acquire) {
                    let result = Store::open_default()
                        .map_err(|e| e.to_string())
                        .and_then(|store| task.drain_one(&store));
                    match result {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(error) => task.notify(Err(error)),
                    }
                    if matches!(
                        receiver.recv_timeout(Duration::from_secs(30)),
                        Err(mpsc::RecvTimeoutError::Disconnected)
                    ) {
                        break;
                    }
                }
            })
            .map_err(|_| crate::tr!("scrobble.worker-failed").to_owned())?;
        Ok(Self {
            session,
            wake,
            persisting: None,
        })
    }

    pub(super) fn enqueue(&mut self, play: &Play, gate: Arc<SharedConsent>) -> bool {
        if let Some(pending) = &self.persisting
            && pending.started == play.at
        {
            match pending.state.load(Ordering::Acquire) {
                1 => return true,
                0 => return false,
                _ if pending.submitted.elapsed() < Duration::from_secs(30) => return false,
                _ => {}
            }
        }
        let state = Arc::new(AtomicU8::new(0));
        self.persisting = Some(Persisting {
            started: play.at,
            state: state.clone(),
            submitted: Instant::now(),
        });
        let result_state = state.clone();
        let revision = gate.revision();
        let item = listen(play);
        let session = self.session.clone();
        let wake = self.wake.clone();
        let scheduled = crate::runtime::database().try_spawn(move || {
            if !gate.allows_at(Kind::Scrobble, revision) {
                result_state.store(2, Ordering::Release);
                return;
            }
            match Store::open_default()
                .and_then(|store| store.enqueue_listenbrainz(&session.account.revision, &item))
            {
                Ok(()) => {
                    result_state.store(1, Ordering::Release);
                    let _ = wake.try_send(());
                }
                Err(error) => {
                    result_state.store(2, Ordering::Release);
                    session.notify(Err(error.to_string()));
                }
            }
        });
        if !scheduled {
            state.store(2, Ordering::Release);
            self.session
                .notify(Err(crate::tr!("scrobble.queue-failed").into()));
        }
        false
    }

    pub(super) fn wake(&self) {
        let _ = self.wake.try_send(());
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.session.stop.store(true, Ordering::Release);
        self.wake();
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .try_into()
        .unwrap_or(i64::MAX)
}
