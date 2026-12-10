use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Instant,
};

use crate::{
    playlist::library::folders::{
        DEBOUNCE, DirectoryWatch, FALLBACK_SCAN, RECONCILE, WATCH_INTERVAL, WatchEvent,
    },
    storage::Store,
};

use super::{
    ScanError, Source, SourceId, SourceKind, prune_posters,
    scan::{self, check_cancelled},
};
use poll::Snapshot;
mod poll;

pub(crate) struct Request {
    pub source: Source,
    pub cancelled: Arc<AtomicBool>,
    pub reply: async_channel::Sender<Result<(), String>>,
}

pub(crate) struct Watch {
    commands: SyncSender<Request>,
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Watch {
    pub(crate) fn scan(&self, request: Request) -> bool {
        self.commands.try_send(request).is_ok()
    }
}

pub(crate) fn start(
    store: Option<Store>,
) -> io::Result<(Watch, async_channel::Receiver<Result<(), String>>)> {
    let (commands, requests) = mpsc::sync_channel(1);
    let (notify, updates) = async_channel::bounded(1);
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = stop.clone();
    thread::Builder::new()
        .name("mediadeka-video-watch".into())
        .spawn(move || {
            let store = match store.map(Ok).unwrap_or_else(Store::open_default) {
                Ok(store) => store,
                Err(error) => {
                    let _ = notify.try_send(Err(error.to_string()));
                    return;
                }
            };
            run(&store, &requests, &notify, &cancelled);
        })?;
    Ok((Watch { commands, stop }, updates))
}

fn run(
    store: &Store,
    requests: &Receiver<Request>,
    notify: &async_channel::Sender<Result<(), String>>,
    stop: &AtomicBool,
) {
    let mut folders = HashMap::new();
    let mut loaded = false;
    let mut refresh_pending = false;
    let send_refresh = || {
        matches!(
            notify.try_send(Ok(())),
            Err(async_channel::TrySendError::Full(_))
        )
    };
    while !stop.load(Ordering::Acquire) {
        if refresh_pending {
            refresh_pending = send_refresh();
        }
        if !loaded {
            match store.video_sources() {
                Ok(sources) => {
                    for source in sources
                        .into_iter()
                        .filter(|s| s.enabled && s.kind == SourceKind::LocalFolder)
                    {
                        folders
                            .entry(source.id)
                            .or_insert_with(|| Folder::new(source.location.into()));
                    }
                    loaded = true;
                }
                Err(error) => {
                    let _ = notify.try_send(Err(error.to_string()));
                }
            }
        }
        for (id, folder) in &mut folders {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match folder.poll(store, id, stop) {
                Ok(true) => {
                    folder.failed = false;
                    refresh_pending = send_refresh();
                }
                Ok(false) => {}
                Err(error) => {
                    if !folder.failed {
                        let _ = notify.try_send(Err(error));
                    }
                    folder.failed = true;
                    folder.retry();
                }
            }
        }
        let request = if loaded && folders.is_empty() {
            match requests.recv() {
                Ok(request) => request,
                Err(_) => break,
            }
        } else {
            match requests.recv_timeout(WATCH_INTERVAL) {
                Ok(request) => request,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        let result = manual(store, &request, &mut folders, &mut refresh_pending);
        let _ = request.reply.try_send(result);
    }
}

fn manual(
    store: &Store,
    request: &Request,
    folders: &mut HashMap<SourceId, Folder>,
    refresh_pending: &mut bool,
) -> Result<(), String> {
    let source = &request.source;
    check_cancelled(&request.cancelled).map_err(|e| e.to_string())?;
    let root = PathBuf::from(&source.location);
    let id = store
        .video_sources()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|row| row.kind == SourceKind::LocalFolder)
        .find_map(|row| {
            Source::local_folder(row.id.clone(), row.location, row.name)
                .ok()
                .filter(|s| s.dedup_key() == source.dedup_key())
                .map(|s| s.id)
        })
        .unwrap_or_else(|| source.id.clone());
    let mut folder = Folder::new(root);
    let prepared = (|| -> Result<_, ScanError> {
        let canonical = folder
            .root
            .canonicalize()
            .map_err(ScanError::RootUnavailable)?;
        folder.arm(&canonical);
        let scan = prepare(
            store,
            &id,
            &canonical,
            None,
            &folder.link_paths,
            &request.cancelled,
        )?;
        Ok((canonical, scan))
    })();
    let (canonical, scan) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            if error.is_root_unavailable() {
                check_cancelled(&request.cancelled).map_err(|e| e.to_string())?;
                *refresh_pending |= if let Some(tracked) = folders.get_mut(&id) {
                    tracked.unreachable(store, &id)?
                } else {
                    store
                        .mark_video_source_unreachable(&id)
                        .map_err(|e| e.to_string())?
                };
            }
            return Err(error.to_string());
        }
    };
    check_cancelled(&request.cancelled).map_err(|e| e.to_string())?;
    store
        .apply_video_scan_cancellable(&id, Some(source), &scan, &request.cancelled)
        .map_err(|e| e.to_string())?;
    folder.remember_link_paths(&scan);
    folder.resolved_root = Some(canonical);
    folder.online = Some(true);
    folder.next = Instant::now()
        + if folder.watch.is_some() {
            RECONCILE
        } else {
            FALLBACK_SCAN
        };
    folders.insert(id, folder);
    prune(store);
    Ok(())
}

fn prepare(
    store: &Store,
    id: &SourceId,
    root: &Path,
    changes: Option<&[PathBuf]>,
    link_paths: &HashSet<PathBuf>,
    cancel: &AtomicBool,
) -> Result<super::FolderScan, ScanError> {
    let mut scan = scan::scan_selection(id, root, changes, cancel)?;
    if scan.coverage.as_ref().is_some_and(|paths| {
        scan.files.iter().any(|file| file.has_multiple_links)
            || link_paths
                .iter()
                .any(|alias| paths.iter().any(|path| alias.starts_with(path)))
    }) {
        scan = scan::scan_selection(id, root, None, cancel)?;
    }
    scan::cache_posters_cancellable(&mut scan, &store.directory().join("video-posters"), cancel)?;
    fs::read_dir(root).map_err(ScanError::RootUnavailable)?;
    Ok(scan)
}

fn prune(store: &Store) {
    if let Ok(keys) = store.video_poster_keys() {
        let _ = prune_posters(&store.directory().join("video-posters"), &keys);
    }
}

struct Folder {
    root: PathBuf,
    resolved_root: Option<PathBuf>,
    online: Option<bool>,
    watch: Option<DirectoryWatch>,
    snapshot: Option<Snapshot>,
    link_paths: HashSet<PathBuf>,
    pending: HashSet<PathBuf>,
    due: Option<Instant>,
    next: Instant,
    retry_at: Option<Instant>,
    failed: bool,
}

impl Folder {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            resolved_root: None,
            online: None,
            watch: None,
            snapshot: None,
            link_paths: HashSet::new(),
            pending: HashSet::new(),
            due: None,
            next: Instant::now(),
            retry_at: None,
            failed: false,
        }
    }

    fn remember_link_paths(&mut self, scan: &super::FolderScan) {
        if scan.coverage.is_none() {
            self.link_paths = scan
                .files
                .iter()
                .filter(|file| file.has_multiple_links)
                .map(|file| PathBuf::from(&file.locator))
                .collect();
        }
    }

    fn arm(&mut self, root: &Path) {
        self.watch = DirectoryWatch::open(root);
    }

    fn retry(&mut self) {
        self.retry_at = Some(Instant::now() + FALLBACK_SCAN);
        self.next = Instant::now();
        self.due = None;
        self.pending.clear();
    }

    fn reset_observation(&mut self) {
        self.watch = None;
        self.snapshot = None;
        self.link_paths.clear();
        self.pending.clear();
        self.due = None;
    }

    fn unreachable(&mut self, store: &Store, id: &SourceId) -> Result<bool, String> {
        self.reset_observation();
        self.resolved_root = None;
        self.next = Instant::now();
        if self.online == Some(false) {
            return Ok(false);
        }
        store
            .mark_video_source_unreachable(id)
            .map_err(|e| e.to_string())?;
        self.online = Some(false);
        Ok(true)
    }

    fn poll(&mut self, store: &Store, id: &SourceId, cancel: &AtomicBool) -> Result<bool, String> {
        let now = Instant::now();
        if self.retry_at.is_some_and(|due| now < due) {
            return Ok(false);
        }
        self.retry_at = None;
        let root = match self.root.canonicalize() {
            Ok(root) if root.is_dir() => root,
            _ => return self.unreachable(store, id),
        };
        let root_changed = self.resolved_root.as_deref() != Some(root.as_path());
        if root_changed {
            self.reset_observation();
        }
        let mut full = root_changed || self.online != Some(true) || self.failed;
        if let Some(watch) = &mut self.watch {
            match watch.poll() {
                Ok(WatchEvent::Quiet) => {}
                Ok(WatchEvent::Changed(paths)) => {
                    self.pending.extend(
                        paths
                            .into_iter()
                            .map(|(path, _)| path)
                            .filter(|path| scan::accepts_change(&root, path)),
                    );
                    if !self.pending.is_empty() {
                        self.due.get_or_insert(now + DEBOUNCE);
                        if self.pending.len() > 4096 {
                            full = true;
                        }
                    }
                }
                Ok(WatchEvent::Overflow) => full = true,
                Err(_) => {
                    self.watch = None;
                    full = true;
                }
            }
        }
        if !full && now < self.next && !self.due.is_some_and(|due| now >= due) {
            return Ok(false);
        }
        let mut snapshot = None;
        if self.watch.is_none() {
            self.arm(&root);
            if self.watch.is_some() {
                full = true;
                self.snapshot = None;
            } else {
                let current = match Snapshot::read(&root, cancel) {
                    Ok(snapshot) => snapshot,
                    Err(_) if fs::read_dir(&root).is_err() => return self.unreachable(store, id),
                    Err(error) => return Err(error.to_string()),
                };
                if let Some(previous) = &self.snapshot {
                    self.pending.extend(current.changed(previous));
                } else {
                    full = true;
                }
                snapshot = Some(current);
            }
        } else if now >= self.next {
            full = true;
        }

        let paths: Vec<_> = self.pending.drain().collect();
        self.due = None;
        if !full && paths.is_empty() {
            if let Some(current) = snapshot {
                self.snapshot = Some(current);
            }
            self.next = now
                + if self.watch.is_some() {
                    RECONCILE
                } else {
                    FALLBACK_SCAN
                };
            return Ok(false);
        }
        let scanned = match prepare(
            store,
            id,
            &root,
            (!full).then_some(&paths[..]),
            &self.link_paths,
            cancel,
        ) {
            Ok(scan) => scan,
            Err(ScanError::RootUnavailable(_)) => return self.unreachable(store, id),
            Err(error) => return Err(error.to_string()),
        };
        store
            .apply_video_scan_cancellable(id, None, &scanned, cancel)
            .map_err(|e| e.to_string())?;
        let fully_reconciled = scanned.coverage.is_none();
        if fully_reconciled || paths.iter().any(|path| scan::is_poster(path)) {
            prune(store);
        }
        self.remember_link_paths(&scanned);
        self.resolved_root = Some(root);
        self.online = Some(true);
        self.snapshot = snapshot;
        if fully_reconciled || self.watch.is_none() {
            self.next = Instant::now()
                + if self.watch.is_some() {
                    RECONCILE
                } else {
                    FALLBACK_SCAN
                };
        }
        Ok(true)
    }
}
