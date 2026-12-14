use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use async_channel::Sender;

use crate::playback::{
    MAX_PREPARATION_ENTRIES, PREFETCH_TAIL, PreparationStatus, QueueEntry, SoundSource,
    SourcePreference, UpcomingPreparation,
};

use super::{Input, PreparedFileGuard, Resolved, local_file, local_original, speculative};

const PREPARED_LIFETIME: Duration = Duration::from_secs(45);
const RETRY_DELAY: Duration = Duration::from_secs(5);
const MAX_ATTEMPTS: u8 = 3;
const AUDIO_PREFIX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Default)]
pub(in crate::playback::worker::driver) struct Ticket(Arc<SharedTicket>);

#[derive(Default)]
struct SharedTicket {
    state: Mutex<TicketState>,
    cancelled: AtomicBool,
}

#[derive(Default)]
struct TicketState {
    value: Option<Prepared>,
    attempts: u8,
    last_attempt: Option<Instant>,
    running: bool,
    completed: bool,
    expired: bool,
}

#[derive(Clone)]
struct Prepared {
    expires: Instant,
    stream: Resolved,
    status: PreparationStatus,
}

impl Prepared {
    fn new(stream: Resolved, status: PreparationStatus) -> Option<Self> {
        let now = Instant::now();
        let remaining = match &stream.input {
            Input::Mpv { url, .. } => signed_url_lifetime(url, SystemTime::now()),
            _ => None,
        }
        .unwrap_or(PREPARED_LIFETIME)
        .min(PREPARED_LIFETIME);
        (!remaining.is_zero()).then_some(Self {
            expires: now + remaining,
            stream,
            status,
        })
    }

    fn fresh(&self) -> bool {
        Instant::now() < self.expires
    }

    fn reusable(&self) -> bool {
        self.fresh()
            && (self.status != PreparationStatus::AudioReady
                || self.stream.file_guard.is_some()
                || (!cfg!(windows)
                    && self.stream.source == SoundSource::Cached
                    && self.stream.content_version.is_unknown()))
    }
}

impl Ticket {
    fn state(&self) -> MutexGuard<'_, TicketState> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn ready(&self) -> Option<Resolved> {
        self.with_ready(Resolved::clone)
    }

    fn with_ready<T>(&self, inspect: impl FnOnce(&Resolved) -> T) -> Option<T> {
        self.with_prepared(|prepared| inspect(&prepared.stream))
    }

    fn with_prepared<T>(&self, inspect: impl FnOnce(&Prepared) -> T) -> Option<T> {
        let state = self.state();
        let prepared = state.value.as_ref()?;
        (prepared.reusable() && !self.0.cancelled.load(Ordering::Acquire))
            .then(|| inspect(prepared))
    }

    fn expires_before_track_end(&self) -> bool {
        let state = self.state();
        state.expired
            || state
                .value
                .as_ref()
                .is_some_and(|prepared| prepared.expires <= Instant::now() + PREFETCH_TAIL)
    }

    fn snapshot(&self) -> PreparationStatus {
        let mut state = self.state();
        if let Some(prepared) = &state.value {
            if prepared.fresh() {
                return prepared.status;
            }
            state.value = None;
            state.expired = true;
        }
        if state.running {
            PreparationStatus::Preparing
        } else if state.completed && !state.expired {
            PreparationStatus::Unavailable
        } else {
            PreparationStatus::Waiting
        }
    }

    fn begin(&self, now: Instant) -> bool {
        let mut state = self.state();
        if state.running
            || state.completed
            || self.0.cancelled.load(Ordering::Acquire)
            || state
                .last_attempt
                .is_some_and(|last| now < last + RETRY_DELAY)
        {
            return false;
        }
        state.running = true;
        true
    }

    fn finish(&self, value: Option<Prepared>) {
        let mut state = self.state();
        state.running = false;
        if self.0.cancelled.load(Ordering::Acquire) {
            return;
        }
        let now = Instant::now();
        state.attempts += 1;
        state.last_attempt = Some(now);
        state.completed = value.is_some() || state.attempts >= MAX_ATTEMPTS;
        state.value = value;
    }

    fn needs_work(&self, now: Instant) -> bool {
        let state = self.state();
        !state.running
            && !state.completed
            && !self.0.cancelled.load(Ordering::Acquire)
            && state
                .last_attempt
                .is_none_or(|last| now >= last + RETRY_DELAY)
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(in crate::playback::worker::driver) fn matches_remote(&self, input: &Resolved) -> bool {
        let state = self.state();
        let Some(prepared) = &state.value else {
            return false;
        };
        prepared.stream.candidate == input.candidate
            && matches!((&prepared.stream.input, &input.input),
                (Input::Mpv { url: prepared_url, headers: prepared_headers }, Input::Mpv { url, headers })
                    if prepared_url == url && prepared_headers == headers
                        && (url.starts_with("https://") || url.starts_with("http://")))
    }
}

#[derive(Clone)]
struct Task {
    entry: Arc<QueueEntry>,
    ticket: Ticket,
    preference: SourcePreference,
}

impl Task {
    fn cancel(&self) {
        if !self.ticket.0.cancelled.swap(true, Ordering::AcqRel) {
            let prepared = self.ticket.state().value.take();
            drop(prepared);
            #[cfg(test)]
            tests::observe(tests::Event::Cancelled(self.entry.index));
        }
    }
}

pub(in crate::playback::worker::driver) struct Prefetch {
    requests: Arc<Mutex<VecDeque<Task>>>,
    wake: Sender<()>,
    preference: SourcePreference,
    upcoming: Vec<Task>,
    enabled: bool,
}

impl Prefetch {
    pub(in crate::playback::worker::driver) fn spawn() -> Result<Self, String> {
        let (wake, queue) = async_channel::bounded::<()>(1);
        let requests = Arc::new(Mutex::new(VecDeque::<Task>::new()));
        let pending = Arc::clone(&requests);
        thread::Builder::new()
            .name("mediadeka-audio-prefetch".into())
            .spawn(move || {
                while queue.recv_blocking().is_ok() {
                    let task = {
                        let mut pending = pending.lock().unwrap_or_else(PoisonError::into_inner);
                        pending
                            .pop_front()
                            .filter(|task| task.ticket.begin(Instant::now()))
                    };
                    let Some(Task {
                        entry,
                        ticket,
                        preference,
                    }) = task
                    else {
                        continue;
                    };
                    let result = prepare(&entry, &ticket.0.cancelled, &preference);
                    ticket.finish(result);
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
            preference: SourcePreference::default(),
            upcoming: Vec::new(),
            enabled: false,
        })
    }

    pub(in crate::playback::worker::driver) fn replace(
        &mut self,
        entries: Vec<QueueEntry>,
        near_end: bool,
        preference: SourcePreference,
    ) {
        if preference != self.preference {
            self.clear();
            self.preference = preference;
        }
        let previous = std::mem::take(&mut self.upcoming);
        for entry in entries.into_iter().take(MAX_PREPARATION_ENTRIES) {
            let ticket = self
                .upcoming
                .iter()
                .find(|task| task.entry.same_recording(&entry))
                .or_else(|| {
                    previous.iter().find(|task| {
                        task.entry.same_recording(&entry)
                            && (!near_end || !task.ticket.expires_before_track_end())
                    })
                })
                .map_or_else(Ticket::default, |task| task.ticket.clone());
            self.upcoming.push(Task {
                entry: Arc::new(entry),
                ticket,
                preference: self.preference.clone(),
            });
        }
        for task in previous {
            if !self
                .upcoming
                .iter()
                .any(|next| task.ticket.same(&next.ticket))
            {
                task.cancel();
            }
        }
        self.drive();
    }

    pub(in crate::playback::worker::driver) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            return;
        }
        self.pending().clear();
        for index in 0..self.upcoming.len() {
            let task = &self.upcoming[index];
            if task.ticket.state().running {
                task.cancel();
                let previous = task.ticket.clone();
                let replacement = Ticket::default();
                for task in &mut self.upcoming[index..] {
                    if previous.same(&task.ticket) {
                        task.ticket = replacement.clone();
                    }
                }
            }
        }
    }

    fn pending(&self) -> MutexGuard<'_, VecDeque<Task>> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drive(&self) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        let mut pending = self.pending();
        pending.clear();
        for task in &self.upcoming {
            if task.ticket.needs_work(now)
                && !pending.iter().any(|job| job.ticket.same(&task.ticket))
            {
                pending.push_back(task.clone());
            }
        }
        if !pending.is_empty() {
            let _ = self.wake.try_send(());
        }
    }

    pub(in crate::playback::worker::driver) fn clear(&mut self) {
        let mut pending = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
        pending.clear();
        for task in self.upcoming.drain(..) {
            task.cancel();
        }
    }

    pub(in crate::playback::worker::driver) fn take(
        &mut self,
        entry: &QueueEntry,
        preference: &SourcePreference,
    ) -> Option<Ticket> {
        if preference != &self.preference {
            return None;
        }
        let index = self
            .upcoming
            .iter()
            .position(|task| task.entry.same_recording(entry))?;
        let task = self.upcoming.remove(index);
        let value = task.ticket.state().value.clone().filter(|prepared| {
            prepared.reusable() && !task.ticket.0.cancelled.load(Ordering::Acquire)
        });
        if value.is_none()
            && !self
                .upcoming
                .iter()
                .any(|next| task.ticket.same(&next.ticket))
        {
            task.cancel();
        }
        let foreground = Ticket::default();
        foreground.state().value = Some(value?);
        Some(foreground)
    }

    pub(in crate::playback::worker::driver) fn ready_file(
        &self,
        entry: &QueueEntry,
        preference: &SourcePreference,
    ) -> Option<Resolved> {
        if preference != &self.preference {
            return None;
        }
        self.upcoming
            .iter()
            .find(|task| task.entry.same_recording(entry))?
            .ticket
            .with_prepared(|prepared| {
                let source = &prepared.stream;
                (prepared.status == PreparationStatus::AudioReady
                    && (!preference.requires_prepared_transition_file()
                        || source.file_guard.is_some())
                    && matches!(source.source, SoundSource::LocalFile | SoundSource::Cached)
                    && matches!(&source.input, Input::Mpv { url, headers }
                        if headers.is_empty() && Path::new(url).is_absolute()))
                .then(|| source.clone())
            })?
    }

    pub(in crate::playback::worker::driver) fn publish(
        &self,
        previous: &mut Arc<[UpcomingPreparation]>,
    ) {
        self.drive();
        let window = self
            .upcoming
            .iter()
            .map(|task| (task.entry.as_ref(), task.ticket.snapshot()));
        let unchanged = previous.len() == self.upcoming.len()
            && previous
                .iter()
                .zip(window.clone())
                .all(|(item, (entry, status))| item.entry == *entry && item.status == status);
        if !unchanged {
            *previous = window
                .map(|(entry, status)| UpcomingPreparation {
                    entry: entry.clone(),
                    status,
                })
                .collect();
        }
    }
}

impl Drop for Prefetch {
    fn drop(&mut self) {
        self.clear();
        self.wake.close();
    }
}

fn prepare(
    entry: &QueueEntry,
    cancelled: &AtomicBool,
    preference: &SourcePreference,
) -> Option<Prepared> {
    if cancelled.load(Ordering::Acquire) {
        return None;
    }
    let local = if preference.uses_direct_local_file() {
        local_file(entry).ok().flatten()
    } else {
        None
    };
    let stream = local.or_else(|| speculative(entry, cancelled, preference))?;
    let (stream, status) = if matches!(stream.source, SoundSource::LocalFile | SoundSource::Cached)
    {
        (warm_file(stream, cancelled)?, PreparationStatus::AudioReady)
    } else {
        (stream, PreparationStatus::SourceReady)
    };
    if cancelled.load(Ordering::Acquire) {
        return None;
    }
    Prepared::new(stream, status)
}

fn warm_file(stream: Resolved, cancelled: &AtomicBool) -> Option<Resolved> {
    let Input::Mpv { url, headers } = &stream.input else {
        return None;
    };
    let path = Path::new(url);
    if !headers.is_empty() || !path.is_absolute() {
        return None;
    }
    if cfg!(windows) && stream.file_guard.is_none() {
        if !stream.content_version.is_unknown() {
            return None;
        }
        let guard = PreparedFileGuard::open(path).ok()?;
        if stream.source == SoundSource::LocalFile
            && (local_original::requires_current_profile_proof(None, path)
                || local_original::requires_current_profile_proof(None, guard.path()))
        {
            return None;
        }
        warm_audio_prefix(guard.path(), cancelled).ok()?;
        return stream.stabilize_file(guard).ok();
    }
    warm_audio_prefix(path, cancelled).ok()?;
    Some(stream)
}

fn signed_url_lifetime(url: &str, wall: SystemTime) -> Option<Duration> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let elapsed = wall.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    url.query_pairs()
        .filter(|(name, _)| {
            name.eq_ignore_ascii_case("expires")
                || name.eq_ignore_ascii_case("expires_at")
                || name.eq_ignore_ascii_case("exp")
        })
        .filter_map(|(_, value)| {
            let timestamp = value.parse::<u64>().ok()?;
            match value.len() {
                10 => Some(Duration::from_secs(timestamp)),
                13 => Some(Duration::from_millis(timestamp)),
                _ => None,
            }
        })
        .min()
        .map(|expiration| {
            expiration
                .saturating_sub(elapsed)
                .saturating_sub(Duration::from_secs(1))
        })
}

fn warm_audio_prefix(path: &Path, cancelled: &AtomicBool) -> io::Result<()> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut prefix = file.take(AUDIO_PREFIX_BYTES);
    let mut buffer = [0; 16 * 1024];
    let mut read_any = false;
    while !cancelled.load(Ordering::Acquire) {
        if prefix.read(&mut buffer)? == 0 {
            return if read_any {
                Ok(())
            } else {
                Err(io::Error::from(io::ErrorKind::UnexpectedEof))
            };
        }
        read_any = true;
    }
    Err(io::Error::from(io::ErrorKind::Interrupted))
}

#[cfg(test)]
mod tests;
