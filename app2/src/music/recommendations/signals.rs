use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use super::{
    Reaction,
    hybrid::track_credits,
    taste::{TasteEvent, TasteEventKind, TasteProfile},
};
use crate::{
    music::{
        ObjectKind, ObjectRef,
        library::Scope,
        likes::{LikeIdentity, remote_liked_tracks},
        normalized,
        page_cache::PageQuery,
    },
    playback::QueueEntry,
    playlist::{PlaylistKey, PlaylistTrack},
    storage::{HistoryRecord, SpaceKind, Store, StoreError},
};

const GENRE_PAGE_BUDGET: usize = 48;
const SKIP_CAPACITY: usize = 128;
const SKIP_WINDOW: i64 = 7 * 86_400;
static SKIPS: LazyLock<Mutex<VecDeque<Skip>>> = LazyLock::new(Default::default);
const LOCAL_LISTEN_CAPACITY: usize = 128;
static LOCAL_LISTENS: LazyLock<Mutex<VecDeque<LocalListen>>> = LazyLock::new(Default::default);

#[derive(Clone, Eq, Hash, PartialEq)]
struct LocalListenKey {
    playlist: i64,
    path: String,
    started_at: i64,
}

struct LocalListen {
    directory: PathBuf,
    key: LocalListenKey,
    measurements: (u64, u64),
    observed_at: i64,
}

impl LocalListenKey {
    fn new(key: &PlaylistKey, track: &PlaylistTrack, started_at: i64) -> Option<Self> {
        let PlaylistKey::Local(playlist) = key else {
            return None;
        };
        let Some(crate::playlist::Media::File(path)) = &track.media else {
            return None;
        };
        (*playlist > 0 && path.as_os_str() == track.id.as_str()).then(|| Self {
            playlist: *playlist,
            path: track.id.clone(),
            started_at,
        })
    }
}

pub(crate) fn record_local_listen(
    entry: &QueueEntry,
    started_at: i64,
    listened: Duration,
    duration: Duration,
) {
    let (Ok(directory), Some(key), Ok(listened_ms), Ok(duration_ms)) = (
        Store::profile_directory(),
        LocalListenKey::new(&entry.playlist, &entry.track, started_at),
        u64::try_from(listened.as_millis()),
        u64::try_from(duration.as_millis()),
    ) else {
        return;
    };
    if duration_ms == 0 || listened_ms.saturating_mul(2) < duration_ms {
        return;
    }
    let mut buffer = LOCAL_LISTENS.lock().unwrap_or_else(|e| e.into_inner());
    if buffer.len() >= LOCAL_LISTEN_CAPACITY {
        buffer.pop_front();
    }
    buffer.push_back(LocalListen {
        directory,
        key,
        measurements: (listened_ms, duration_ms),
        observed_at: chrono::Utc::now().timestamp(),
    });
}

fn local_listen_measurements(
    store: &Store,
    history: &[HistoryRecord],
    now: i64,
) -> HashMap<LocalListenKey, (u64, u64)> {
    let mut measurements: HashMap<_, Option<(u64, u64)>> = HashMap::new();
    {
        let buffer = LOCAL_LISTENS.lock().unwrap_or_else(|e| e.into_inner());
        for listen in buffer
            .iter()
            .filter(|listen| listen.directory == store.directory() && listen.observed_at <= now)
        {
            measurements
                .entry(listen.key.clone())
                .and_modify(|measurement| *measurement = None)
                .or_insert(Some(listen.measurements));
        }
    }
    if measurements.is_empty() {
        return HashMap::new();
    }
    let mut counts: HashMap<_, usize> = HashMap::new();
    for row in history {
        if let Some(key) = LocalListenKey::new(&row.key, &row.track, row.started)
            && measurements.contains_key(&key)
        {
            *counts.entry(key).or_default() += 1;
        }
    }
    measurements
        .into_iter()
        .filter_map(|(key, measurement)| {
            (counts.get(&key) == Some(&1)).then_some((key, measurement?))
        })
        .collect()
}

struct Skip {
    directory: PathBuf,
    identity: LikeIdentity,
    at: i64,
    artist: String,
    artists: Vec<String>,
}

pub(crate) fn record_skip(entry: &QueueEntry) {
    let (Ok(directory), Some(identity)) = (
        Store::profile_directory(),
        LikeIdentity::from_track(&entry.playlist, &entry.track),
    ) else {
        return;
    };
    let skip = Skip {
        directory,
        identity,
        at: chrono::Utc::now().timestamp(),
        artist: entry.track.artist.clone(),
        artists: track_credits(&entry.track),
    };
    let mut buffer = SKIPS.lock().unwrap_or_else(|e| e.into_inner());
    if buffer.len() >= SKIP_CAPACITY {
        buffer.pop_front();
    }
    buffer.push_back(skip);
}

pub(crate) fn forget_skips(provider: crate::providers::ProviderId, profile: &str) {
    SKIPS.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| {
        s.identity.provider != Some(provider) || s.identity.profile.as_deref() != Some(profile)
    });
}

pub(super) fn allowed(scope: Option<&Scope>, id: &LikeIdentity) -> bool {
    match scope {
        None => true,
        Some(Scope::Local) => id.provider.is_none(),
        Some(Scope::Provider { provider, profile }) => {
            id.provider == Some(*provider) && id.profile.as_ref() == Some(profile)
        }
    }
}

pub(super) fn key(id: &LikeIdentity) -> String {
    format!(
        "{}:{}:{}:{}",
        id.provider.map_or("", |p| p.as_str()),
        id.profile.as_ref().map_or(0, String::len),
        id.profile.as_deref().unwrap_or(""),
        id.id
    )
}

pub(super) enum Signal {
    Liked,
    Started(i64),
    Skipped(i64),
    Reaction(Reaction, Option<String>),
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub profile: TasteProfile,
    pub signals: Vec<(LikeIdentity, Signal)>,
    pub recent_artists: HashMap<String, u32>,
    genre_pages: HashMap<(String, ObjectRef), Vec<String>>,
}

impl Snapshot {
    pub(super) fn load(
        store: &Store,
        scope: Option<&Scope>,
        region: &str,
        now: i64,
    ) -> Result<Self, StoreError> {
        let mut snapshot = Self::default();
        let mut events = Vec::new();
        let mut accounts = Vec::new();
        if scope != Some(&Scope::Local) {
            for summary in store.accounts()? {
                if scope.is_some_and(|s| {
                    !matches!(s, Scope::Provider { provider, profile }
                    if *provider == summary.provider && profile == &summary.profile.id)
                }) {
                    continue;
                }
                let Some(account) = store.account(summary.provider, &summary.profile.id)? else {
                    continue;
                };
                if !store.account_binding_is_current(&account)? {
                    continue;
                }
                let tracks = remote_liked_tracks(store, &account, region)
                    .map(|(tracks, _)| tracks)
                    .unwrap_or_default();
                if store.account_binding_is_current(&account)? {
                    accounts.push((account, tracks));
                }
            }
        }
        let current: HashSet<_> = accounts
            .iter()
            .map(|(account, _)| (account.provider, account.profile.id.as_str()))
            .collect();
        let allows_signal = |id: &LikeIdentity| {
            allowed(scope, id)
                && match (id.provider, id.profile.as_deref()) {
                    (None, None) => true,
                    (Some(provider), Some(profile)) => current.contains(&(provider, profile)),
                    (Some(provider), None) => !provider.is_profile_scoped(),
                    (None, Some(_)) => false,
                }
        };
        let mut likes: HashSet<_> = store
            .local_like_identities()?
            .into_iter()
            .filter(&allows_signal)
            .collect();
        let local = PlaylistKey::Local(0);
        let mut liked_events = HashSet::new();
        for track in store.local_liked_tracks()? {
            if let Some(id) = LikeIdentity::from_track(&local, &track)
                && likes.contains(&id)
                && liked_events.insert(id.clone())
            {
                events.push(event(&id, &track, TasteEventKind::Like, now, vec![]));
            }
        }
        let (kind, provider, profile) = match scope {
            None => (SpaceKind::All, "", ""),
            Some(Scope::Local) => (SpaceKind::Local, "", ""),
            Some(Scope::Provider { provider, profile }) => {
                (SpaceKind::Profile, provider.as_str(), profile.as_str())
            }
        };
        let mut history = store.listening_history_in(kind, provider, profile, 0)?;
        history.retain(|row| row.started <= now && !row.track.id.is_empty());
        let local_measurements = if matches!(scope, Some(Scope::Provider { .. })) {
            HashMap::new()
        } else {
            local_listen_measurements(store, &history, now)
        };
        for row in history {
            let Some(id) = LikeIdentity::from_track(&row.key, &row.track).filter(&allows_signal)
            else {
                continue;
            };
            let genres = snapshot.genres(store, region, &id, &row.track);
            let mut event = event(
                &id,
                &row.track,
                TasteEventKind::Started,
                row.started,
                genres,
            );
            if row.source == crate::playback::SoundSource::LocalFile
                && let Some((listened_ms, duration_ms)) =
                    LocalListenKey::new(&row.key, &row.track, row.started)
                        .and_then(|key| local_measurements.get(&key).copied())
            {
                event.kind = TasteEventKind::Play;
                event.listened_ms = Some(listened_ms);
                event.duration_ms = Some(duration_ms);
            }
            if now.saturating_sub(row.started) < 24 * 3600 {
                let credits: HashSet<_> = if event.artists.is_empty() {
                    [normalized(&event.artist)].into_iter().collect()
                } else {
                    event.artists.iter().map(|name| normalized(name)).collect()
                };
                for credit in credits.into_iter().filter(|c| !c.is_empty()) {
                    *snapshot.recent_artists.entry(credit).or_default() += 1;
                }
            }
            events.push(event);
            snapshot.signals.push((id, Signal::Started(row.started)));
        }
        for (account, tracks) in &accounts {
            let provider = account.provider;
            let profile = &account.profile.id;
            let playlist = PlaylistKey::Source {
                provider,
                profile: Some(profile.clone()),
                id: String::new(),
            };
            for track in tracks {
                if let Some(id) = LikeIdentity::from_track(&playlist, track).filter(|id| {
                    id.provider == Some(provider)
                        && id.profile.as_deref() == Some(profile.as_str())
                        && allows_signal(id)
                }) {
                    if liked_events.insert(id.clone()) {
                        events.push(event(&id, track, TasteEventKind::Like, now, vec![]));
                    }
                    likes.insert(id);
                }
            }
        }
        snapshot
            .signals
            .extend(likes.into_iter().map(|id| (id, Signal::Liked)));
        snapshot.signals.extend(
            store
                .recommendation_reactions()?
                .into_iter()
                .filter(|(id, _, _)| allows_signal(id))
                .map(|(id, reaction, artist)| (id, Signal::Reaction(reaction, artist))),
        );
        {
            let buffer = SKIPS.lock().unwrap_or_else(|e| e.into_inner());
            for skip in buffer.iter().filter(|s| {
                s.directory == store.directory()
                    && (0..=SKIP_WINDOW).contains(&now.saturating_sub(s.at))
                    && allows_signal(&s.identity)
            }) {
                events.push(TasteEvent {
                    kind: TasteEventKind::Skip,
                    recording: key(&skip.identity),
                    title: String::new(),
                    artist: skip.artist.clone(),
                    artists: skip.artists.clone(),
                    genres: vec![],
                    at: skip.at,
                    listened_ms: None,
                    duration_ms: None,
                });
                snapshot
                    .signals
                    .push((skip.identity.clone(), Signal::Skipped(skip.at)));
            }
        }
        snapshot.profile = TasteProfile::build(&events, now);
        Ok(snapshot)
    }

    pub(super) fn known_genres(&self, id: &LikeIdentity, track: &PlaylistTrack) -> Vec<String> {
        let Some(profile) = &id.profile else {
            return vec![];
        };
        let mut out: Vec<_> = refs(id, track)
            .filter_map(|r| self.genre_pages.get(&(profile.clone(), r.clone())))
            .flatten()
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn genres(
        &mut self,
        store: &Store,
        region: &str,
        id: &LikeIdentity,
        track: &PlaylistTrack,
    ) -> Vec<String> {
        let Some(profile) = &id.profile else {
            return vec![];
        };
        for r in refs(id, track) {
            let cache_key = (profile.clone(), r.clone());
            if self.genre_pages.len() >= GENRE_PAGE_BUDGET
                || self.genre_pages.contains_key(&cache_key)
            {
                continue;
            }
            let genres = PageQuery::resolve(store, r, Some(profile), region)
                .ok()
                .and_then(|query| query.cached().ok().flatten())
                .map(|page| match r.kind {
                    ObjectKind::Album => page
                        .data
                        .release_details
                        .as_ref()
                        .map(|d| d.genres.clone())
                        .unwrap_or_default(),
                    ObjectKind::Artist => page
                        .data
                        .artist_details
                        .as_ref()
                        .map(|d| d.genres.clone())
                        .unwrap_or_default(),
                    _ => vec![],
                })
                .unwrap_or_default();
            self.genre_pages.insert(cache_key, genres);
        }
        self.known_genres(id, track)
    }
}

fn refs<'a>(id: &'a LikeIdentity, track: &'a PlaylistTrack) -> impl Iterator<Item = &'a ObjectRef> {
    track
        .album_ref
        .iter()
        .chain(
            track
                .artist_credits
                .iter()
                .filter_map(|c| c.reference.as_ref()),
        )
        .filter(move |r| {
            Some(r.provider) == id.provider
                && matches!(r.kind, ObjectKind::Artist | ObjectKind::Album)
        })
}

fn event(
    id: &LikeIdentity,
    track: &PlaylistTrack,
    kind: TasteEventKind,
    at: i64,
    genres: Vec<String>,
) -> TasteEvent {
    TasteEvent {
        kind,
        recording: key(id),
        title: track.title.clone(),
        artist: track.artist.clone(),
        artists: track_credits(track),
        genres,
        at,
        listened_ms: None,
        duration_ms: None,
    }
}

#[cfg(test)]
mod tests;
