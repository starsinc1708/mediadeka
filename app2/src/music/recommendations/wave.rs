use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::{
    music::station::recommendations::{
        self as stations, StationCandidates, StationSessions, StationSource,
    },
    playback::QueueEntry,
    providers::ProviderId,
    storage::{Store, StoreError},
};

use super::{Mix, Mode, Ranking, Selection, antislop, assemble_candidates};

const REFILL_REMAINING: usize = 4;

#[derive(Clone, Copy)]
pub(crate) enum Access {
    Live,
    #[cfg(any(test, feature = "capture"))]
    Saved,
}

#[derive(Clone)]
pub(crate) struct Feed {
    personal: Arc<Mix>,
    stations: Arc<[StationSource]>,
    sessions: StationSessions,
    mode: Mode,
    access: Access,
}

pub(crate) struct Batch {
    pub feed: Feed,
    pub unavailable: Vec<ProviderId>,
    ranking: Ranking,
    candidates: Vec<QueueEntry>,
    initial: Vec<QueueEntry>,
}

pub(crate) fn should_refill(position: Option<usize>, queue_len: usize) -> bool {
    position.is_some_and(|index| queue_len.saturating_sub(index + 1) <= REFILL_REMAINING)
}

pub(crate) fn start(
    store: &Store,
    playlists: Vec<Selection>,
    sources: Vec<StationSource>,
    mode: Mode,
    access: Access,
    queued: &[QueueEntry],
    cancelled: &AtomicBool,
) -> Result<Batch, StoreError> {
    let read = || {
        read_stations(
            store,
            &sources,
            StationSessions::default(),
            access,
            cancelled,
        )
    };
    let (personal, station_batch) = thread::scope(|scope| {
        if playlists.is_empty() {
            return (Ok(Mix::default()), read());
        }
        let station_job = scope.spawn(read);
        let personal = match access {
            Access::Live => assemble_candidates(store, playlists, cancelled),
            #[cfg(any(test, feature = "capture"))]
            Access::Saved => super::assemble_cached_candidates(store, playlists, cancelled),
        };
        (
            personal,
            station_job.join().unwrap_or_else(|_| StationCandidates {
                entries: Vec::new(),
                unavailable: Vec::new(),
                sessions: StationSessions::default(),
            }),
        )
    });
    Feed {
        personal: Arc::new(personal?),
        stations: sources.into(),
        sessions: StationSessions::default(),
        mode,
        access,
    }
    .finish_batch(store, station_batch, queued, cancelled)
}

impl Feed {
    pub(crate) fn refill(
        mut self,
        store: &Store,
        queued: &[QueueEntry],
        cancelled: &AtomicBool,
    ) -> Result<Batch, StoreError> {
        let stations = read_stations(
            store,
            &self.stations,
            std::mem::take(&mut self.sessions),
            self.access,
            cancelled,
        );
        self.finish_batch(store, stations, queued, cancelled)
    }

    fn finish_batch(
        self,
        store: &Store,
        stations: StationCandidates,
        queued: &[QueueEntry],
        cancelled: &AtomicBool,
    ) -> Result<Batch, StoreError> {
        let mut batch = self.merge(store, stations)?;
        let mut filter = antislop::Filter::new(store, batch.feed.access, cancelled);
        let had_candidates = !batch.candidates.is_empty();
        let prepared = filter.entries(&mut batch.candidates, &batch.ranking, queued);
        batch.initial = match prepared {
            Some(picks) => picks.into_iter().take(super::ranking::MIX_LENGTH)
                .map(|pick| pick.entry).collect(),
            None => batch.entries(queued),
        };
        if matches!(batch.feed.access, Access::Live)
            && had_candidates
            && !cancelled.load(Ordering::Relaxed)
            && batch.initial.is_empty()
            && let Some(mut entries) = stations::retry_rotor(
                store,
                &batch.feed.stations,
                &mut batch.feed.sessions,
                cancelled,
            )
        {
            let _ = filter.entries(&mut entries, &batch.ranking, queued);
            if !entries.is_empty() {
                batch.candidates.splice(..0, entries);
                batch.initial = batch.entries(queued);
            }
        }
        Ok(batch)
    }

    fn merge(mut self, store: &Store, stations: StationCandidates) -> Result<Batch, StoreError> {
        let StationCandidates {
            mut entries,
            unavailable,
            sessions,
        } = stations;
        self.sessions = sessions;
        entries.sort_by_key(|entry| entry.index);
        let mut connected = BTreeSet::new();
        let mut lost = BTreeSet::new();
        for (provider, profile) in self
            .personal
            .entries
            .iter()
            .filter_map(|entry| entry.playlist.connected_source())
            .filter_map(|(provider, profile)| Some((provider, profile?)))
            .collect::<BTreeSet<_>>()
        {
            let account = store.account(provider, profile)?;
            if let Some(account) = account
                && !store.account_revoked(&account)?
            {
                connected.insert((provider, Some(profile)));
            } else {
                lost.insert(provider);
            }
        }
        let mut personal = self
            .personal
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .playlist
                    .connected_source()
                    .is_some_and(|source| connected.contains(&source))
            })
            .cloned();
        let mut stations = entries.into_iter();
        let mut candidates = Vec::new();
        loop {
            let station = stations.next();
            let playlist = personal.next();
            if station.is_none() && playlist.is_none() {
                break;
            }
            candidates.extend(station);
            candidates.extend(playlist);
        }
        let mut unavailable =
            [self.personal.unavailable.as_slice(), unavailable.as_slice()].concat();
        unavailable.extend(lost);
        unavailable.sort_unstable();
        unavailable.dedup();
        Ok(Batch {
            ranking: Ranking::load(store, self.mode)?,
            feed: self,
            unavailable,
            candidates,
            initial: Vec::new(),
        })
    }
}

impl Batch {
    pub(crate) fn take_initial_entries(&mut self) -> Vec<QueueEntry> {
        std::mem::take(&mut self.initial)
    }

    pub(crate) fn entries(&self, queued: &[QueueEntry]) -> Vec<QueueEntry> {
        // The ordinary queue also contains already played entries until replaced,
        // so using it here excludes both upcoming and recent wave recordings.
        self.ranking.entries(&self.candidates, queued)
    }

    pub(crate) fn continuation(
        &self,
        queue: u64,
        current: u64,
        queued: impl Iterator<Item = QueueEntry>,
        cancelled: &AtomicBool,
    ) -> Option<Vec<QueueEntry>> {
        if queue != current || cancelled.load(Ordering::Relaxed) {
            return None;
        }
        Some(self.entries(&queued.collect::<Vec<_>>()))
    }

    #[cfg(all(test, windows))]
    pub(crate) fn candidates(&self) -> &[QueueEntry] {
        &self.candidates
    }
}

fn read_stations(
    store: &Store,
    sources: &[StationSource],
    sessions: StationSessions,
    access: Access,
    cancelled: &AtomicBool,
) -> StationCandidates {
    if cancelled.load(Ordering::Relaxed) {
        return StationCandidates {
            entries: Vec::new(),
            unavailable: Vec::new(),
            sessions,
        };
    }
    match access {
        Access::Live => stations::load(store, sources, sessions, cancelled),
        #[cfg(any(test, feature = "capture"))]
        Access::Saved => stations::load_cached(store, sources, sessions, cancelled),
    }
}
