use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use crate::storage::{FolderScan, Store, StoreError};

#[cfg(windows)]
mod windows;

const FALLBACK_SCAN: Duration = Duration::from_secs(2);
const RECONCILE: Duration = Duration::from_secs(60);
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_millis(350);

pub(crate) struct FolderMonitor {
    store: Store,
    folders: HashMap<i64, Folder>,
}

impl FolderMonitor {
    pub(crate) fn new(store: Store) -> Self {
        Self {
            store,
            folders: HashMap::new(),
        }
    }

    pub(crate) fn reload(&mut self) -> Result<(), StoreError> {
        let folders = self.store.connected_local_folders()?;
        self.folders = folders
            .into_iter()
            .map(|(id, root)| {
                (
                    id,
                    self.folders
                        .remove(&id)
                        .unwrap_or_else(|| Folder::new(root)),
                )
            })
            .collect();
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub(crate) fn poll(&mut self, cancelled: &AtomicBool) -> Vec<i64> {
        self.folders
            .iter_mut()
            .filter_map(|(&id, folder)| folder.poll(&self.store, id, cancelled).then_some(id))
            .collect()
    }
}

struct Folder {
    root: PathBuf,
    online: Option<bool>,
    watch: Option<DirectoryWatch>,
    next_scan: Instant,
    scan_failed: bool,
}

impl Folder {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            online: None,
            watch: None,
            next_scan: Instant::now(),
            scan_failed: false,
        }
    }

    fn poll(&mut self, store: &Store, id: i64, cancelled: &AtomicBool) -> bool {
        let now = Instant::now();
        let online = self.root.is_dir();
        let availability_changed = self.online.replace(online) != Some(online);
        if !online {
            self.watch = None;
            self.next_scan = now;
            self.scan_failed = false;
            return availability_changed;
        }
        if let Some(watch) = &self.watch {
            match watch.changed() {
                Ok(true) => self.next_scan = self.next_scan.min(now + WATCH_INTERVAL),
                Ok(false) => {}
                Err(_) => {
                    self.watch = None;
                    self.next_scan = now;
                }
            }
        }
        if now < self.next_scan {
            return availability_changed;
        }
        if self.watch.is_none() {
            // Arm the watch before scanning so writes during the scan trigger another pass.
            self.watch = DirectoryWatch::open(&self.root);
        }
        let scan = store.rescan_local_folder(id, &self.root, cancelled);
        let delay = match scan {
            Ok(FolderScan::Retry) => WATCH_INTERVAL,
            Ok(_) if self.watch.is_some() => RECONCILE,
            _ => FALLBACK_SCAN,
        };
        self.next_scan = Instant::now() + delay;
        if let Err(error) = &scan
            && !self.scan_failed
            && !matches!(error, StoreError::ImportCancelled)
        {
            eprintln!("Не удалось обновить музыкальную папку: {error}");
        }
        self.scan_failed = scan.is_err();
        availability_changed || matches!(scan, Ok(FolderScan::Changed))
    }
}

#[cfg(windows)]
use windows::DirectoryWatch;

#[cfg(not(windows))]
struct DirectoryWatch;

#[cfg(not(windows))]
impl DirectoryWatch {
    fn open(_: &std::path::Path) -> Option<Self> {
        None
    }

    fn changed(&self) -> std::io::Result<bool> {
        Ok(false)
    }
}

#[cfg(all(test, windows))]
mod tests;
