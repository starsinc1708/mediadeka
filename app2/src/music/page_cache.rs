use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    playlist::PlaylistTrack,
    providers::{Credentials, ErrorKind, HomeItem, ProviderError, ProviderId, catalog},
    storage::{Account, CatalogSave, MusicSnapshot, Store, StoreError},
    telemetry,
};

use super::{
    ArtistDetails, MusicPage, ObjectKind, ObjectRef,
    negative_cache::NegativeCache,
    shared_reads::{SharedReads, cache_cleared, trace_source},
};

mod retained;

const MAX_RESIDENT_PAGES: usize = 64;
const MAX_RESIDENT_BYTES: usize = 16 * 1024 * 1024;
const MINUTE_MS: u64 = 60 * 1_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;
static PENDING: SharedReads<(Key, i64), CachedPage> = SharedReads::new();
static PENDING_ARTIST: SharedReads<(Key, i64), Option<CachedPage>> = SharedReads::new();
const ESTIMATED_COUNT_ENTRY_BYTES: usize = size_of::<(String, u64)>() * 2;
static NEGATIVE: NegativeCache<(Key, i64, ReadPhase)> = NegativeCache::new();

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReadPhase {
    Page,
    ContentVersion,
    ArtistReleases,
}

pub(crate) fn clear_catalog_cache() -> Result<i64, StoreError> {
    let store = Store::open_default()?;
    let (_, generation) = store.clear_catalog_snapshots()?;
    let mut resident = lock_resident();
    resident.retire(store.directory(), generation);
    telemetry::catalog_resident(resident.entries.len(), resident.bytes);
    NEGATIVE.clear_all();
    super::search_cache::clear();
    super::library::clear_playlist_failures();
    telemetry::catalog_invalidated(telemetry::CatalogInvalidation::CacheCleared);
    Ok(generation)
}

pub(crate) fn invalidate_account(provider: ProviderId, profile_id: &str) {
    let mut resident = lock_resident();
    resident.entries.retain(|entry| {
        !matches!(
            &entry.key.account,
            Some(account) if account.provider == provider && account.profile.id == profile_id
        )
    });
    resident.bytes = resident.entries.iter().map(|entry| entry.bytes).sum();
    telemetry::catalog_resident(resident.entries.len(), resident.bytes);
    NEGATIVE.retain(|(key, _, _)| {
        !matches!(
            &key.account,
            Some(account) if account.provider == provider && account.profile.id == profile_id
        )
    });
}

#[derive(Clone, Eq, PartialEq)]
struct Key {
    directory: PathBuf,
    region: String,
    object: ObjectRef,
    account: Option<Account>,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct PageReceipt {
    scope: Arc<Key>,
    saved_at_ms: u64,
    generation: i64,
}

impl std::fmt::Debug for PageReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageReceipt").finish_non_exhaustive()
    }
}

impl PageReceipt {
    pub(super) fn fresh(&self) -> bool {
        fresh_snapshot(self.scope.object.kind, self.saved_at_ms)
    }

    pub(super) fn account_is_current(&self, store: &Store) -> bool {
        self.scope.account.as_ref().is_none_or(|account| {
            store
                .account(account.provider, &account.profile.id)
                .ok()
                .flatten()
                .as_ref()
                == Some(account)
                && matches!(store.account_revoked(account), Ok(false))
        })
    }
}

pub(super) struct PageQuery<'a> {
    store: &'a Store,
    key: Key,
    slot: String,
}

#[derive(Clone, Debug)]
pub(super) struct CachedPage {
    pub(super) data: Arc<MusicPage>,
    modified_ms: Option<u64>,
    generation: i64,
}

impl CachedPage {
    pub(super) fn fresh(&self, kind: ObjectKind) -> bool {
        self.modified_ms
            .is_some_and(|time| fresh_snapshot(kind, time))
    }
}

pub(super) fn fresh_snapshot(kind: ObjectKind, saved_at_ms: u64) -> bool {
    let ttl = match kind {
        ObjectKind::Track => DAY_MS,
        ObjectKind::Album => 3 * DAY_MS,
        ObjectKind::Artist => HOUR_MS,
        ObjectKind::Collection => 15 * MINUTE_MS,
        ObjectKind::Playlist => 5 * MINUTE_MS,
        ObjectKind::Station => 3 * MINUTE_MS,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |age| age.as_millis() as u64);
    saved_at_ms != 0 && now.checked_sub(saved_at_ms).is_some_and(|age| age < ttl)
}

impl<'a> PageQuery<'a> {
    pub(super) fn resolve(
        store: &'a Store,
        object: &ObjectRef,
        profile: Option<&str>,
        region: &str,
    ) -> Result<Self, ProviderError> {
        if object.provider == crate::model::ProviderId::OpenSubsonic && profile.is_none() {
            return Err(access_error(
                ErrorKind::Expired,
                "Для этой страницы нужен исходный профиль OpenSubsonic.",
            ));
        }
        let account = match profile {
            Some(id) => Some(
                store
                    .account(object.provider, id)
                    .map_err(storage_error)?
                    .ok_or_else(|| {
                        access_error(
                            ErrorKind::Expired,
                            "Для этой страницы нужно подключить аккаунт.",
                        )
                    })?,
            ),
            None => store
                .preferred_account(object.provider)
                .map_err(storage_error)?,
        };
        if let Some(account) = &account
            && store.account_revoked(account).map_err(storage_error)?
        {
            return Err(access_error(
                ErrorKind::Revoked,
                "Подтвердите вход в источник заново.",
            ));
        }
        Ok(Self::for_account(store, object, account, region))
    }

    pub(super) fn for_account(
        store: &'a Store,
        object: &ObjectRef,
        account: Option<Account>,
        region: &str,
    ) -> Self {
        Self {
            store,
            key: Key {
                directory: store.directory().to_owned(),
                region: region.to_owned(),
                object: object.clone(),
                account,
            },
            slot: crate::model::scoped_key(object.kind, &object.id),
        }
    }

    pub(super) fn account(&self) -> Option<&Account> {
        self.key.account.as_ref()
    }

    pub(super) fn cached(&self) -> Result<Option<CachedPage>, ProviderError> {
        let resident = {
            let mut cache = lock_resident();
            let index = cache.entries.iter().position(|entry| entry.key == self.key);
            index.and_then(|index| {
                let entry = cache.entries.remove(index)?;
                let page = entry.page.clone();
                cache.entries.push_back(entry);
                Some(page)
            })
        };
        let stored = self
            .store
            .versioned_music_snapshot(
                self.key.object.provider,
                self.account(),
                &self.key.region,
                &self.slot,
                resident
                    .as_ref()
                    .and_then(|page| page.modified_ms.map(|time| (time, page.generation))),
            )
            .map_err(storage_error)?;
        Ok(match stored {
            Some(MusicSnapshot::Unchanged) => resident,
            Some(MusicSnapshot::Changed {
                mut value,
                saved_at_ms,
                encoded_bytes,
                generation,
            }) => {
                catalog::restore_cached_page(&self.key.object, &mut value);
                Some(self.remember(value, saved_at_ms, encoded_bytes, generation))
            }
            None => {
                self.evict();
                None
            }
        })
    }

    pub(super) fn refresh(&self, cancelled: &AtomicBool) -> Result<Arc<MusicPage>, ProviderError> {
        self.refresh_cached(cancelled).map(|page| page.data)
    }

    pub(super) fn refresh_content_version(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Arc<MusicPage>, ProviderError> {
        let refresh = || {
            self.refresh_with_phase(cancelled, ReadPhase::ContentVersion, |credentials| {
                catalog::read(&self.key.object, credentials, cancelled)
            })
        };
        let page = refresh()?;
        if page.data.content_version.is_some() {
            Ok(page.data)
        } else {
            refresh().map(|page| page.data)
        }
    }

    pub(super) fn receipt(&self, page: &CachedPage) -> Option<PageReceipt> {
        page.modified_ms.map(|saved_at_ms| PageReceipt {
            scope: Arc::new(self.key.clone()),
            saved_at_ms,
            generation: page.generation,
        })
    }

    pub(super) fn refresh_cached(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<CachedPage, ProviderError> {
        self.refresh_with(cancelled, |credentials| {
            catalog::read(&self.key.object, credentials, cancelled)
        })
    }

    fn refresh_with(
        &self,
        cancelled: &AtomicBool,
        load: impl FnOnce(Option<&Credentials>) -> Result<MusicPage, ProviderError>,
    ) -> Result<CachedPage, ProviderError> {
        self.refresh_with_phase(cancelled, ReadPhase::Page, load)
    }

    fn refresh_with_phase(
        &self,
        cancelled: &AtomicBool,
        phase: ReadPhase,
        load: impl FnOnce(Option<&Credentials>) -> Result<MusicPage, ProviderError>,
    ) -> Result<CachedPage, ProviderError> {
        let generation = self.store.catalog_generation().map_err(storage_error)?;
        PENDING.read(&(self.key.clone(), generation), cancelled, || {
            let failure_key = (self.key.clone(), generation, ReadPhase::Page);
            let mut from_negative = false;
            let result = (|| {
                let previous = self.cached().ok().flatten();
                if let Some(page) = &previous
                    && page.fresh(self.key.object.kind)
                    && (phase != ReadPhase::ContentVersion || page.data.content_version.is_some())
                {
                    return Ok(page.clone());
                }
                if let Some(error) = NEGATIVE.get(&failure_key, Instant::now()) {
                    from_negative = true;
                    return Err(error);
                }
                let credentials = self.credentials()?;
                let mut value = self.read(cancelled, || {
                    let _cause = previous.as_ref().and_then(|_| {
                        crate::telemetry::diagnostics::default_reason("background_refresh")
                    });
                    load(credentials.as_ref())
                })?;
                if let Some(previous) = &previous {
                    retained::retain_existing(&mut value, &previous.data);
                }
                self.persist(value, generation)
            })();
            match &result {
                Ok(_) => NEGATIVE.clear(&failure_key),
                Err(error)
                    if !from_negative && !cancelled.load(std::sync::atomic::Ordering::Relaxed) =>
                {
                    NEGATIVE.remember(failure_key, error);
                }
                Err(_) => {}
            }
            result
        })
    }

    pub(super) fn extend_artist_releases(
        &self,
        cancelled: &AtomicBool,
        generation: i64,
    ) -> Result<Option<CachedPage>, ProviderError> {
        self.extend_artist_with(cancelled, generation, |page, credentials| {
            let _cause = crate::telemetry::diagnostics::reason("discography");
            catalog::extend_artist_releases(page, credentials, cancelled)
        })
    }

    fn extend_artist_with(
        &self,
        cancelled: &AtomicBool,
        generation: i64,
        fetch: impl FnOnce(&mut MusicPage, Option<&Credentials>) -> Result<(), ProviderError>,
    ) -> Result<Option<CachedPage>, ProviderError> {
        PENDING_ARTIST.read(&(self.key.clone(), generation), cancelled, || {
            let Some(current) = self.cached()? else {
                return Ok(None);
            };
            if current.generation != generation {
                return Err(cache_cleared());
            }
            if current
                .data
                .artist_details
                .as_ref()
                .is_some_and(|details| details.releases_extended)
            {
                return Ok(Some(current));
            }
            let failure_key = (self.key.clone(), generation, ReadPhase::ArtistReleases);
            if let Some(error) = NEGATIVE.get(&failure_key, Instant::now()) {
                return Err(error);
            }
            let credentials = self.credentials()?;
            let mut page = Arc::unwrap_or_clone(current.data.clone());
            let preview = retained::artist_preview(&mut page);
            let progress = |page: &MusicPage| {
                let details = page.artist_details.as_ref()?;
                details
                    .release_progress
                    .as_ref()
                    .map(|progress| progress.next_page)
                    .or_else(|| {
                        details
                            .spotify_discography
                            .as_ref()
                            .map(|progress| progress.next_offset)
                    })
            };
            if let Err(error) = self.read(cancelled, || fetch(&mut page, credentials.as_ref())) {
                if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(error);
                }
                NEGATIVE.remember(failure_key, &error);
                if matches!(
                    error.kind,
                    ErrorKind::Cancelled | ErrorKind::Expired | ErrorKind::Revoked
                ) || progress(&page) == progress(&current.data)
                {
                    return Err(error);
                }
            } else {
                NEGATIVE.clear(&failure_key);
            }
            if !page
                .artist_details
                .as_ref()
                .is_some_and(|details| details.releases_extended)
            {
                if progress(&page).is_some() {
                    page.artist_details
                        .get_or_insert_with(ArtistDetails::default)
                        .release_preview_ids =
                        Some(page.releases.iter().map(|item| item.id.clone()).collect());
                } else if page.releases.len() > preview.len() {
                    page.artist_details
                        .get_or_insert_with(ArtistDetails::default)
                        .release_preview_ids = Some(preview);
                }
                retained::retain_discography(&mut page, &current.data);
            }
            if page == *current.data {
                return Ok(Some(current));
            }
            self.persist(page, generation).map(Some)
        })
    }

    fn credentials(&self) -> Result<Option<Credentials>, ProviderError> {
        self.account()
            .map(|account| {
                self.store
                    .credentials(account)
                    .map_err(storage_error)?
                    .ok_or_else(|| {
                        access_error(ErrorKind::Expired, "Подтвердите вход в источник заново.")
                    })
            })
            .transpose()
    }

    fn read<T>(
        &self,
        cancelled: &AtomicBool,
        load: impl FnOnce() -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let result = trace_source(self.key.object.provider, cancelled, load);
        if let Err(error) = &result
            && error.kind == ErrorKind::Revoked
            && let Some(account) = self.account()
        {
            let _ = self.store.forget_music_account(account);
            self.evict();
        }
        result
    }

    fn persist(&self, value: MusicPage, generation: i64) -> Result<CachedPage, ProviderError> {
        let saved = self
            .store
            .save_catalog_snapshot(
                self.key.object.provider,
                self.account(),
                &self.key.region,
                &self.slot,
                &value,
                generation,
            )
            .map_err(storage_error)?;
        match saved {
            CatalogSave::Stored {
                saved_at_ms,
                encoded_bytes,
            } => Ok(self.remember(value, saved_at_ms, encoded_bytes, generation)),
            CatalogSave::Uncached { .. } => Ok(CachedPage {
                data: Arc::new(value),
                modified_ms: None,
                generation,
            }),
            CatalogSave::AccountChanged => Err(access_error(
                ErrorKind::Revoked,
                "Подключение изменилось во время загрузки.",
            )),
            CatalogSave::CacheCleared => Err(cache_cleared()),
        }
    }

    fn remember(
        &self,
        value: MusicPage,
        modified_ms: u64,
        encoded_bytes: usize,
        generation: i64,
    ) -> CachedPage {
        // The JSON size covers string storage. Include in-memory row and item
        // headers, which are larger than serialized empty or partial records.
        let bytes = encoded_bytes
            .saturating_add(size_of::<MusicPage>())
            .saturating_add(
                value
                    .track_play_counts
                    .len()
                    .saturating_mul(ESTIMATED_COUNT_ENTRY_BYTES),
            )
            .saturating_add(
                value
                    .tracks
                    .capacity()
                    .saturating_mul(size_of::<PlaylistTrack>()),
            )
            .saturating_add(
                value
                    .releases
                    .capacity()
                    .saturating_mul(size_of::<HomeItem>()),
            );
        let page = CachedPage {
            data: Arc::new(value),
            modified_ms: Some(modified_ms),
            generation,
        };
        let mut resident = lock_resident();
        resident.insert(self.key.clone(), page.clone(), bytes);
        telemetry::catalog_resident(resident.entries.len(), resident.bytes);
        page
    }

    fn evict(&self) {
        let mut resident = lock_resident();
        resident.remove(&self.key);
        telemetry::catalog_resident(resident.entries.len(), resident.bytes);
    }
}

fn lock_resident() -> std::sync::MutexGuard<'static, ResidentCache> {
    static CACHE: Mutex<ResidentCache> = Mutex::new(ResidentCache {
        entries: VecDeque::new(),
        bytes: 0,
        generations: BTreeMap::new(),
    });
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn clear_negative_for(object: &ObjectRef) {
    NEGATIVE.retain(|(key, _, _)| key.object != *object);
}

struct ResidentPage {
    key: Key,
    page: CachedPage,
    bytes: usize,
}

struct ResidentCache {
    entries: VecDeque<ResidentPage>,
    bytes: usize,
    generations: BTreeMap<PathBuf, i64>,
}

impl ResidentCache {
    fn remove(&mut self, key: &Key) {
        if let Some(index) = self.entries.iter().position(|entry| &entry.key == key)
            && let Some(entry) = self.entries.remove(index)
        {
            self.bytes -= entry.bytes;
        }
    }

    fn insert(&mut self, key: Key, page: CachedPage, bytes: usize) {
        if self
            .generations
            .get(&key.directory)
            .is_some_and(|generation| page.generation < *generation)
        {
            return;
        }
        self.remove(&key);
        if bytes > MAX_RESIDENT_BYTES {
            return;
        }
        while self.entries.len() >= MAX_RESIDENT_PAGES || self.bytes + bytes > MAX_RESIDENT_BYTES {
            let evicted = self
                .entries
                .pop_front()
                .expect("a full cache has a resident page");
            self.bytes -= evicted.bytes;
        }
        self.bytes += bytes;
        self.entries.push_back(ResidentPage { key, page, bytes });
    }

    fn retire(&mut self, directory: &std::path::Path, generation: i64) {
        let latest = self
            .generations
            .entry(directory.to_owned())
            .or_insert(generation);
        *latest = (*latest).max(generation);
        self.entries
            .retain(|entry| entry.key.directory != directory || entry.page.generation >= *latest);
        self.bytes = self.entries.iter().map(|entry| entry.bytes).sum();
    }
}

fn storage_error(error: StoreError) -> ProviderError {
    access_error(ErrorKind::InvalidResponse, error.to_string())
}

fn access_error(kind: ErrorKind, message: impl Into<String>) -> ProviderError {
    ProviderError {
        kind,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests;
