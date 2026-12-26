use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{OpenDownload, Store, TargetIds, TorrentSearchQuery, err};

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Source {
    Magnet(String),
    Http {
        url: String,
        name: String,
        size: u64,
    },
}

impl Source {
    // The open journal contains locators, never grants. Approved originals
    // are admitted separately via accept_search_hit and its checked preview.
    pub(super) fn allowed(&self) -> bool {
        #[cfg(test)]
        match self {
            Self::Magnet(value) => super::super::loopback_mvp::permits(value),
            Self::Http { url, .. } => url::Url::parse(url).is_ok_and(|parsed| {
                parsed.scheme() == "http" && parsed.host_str() == Some("127.0.0.1")
            }),
        }
        #[cfg(not(test))]
        false
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Job {
    pub view: OpenDownload,
    #[serde(default)]
    pub ids: TargetIds,
    pub generation: i64,
    pub sources: Vec<Source>,
    pub cursor: usize,
    pub lengths: Vec<u64>,
    pub digests: Vec<String>,
    artist: Option<String>,
    album: Option<String>,
    track: Option<String>,
    edition: Option<String>,
    year: Option<u16>,
}

impl Job {
    pub fn query(&self) -> TorrentSearchQuery {
        TorrentSearchQuery {
            artist: self.artist.clone(),
            album: self.album.clone(),
            track: self.track.clone(),
            edition: self.edition.clone(),
            year: self.year,
        }
    }

    pub fn next_attempt(&mut self) {
        self.view.attempt_id += 1;
        self.view.manifest_revision = self.view.attempt_id;
        self.view.files.clear();
        self.lengths.clear();
        self.digests.clear();
        self.view.save_path.clear();
        self.view.progress = 0.0;
        self.view.total_bytes = 0;
        self.view.downloaded_bytes = 0;
        self.view.seeds = 0;
        self.view.peers = 0;
        self.view.download_rate = 0;
    }

    pub fn save(&mut self, store: &Store, state: &str) -> Result<(), String> {
        let previous = self.view.revision;
        self.view.state = state.into();
        self.view.revision += 1;
        let result = self.write(store, previous);
        if result.is_err() {
            self.view.revision = previous;
        }
        result
    }

    fn write(&self, store: &Store, previous: i64) -> Result<(), String> {
        let rows = store.connect().map_err(err)?.execute(
            "UPDATE download_job SET attempt_id=?2, generation=?3, revision=?4, state=?5, payload=?6
             WHERE job_id=?1 AND revision=?7",
            params![self.view.id, self.view.attempt_id, self.generation, self.view.revision,
                self.view.state, serde_json::to_string(self).map_err(err)?, previous],
        ).map_err(err)?;
        if rows != 1 {
            return Err("Download superseded".into());
        }
        Ok(())
    }
}

fn decode(data: &str) -> Result<Job, String> {
    let job: Job = serde_json::from_str(data).map_err(err)?;
    if job.view.id.len() != 32
        || !job.view.id.bytes().all(|c| c.is_ascii_hexdigit())
        || job.view.attempt_id < 1
    {
        return Err("Invalid download identity".into());
    }
    Ok(job)
}

pub(super) fn insert(
    store: &Store,
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    sources: Vec<Source>,
) -> Result<(Job, bool), String> {
    let mut db = store.connect().map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let result = insert_in(&tx, query, ids, sources, None)?;
    tx.commit().map_err(err)?;
    Ok(result)
}

fn insert_in(
    tx: &rusqlite::Transaction<'_>,
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    sources: Vec<Source>,
    legacy_name: Option<String>,
) -> Result<(Job, bool), String> {
    let normalize = |s: &Option<String>| {
        s.as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let target = (
        normalize(&query.artist),
        normalize(&query.album),
        normalize(&query.track),
        normalize(&query.edition),
        query.year,
    );
    let data = if ids == &TargetIds::default() {
        serde_json::to_vec(&(target, &sources))
    } else {
        serde_json::to_vec(&(target, &sources, ids))
    }
    .map_err(err)?;
    let key = format!("{:x}", Sha256::digest(data));
    if let Some(data) = tx
        .query_row(
            "SELECT payload FROM download_job WHERE dedupe_key=?1",
            [&key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(err)?
    {
        let job = decode(&data)?;
        if job.ids != *ids {
            return Err("Download identity mismatch".into());
        }
        return Ok((job, false));
    }
    let id: String = tx
        .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
        .map_err(err)?;
    let mut job = Job {
        ids: ids.clone(),
        view: OpenDownload {
            id,
            name: query
                .track
                .clone()
                .or_else(|| query.album.clone())
                .or_else(|| query.artist.clone())
                .unwrap_or_default(),
            attempt_id: 1,
            manifest_revision: 1,
            revision: 1,
            state: "queued".into(),
            ..Default::default()
        },
        sources,
        cursor: 0,
        generation: 1,
        lengths: Vec::new(),
        digests: Vec::new(),
        artist: query.artist.clone(),
        album: query.album.clone(),
        track: query.track.clone(),
        edition: query.edition.clone(),
        year: query.year,
    };
    if let Some(name) = legacy_name {
        job.view.name = name;
        job.view.state = "paused".into();
    }
    tx.execute(
        "INSERT INTO download_job(job_id,dedupe_key,attempt_id,generation,revision,state,payload)
        VALUES(?1,?2,1,1,1,?3,?4)",
        params![
            job.view.id,
            key,
            job.view.state,
            serde_json::to_string(&job).map_err(err)?
        ],
    )
    .map_err(err)?;
    Ok((job, true))
}

pub(super) fn restore_legacy(store: &Store) -> Result<(), String> {
    let root = std::env::var("MEDIADEKA_DOWNLOAD_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| store.directory().join("downloads"));
    restore_from(store, &root)
}

pub(super) fn restore_from(store: &Store, root: &std::path::Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Legacy {
        magnet: String,
        name: String,
    }
    if !root.try_exists().map_err(err)? {
        return Ok(());
    }
    let path = super::private_dir(root)?.join(".mediadeka-open-downloads.json");
    if !super::regular_if_present(&path)? {
        return Ok(());
    }
    let key = root
        .canonicalize()
        .map_err(err)?
        .to_string_lossy()
        .into_owned();
    let mut db = store.connect().map_err(err)?;
    if db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM download_legacy_import WHERE root=?1)",
            [&key],
            |r| r.get::<_, bool>(0),
        )
        .map_err(err)?
    {
        return Ok(());
    }
    let file = std::fs::File::open(path).map_err(err)?;
    if file.metadata().map_err(err)?.len() > 32 * 1024 * 1024 {
        return Err("Legacy download list too large".into());
    }
    let items: Vec<Legacy> = serde_json::from_reader(std::io::BufReader::new(file)).map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    if tx
        .execute(
            "INSERT OR IGNORE INTO download_legacy_import(root) VALUES(?1)",
            [&key],
        )
        .map_err(err)?
        == 0
    {
        return Ok(());
    }
    for item in items
        .into_iter()
        .filter(|item| super::valid_magnet(&item.magnet))
    {
        insert_in(
            &tx,
            &TorrentSearchQuery::default(),
            &TargetIds::default(),
            vec![Source::Magnet(item.magnet)],
            Some(item.name),
        )?;
    }
    tx.commit().map_err(err)
}

pub(super) fn scan(store: &Store, id: Option<&str>) -> Result<Vec<Result<Job, String>>, String> {
    let db = store.connect().map_err(err)?;
    let mut stmt = db
        .prepare(
            "SELECT job_id, payload FROM download_job
         WHERE (?1 IS NULL OR job_id=?1) AND state!='cancelled' ORDER BY rowid DESC",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(err)?;
    Ok(rows
        .map(|row| {
            let (key, data) = row.map_err(err)?;
            let job = decode(&data)?;
            if job.view.id != key {
                return Err("Download identity mismatch".into());
            }
            Ok(job)
        })
        .collect())
}

pub(super) fn read(store: &Store, id: Option<&str>) -> Result<Vec<Job>, String> {
    let rows = scan(store, id)?;
    if id.is_some() {
        return rows.into_iter().collect();
    }
    Ok(rows.into_iter().flatten().collect())
}

pub(super) fn remove(store: &Store, id: &str) -> Result<bool, String> {
    store.connect().map_err(err)?.execute(
        "UPDATE download_job SET state='cancelled',generation=generation+1,revision=revision+1,dedupe_key='removed:'||job_id,payload='{}' WHERE job_id=?1 AND state!='cancelled'",
        [id]
    ).map(|rows|rows==1).map_err(err)
}
