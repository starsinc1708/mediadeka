use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use async_channel::Sender;

use crate::{
    music::sound,
    playback::{PREFETCH_TAIL, QueueEntry},
};

use super::{Resolved, speculative};

const PREPARED_LIFETIME: Duration = Duration::from_secs(45);
const RENEW_AFTER: Duration = PREPARED_LIFETIME.saturating_sub(PREFETCH_TAIL);
const RETRY_DELAY: Duration = Duration::from_secs(5);
const MAX_ATTEMPTS: usize = 3;
const CANCELLATION_POLL: Duration = Duration::from_millis(250);

fn retry_delay(attempts: usize) -> Option<Duration> {
    (attempts < MAX_ATTEMPTS).then_some(RETRY_DELAY)
}

fn wait_for_retry(cancelled: &AtomicBool) -> bool {
    let deadline = Instant::now() + RETRY_DELAY;
    while Instant::now() < deadline {
        if cancelled.load(Ordering::Acquire) {
            return false;
        }
        thread::sleep(CANCELLATION_POLL.min(deadline.saturating_duration_since(Instant::now())));
    }
    !cancelled.load(Ordering::Acquire)
}

#[derive(Clone, Default)]
pub(in crate::playback::worker::driver) struct Ticket(Arc<SharedTicket>);

#[derive(Default)]
struct SharedTicket {
    value: Mutex<Option<(Instant, Resolved)>>,
    cancelled: AtomicBool,
    finished: AtomicBool,
}

impl Ticket {
    pub(super) fn ready(&self) -> Option<Resolved> {
        self.with_ready(Resolved::clone)
    }

    fn with_ready<T>(&self, inspect: impl FnOnce(&Resolved) -> T) -> Option<T> {
        let value = self.0.value.lock().ok()?;
        let (prepared, stream) = value.as_ref()?;
        (prepared.elapsed() < PREPARED_LIFETIME && !self.0.cancelled.load(Ordering::Acquire))
            .then(|| inspect(stream))
    }

    fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
    }

    fn expires_before_track_end(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
            && self.0.value.lock().is_ok_and(|value| {
                value
                    .as_ref()
                    .is_none_or(|(prepared, _)| prepared.elapsed() >= RENEW_AFTER)
            })
    }
}

#[derive(Clone)]
struct Task {
    entry: Arc<QueueEntry>,
    ticket: Ticket,
}

impl Task {
    fn cancel(&self) {
        self.ticket.cancel();
        #[cfg(test)]
        tests::observe(tests::Event::Cancelled(self.entry.index));
    }
}

pub(in crate::playback::worker::driver) struct Prefetch {
    requests: Arc<Mutex<Option<Task>>>,
    wake: Sender<()>,
    upcoming: Option<Task>,
}

impl Prefetch {
    pub(in crate::playback::worker::driver) fn spawn() -> Result<Self, String> {
        let (wake, queue) = async_channel::bounded::<()>(1);
        let requests = Arc::new(Mutex::new(None));
        let pending = Arc::clone(&requests);
        thread::Builder::new()
            .name("mediadeka-audio-prefetch".into())
            .spawn(move || {
                while queue.recv_blocking().is_ok() {
                    let Some(Task { entry, ticket }) = pending
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take()
                    else {
                        continue;
                    };
                    let mut attempts = 0;
                    loop {
                        if ticket.0.cancelled.load(Ordering::Acquire) {
                            break;
                        }
                        if let Some(stream) = speculative(&entry, &ticket.0.cancelled) {
                            if let Ok(mut value) = ticket.0.value.lock()
                                && !ticket.0.cancelled.load(Ordering::Acquire)
                            {
                                *value = Some((Instant::now(), stream));
                            }
                            break;
                        }
                        attempts += 1;
                        if retry_delay(attempts).is_none() || !wait_for_retry(&ticket.0.cancelled) {
                            break;
                        }
                    }
                    ticket.0.finished.store(true, Ordering::Release);
                    #[cfg(test)]
                    tests::observe(tests::Event::Settled {
                        index: entry.index,
                        ready: ticket.with_ready(|_| ()).is_some(),
                    });
                }
            })
            .map_err(|_| "Не удалось запустить предзагрузку очереди.")?;
        Ok(Self {
            requests,
            wake,
            upcoming: None,
        })
    }

    pub(in crate::playback::worker::driver) fn replace(
        &mut self,
        entries: Vec<QueueEntry>,
        near_end: bool,
    ) {
        // Audio preparation follows the actual next occurrence. A local file
        // already needs no network preparation.
        let next = entries.into_iter().next().filter(|entry| {
            sound::recording(&entry.playlist, &entry.track).is_some_and(|recording| {
                recording.provider != crate::providers::ProviderId::OpenSubsonic
            })
        });
        if self
            .upcoming
            .as_ref()
            .zip(next.as_ref())
            .is_some_and(|(task, entry)| {
                task.entry.same_recording(entry)
                    && (!near_end || !task.ticket.expires_before_track_end())
            })
        {
            return;
        }
        if let Some(task) = self.upcoming.take() {
            task.cancel();
        }
        if let Some(entry) = next {
            let task = Task {
                entry: Arc::new(entry),
                ticket: Ticket::default(),
            };
            self.upcoming = Some(task.clone());
            *self.requests.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
            let _ = self.wake.try_send(());
        }
    }

    pub(in crate::playback::worker::driver) fn take(
        &mut self,
        entry: &QueueEntry,
    ) -> Option<Ticket> {
        let task = self
            .upcoming
            .take_if(|task| task.entry.same_recording(entry))?;
        if task.ticket.with_ready(|_| ()).is_some() {
            Some(task.ticket)
        } else {
            task.cancel();
            None
        }
    }

    pub(in crate::playback::worker::driver) fn ready_matching(
        &self,
        entry: &QueueEntry,
    ) -> Option<Resolved> {
        let task = self
            .upcoming
            .as_ref()
            .filter(|task| task.entry.same_recording(entry))?;
        task.ticket.ready().filter(|input| {
            input.source == crate::playback::SoundSource::Cached
                && matches!(&input.input, super::Input::Mpv { url, .. } if std::path::Path::new(url).is_absolute())
        })
    }
}

impl Drop for Prefetch {
    fn drop(&mut self) {
        if let Some(task) = &self.upcoming {
            task.cancel();
        }
        *self.requests.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.wake.close();
    }
}

#[cfg(test)]
mod tests;
