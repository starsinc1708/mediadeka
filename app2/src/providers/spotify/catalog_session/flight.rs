use super::*;
use std::time::Instant;
use tokio::{sync::watch, task::AbortHandle};

const RECONNECT_DELAY: Duration = Duration::from_secs(2);
type Connection = Result<Arc<ApSession>, ProviderError>;
type Waiter = watch::Receiver<Option<Connection>>;

enum State {
    Idle,
    Connecting(Waiter, AbortHandle, usize),
    Ready(Arc<ApSession>, Instant),
    Failed(ProviderError, Option<Instant>),
    Closed,
}

pub(super) struct Slot {
    pub(super) binding: Arc<Binding>,
    pub(super) client_id: String,
    pub(super) closed: watch::Sender<bool>,
    state: Mutex<State>,
}

impl Slot {
    pub(super) fn new(binding: Arc<Binding>, client_id: &str) -> Self {
        Self {
            binding,
            client_id: client_id.to_owned(),
            closed: watch::channel(false).0,
            state: Mutex::new(State::Idle),
        }
    }

    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.closed.send_replace(true);
        match std::mem::replace(&mut *state, State::Closed) {
            State::Connecting(_, task, _) => task.abort(),
            State::Ready(session, _) => session.0.shutdown(),
            _ => {}
        }
    }

    pub(super) async fn acquire(
        self: &Arc<Self>,
        saved: &SpotifySessionCredentials,
        cancelled: &AtomicBool,
        parent: Option<SpotifyPhases>,
    ) -> Connection {
        let (mut waiter, joined) = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match &*state {
                State::Closed => return Err(obsolete()),
                State::Ready(session, _) if !session.0.is_invalid() => {
                    SpotifyPhase::start(parent, "reuse_ready").finish(None);
                    return Ok(session.clone());
                }
                State::Ready(_, opened) if opened.elapsed() < RECONNECT_DELAY => {
                    return Err(disconnected());
                }
                State::Failed(error, retry) if retry.is_none_or(|at| at > Instant::now()) => {
                    return Err(error.clone());
                }
                _ => {}
            }
            if let State::Connecting(rx, _, n) = &mut *state {
                *n += 1;
                (rx.clone(), true)
            } else {
                let (tx, rx) = watch::channel(None);
                let slot = self.clone();
                let saved = saved.clone();
                let flight_id = rx.clone();
                let task = tokio::spawn(async move {
                    let result = connect_ap(&slot.client_id, None, Some(&saved), None, parent)
                        .await
                        .map(Arc::new);
                    let result = match result {
                        Ok(ap) => {
                            let binding = slot.binding.clone();
                            tokio::task::spawn_blocking(move || binding.current())
                                .await
                                .map_err(|_| unavailable())
                                .and_then(|r| r)
                                .map(|()| ap)
                        }
                        Err(e) => Err(e),
                    };
                    let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if !matches!(&*state, State::Connecting(active, _, _) if active.same_channel(&flight_id))
                    {
                        return;
                    }
                    *state = match &result {
                        Ok(session) => State::Ready(session.clone(), Instant::now()),
                        Err(e) => State::Failed(
                            e.clone(),
                            (!matches!(
                                e.kind,
                                ErrorKind::Expired | ErrorKind::Revoked | ErrorKind::Rejected
                            ))
                            .then(|| Instant::now() + RECONNECT_DELAY),
                        ),
                    };
                    tx.send_replace(Some(result));
                });
                *state = State::Connecting(rx.clone(), task.abort_handle(), 1);
                (rx, false)
            }
        };
        let _interest = Interest(self, waiter.clone());
        let phase = SpotifyPhase::start(
            parent,
            if joined {
                "wait_shared_connection"
            } else {
                "await_connection"
            },
        );
        let result = interruptible(
            async {
                let value = waiter
                    .wait_for(|r| r.is_some())
                    .await
                    .map_err(|_| obsolete())?;
                value.as_ref().cloned().ok_or_else(unavailable)?
            },
            Some(cancelled),
        )
        .await
        .and_then(|r| r);
        phase.finish(category(&result));
        result
    }
}

struct Interest<'a>(&'a Slot, Waiter);

impl Drop for Interest<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let State::Connecting(rx, task, remaining) = &mut *state
            && rx.same_channel(&self.1)
        {
            *remaining -= 1;
            if *remaining == 0 {
                task.abort();
                *state = State::Idle;
            }
        }
    }
}

fn disconnected() -> ProviderError {
    ProviderError::new(
        ErrorKind::Network,
        crate::tr!("provider.spotify.verification-network"),
    )
}
