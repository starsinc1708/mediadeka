use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use crate::{
    music::{
        ObjectKind,
        likes::{LikeIdentity, timestamp_ms},
    },
    playlist::PlaylistTrack,
    providers::{
        ErrorKind, ProviderError, ProviderId,
        collections::{self, Collection, CollectionKind},
    },
    storage::{Account, Store, StoreError},
};

pub(crate) use super::matching::MatchLinks;
use super::region;

mod index;
pub(crate) mod lidarr_sync;
mod local;
pub(crate) mod native_matching;
pub(crate) mod native_watch;
pub(crate) use local::read as read_local_library;
pub(crate) mod playlist_destinations;
mod playlist_source;
#[cfg(test)]
mod tests;
#[cfg(any(test, feature = "capture"))]
pub(crate) use index::source_entries;
pub(crate) use index::{
    Entry, EntryAction, EntryId, EntryKey, LIBRARY_PAGE_SIZE, LibraryGeneration, LibraryGroup,
    LibraryIndex, LibraryResults, LibraryRow, LibrarySort, Scope, SmartProjection, TrackAdded,
    TrackEncoding, TrackEncodings, TrackFilters, TrackVersion, inspect_track_encodings,
};
pub(super) use local::like_change as local_like_change;
pub(crate) use local::playlist_entry;
pub(crate) use playlist_source::{
    PlaylistCache, PlaylistReceipt, PlaylistScope, SavedPlaylist, clear as clear_playlist_failures,
    invalidate_account as invalidate_playlist_account, playlist_snapshot_fresh,
};

#[derive(Debug)]
pub(crate) struct LikeChange {
    pub key: EntryKey,
    pub entry: Option<Entry>,
    pub link: Option<(LikeIdentity, LikeIdentity)>,
}

pub(super) fn remote_like_change(
    target: LikeIdentity,
    source: &LikeIdentity,
    provider: ProviderId,
    profile: &str,
    track: PlaylistTrack,
    liked: bool,
) -> LikeChange {
    let scope = Scope::Provider {
        provider,
        profile: profile.to_owned(),
    };
    let key = EntryKey(scope.clone(), EntryId::Source(track.id.clone()));
    let entry = liked.then(|| index::remote_liked_track(scope, provider, profile, track));
    let link = (source != &target).then(|| (source.clone(), target));
    LikeChange { key, entry, link }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SearchSources {
    All,
    Only(Vec<Scope>),
}

impl SearchSources {
    pub(crate) fn contains(&self, scope: &Scope) -> bool {
        match scope {
            Scope::Local => self.includes_local(),
            Scope::Provider { provider, profile } => self.includes_account(*provider, profile),
        }
    }

    pub(crate) fn includes_remote(&self) -> bool {
        match self {
            Self::All => true,
            Self::Only(scopes) => scopes.iter().any(|scope| scope.provider().is_some()),
        }
    }

    pub(crate) fn includes_local(&self) -> bool {
        match self {
            Self::All => true,
            Self::Only(scopes) => scopes.contains(&Scope::Local),
        }
    }

    pub(crate) fn includes_account(&self, provider: ProviderId, profile: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(scopes) => scopes.iter().any(|scope| {
                matches!(scope, Scope::Provider { provider: kind, profile: id }
                    if *kind == provider && id == profile)
            }),
        }
    }
}

#[cfg(test)]
pub(crate) fn search_saved(
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
    emit: impl Fn(Vec<Arc<Entry>>),
) -> Result<(), StoreError> {
    search_saved_in(kind, query, &SearchSources::All, cancelled, emit)
}

pub(crate) fn search_saved_in(
    kind: ObjectKind,
    query: &str,
    sources: &SearchSources,
    cancelled: &AtomicBool,
    emit: impl Fn(Vec<Arc<Entry>>),
) -> Result<(), StoreError> {
    const LOCAL_LIMIT: usize = 30;
    const SAVED_SOURCE_LIMIT: usize = 12;

    let kind = match kind {
        ObjectKind::Track => CollectionKind::Liked,
        ObjectKind::Album => CollectionKind::Albums,
        ObjectKind::Artist => CollectionKind::Artists,
        ObjectKind::Playlist => CollectionKind::Playlists,
        ObjectKind::Station | ObjectKind::Collection => return Ok(()),
    };
    let Some(query) = super::SearchQuery::parse(query) else {
        return Ok(());
    };
    if cancelled.load(Ordering::Relaxed)
        || (!sources.includes_local() && !sources.includes_remote())
    {
        return Ok(());
    }
    let store = Store::open_default()?;
    let matches = |entries: Vec<Entry>, limit| {
        entries
            .into_iter()
            .filter(|entry| entry.matches_query(&query))
            .take(limit)
            .map(Arc::new)
            .collect::<Vec<_>>()
    };
    if sources.includes_local() {
        let local = match kind {
            CollectionKind::Liked => {
                local::matching_tracks(&store, &query, LOCAL_LIMIT, cancelled)?
                    .into_iter()
                    .map(Arc::new)
                    .collect()
            }
            CollectionKind::Playlists => matches(
                store
                    .local_playlists()?
                    .iter()
                    .map(playlist_entry)
                    .collect(),
                LOCAL_LIMIT,
            ),
            _ => matches(local::read(&store, kind)?, LOCAL_LIMIT),
        };
        if !cancelled.load(Ordering::Relaxed) {
            emit(local);
        }
    }
    if !sources.includes_remote() || cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }
    let region = region();
    for summary in store.accounts()? {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        if !sources.includes_account(summary.provider, &summary.profile.id) {
            continue;
        }
        if let Some(account) = store.account(summary.provider, &summary.profile.id)?
            && let Some(collection) = cached_data(&store, &account, &region, kind)?
        {
            let entries = matches(
                index::source_entries(account.provider, &account.profile.id, collection),
                SAVED_SOURCE_LIMIT,
            );
            if !cancelled.load(Ordering::Relaxed) {
                emit(entries);
            }
        }
    }
    Ok(())
}

impl CollectionKind {
    const fn slot(self) -> &'static str {
        match self {
            Self::Liked => "liked",
            Self::Albums => "saved-albums",
            Self::Artists => "followed-artists",
            Self::Playlists => "playlists",
        }
    }

    fn object_kind(self) -> ObjectKind {
        match self {
            Self::Liked => ObjectKind::Track,
            Self::Albums => ObjectKind::Album,
            Self::Artists => ObjectKind::Artist,
            Self::Playlists => ObjectKind::Playlist,
        }
    }
}

pub(crate) enum CollectionUpdate {
    Data {
        provider: ProviderId,
        profile: String,
        entries: Arc<[Entry]>,
    },
    Local(Vec<Entry>),
    Downloads(std::collections::HashSet<LikeIdentity>),
    Links(MatchLinks),
    Issue(String),
    Progress {
        done: usize,
        total: usize,
    },
    Error {
        provider: ProviderId,
        profile: String,
        message: String,
        hide: bool,
    },
}

pub(crate) fn load_collections(
    kind: CollectionKind,
    cancelled: &AtomicBool,
    emit: impl Fn(CollectionUpdate) + Sync,
) -> Result<(), StoreError> {
    let store = Store::open_default()?;
    load_from_store(&store, kind, cancelled, emit)
}

fn load_from_store(
    store: &Store,
    kind: CollectionKind,
    cancelled: &AtomicBool,
    emit: impl Fn(CollectionUpdate) + Sync,
) -> Result<(), StoreError> {
    let region = region();
    if kind == CollectionKind::Liked {
        match store.cached_recordings() {
            Ok(downloaded) => emit(CollectionUpdate::Downloads(downloaded)),
            Err(error) => emit(CollectionUpdate::Issue(format!("Аудиокэш · {error}"))),
        }
    }
    match local::read(store, kind) {
        Ok(entries) => emit(CollectionUpdate::Local(entries)),
        Err(error) => emit(CollectionUpdate::Issue(format!(
            "Локальная медиатека · {error}"
        ))),
    }
    match MatchLinks::load(store, &region, kind.object_kind()) {
        Ok(links) => emit(CollectionUpdate::Links(links)),
        Err(error) => emit(CollectionUpdate::Issue(format!("Связи записей · {error}"))),
    }
    let mut accounts = Vec::new();
    for summary in store.accounts()? {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        let provider = summary.provider;
        let Some(account) = store.account(provider, &summary.profile.id)? else {
            continue;
        };
        match cached_data(store, &account, &region, kind) {
            Ok(Some(collection)) => emit(data(&account, collection)),
            Ok(None) => {}
            Err(error) => emit(CollectionUpdate::Error {
                provider,
                profile: account.profile.id.clone(),
                message: error.to_string(),
                hide: false,
            }),
        }
        accounts.push(account);
    }
    let total = accounts.len();
    let finished = AtomicUsize::new(0);
    if total > 1 {
        emit(CollectionUpdate::Progress { done: 0, total });
    }
    std::thread::scope(|scope| {
        for account in accounts {
            let region = &region;
            let emit = &emit;
            let finished = &finished;
            crate::telemetry::diagnostics::spawn_with_action(scope, move || {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let update =
                    refresh(store, &account, region, kind, cancelled).unwrap_or_else(|error| {
                        CollectionUpdate::Error {
                            provider: account.provider,
                            profile: account.profile.id.clone(),
                            message: error.to_string(),
                            hide: false,
                        }
                    });
                if !cancelled.load(Ordering::Relaxed) {
                    emit(update);
                    if total > 1 {
                        emit(CollectionUpdate::Progress {
                            done: finished.fetch_add(1, Ordering::AcqRel) + 1,
                            total,
                        });
                    }
                }
            });
        }
    });
    Ok(())
}

fn data(account: &Account, collection: Collection) -> CollectionUpdate {
    CollectionUpdate::Data {
        provider: account.provider,
        profile: account.profile.id.clone(),
        entries: index::source_entries(account.provider, &account.profile.id, collection).into(),
    }
}

fn cached_data(
    store: &Store,
    account: &Account,
    region: &str,
    kind: CollectionKind,
) -> Result<Option<Collection>, StoreError> {
    let mut collection =
        store.music_snapshot(account.provider, Some(account), region, kind.slot())?;
    if let Some(Collection::Liked(tracks)) = collection.as_mut() {
        store.apply_liked_changes(account.provider, &account.profile.id, tracks)?;
    } else if collection.is_none() && kind == CollectionKind::Liked {
        let mut tracks = Vec::new();
        store.apply_liked_changes(account.provider, &account.profile.id, &mut tracks)?;
        if !tracks.is_empty() {
            collection = Some(Collection::Liked(tracks));
        }
    }
    Ok(collection)
}

#[cfg(feature = "capture")]
pub(crate) fn spotify_album_snapshot(
    directory: &std::path::Path,
) -> Result<Option<Collection>, StoreError> {
    let store = Store::open(directory)?;
    let provider = ProviderId::Spotify;
    let Some(profile) = store.preferred_account(provider)? else {
        return Ok(None);
    };
    let Some(account) = store.account(provider, &profile.profile.id)? else {
        return Ok(None);
    };
    cached_data(&store, &account, &region(), CollectionKind::Albums)
}

fn refresh(
    store: &Store,
    account: &Account,
    region: &str,
    kind: CollectionKind,
    cancelled: &AtomicBool,
) -> Result<CollectionUpdate, StoreError> {
    let provider = account.provider;
    let Some(credentials) = store.credentials(account)? else {
        return Ok(CollectionUpdate::Error {
            provider,
            profile: account.profile.id.clone(),
            message: "Подтвердите вход заново.".into(),
            hide: false,
        });
    };
    let _cause = crate::telemetry::diagnostics::reason("collection_refresh");
    let read_started = timestamp_ms();
    match collections::read(&credentials, &account.profile, kind, cancelled) {
        Ok(mut collection) if !cancelled.load(Ordering::Relaxed) => {
            let saved = if matches!(&collection, Collection::Liked(_)) {
                store.save_liked_snapshot(
                    account,
                    region,
                    kind.slot(),
                    read_started,
                    &mut collection,
                )?
            } else {
                store.save_music_snapshot(
                    provider,
                    Some(account),
                    region,
                    kind.slot(),
                    &collection,
                )?
            };
            if saved {
                return Ok(data(account, collection));
            }
            Ok(CollectionUpdate::Error {
                provider,
                profile: account.profile.id.clone(),
                message: "Подключение изменилось.".into(),
                hide: true,
            })
        }
        Ok(collection) => Ok(data(account, collection)),
        Err(error) => collection_failure(store, account, error, cancelled),
    }
}

fn collection_failure(
    store: &Store,
    account: &Account,
    error: ProviderError,
    cancelled: &AtomicBool,
) -> Result<CollectionUpdate, StoreError> {
    let hide = error.kind == ErrorKind::Revoked;
    if hide && !cancelled.load(Ordering::Relaxed) {
        store.forget_music_account(account)?;
    }
    Ok(CollectionUpdate::Error {
        provider: account.provider,
        profile: account.profile.id.clone(),
        message: error.to_string(),
        hide,
    })
}
