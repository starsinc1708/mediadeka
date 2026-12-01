use std::{
    collections::HashMap,
    collections::HashSet,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use crate::storage::{FolderScan, Store, StoreError};

#[cfg(windows)]
mod windows;

const FALLBACK_SCAN: Duration = Duration::from_secs(2);
const RECONCILE: Duration = Duration::from_secs(10 * 60);
const DEBOUNCE: Duration = Duration::from_millis(400);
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
    pending: HashSet<PathBuf>,
    apply_at: Option<Instant>,
    next_scan: Instant,
    scan_failed: bool,
}

impl Folder {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            online: None,
            watch: None,
            pending: HashSet::new(),
            apply_at: None,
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
            self.pending.clear();
            self.apply_at = None;
            self.next_scan = now;
            self.scan_failed = false;
            return availability_changed;
        }

        let mut reconcile = false;
        if let Some(watch) = &mut self.watch {
            match watch.poll() {
                Ok(WatchEvent::Quiet) => {}
                Ok(WatchEvent::Changed(paths)) => {
                    if !paths.is_empty() {
                        self.pending.extend(paths);
                        self.apply_at = Some(now + DEBOUNCE);
                    }
                }
                Ok(WatchEvent::Overflow) => reconcile = true,
                Err(_) => {
                    self.watch = None;
                    self.next_scan = now;
                }
            }
        }

        let mut changed = false;
        if self.watch.is_some()
            && let Some(deadline) = self.apply_at
            && now >= deadline
        {
            self.apply_at = None;
            let paths = self.pending.drain().collect::<Vec<_>>();
            match store.apply_local_folder_changes(id, &self.root, &paths, cancelled) {
                Ok(FolderScan::Changed) => {
                    changed = true;
                    self.scan_failed = false;
                }
                Ok(FolderScan::Retry) => reconcile = true,
                Ok(FolderScan::Unchanged) => {}
                Err(StoreError::ImportCancelled) => {
                    self.pending.clear();
                    return availability_changed;
                }
                Err(error) => {
                    if !self.scan_failed {
                        eprintln!("Не удалось обновить музыкальную папку (incremental): {error}");
                    }
                    self.scan_failed = true;
                    reconcile = true;
                }
            }
        }

        if !reconcile && now < self.next_scan {
            return availability_changed || changed;
        }

        if self.watch.is_none() {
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
            eprintln!("Не удалось обновить музыкальную папку (scan): {error}");
        }
        self.scan_failed = scan.is_err();
        availability_changed || changed || matches!(scan, Ok(FolderScan::Changed))
    }
}

#[cfg(windows)]
use windows::{DirectoryWatch, WatchEvent};

#[cfg(not(windows))]
struct DirectoryWatch;

#[cfg(not(windows))]
#[allow(dead_code)]
enum WatchEvent {
    Quiet,
    Changed(Vec<PathBuf>),
    Overflow,
}

#[cfg(not(windows))]
impl DirectoryWatch {
    fn open(_: &std::path::Path) -> Option<Self> {
        None
    }

    fn poll(&mut self) -> std::io::Result<WatchEvent> {
        Ok(WatchEvent::Quiet)
    }
}

#[cfg(all(test, windows))]
mod tests;
