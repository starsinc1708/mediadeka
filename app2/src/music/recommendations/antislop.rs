use std::{
    collections::{HashMap, HashSet},
    sync::{
        Condvar, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    model::reference::{yandex_track_id, yandex_valid_track_id},
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{ProviderError, ProviderId, yandex::confirmed_ai_generation},
    storage::{AntislopTrack, Store},
};

use super::{Ranking, hybrid::Pick, wave::Access};

#[cfg(test)]
mod tests;

const MAX_LOOKUPS: usize = 48;
const MAX_IN_FLIGHT: usize = 2;
const CACHE_CAPACITY: usize = 1024;
const CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const BATCH_BUDGET: Duration = Duration::from_secs(2);
const CANCELLATION_POLL: Duration = Duration::from_millis(40);

static EVIDENCE: LazyLock<Evidence> = LazyLock::new(Evidence::default);

#[cfg(test)]
pub(super) fn remember_fixture(id: &str, value: bool) {
    EVIDENCE
        .lock()
        .known
        .insert(id.into(), (Instant::now() + CACHE_TTL, value));
}

pub(in crate::music) struct Filter<'a> {
    store: &'a Store,
    cancelled: &'a AtomicBool,
    access: Access,
    deadline: Instant,
    remaining: usize,
}

impl<'a> Filter<'a> {
    pub(in crate::music) fn new(
        store: &'a Store,
        access: Access,
        cancelled: &'a AtomicBool,
    ) -> Self {
        Self {
            store,
            cancelled,
            access,
            deadline: Instant::now() + BATCH_BUDGET,
            remaining: MAX_LOOKUPS,
        }
    }

    pub(super) fn entries(
        &mut self,
        candidates: &mut Vec<QueueEntry>,
        ranking: &Ranking,
        queued: &[QueueEntry],
    ) -> Option<Vec<Pick>> {
        let recording = |entry: &QueueEntry| canonical_id(&entry.playlist, &entry.track).is_some();
        if !candidates.iter().any(recording) || !self.enabled() {
            return None;
        }
        let priority = ranking.picks_for_day(candidates, queued, MAX_LOOKUPS);
        let ordered = priority
            .iter()
            .map(|pick| &pick.entry)
            .chain(candidates.iter())
            .map(|entry| (&entry.playlist, &entry.track));
        let excluded = self.excluded(&EVIDENCE, ordered, &confirmed_ai_generation);
        let kept = |entry: &QueueEntry| {
            !canonical_id(&entry.playlist, &entry.track).is_some_and(|id| excluded.contains(id))
        };
        let count = candidates.len();
        candidates.retain(kept);
        (candidates.len() == count).then_some(priority)
    }

    pub(in crate::music) fn station_tracks(
        &mut self,
        key: &PlaylistKey,
        tracks: &mut Vec<PlaylistTrack>,
    ) -> Vec<String> {
        if !tracks
            .iter()
            .any(|track| canonical_id(key, track).is_some())
            || !self.enabled()
        {
            return Vec::new();
        }
        let excluded = self.excluded(
            &EVIDENCE,
            tracks.iter().map(|track| (key, track)),
            &confirmed_ai_generation,
        );
        let mut omitted = Vec::new();
        tracks.retain(|track| {
            if canonical_id(key, track).is_some_and(|id| excluded.contains(id)) {
                omitted.push(track.id.clone());
                false
            } else {
                true
            }
        });
        omitted
    }

    fn enabled(&self) -> bool {
        !self.cancelled.load(Ordering::Relaxed) && self.store.antislop_enabled().unwrap_or(false)
    }

    fn excluded<'b>(
        &mut self,
        evidence: &Evidence,
        candidates: impl Iterator<Item = (&'b PlaylistKey, &'b PlaylistTrack)>,
        read: &(impl Fn(&str, Instant, &AtomicBool) -> Result<bool, ProviderError> + Sync),
    ) -> HashSet<String> {
        if self.cancelled.load(Ordering::Relaxed) {
            return HashSet::new();
        }
        let mut confirmed = Vec::new();
        let mut pending = Vec::new();
        let mut seen = HashSet::new();
        let live = matches!(self.access, Access::Live) && Instant::now() < self.deadline;
        let snapshot = evidence.lock().known.clone();
        for (key, track) in candidates {
            let Some(id) = canonical_id(key, track) else {
                continue;
            };
            match known(&snapshot, id) {
                Some(true) if seen.insert(id) => confirmed.push(exclusion(id, track)),
                None if live && pending.len() < self.remaining && seen.insert(id) => {
                    pending.push((id, track));
                }
                _ => {}
            }
        }
        let workers = pending.len().min(MAX_IN_FLIGHT);
        self.remaining -= pending.len();
        let cancelled = self.cancelled;
        let deadline = self.deadline;
        thread::scope(|scope| {
            let jobs = (0..workers)
                .map(|worker| {
                    let pending = &pending;
                    scope.spawn(move || {
                        pending
                            .iter()
                            .skip(worker)
                            .step_by(workers)
                            .filter(|&&(id, _)| {
                                evidence.verify(id, deadline, cancelled, read) == Some(true)
                            })
                            .map(|&(id, track)| exclusion(id, track))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>();
            for job in jobs {
                confirmed.extend(job.join().unwrap_or_default());
            }
        });
        if confirmed.is_empty() || cancelled.load(Ordering::Relaxed) {
            return HashSet::new();
        }
        self.store
            .record_antislop_exclusions(&confirmed, cancelled)
            .unwrap_or_default()
    }
}

fn canonical_id<'a>(key: &PlaylistKey, track: &'a PlaylistTrack) -> Option<&'a str> {
    if key.provider() != Some(ProviderId::YandexMusic) {
        return None;
    }
    let id = match &track.media {
        Some(Media::Provider {
            provider: ProviderId::YandexMusic,
            id,
        }) => id,
        None if crate::music::sound::recording(key, track).is_some() => &track.id,
        _ => return None,
    };
    let canonical = yandex_track_id(id);
    (yandex_valid_track_id(&track.id)
        && yandex_valid_track_id(id)
        && yandex_track_id(&track.id) == canonical
        && canonical.bytes().any(|byte| byte != b'0'))
    .then_some(canonical)
}

fn exclusion(id: &str, track: &PlaylistTrack) -> AntislopTrack {
    AntislopTrack {
        id: id.into(),
        title: track.title.clone(),
        artist: track.artist.clone(),
    }
}

#[derive(Default)]
struct Evidence {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    known: HashMap<String, (Instant, bool)>,
    in_flight: HashSet<String>,
}

fn known(cache: &HashMap<String, (Instant, bool)>, id: &str) -> Option<bool> {
    let (until, value) = cache.get(id)?;
    (*until > Instant::now()).then_some(*value)
}

impl Evidence {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn verify(
        &self,
        id: &str,
        deadline: Instant,
        cancelled: &AtomicBool,
        read: &impl Fn(&str, Instant, &AtomicBool) -> Result<bool, ProviderError>,
    ) -> Option<bool> {
        let mut state = self.lock();
        loop {
            let now = Instant::now();
            if cancelled.load(Ordering::Relaxed) || now >= deadline {
                return None;
            }
            if let Some(value) = known(&state.known, id) {
                return Some(value);
            }
            let joined = state.in_flight.contains(id);
            if !joined && state.in_flight.len() < MAX_IN_FLIGHT {
                state.in_flight.insert(id.to_owned());
                break;
            }
            let timeout = CANCELLATION_POLL.min(deadline - now);
            let (next, _) = self
                .changed
                .wait_timeout(state, timeout)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            if joined && !state.in_flight.contains(id) {
                return known(&state.known, id);
            }
        }
        drop(state);
        let _flight = Flight { evidence: self, id };
        let result = read(id, deadline, cancelled).ok()?;
        let now = Instant::now();
        if now >= deadline || cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let mut state = self.lock();
        state.known.retain(|_, (until, _)| *until > now);
        if state.known.len() >= CACHE_CAPACITY
            && let Some(oldest) = state
                .known
                .iter()
                .min_by_key(|(_, (until, _))| *until)
                .map(|(id, _)| id.clone())
        {
            state.known.remove(&oldest);
        }
        state.known.insert(id.to_owned(), (now + CACHE_TTL, result));
        Some(result)
    }
}

struct Flight<'a> {
    evidence: &'a Evidence,
    id: &'a str,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.evidence.lock().in_flight.remove(self.id);
        self.evidence.changed.notify_all();
    }
}
