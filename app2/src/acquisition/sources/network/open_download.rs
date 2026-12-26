use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session,
    api::TorrentIdOrHash,
};
use serde::{Deserialize, Serialize};

use super::torrent_search::{OpenDownload, OpenServiceError};

const PERSIST_FILE: &str = ".mediadeka-open-downloads.json";
const STALL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Persisted {
    id: String,
    magnet: String,
    name: String,
}

struct Entry {
    handle: Arc<ManagedTorrent>,
    magnet: String,
    alternatives: Vec<String>,
    cursor: usize,
    paused: bool,
    last_progress: u64,
    last_progress_at: Instant,
}

struct Registry {
    session: Arc<Session>,
    torrents: BTreeMap<String, Entry>,
    folder: String,
    imported: BTreeSet<String>,
}

static REGISTRY: OnceLock<Mutex<Option<Registry>>> = OnceLock::new();

fn registry_lock() -> &'static Mutex<Option<Registry>> {
    REGISTRY.get_or_init(|| Mutex::new(None))
}

fn output_folder() -> PathBuf {
    std::env::var("MEDIADEKA_DOWNLOAD_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            crate::storage::Store::profile_directory()
                .ok()
                .map(|path| path.join("downloads"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join("mediadeka-downloads"))
}

fn persist_path(folder: &str) -> PathBuf {
    Path::new(folder).join(PERSIST_FILE)
}

fn save_persisted(registry: &Registry) {
    let items: Vec<Persisted> = registry
        .torrents
        .iter()
        .filter(|(_, entry)| !entry.magnet.is_empty())
        .map(|(id, entry)| Persisted {
            id: id.clone(),
            magnet: entry.magnet.clone(),
            name: entry.handle.name().unwrap_or_default(),
        })
        .collect();
    if let Ok(bytes) = serde_json::to_vec(&items) {
        let _ = std::fs::create_dir_all(&registry.folder);
        let _ = std::fs::write(persist_path(&registry.folder), bytes);
    }
}

fn load_persisted(folder: &str) -> Vec<Persisted> {
    std::fs::read(persist_path(folder))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<Persisted>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|item| {
            item.magnet.starts_with("magnet:?")
                && item.magnet.len() <= 4096
                && !item.magnet.chars().any(char::is_control)
        })
        .take(256)
        .collect()
}

fn add_magnet(
    runtime: &tokio::runtime::Handle,
    session: &Arc<Session>,
    magnet: &str,
) -> Result<(String, Arc<ManagedTorrent>), OpenServiceError> {
    let owned = magnet.to_owned();
    let options = AddTorrentOptions {
        overwrite: true,
        ..Default::default()
    };
    let session = session.clone();
    let response = runtime
        .block_on(async move {
            session
                .add_torrent(AddTorrent::Url(Cow::Owned(owned)), Some(options))
                .await
        })
        .map_err(|error| {
            OpenServiceError::Unavailable(format!("Could not add the torrent: {error}"))
        })?;
    match response {
        AddTorrentResponse::Added(id, handle) | AddTorrentResponse::AlreadyManaged(id, handle) => {
            Ok((id.to_string(), handle))
        }
        AddTorrentResponse::ListOnly(_) => Err(OpenServiceError::Invalid(
            "Unexpected torrent response".into(),
        )),
    }
}

fn with_session<T>(
    work: impl FnOnce(&mut Registry, &tokio::runtime::Handle) -> Result<T, OpenServiceError>,
) -> Result<T, OpenServiceError> {
    let runtime = crate::runtime::async_handle()
        .ok_or_else(|| OpenServiceError::Unavailable("Async runtime is unavailable".into()))?;
    let mut guard = registry_lock()
        .lock()
        .map_err(|_| OpenServiceError::Unavailable("Download registry is poisoned".into()))?;
    if guard.is_none() {
        let folder = output_folder();
        let session = runtime
            .block_on(async { Session::new(folder.clone()).await })
            .map_err(|error| {
                OpenServiceError::Unavailable(format!("Could not start torrent session: {error}"))
            })?;
        let mut torrents = BTreeMap::new();
        let persisted = load_persisted(&folder.to_string_lossy());
        for item in persisted {
            match add_magnet(&runtime, &session, &item.magnet) {
                Ok((id, handle)) => {
                    torrents.insert(
                        id,
                        Entry {
                            handle,
                            magnet: item.magnet,
                            alternatives: Vec::new(),
                            cursor: 0,
                            paused: false,
                            last_progress: 0,
                            last_progress_at: Instant::now(),
                        },
                    );
                }
                Err(_) => continue,
            }
        }
        *guard = Some(Registry {
            session,
            torrents,
            folder: folder.to_string_lossy().into_owned(),
            imported: BTreeSet::new(),
        });
    }
    let registry = guard.as_mut().expect("registry initialized");
    work(registry, &runtime)
}

fn to_open(id: &str, entry: &Entry, folder: &str, imported: bool) -> OpenDownload {
    let handle = &entry.handle;
    let stats = handle.stats();
    let total = stats.total_bytes;
    let progress = if total > 0 {
        stats.progress_bytes as f64 * 100.0 / total as f64
    } else {
        0.0
    };
    let state = if stats.finished {
        "finished".to_owned()
    } else if entry.paused {
        "paused".to_owned()
    } else {
        stats.state.to_string()
    };
    let download_rate = if entry.paused {
        0
    } else {
        stats
            .live
            .as_ref()
            .map_or(0, |live| live.download_speed.as_bytes())
    };
    let (seeds, peers) = stats.live.as_ref().map_or((0, 0), |live| {
        (
            live.snapshot.peer_stats.live_seeders,
            live.snapshot.peer_stats.live,
        )
    });
    let name = handle.name().unwrap_or_default();
    let files = if name.is_empty() {
        Vec::new()
    } else {
        vec![name.clone()]
    };
    OpenDownload {
        id: id.to_owned(),
        name,
        state,
        progress,
        downloaded_bytes: stats.progress_bytes,
        total_bytes: total,
        download_rate,
        seeds,
        peers,
        save_path: folder.to_owned(),
        files,
        imported,
    }
}

fn import_folder(folder: &str) -> Result<(), String> {
    let path = Path::new(folder);
    if !path.is_dir() {
        return Ok(());
    }
    let store = crate::storage::Store::open_default().map_err(|error| error.to_string())?;
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let (id, _) = store
        .connect_local_folder(path, &cancelled, |_| {})
        .map_err(|error| error.to_string())?;
    let _ = store.rescan_local_folder(id, path, &cancelled);
    Ok(())
}

fn check_stalled(registry: &mut Registry, runtime: &tokio::runtime::Handle) {
    let now = Instant::now();
    let mut replace: Vec<(String, String, Vec<String>)> = Vec::new();
    for (id, entry) in registry.torrents.iter_mut() {
        let stats = entry.handle.stats();
        if stats.finished || entry.paused {
            continue;
        }
        if stats.progress_bytes != entry.last_progress {
            entry.last_progress = stats.progress_bytes;
            entry.last_progress_at = now;
            continue;
        }
        let seeds = stats
            .live
            .as_ref()
            .map_or(0, |live| live.snapshot.peer_stats.live_seeders);
        if seeds > 0
            || now.duration_since(entry.last_progress_at) < STALL_TIMEOUT
            || entry.cursor + 1 >= entry.alternatives.len()
        {
            continue;
        }
        entry.cursor += 1;
        let Some(next) = entry.alternatives.get(entry.cursor).cloned() else {
            continue;
        };
        replace.push((id.clone(), next, Vec::new()));
    }
    for (id, next, _) in replace {
        let Some(entry) = registry.torrents.get(&id) else {
            continue;
        };
        let old_handle = entry.handle.clone();
        let alternatives = entry.alternatives.clone();
        let cursor = entry.cursor;
        let old_torrent = TorrentIdOrHash::Id(old_handle.id());
        let session = registry.session.clone();
        let _ = runtime.block_on(async { session.delete(old_torrent, false).await });
        if let Ok((new_id, handle)) = add_magnet(runtime, &session, &next) {
            registry.torrents.remove(&id);
            registry.torrents.insert(
                new_id,
                Entry {
                    handle,
                    magnet: next,
                    alternatives,
                    cursor,
                    paused: false,
                    last_progress: 0,
                    last_progress_at: Instant::now(),
                },
            );
        }
    }
    save_persisted(registry);
}

pub(crate) fn queue_magnet_with(
    magnet: &str,
    alternatives: &[String],
) -> Result<OpenDownload, OpenServiceError> {
    let magnet = magnet.trim();
    if !magnet.starts_with("magnet:?")
        || magnet.len() > 4096
        || magnet.chars().any(char::is_control)
    {
        return Err(OpenServiceError::Invalid(
            "A valid magnet link is required".into(),
        ));
    }
    let cleaned: Vec<String> = alternatives
        .iter()
        .map(|item| item.trim())
        .filter(|item| {
            item.starts_with("magnet:?")
                && item.len() <= 4096
                && !item.chars().any(char::is_control)
                && *item != magnet
        })
        .take(8)
        .map(str::to_owned)
        .collect();
    with_session(|registry, runtime| {
        let (id, handle) = add_magnet(runtime, &registry.session, magnet)?;
        registry.torrents.insert(
            id.clone(),
            Entry {
                handle: handle.clone(),
                magnet: magnet.to_owned(),
                alternatives: cleaned,
                cursor: 0,
                paused: false,
                last_progress: 0,
                last_progress_at: Instant::now(),
            },
        );
        save_persisted(registry);
        let entry = registry.torrents.get(&id).expect("inserted");
        Ok(to_open(&id, entry, &registry.folder, false))
    })
}

pub(crate) fn queue_magnet(magnet: &str) -> Result<OpenDownload, OpenServiceError> {
    queue_magnet_with(magnet, &[])
}

pub(crate) fn list() -> Result<Vec<OpenDownload>, String> {
    with_session(|registry, runtime| {
        check_stalled(registry, runtime);
        let finished_new: Vec<String> = registry
            .torrents
            .iter()
            .filter(|(id, entry)| !registry.imported.contains(*id) && entry.handle.stats().finished)
            .map(|(id, _)| id.clone())
            .collect();
        let folder = registry.folder.clone();
        if !finished_new.is_empty() && import_folder(&folder).is_ok() {
            for id in finished_new {
                registry.imported.insert(id);
            }
        }
        Ok(registry
            .torrents
            .iter()
            .map(|(id, entry)| to_open(id, entry, &registry.folder, registry.imported.contains(id)))
            .collect())
    })
    .map_err(|error| error.message().to_owned())
}

pub(crate) fn set_paused(id: &str, paused: bool) -> Result<bool, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 128 || id.chars().any(|c| !c.is_ascii_alphanumeric()) {
        return Err("Invalid download id".into());
    }
    with_session(|registry, runtime| {
        let Some(entry) = registry.torrents.get_mut(id) else {
            return Ok(false);
        };
        if entry.paused == paused {
            return Ok(true);
        }
        let handle = entry.handle.clone();
        let session = registry.session.clone();
        let result = runtime.block_on(async {
            if paused {
                session.pause(&handle).await
            } else {
                session.unpause(&handle).await
            }
        });
        match result {
            Ok(()) => {
                entry.paused = paused;
                Ok(true)
            }
            Err(error) => Err(OpenServiceError::Unavailable(format!(
                "Could not change the torrent state: {error}"
            ))),
        }
    })
    .map_err(|error| error.message().to_owned())
}

pub(crate) fn remove(id: &str) -> Result<bool, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 128 || id.chars().any(|c| !c.is_ascii_alphanumeric()) {
        return Err("Invalid download id".into());
    }
    with_session(|registry, runtime| {
        let Some(handle) = registry.torrents.get(id).map(|entry| entry.handle.clone()) else {
            return Ok(false);
        };
        let torrent_id = TorrentIdOrHash::Id(handle.id());
        runtime
            .block_on(async { registry.session.delete(torrent_id, false).await })
            .map_err(|error| {
                OpenServiceError::Unavailable(format!("Could not remove the torrent: {error}"))
            })?;
        registry.torrents.remove(id);
        save_persisted(registry);
        Ok(true)
    })
    .map_err(|error| error.message().to_owned())
}
