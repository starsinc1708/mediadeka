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
    music::{library::Scope, likes::LikeIdentity, normalized},
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    storage::{HistoryRecord, SpaceKind, Store, StoreError},
};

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
    let local_tags = local_file_metadata(&identity, &entry.track);
    let skip = Skip {
        directory,
        identity,
        at: chrono::Utc::now().timestamp(),
        artist: local_tags
            .map(|track| track.artist.clone())
            .unwrap_or_default(),
        artists: local_tags.map(track_credits).unwrap_or_default(),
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
}

impl Snapshot {
    pub(super) fn load(store: &Store, scope: Option<&Scope>, now: i64) -> Result<Self, StoreError> {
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
                if store.account_binding_is_current(&account)? {
                    accounts.push(account);
                }
            }
        }
        let current: HashSet<_> = accounts
            .iter()
            .map(|account| (account.provider, account.profile.id.as_str()))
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
        let likes: HashSet<_> = store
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
                events.push(event(
                    &id,
                    local_file_metadata(&id, &track),
                    TasteEventKind::Like,
                    now,
                ));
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
            let local_sound = row.source == crate::playback::SoundSource::LocalFile;
            let metadata = if local_sound {
                local_file_metadata(&id, &row.track)
            } else {
                None
            };
            let mut event = event(&id, metadata, TasteEventKind::Started, row.started);
            if local_sound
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
        snapshot
            .signals
            .extend(likes.into_iter().map(|id| (id, Signal::Liked)));
        snapshot.signals.extend(
            store
                .recommendation_reactions()?
                .into_iter()
                .filter(|(id, _, _)| allows_signal(id))
                .map(|(id, reaction, artist)| {
                    let artist = if id.provider.is_none() { artist } else { None };
                    (id, Signal::Reaction(reaction, artist))
                }),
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
}

fn local_file_metadata<'a>(
    id: &LikeIdentity,
    track: &'a PlaylistTrack,
) -> Option<&'a PlaylistTrack> {
    (id.provider.is_none()
        && id.profile.is_none()
        && matches!(&track.media, Some(Media::File(path)) if path.as_os_str() == id.id.as_str()))
    .then_some(track)
}

fn event(
    id: &LikeIdentity,
    metadata: Option<&PlaylistTrack>,
    kind: TasteEventKind,
    at: i64,
) -> TasteEvent {
    TasteEvent {
        kind,
        recording: key(id),
        title: metadata
            .map(|track| track.title.clone())
            .unwrap_or_default(),
        artist: metadata
            .map(|track| track.artist.clone())
            .unwrap_or_default(),
        artists: metadata.map(track_credits).unwrap_or_default(),
        genres: vec![],
        at,
        listened_ms: None,
        duration_ms: None,
    }
}

#[cfg(test)]
mod tests;
