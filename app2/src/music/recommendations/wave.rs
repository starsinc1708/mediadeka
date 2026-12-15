use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::{
    music::{
        library::Scope,
        station::recommendations::{
            self as stations, StationCandidates, StationSessions, StationSource,
        },
    },
    playback::QueueEntry,
    providers::ProviderId,
    storage::{Store, StoreError},
};

use super::{
    Mix, Mode, Ranking, Selection, antislop, assemble_candidates, hybrid::Pick, local_candidates,
    ranking::RankPolicy,
};

pub(crate) mod balance;
#[cfg(test)]
mod tests;
pub(crate) use super::ranking::DiscoveryBalance;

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
    policy: RankPolicy,
    access: Access,
    local_track: Option<Arc<QueueEntry>>,
}

pub(crate) struct Batch {
    pub feed: Feed,
    pub unavailable: Vec<ProviderId>,
    ranking: Ranking,
    candidates: Vec<QueueEntry>,
    initial: Vec<Pick>,
}

pub(crate) fn should_refill(position: Option<usize>, queue_len: usize) -> bool {
    position.is_some_and(|index| index < queue_len && queue_len - index - 1 <= REFILL_REMAINING)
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
        policy: RankPolicy::Mode(mode),
        access,
        local_track: None,
    }
    .finish_batch(store, station_batch, queued, cancelled)
}

pub(crate) fn start_local(
    store: &Store,
    balance: DiscoveryBalance,
    access: Access,
    cancelled: &AtomicBool,
) -> Result<Batch, StoreError> {
    local_feed(balance, access, None).refill(store, &[], cancelled)
}

pub(crate) fn start_local_track(
    store: &Store,
    track: QueueEntry,
    balance: DiscoveryBalance,
    access: Access,
    cancelled: &AtomicBool,
) -> Result<Batch, StoreError> {
    let track = Arc::new(track);
    local_feed(balance, access, Some(track.clone())).refill(
        store,
        std::slice::from_ref(track.as_ref()),
        cancelled,
    )
}

fn local_feed(
    balance: DiscoveryBalance,
    access: Access,
    local_track: Option<Arc<QueueEntry>>,
) -> Feed {
    Feed {
        personal: Arc::new(Mix::default()),
        stations: Vec::new().into(),
        sessions: StationSessions::default(),
        policy: RankPolicy::LocalWave(balance),
        access,
        local_track,
    }
}

fn artist_names(track: &crate::playlist::PlaylistTrack) -> impl Iterator<Item = &str> {
    track
        .artist_credits
        .iter()
        .map(|credit| credit.name.as_str())
        .chain(track.artists.iter().map(String::as_str))
        .chain(std::iter::once(track.artist.as_str()))
        .filter(|name| !name.trim().is_empty())
}

pub(crate) fn supports_local_track(entry: &QueueEntry) -> bool {
    matches!(&entry.track.media, Some(crate::playlist::Media::File(_)))
        && artist_names(&entry.track).next().is_some()
}

pub(crate) fn local_track_matches(
    store: &Store,
    seed: &QueueEntry,
    now: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<QueueEntry>, StoreError> {
    let artists: BTreeSet<_> = artist_names(&seed.track)
        .map(crate::music::normalized)
        .collect();
    if artists.is_empty() {
        return Ok(Vec::new());
    }
    let mut candidates = local_candidates(store, now, cancelled)?;
    candidates.retain(|candidate| {
        !candidate.same_recording(seed)
            && artist_names(&candidate.track)
                .any(|artist| artists.contains(&crate::music::normalized(artist)))
    });
    Ok(candidates)
}

impl Feed {
    pub(crate) fn is_local(&self) -> bool {
        matches!(self.policy, RankPolicy::LocalWave(_))
    }

    pub(crate) fn update_preferences(&mut self, mode: Mode, balance: DiscoveryBalance) -> bool {
        let next = if self.is_local() {
            RankPolicy::LocalWave(balance)
        } else {
            RankPolicy::Mode(mode)
        };
        let changed = self.policy != next;
        self.policy = next;
        changed
    }

    pub(crate) fn refill(
        mut self,
        store: &Store,
        queued: &[QueueEntry],
        cancelled: &AtomicBool,
    ) -> Result<Batch, StoreError> {
        if self.is_local() {
            let now = chrono::Utc::now().timestamp();
            let candidates = if cancelled.load(Ordering::Acquire) {
                Vec::new()
            } else if let Some(seed) = &self.local_track {
                local_track_matches(store, seed, now, cancelled)?
            } else {
                local_candidates(store, now, cancelled)?
            };
            let ranking = Ranking::load_with_policy(store, self.policy, Some(Scope::Local), now)?;
            let initial = ranking.picks_for_day(&candidates, queued, super::ranking::MIX_LENGTH);
            return Ok(Batch {
                feed: self,
                unavailable: Vec::new(),
                ranking,
                candidates,
                initial,
            });
        }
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
            Some(mut picks) => {
                picks.truncate(super::ranking::MIX_LENGTH);
                picks
            }
            None => batch.picks(queued),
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
                batch.initial = batch.picks(queued);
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
        let RankPolicy::Mode(mode) = self.policy else {
            return Err(StoreError::InvalidData);
        };
        Ok(Batch {
            ranking: Ranking::load(store, mode)?,
            feed: self,
            unavailable,
            candidates,
            initial: Vec::new(),
        })
    }
}

impl Batch {
    pub(crate) fn take_initial_entries(&mut self) -> Vec<QueueEntry> {
        self.take_initial_picks()
            .into_iter()
            .map(|pick| pick.entry)
            .collect()
    }

    pub(crate) fn take_initial_picks(&mut self) -> Vec<Pick> {
        std::mem::take(&mut self.initial)
    }

    pub(crate) fn update_preferences(&mut self, mode: Mode, balance: DiscoveryBalance) -> bool {
        let changed = self.feed.update_preferences(mode, balance);
        if changed {
            self.ranking.set_policy(self.feed.policy);
        }
        changed
    }

    pub(crate) fn picks(&self, queued: &[QueueEntry]) -> Vec<Pick> {
        self.ranking
            .picks_for_day(&self.candidates, queued, super::ranking::MIX_LENGTH)
    }

    pub(crate) fn entries(&self, queued: &[QueueEntry]) -> Vec<QueueEntry> {
        // The ordinary queue also contains already played entries until replaced,
        // so using it here excludes both upcoming and recent wave recordings.
        self.picks(queued)
            .into_iter()
            .map(|pick| pick.entry)
            .collect()
    }

    #[cfg(all(test, windows))]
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
