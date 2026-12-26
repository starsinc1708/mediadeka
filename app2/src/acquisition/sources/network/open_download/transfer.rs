use std::{
    borrow::Cow,
    io::{Read, Seek, SeekFrom, Write},
    path::Component,
    sync::Arc,
};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, Session, SessionOptions,
};

use super::{
    AtomicBool, Duration, Instant, Job, Ordering, Path, Source, Store, err, private_dir,
    regular_if_present,
};
use crate::acquisition::jobs::files::open_private;

type Files = Vec<(String, u64)>;

pub(super) fn fetch(
    store: &Store,
    job: &mut Job,
    source: &Source,
    stage: &Path,
    stop: &AtomicBool,
) -> Result<Files, String> {
    if !source.allowed() {
        return Err("unapproved".into());
    }
    match source {
        Source::Magnet(magnet) => torrent(store, job, magnet, stage, stop),
        Source::Http { url, name, size } => http(store, job, url, name, *size, stage, stop),
    }
}

fn progress(store: &Store, job: &mut Job, received: u64, total: u64) -> Result<(), String> {
    let v = &mut job.view;
    v.downloaded_bytes = received;
    v.total_bytes = total;
    v.progress = if total > 0 {
        100.0 * received as f64 / total as f64
    } else {
        0.0
    };
    job.save(store, "downloading")
}

fn safe_stage(stage: &Path, depth: u8) -> Result<(), String> {
    if depth > 32 {
        return Err("storage".into());
    }
    private_dir(stage)?;
    for item in std::fs::read_dir(stage).map_err(err)? {
        let path = item.map_err(err)?.path();
        if path.is_dir() {
            safe_stage(&path, depth + 1)?;
        } else if regular_if_present(&path)? {
            open_private(&path)?;
        } else {
            return Err("storage".into());
        }
    }
    Ok(())
}

fn torrent(
    store: &Store,
    job: &mut Job,
    magnet: &str,
    stage: &Path,
    stop: &AtomicBool,
) -> Result<Files, String> {
    if !super::valid_magnet(magnet) {
        return Err("transfer".into());
    }
    safe_stage(stage, 0)?;
    let runtime = crate::runtime::async_handle().ok_or("transfer")?;
    let options = SessionOptions {
        disable_upload: true,
        dht: Some(DhtSessionConfig {
            persistence: None,
            ..Default::default()
        }),
        ..Default::default()
    };
    #[cfg(test)]
    let options = if super::super::loopback_mvp::peer().is_some() {
        super::super::loopback_mvp::options()
    } else {
        options
    };
    let opts = AddTorrentOptions {
        #[cfg(test)]
        initial_peers: super::super::loopback_mvp::peer().map(|p| vec![p]),
        output_folder: Some(stage.to_str().ok_or("storage")?.into()),
        only_files_regex: Some(
            r"(?i)\.(flac|wav|mp3|m4a|aac|ogg|opus|alac|aiff|ape|wv|oga)$".into(),
        ),
        overwrite: true,
        ..Default::default()
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    let session = runtime.block_on(async {
        tokio::time::timeout_at(
            deadline.into(),
            Session::new_with_opts(stage.to_owned(), options),
        )
        .await
        .map_err(|_| "timeout")?
        .map_err(|_| "transfer")
    })?;
    let result = runtime
        .block_on(async {
            let connect =
                session.add_torrent(AddTorrent::Url(Cow::Owned(magnet.to_owned())), Some(opts));
            let cancelled = async {
                while !stop.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            };
            tokio::select! {
                result = tokio::time::timeout_at(deadline.into(), connect) => match result {
                    Ok(Ok(AddTorrentResponse::Added(_, handle))) => Ok(handle),
                    Ok(_) => Err("transfer".to_owned()),
                    Err(_) => Err("timeout".to_owned()),
                },
                () = cancelled => Err("cancelled".to_owned()),
            }
        })
        .and_then(|handle| monitor(store, job, &handle, stop));
    runtime.block_on(session.stop());
    result
}

fn monitor(
    store: &Store,
    job: &mut Job,
    handle: &Arc<librqbit::ManagedTorrent>,
    stop: &AtomicBool,
) -> Result<Files, String> {
    if job.view.name.is_empty() {
        job.view.name = handle.name().unwrap_or_default();
    }
    let selected = handle.only_files();
    let files = handle
        .with_metadata(|meta| {
            meta.file_infos
                .iter()
                .enumerate()
                .filter(|(index, _)| selected.as_ref().is_none_or(|ids| ids.contains(index)))
                .map(|(_, f)| (f.relative_filename.to_string_lossy().into_owned(), f.len))
                .collect::<Files>()
        })
        .map_err(|_| "transfer")?;
    if files.is_empty() {
        return Err("transfer".into());
    }
    let mut last = None;
    let mut at = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let stats = handle.stats();
        if stats.error.is_some() {
            return Err("transfer".into());
        }
        if last != Some(stats.progress_bytes) {
            last = Some(stats.progress_bytes);
            at = Instant::now();
        } else if at.elapsed() >= Duration::from_secs(15) {
            return Err("stalled".into());
        }
        if let Some(live) = stats.live {
            job.view.download_rate = live.download_speed.as_bytes();
            job.view.seeds = live.snapshot.peer_stats.live_seeders;
            job.view.peers = live.snapshot.peer_stats.live;
        }
        progress(store, job, stats.progress_bytes, stats.total_bytes)?;
        if stats.finished {
            return Ok(files);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn http(
    store: &Store,
    job: &mut Job,
    url: &str,
    name: &str,
    size: u64,
    stage: &Path,
    stop: &AtomicBool,
) -> Result<Files, String> {
    let parsed = url::Url::parse(url).map_err(|_| "transfer")?;
    if parsed.scheme() != "http"
        || parsed.host_str() != Some("127.0.0.1")
        || parsed.password().is_some()
        || !parsed.username().is_empty()
        || !(1..=536870912).contains(&size)
        || !matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
        || name.contains([':', '/', '\\'])
    {
        return Err("transfer".into());
    }
    let mut file = open_private(&stage.join(name))?;
    let mut offset = file.seek(SeekFrom::End(0)).map_err(err)?;
    if offset > size {
        return Err("storage".into());
    }
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .new_agent();
    progress(store, job, offset, size)?;
    let mut buf = vec![0; 64 * 1024];
    for _ in 0..3 {
        if offset == size {
            break;
        }
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let mut req = agent
            .get(parsed.as_str())
            .header("Accept-Encoding", "identity");
        if offset > 0 {
            req = req.header("Range", format!("bytes={offset}-"));
        }
        let Ok(mut response) = req.call() else {
            continue;
        };
        if offset == 0 {
            if response.status().as_u16() != 200 {
                return Err("transfer".into());
            }
        } else {
            let range = format!("bytes {offset}-{}/{size}", size - 1);
            if response.status().as_u16() != 206
                || response
                    .headers()
                    .get("Content-Range")
                    .and_then(|v| v.to_str().ok())
                    != Some(range.as_str())
            {
                return Err("transfer".into());
            }
        }
        if response
            .headers()
            .get("Content-Length")
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
            != Some(size - offset)
        {
            return Err("transfer".into());
        }
        let mut body = response.body_mut().as_reader();
        while offset < size {
            if stop.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            let Ok(n) = body.read(&mut buf) else { break };
            if n == 0 {
                break;
            }
            if n as u64 > size - offset {
                return Err("transfer".into());
            }
            file.write_all(&buf[..n]).map_err(err)?;
            offset += n as u64;
            progress(store, job, offset, size)?;
        }
    }
    if offset != size {
        return Err("transfer".into());
    }
    file.sync_all().map_err(err)?;
    Ok(vec![(name.into(), size)])
}
