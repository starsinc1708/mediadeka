use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

use crate::{
    music::{
        ObjectKind,
        negative_cache::NegativeCache,
        page_cache::fresh_snapshot,
        region,
        shared_reads::{SharedReads, cache_cleared, check_cancelled, trace_source},
    },
    playlist::{
        Playlist, PlaylistKey,
        library::{AccessError, ReadError},
    },
    providers::{self, ErrorKind, ProviderError, ProviderId},
    storage::{Account, CatalogSave, MusicSnapshot, Store, StoreError},
};

static READS: SharedReads<Key, SavedPlaylist, PlaylistUpdate> = SharedReads::new();
static NEGATIVE: NegativeCache<Key> = NegativeCache::new();

pub(crate) fn invalidate_account(provider: ProviderId, profile_id: &str) {
    NEGATIVE.retain(|key| {
        !matches!(
            &key.account,
            Some(account) if account.provider == provider && account.profile.id == profile_id
        )
    });
}

pub(crate) fn clear() {
    NEGATIVE.clear_all();
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    provider: ProviderId,
    account: Option<Account>,
    directory: PathBuf,
    region: String,
    id: String,
    generation: i64,
}

#[derive(Debug)]
pub(crate) struct PlaylistScope {
    key: Key,
    slot: String,
    store: Store,
}

#[derive(Clone)]
pub(crate) struct SavedPlaylist {
    pub(crate) playlist: Arc<Playlist>,
    pub(crate) receipt: Option<PlaylistReceipt>,
    pub(crate) encoded_bytes: usize,
}

impl SavedPlaylist {
    fn is_fresh(&self) -> bool {
        self.receipt
            .as_ref()
            .is_some_and(|receipt| playlist_snapshot_fresh(receipt.saved_at_ms))
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct PlaylistReceipt {
    scope: Key,
    pub(crate) saved_at_ms: u64,
}

impl PlaylistReceipt {
    pub(crate) fn generation(&self) -> i64 {
        self.scope.generation
    }
}

pub(crate) enum PlaylistCache {
    Unchanged,
    Changed(SavedPlaylist),
}

#[derive(Clone)]
pub(crate) struct PlaylistUpdate {
    pub(crate) playlist: Arc<Playlist>,
    pub(crate) offset: usize,
    pub(crate) total: Option<usize>,
}

pub(crate) fn playlist_snapshot_fresh(saved_at_ms: u64) -> bool {
    fresh_snapshot(ObjectKind::Playlist, saved_at_ms)
}

impl PlaylistScope {
    pub(crate) fn open(key: &PlaylistKey) -> Result<Self, ReadError> {
        let PlaylistKey::Source {
            provider,
            profile,
            id,
        } = key
        else {
            return Err(ReadError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                message: "Для чтения каталога нужен плейлист площадки.".into(),
            }));
        };
        if *provider == ProviderId::OpenSubsonic && profile.is_none() {
            return Err(ReadError::Access(AccessError::Disconnected));
        }
        let store = Store::open_default().map_err(ReadError::Store)?;
        let account = match profile.as_deref() {
            Some(profile) => Some(
                store
                    .account(*provider, profile)
                    .map_err(ReadError::Store)?
                    .ok_or(ReadError::Access(AccessError::Disconnected))?,
            ),
            None => store
                .preferred_account(*provider)
                .map_err(ReadError::Store)?,
        };
        if let Some(account) = &account
            && store.account_revoked(account).map_err(ReadError::Store)?
        {
            return Err(ReadError::Provider(account_changed()));
        }
        Self::for_source(&store, *provider, account, id, &region()).map_err(ReadError::Store)
    }

    pub(in crate::music) fn for_source(
        store: &Store,
        provider: ProviderId,
        account: Option<Account>,
        id: &str,
        region: &str,
    ) -> Result<Self, StoreError> {
        if provider == ProviderId::OpenSubsonic
            && !account
                .as_ref()
                .is_some_and(|account| account.provider == provider)
        {
            return Err(StoreError::InvalidData);
        }
        Ok(Self {
            key: Key {
                provider,
                account,
                directory: store.directory().to_owned(),
                region: region.to_owned(),
                id: id.to_owned(),
                generation: store.catalog_generation()?,
            },
            slot: crate::model::scoped_key(crate::model::ObjectKind::Playlist, id),
            store: store.clone(),
        })
    }

    pub(crate) fn cached(&self) -> Result<Option<Playlist>, StoreError> {
        self.store.music_snapshot(
            self.key.provider,
            self.key.account.as_ref(),
            &self.key.region,
            &self.slot,
        )
    }

    pub(super) fn remove_snapshot(&self, playlist: &Playlist) -> Result<bool, StoreError> {
        NEGATIVE.retain(|key| key != &self.key);
        let Some(account) = self.key.account.as_ref() else {
            return Ok(false);
        };
        self.store.remove_catalog_snapshot_if(
            account,
            &self.key.region,
            &self.slot,
            playlist,
            self.key.generation,
        )
    }

    pub(crate) fn saved(&self) -> Result<Option<SavedPlaylist>, StoreError> {
        Ok(match self.saved_version(None)? {
            Some(PlaylistCache::Changed(saved)) => Some(saved),
            _ => None,
        })
    }

    pub(crate) fn saved_version(
        &self,
        resident: Option<&PlaylistReceipt>,
    ) -> Result<Option<PlaylistCache>, StoreError> {
        let known = resident
            .filter(|receipt| receipt.scope == self.key)
            .map(|receipt| (receipt.saved_at_ms, receipt.generation()));
        Ok(
            match self.store.versioned_music_snapshot(
                self.key.provider,
                self.key.account.as_ref(),
                &self.key.region,
                &self.slot,
                known,
            )? {
                Some(MusicSnapshot::Unchanged) => Some(PlaylistCache::Unchanged),
                Some(MusicSnapshot::Changed {
                    value,
                    saved_at_ms,
                    encoded_bytes,
                    generation,
                }) => Some(PlaylistCache::Changed(SavedPlaylist {
                    playlist: Arc::new(value),
                    receipt: Some(self.receipt(saved_at_ms, generation)),
                    encoded_bytes,
                })),
                None => None,
            },
        )
    }

    fn receipt(&self, saved_at_ms: u64, generation: i64) -> PlaylistReceipt {
        let mut scope = self.key.clone();
        scope.generation = generation;
        PlaylistReceipt { scope, saved_at_ms }
    }

    pub(crate) fn save(&self, playlist: &Playlist) -> Result<bool, StoreError> {
        let saved = if let Some(account) = &self.key.account {
            let Some(sync) =
                self.store
                    .begin_library_sync(account, &self.key.region, &self.slot)?
            else {
                return Ok(false);
            };
            sync.publish_playlist(playlist, self.key.generation, &AtomicBool::new(false))?
        } else {
            self.save_catalog(playlist)?
        };
        Ok(matches!(
            saved,
            CatalogSave::Stored { .. } | CatalogSave::Uncached { .. }
        ))
    }

    fn save_catalog(&self, playlist: &Playlist) -> Result<CatalogSave, StoreError> {
        self.store.save_catalog_snapshot(
            self.key.provider,
            self.key.account.as_ref(),
            &self.key.region,
            &self.slot,
            playlist,
            self.key.generation,
        )
    }

    pub(crate) fn refresh(
        &self,
        force: bool,
        cancelled: &AtomicBool,
    ) -> Result<SavedPlaylist, ReadError> {
        self.refresh_with_progress(force, cancelled, |_| {})
    }

    pub(crate) fn refresh_with_progress(
        &self,
        force: bool,
        cancelled: &AtomicBool,
        notify: impl Fn(&PlaylistUpdate),
    ) -> Result<SavedPlaylist, ReadError> {
        check_cancelled(cancelled).map_err(ReadError::Provider)?;
        let prior = if force {
            None
        } else {
            match self.saved() {
                Ok(Some(saved)) if saved.is_fresh() => return Ok(saved),
                Ok(Some(saved)) => saved.receipt,
                _ => None,
            }
        };
        if !force && let Some(error) = NEGATIVE.get(&self.key, Instant::now()) {
            return Err(ReadError::Provider(error));
        }
        let result = READS.read_with_progress(
            &self.key,
            cancelled,
            |progress| {
                if self.require_current().is_ok() {
                    notify(progress);
                }
            },
            |publish| {
                if !force
                    && let Ok(Some(PlaylistCache::Changed(saved))) =
                        self.saved_version(prior.as_ref())
                    && saved.is_fresh()
                {
                    NEGATIVE.clear(&self.key);
                    return Ok(saved);
                }
                if !force && let Some(error) = NEGATIVE.get(&self.key, Instant::now()) {
                    return Err(error);
                }
                let result = self.read_source(cancelled, publish);
                match &result {
                    Ok(_) => NEGATIVE.clear(&self.key),
                    Err(error) if check_cancelled(cancelled).is_ok() => {
                        NEGATIVE.remember(self.key.clone(), error);
                    }
                    Err(_) => {}
                }
                result
            },
        );
        let saved = result.map_err(ReadError::Provider)?;
        self.require_current().map_err(ReadError::Provider)?;
        Ok(saved)
    }

    fn read_source(
        &self,
        cancelled: &AtomicBool,
        publish: &dyn Fn(PlaylistUpdate),
    ) -> Result<SavedPlaylist, ProviderError> {
        self.require_current()?;
        let account = self.key.account.as_ref();
        let sync = account
            .map(|account| {
                self.store
                    .begin_library_sync(account, &self.key.region, &self.slot)
                    .map_err(store_error)?
                    .ok_or_else(account_changed)
            })
            .transpose()?;
        let credentials = account
            .map(|account| {
                self.store
                    .credentials(account)
                    .map_err(store_error)?
                    .ok_or_else(|| ProviderError {
                        kind: ErrorKind::Expired,
                        message: AccessError::MissingCredentials.to_string(),
                    })
            })
            .transpose()?;
        let mut expected = None;
        let loaded = trace_source(self.key.provider, cancelled, || {
            providers::read_playlist_with_progress(
                self.key.provider,
                credentials.as_ref(),
                &self.key.id,
                cancelled,
                &mut |page| {
                    check_cancelled(cancelled)?;
                    self.require_current()?;
                    if let Some(total) = page.total {
                        if expected.is_some_and(|prior| total != prior)
                            || page.offset.saturating_add(page.tracks.len()) > total
                        {
                            return Err(providers::collections::incomplete());
                        }
                        expected = Some(total);
                    }
                    publish(PlaylistUpdate {
                        playlist: Arc::new(Playlist {
                            name: page.playlist.name.clone(),
                            owner: page.playlist.owner.clone(),
                            artwork: page.playlist.artwork.clone(),
                            link: page.playlist.link.clone(),
                            source_revision: page.playlist.source_revision.clone(),
                            tracks: page.tracks.to_vec(),
                        }),
                        offset: page.offset,
                        total: page.total,
                    });
                    check_cancelled(cancelled)
                },
            )
        });
        check_cancelled(cancelled)?;
        if let (Err(error), Some(sync)) = (&loaded, &sync)
            && error.kind == ErrorKind::Revoked
        {
            sync.revoke().map_err(store_error)?;
        }
        let playlist = loaded?;
        if expected.is_some_and(|total| total != playlist.tracks.len()) {
            return Err(providers::collections::incomplete());
        }
        let saved = match sync {
            Some(sync) => sync.publish_playlist(&playlist, self.key.generation, cancelled),
            None => self.save_catalog(&playlist),
        }
        .map_err(store_error)?;
        check_cancelled(cancelled)?;
        match saved {
            CatalogSave::Stored {
                saved_at_ms,
                encoded_bytes,
            } => Ok(SavedPlaylist {
                playlist: Arc::new(playlist),
                receipt: Some(self.receipt(saved_at_ms, self.key.generation)),
                encoded_bytes,
            }),
            CatalogSave::Uncached { encoded_bytes } => Ok(SavedPlaylist {
                playlist: Arc::new(playlist),
                receipt: None,
                encoded_bytes,
            }),
            CatalogSave::AccountChanged => Err(account_changed()),
            CatalogSave::CacheCleared => Err(cache_cleared()),
        }
    }

    pub(crate) fn require_current(&self) -> Result<(), ProviderError> {
        if self.store.catalog_generation().map_err(store_error)? != self.key.generation {
            return Err(cache_cleared());
        }
        if let Some(account) = self.key.account.as_ref()
            && (self
                .store
                .account(account.provider, &account.profile.id)
                .map_err(store_error)?
                .as_ref()
                != Some(account)
                || self.store.account_revoked(account).map_err(store_error)?)
        {
            return Err(account_changed());
        }
        Ok(())
    }
}

fn account_changed() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Revoked,
        message: AccessError::Disconnected.to_string(),
    }
}

fn store_error(error: StoreError) -> ProviderError {
    ProviderError {
        kind: ErrorKind::InvalidResponse,
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static NEGATIVE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn negative_test_guard() -> std::sync::MutexGuard<'static, ()> {
        NEGATIVE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn scope() -> (tempfile::TempDir, PlaylistScope) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let scope =
            PlaylistScope::for_source(&store, ProviderId::YandexMusic, None, "playlist-1", "ZZ")
                .unwrap();
        (directory, scope)
    }

    #[test]
    fn opensubsonic_playlist_requires_its_original_profile() {
        let key = PlaylistKey::Source {
            provider: ProviderId::OpenSubsonic,
            profile: None,
            id: "shared-list-id".into(),
        };
        assert!(matches!(
            PlaylistScope::open(&key),
            Err(ReadError::Access(AccessError::Disconnected))
        ));
    }

    #[test]
    fn playlist_failures_are_negative_cached_until_their_ttl_expires() {
        let _guard = negative_test_guard();
        let (_directory, scope) = scope();
        let error = ProviderError {
            kind: ErrorKind::Network,
            message: "Нет соединения.".into(),
        };
        NEGATIVE.remember(scope.key.clone(), &error);
        assert_eq!(NEGATIVE.get(&scope.key, Instant::now()), Some(error));
        NEGATIVE.expire_all();
        assert!(NEGATIVE.get(&scope.key, Instant::now()).is_none());
    }

    #[test]
    fn auth_and_cancelled_failures_are_not_negative_cached() {
        let _guard = negative_test_guard();
        let (_directory, scope) = scope();
        for kind in [ErrorKind::Expired, ErrorKind::Revoked, ErrorKind::Cancelled] {
            NEGATIVE.remember(
                scope.key.clone(),
                &ProviderError {
                    kind,
                    message: "fixture".into(),
                },
            );
            assert!(NEGATIVE.get(&scope.key, Instant::now()).is_none());
        }
    }

    #[test]
    fn clearing_catalog_failures_releases_every_playlist() {
        let _guard = negative_test_guard();
        let (_directory, scope) = scope();
        NEGATIVE.remember(
            scope.key.clone(),
            &ProviderError {
                kind: ErrorKind::Unavailable,
                message: "fixture".into(),
            },
        );
        assert!(NEGATIVE.get(&scope.key, Instant::now()).is_some());
        clear();
        assert!(NEGATIVE.get(&scope.key, Instant::now()).is_none());
    }
}
