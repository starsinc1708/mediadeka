use crate::acquisition::target_ids::TargetIds;
mod journal;
mod target;
#[cfg(test)]
mod tests;
mod transfer;

use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    acquisition::jobs::files::{private_dir, regular_if_present},
    storage::{Store, import_receipt::ManifestItem},
};

use super::{
    TorrentSearchQuery, open_index,
    torrent_search::{OpenDownload, OpenServiceError},
};
use journal::{Job, Source};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn valid_magnet(value: &str) -> bool {
    value.starts_with("magnet:?") && value.len() <= 4096 && !value.chars().any(char::is_control)
}

pub(super) fn search(
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    start: Instant,
) -> Result<OpenDownload, OpenServiceError> {
    enqueue(query, ids, Vec::new(), start)
}

fn enqueue(
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    sources: Vec<Source>,
    start: Instant,
) -> Result<OpenDownload, OpenServiceError> {
    let store = Store::open_default().map_err(|e| OpenServiceError::Unavailable(err(e)))?;
    submit(&store, query, ids, sources, start).map_err(OpenServiceError::Unavailable)
}

fn submit(
    store: &Store,
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    sources: Vec<Source>,
    start: Instant,
) -> Result<OpenDownload, String> {
    let (job, created) = prepare(store, query, ids, sources)?;
    let view = job.view.clone();
    if created {
        schedule(store.clone(), job, start)?;
    }
    Ok(view)
}

fn prepare(
    store: &Store,
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    sources: Vec<Source>,
) -> Result<(Job, bool), String> {
    let (mut job, created) = journal::insert(store, query, ids, sources)?;
    if created || !matches!(job.view.state.as_str(), "failed" | "finished") {
        return Ok((job, created));
    }
    if job.view.state == "finished" && current(store, &job)? {
        return Ok((job, false));
    }
    restart(store, &mut job);
    if let Err(error) = job.save(store, "queued") {
        let Some(active) = journal::read(store, Some(&job.view.id))?.pop() else {
            return Err(error);
        };
        if active.generation >= job.generation {
            return Ok((active, false));
        }
        return Err(error);
    }
    Ok((job, true))
}

fn current(store: &Store, job: &Job) -> Result<bool, String> {
    let view = &job.view;
    let receipts = store
        .import_receipts(&view.id, view.manifest_revision)
        .map_err(err)?;
    let stop = AtomicBool::new(false);
    if receipts.is_empty()
        || receipts.len() != view.files.len()
        || !receipts
            .iter()
            .all(|r| r.verified() && r.verify_bytes(&stop))
    {
        return Ok(false);
    }
    let root = store
        .directory()
        .join("downloads")
        .join(&view.id)
        .join(view.attempt_id.to_string());
    let Ok(items) = verify_manifest(job, &root) else {
        return Ok(false);
    };
    target::present(&job.query(), &job.ids, &root, &items, &stop)
}

fn restart(store: &Store, job: &mut Job) {
    let root = store
        .directory()
        .join("downloads")
        .join(&job.view.id)
        .join(job.view.attempt_id.to_string());
    let retry_import = job.view.reason.as_deref() == Some("import")
        && job.view.files.len() == job.digests.len()
        && verify_manifest(job, &root).is_ok_and(|items| {
            items.iter().all(|item| {
                digest(&root.join(&item.relative_path), &AtomicBool::new(false))
                    .is_ok_and(|hash| Some(hash) == item.sha256)
            })
        });
    if !retry_import {
        job.next_attempt();
        job.cursor = 0;
        if job.query() != TorrentSearchQuery::default()
            && matches!(job.sources.first(), Some(Source::Magnet(_)))
        {
            job.sources.clear();
        }
    }
    job.generation += 1;
    job.view.reason = None;
    job.view.imported = false;
}

pub(super) fn queue_magnet(value: &str) -> Result<OpenDownload, OpenServiceError> {
    let magnet = value.trim();
    if !valid_magnet(magnet) {
        return Err(OpenServiceError::Invalid("Invalid magnet".into()));
    }
    enqueue(
        &TorrentSearchQuery::default(),
        &TargetIds::default(),
        vec![Source::Magnet(magnet.into())],
        Instant::now(),
    )
}

#[cfg(test)]
pub(super) fn queue_open_http(
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    urls: &[String],
    name: &str,
    size: u64,
    start: Instant,
) -> Result<OpenDownload, OpenServiceError> {
    let sources = urls
        .iter()
        .map(|url| Source::Http {
            url: url.clone(),
            name: name.into(),
            size,
        })
        .collect();
    enqueue(query, ids, sources, start)
}

pub(super) fn list() -> Result<Vec<OpenDownload>, String> {
    let store = Store::open_default().map_err(err)?;
    Ok(journal::read(&store, None)?
        .into_iter()
        .map(|job| job.view)
        .collect())
}

pub(super) fn recover() -> Result<(), String> {
    let store = Store::open_default().map_err(err)?;
    let restored = journal::restore_legacy(&store);
    let scheduled = recover_jobs(&store, |job| schedule(store.clone(), job, Instant::now()));
    restored.and(scheduled)
}

fn recover_jobs(
    store: &Store,
    mut start: impl FnMut(Job) -> Result<(), String>,
) -> Result<(), String> {
    let mut result = Ok(());
    for row in journal::scan(store, None)? {
        let next = row.and_then(|job| {
            if matches!(job.view.state.as_str(), "paused" | "failed" | "finished") {
                Ok(())
            } else {
                start(job)
            }
        });
        result = result.and(next);
    }
    result
}

pub(super) fn set_paused(id: &str, paused: bool) -> Result<bool, String> {
    change(
        &Store::open_default().map_err(err)?,
        id,
        if paused { "pause" } else { "resume" },
    )
}

pub(super) fn retry(id: &str) -> Result<bool, String> {
    change(&Store::open_default().map_err(err)?, id, "retry")
}

pub(super) fn remove(id: &str) -> Result<bool, String> {
    let removed = journal::remove(&Store::open_default().map_err(err)?, id)?;
    if removed {
        cancel_before(id, i64::MAX);
    }
    Ok(removed)
}

fn change(store: &Store, id: &str, action: &str) -> Result<bool, String> {
    let Some(mut job) = journal::read(store, Some(id))?.pop() else {
        return Ok(false);
    };
    match (action, job.view.state.as_str()) {
        ("pause", "queued" | "searching" | "resolving" | "downloading") => {
            job.generation += 1;
            job.view.download_rate = 0;
            job.save(store, "paused")?;
            cancel_before(id, job.generation);
            return Ok(true);
        }
        ("retry", "failed") => restart(store, &mut job),
        ("resume", "paused") => job.generation += 1,
        _ => return Ok(false),
    }
    job.save(store, "queued")?;
    schedule(store.clone(), job, Instant::now())?;
    Ok(true)
}

struct Running {
    generation: i64,
    stop: Arc<AtomicBool>,
    serial: Arc<tokio::sync::Mutex<()>>,
}

static RUNNING: LazyLock<Mutex<HashMap<String, Running>>> = LazyLock::new(Default::default);
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

fn cancel_before(id: &str, generation: i64) {
    if let Some(task) = RUNNING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(id)
        && task.generation < generation
    {
        task.stop.store(true, Ordering::Release);
    }
}

fn schedule(store: Store, mut job: Job, start: Instant) -> Result<(), String> {
    let runtime = crate::runtime::async_handle().ok_or("Download runtime unavailable")?;
    let id = job.view.id.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let serial = {
        let mut running = RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let serial = if let Some(active) = running.get(&id) {
            if active.generation >= job.generation {
                return Ok(());
            }
            active.stop.store(true, Ordering::Release);
            active.serial.clone()
        } else {
            Arc::default()
        };
        running.insert(
            id.clone(),
            Running {
                generation: job.generation,
                stop: stop.clone(),
                serial: serial.clone(),
            },
        );
        serial
    };
    runtime.spawn(async move {
        let _guard = serial.lock().await;
        let token = stop.clone();
        let slot = if job.sources.is_empty() {
            tokio::time::timeout(
                Duration::from_secs(10).saturating_sub(start.elapsed()),
                SLOTS.acquire(),
            )
            .await
            .ok()
            .and_then(Result::ok)
        } else {
            SLOTS.acquire().await.ok()
        };
        let _ = tokio::task::spawn_blocking(move || {
            if token.load(Ordering::Acquire) {
                return;
            }
            let result = if let Some(_slot) = slot {
                run(&store, &mut job, &token, start)
            } else {
                Err("timeout".into())
            };
            if let Err(reason) = result
                && !token.load(Ordering::Acquire)
            {
                job.view.download_rate = 0;
                job.view.imported = false;
                job.view.reason = Some(match reason.as_str() {
                    "not_found" | "search" | "timeout" | "stalled" | "transfer" | "import" => {
                        reason
                    }
                    _ => "storage".into(),
                });
                let _ = job.save(&store, "failed");
            }
        })
        .await;
        let mut running = RUNNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if running
            .get(&id)
            .is_some_and(|active| Arc::ptr_eq(&active.stop, &stop))
        {
            running.remove(&id);
        }
    });
    Ok(())
}

fn run(store: &Store, job: &mut Job, stop: &AtomicBool, start: Instant) -> Result<(), String> {
    if job.sources.is_empty() {
        if start.elapsed() >= Duration::from_secs(10) {
            return Err("timeout".into());
        }
        job.save(store, "searching")?;
        let query = job.query();
        let hits =
            open_index::search_queued(&query, stop, Some("maximum"), start).map_err(|_| {
                if start.elapsed() >= Duration::from_secs(10) {
                    "timeout"
                } else {
                    "search"
                }
            })?;
        job.sources = open_index::automatic_magnets(&query, &hits)
            .into_iter()
            .filter(|s| valid_magnet(s))
            .take(3)
            .map(Source::Magnet)
            .collect();
        if job.sources.is_empty() {
            return Err(if start.elapsed() >= Duration::from_secs(10) {
                "timeout"
            } else {
                "not_found"
            }
            .into());
        }
    }
    let downloads = private_dir(&store.directory().join("downloads"))?;
    let parent = private_dir(&downloads.join(&job.view.id))?;
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let root = parent.join(job.view.attempt_id.to_string());
        let stage = parent.join(format!(".{}.part", job.view.attempt_id));
        if job.view.files.is_empty() {
            job.save(store, "resolving")?;
            private_dir(&stage)?;
            let source = job.sources.get(job.cursor).ok_or("not_found")?.clone();
            let files = match transfer::fetch(store, job, &source, &stage, stop) {
                Ok(files) => files,
                Err(reason) => {
                    if stop.load(Ordering::Acquire) || job.cursor + 1 >= job.sources.len() {
                        return Err(reason);
                    }
                    job.cursor += 1;
                    job.next_attempt();
                    continue;
                }
            };
            (job.view.files, job.lengths) = files.into_iter().unzip();
            if root.try_exists().map_err(err)? {
                return Err("storage".into());
            }
            let items = verify_manifest(job, &stage)?;
            job.digests = items
                .iter()
                .map(|item| digest(&stage.join(&item.relative_path), stop))
                .collect::<Result<_, _>>()?;
            job.view.download_rate = 0;
            job.view.save_path = root.to_string_lossy().into_owned();
            job.save(store, "verifying")?;
        }
        if job.digests.len() != job.view.files.len() {
            return Err("import".into());
        }
        let published = root.try_exists().map_err(err)?;
        let location = if published { &root } else { &stage };
        let items = verify_manifest(job, location)?;
        if !target::present(&job.query(), &job.ids, location, &items, stop)? {
            if job.cursor + 1 >= job.sources.len() {
                return Err("not_found".into());
            }
            job.cursor += 1;
            job.next_attempt();
            continue;
        }
        if !published {
            if stop.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            fs::rename(&stage, &root).map_err(err)?;
        }
        let items = verify_manifest(job, &root)?;
        job.save(store, "importing")?;
        let v = &job.view;
        let receipts = store
            .import_manifest_generation(
                &v.id,
                v.manifest_revision,
                v.attempt_id,
                job.generation,
                &root,
                &items,
                stop,
            )
            .map_err(|_| "import")?;
        if receipts.len() != items.len() || !receipts.iter().all(|item| item.verified()) {
            return Err("import".into());
        }
        job.view.imported = true;
        job.view.progress = 100.0;
        return job.save(store, "finished");
    }
}

fn digest(path: &Path, stop: &AtomicBool) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(err)?;
    let mut digest = Sha256::new();
    let mut block = vec![0; 128 * 1024];
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let n = file.read(&mut block).map_err(err)?;
        if n == 0 {
            break;
        }
        digest.update(&block[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn verify_manifest(job: &Job, root: &Path) -> Result<Vec<ManifestItem>, String> {
    if job.view.files.is_empty() || job.view.files.len() != job.lengths.len() || !root.is_dir() {
        return Err("import".into());
    }
    private_dir(root)?;
    let mut items = Vec::new();
    for (name, &bytes) in job.view.files.iter().zip(&job.lengths) {
        let relative_path = Path::new(name);
        let mut path = root.to_path_buf();
        let mut parts = relative_path.components().peekable();
        while let Some(part) = parts.next() {
            let Component::Normal(value) = part else {
                return Err("import".into());
            };
            path.push(value);
            if parts.peek().is_some() {
                if !path.is_dir() {
                    return Err("import".into());
                }
                private_dir(&path)?;
            }
        }
        if bytes == 0
            || !regular_if_present(&path)?
            || fs::metadata(path).map_err(err)?.len() != bytes
        {
            return Err("import".into());
        }
        items.push(ManifestItem {
            slot: items.len() as i64,
            relative_path: relative_path.to_owned(),
            bytes,
            sha256: job.digests.get(items.len()).cloned(),
        });
    }
    Ok(items)
}
