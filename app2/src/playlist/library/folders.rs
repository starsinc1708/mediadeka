use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::storage::{FolderChange, FolderScan, Store, StoreError};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

pub(crate) const FALLBACK_SCAN: Duration = Duration::from_secs(2);
pub(crate) const RECONCILE: Duration = Duration::from_secs(10 * 60);
pub(crate) const DEBOUNCE: Duration = Duration::from_millis(400);
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_millis(350);

pub(crate) fn watch(
    store: Store,
    reloads: Receiver<()>,
    updates: async_channel::Sender<Vec<i64>>,
    cancelled: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("mediadeka-folder-watch".into())
        .spawn(move || {
            let mut monitor = FolderMonitor::new(store);
            let mut reload = true;
            while !cancelled.load(Ordering::Relaxed) {
                if reload {
                    reload = monitor.reload().is_err();
                }
                let changed = monitor.poll(&cancelled);
                if !changed.is_empty() && updates.send_blocking(changed).is_err() {
                    break;
                }
                if !reload && monitor.is_empty() {
                    if reloads.recv().is_err() {
                        break;
                    }
                    reload = true;
                } else {
                    match reloads.recv_timeout(WATCH_INTERVAL) {
                        Ok(()) => reload = true,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
            }
        })
}

struct FolderMonitor {
    store: Store,
    folders: HashMap<i64, Folder>,
}

impl FolderMonitor {
    fn new(store: Store) -> Self {
        Self {
            store,
            folders: HashMap::new(),
        }
    }

    fn reload(&mut self) -> Result<(), StoreError> {
        if !self.store.profile_preferences()?.auto_refresh {
            self.folders.clear();
            return Ok(());
        }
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

    fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    fn poll(&mut self, cancelled: &AtomicBool) -> Vec<i64> {
        self.folders
            .iter_mut()
            .take_while(|_| !cancelled.load(Ordering::Relaxed))
            .filter_map(|(&id, folder)| folder.poll(&self.store, id, cancelled).then_some(id))
            .collect()
    }
}

struct Folder {
    root: PathBuf,
    online: Option<bool>,
    watch: Option<DirectoryWatch>,
    pending: HashMap<PathBuf, FolderChange>,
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
            pending: HashMap::new(),
            apply_at: None,
            next_scan: Instant::now(),
            scan_failed: false,
        }
    }

    fn queue_changes(
        &mut self,
        changes: impl IntoIterator<Item = (PathBuf, FolderChange)>,
        now: Instant,
    ) {
        self.pending.extend(changes);
        if !self.pending.is_empty() {
            self.apply_at.get_or_insert(now + DEBOUNCE);
        }
    }

    fn clear_changes(&mut self) {
        self.pending.clear();
        self.apply_at = None;
    }

    fn poll(&mut self, store: &Store, id: i64, cancelled: &AtomicBool) -> bool {
        let now = Instant::now();
        let online = self.root.is_dir();
        let availability_changed = self.online.replace(online) != Some(online);
        if !online {
            if availability_changed && store.native_root_offline(id).is_err() {
                self.online = None;
            }
            self.watch = None;
            self.clear_changes();
            self.next_scan = now;
            self.scan_failed = false;
            return availability_changed;
        }

        let mut reconcile = false;
        if let Some(watch) = &mut self.watch {
            match watch.poll() {
                Ok(WatchEvent::Quiet) => {}
                Ok(WatchEvent::Changed(changes)) => self.queue_changes(changes, now),
                Ok(WatchEvent::Overflow) => {
                    self.watch = None;
                    self.clear_changes();
                    reconcile = true;
                }
                Err(_) => {
                    self.watch = None;
                    self.clear_changes();
                    self.next_scan = now;
                }
            }
        }

        let mut changed = false;
        if self.watch.is_some()
            && let Some(deadline) = self.apply_at
            && now >= deadline
        {
            let result = store.apply_local_folder_changes(id, &self.root, &self.pending, cancelled);
            match result {
                Ok(FolderScan::Changed) => {
                    self.clear_changes();
                    changed = true;
                    self.scan_failed = false;
                }
                Ok(FolderScan::Retry) => {
                    self.apply_at = Some(now + DEBOUNCE);
                    reconcile = true;
                }
                Ok(FolderScan::Unchanged) => self.clear_changes(),
                Err(StoreError::ImportCancelled) => {
                    self.clear_changes();
                    return availability_changed;
                }
                Err(error) => {
                    if !self.scan_failed {
                        eprintln!("Не удалось обновить музыкальную папку (incremental): {error}");
                    }
                    self.scan_failed = true;
                    self.apply_at = Some(now + FALLBACK_SCAN);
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

#[cfg(target_os = "linux")]
pub(crate) use linux::{DirectoryWatch, WatchEvent};
#[cfg(windows)]
pub(crate) use windows::{DirectoryWatch, WatchEvent};

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) struct DirectoryWatch;

#[cfg(not(any(windows, target_os = "linux")))]
#[allow(dead_code)]
pub(crate) enum WatchEvent {
    Quiet,
    Changed(Vec<(PathBuf, FolderChange)>),
    Overflow,
}

#[cfg(not(any(windows, target_os = "linux")))]
impl DirectoryWatch {
    pub(crate) fn open(_: &std::path::Path) -> Option<Self> {
        None
    }

    pub(crate) fn poll(&mut self) -> std::io::Result<WatchEvent> {
        Ok(WatchEvent::Quiet)
    }
}

#[cfg(all(test, windows))]
mod tests;
