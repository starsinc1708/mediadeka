mod paths;

use std::{
    collections::{BTreeSet, HashSet},
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    providers::{ProviderError, lidarr::Client},
    storage::{Store, StoreError, lidarr::LidarrSession},
};
use paths::Mapping;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SyncReport {
    pub(crate) scanned: usize,
    pub(crate) imported: usize,
    pub(crate) existing: usize,
    pub(crate) skipped: usize,
}

#[derive(Debug)]
pub(crate) enum SyncError {
    Provider(ProviderError),
    Storage(StoreError),
    Mapping,
    TooLarge,
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Provider(e) => fmt::Display::fmt(e, f),
            Self::Storage(e) => fmt::Display::fmt(e, f),
            Self::Mapping => f.write_str(crate::tr!("provider.lidarr.sync-mapping")),
            Self::TooLarge => f.write_str(crate::tr!("provider.lidarr.sync-limit")),
        }
    }
}

impl From<StoreError> for SyncError {
    fn from(value: StoreError) -> Self {
        Self::Storage(value)
    }
}

impl From<ProviderError> for SyncError {
    fn from(value: ProviderError) -> Self {
        Self::Provider(value)
    }
}

pub(crate) fn sync(
    store: &Store,
    session: &LidarrSession,
    cancelled: &AtomicBool,
) -> Result<SyncReport, SyncError> {
    let check = || -> Result<(), StoreError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(StoreError::ImportCancelled);
        }
        if !store.lidarr_epoch_current(session.epoch)? {
            return Err(StoreError::LocalChangeRejected);
        }
        Ok(())
    };
    check()?;
    let mapping = Mapping::new(
        session.remote_root.as_deref().ok_or(SyncError::Mapping)?,
        session.local_root.as_deref().ok_or(SyncError::Mapping)?,
        store.directory(),
    )
    .ok_or(SyncError::Mapping)?;
    let api = Client::new(&session.server, &session.api_key)?;
    if !api
        .root_folders(cancelled)?
        .iter()
        .any(|root| mapping.is_root(&root.path))
    {
        return Err(SyncError::Mapping);
    }
    check()?;
    let artists = api.artists(cancelled)?;
    if artists.len() > 20_000 {
        return Err(SyncError::TooLarge);
    }
    let mut report = SyncReport::default();
    let mut seen = HashSet::new();
    let mut paths = BTreeSet::new();
    for artist in artists {
        check()?;
        if !seen.insert(artist.id) {
            continue;
        }
        for file in api.track_files(artist.id, cancelled)? {
            if cancelled.load(Ordering::Acquire) {
                return Err(StoreError::ImportCancelled.into());
            }
            report.scanned += 1;
            if report.scanned > 250_000 {
                return Err(SyncError::TooLarge);
            }
            if let Some(path) = mapping.map(&file.path)
                && file.size.is_none_or(|size| {
                    size > 0 && path.metadata().is_ok_and(|m| m.len() == size as u64)
                })
            {
                paths.insert(path);
            }
        }
    }
    check()?;
    (report.imported, report.existing) =
        store.import_lidarr_files(session.epoch, paths.into_iter(), cancelled, |path| {
            mapping.permits(path)
        })?;
    report.skipped = report.scanned - report.imported - report.existing;
    Ok(report)
}
