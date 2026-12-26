use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufReader, Read, Seek},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use lofty::file::AudioFile;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use super::{
    Result, Store, StoreError, file_binding,
    native_inventory::{self, stamp},
    native_metadata::{NativeTrackMetadata, parser},
    playlists,
};
use crate::model::TrackId;

pub(super) const MIGRATION: &str = "
CREATE TABLE import_receipt (
    job_id TEXT NOT NULL REFERENCES download_job(job_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK(revision>0),
    slot INTEGER NOT NULL CHECK(slot>=0),
    manifest_hash TEXT NOT NULL,
    path TEXT NOT NULL,
    file_id INTEGER REFERENCES native_file(file_id),
    track_id INTEGER REFERENCES library_recording(track_id),
    stamp TEXT,
    sha256 TEXT,
    reason TEXT,
    PRIMARY KEY(job_id,revision,slot),
    CHECK((reason IS NULL AND file_id IS NOT NULL AND track_id IS NOT NULL AND stamp IS NOT NULL AND sha256 IS NOT NULL)
       OR (reason IS NOT NULL AND file_id IS NULL AND track_id IS NULL AND stamp IS NULL AND sha256 IS NULL))
) STRICT;";

#[derive(Clone, Debug)]
pub(crate) struct ManifestItem {
    pub(crate) slot: i64,
    pub(crate) relative_path: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ImportReceipt {
    pub(crate) slot: i64,
    pub(crate) file_id: Option<i64>,
    pub(crate) track_id: Option<TrackId>,
    pub(crate) path: PathBuf,
    pub(crate) reason: Option<String>,
    stamp: Option<String>,
    sha256: Option<String>,
}

impl ImportReceipt {
    pub(crate) fn verified(&self) -> bool {
        self.reason.is_none() && self.file_id.is_some() && self.track_id.is_some()
    }

    pub(crate) fn verify_bytes(&self, cancelled: &AtomicBool) -> bool {
        let (Some(expected), Some(saved)) = (&self.sha256, &self.stamp) else {
            return false;
        };
        self.verified()
            && native_inventory::path_matches_stamp(&self.path, saved)
            && File::open(&self.path)
                .is_ok_and(|mut file| hash_file(&mut file, cancelled).as_ref() == Some(expected))
            && native_inventory::path_matches_stamp(&self.path, saved)
    }
}

struct Evidence {
    stamp: String,
    sha256: String,
    metadata: NativeTrackMetadata,
    cover: Option<String>,
}

fn check(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Acquire) {
        return Err(StoreError::ImportCancelled);
    }
    Ok(())
}

fn hash_file(file: &mut File, cancelled: &AtomicBool) -> Option<String> {
    let mut hash = Sha256::new();
    let mut buf = [0; 32768];
    while !cancelled.load(Ordering::Acquire) {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            return Some(format!("{:x}", hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
    None
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| matches!(part, Component::Normal(name)
            if name.to_str().is_some_and(|s| !s.contains([':', '\\', '\0']) && !s.ends_with(['.', ' ']))))
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        !meta.file_type().is_symlink()
    })
}

fn verify(
    root: &Path,
    path: &Path,
    item: &ManifestItem,
    cancelled: &AtomicBool,
) -> std::result::Result<Evidence, &'static str> {
    if !playlists::is_audio_path(path) {
        return Err("unsupported");
    }
    if !path.ancestors().all(regular)
        || !path.canonicalize().is_ok_and(|p| p.starts_with(root))
        || !path.is_file()
    {
        return Err("unavailable");
    }
    let mut file = File::open(path).map_err(|_| "unavailable")?;
    let (saved, shared) = stamp::handle(&file).map_err(|_| "unavailable")?;
    if shared || item.bytes == 0 || file.metadata().map_err(|_| "unavailable")?.len() != item.bytes
    {
        return Err("size_or_link");
    }
    let sha256 = hash_file(&mut file, cancelled).ok_or("unreadable")?;
    if item
        .sha256
        .as_ref()
        .is_some_and(|digest| !sha256.eq_ignore_ascii_case(digest))
    {
        return Err("digest");
    }
    file.rewind().map_err(|_| "unreadable")?;
    let (tagged, codec) =
        parser::probe_reader(BufReader::new(&file), true).map_err(|_| "header")?;
    let metadata = parser::extract(&tagged, codec);
    if metadata.identity_conflict {
        return Err("ambiguous");
    }
    let scratch = tempfile::tempdir().map_err(|_| "scratch")?;
    crate::playback::validate_acquired_audio(
        path,
        &scratch.path().join("decoded.pcm"),
        tagged.properties().duration(),
        cancelled,
    )
    .map_err(|_| "decode")?;
    if !native_inventory::path_matches_stamp(path, &saved) {
        return Err("changed");
    }
    Ok(Evidence {
        stamp: saved,
        sha256,
        metadata,
        cover: crate::acquisition::import::cover_digest(&tagged),
    })
}

fn active(db: &Connection, job: &str, attempt: i64, generation: i64) -> Result<()> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM download_job
         WHERE job_id=?1 AND attempt_id=?2 AND generation=?3 AND state='importing')",
        params![job, attempt, generation],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(StoreError::LocalChangeRejected);
    }
    Ok(())
}

impl Store {
    pub(crate) fn import_receipts(&self, job: &str, revision: i64) -> Result<Vec<ImportReceipt>> {
        Self::read_receipts(&self.connect()?, job, revision, None)
    }

    fn read_receipts(
        db: &Connection,
        job: &str,
        revision: i64,
        hash: Option<&str>,
    ) -> Result<Vec<ImportReceipt>> {
        let mut stmt = db.prepare(
            "SELECT r.slot,r.file_id,r.track_id,r.path,r.reason,r.stamp,r.sha256,
             EXISTS(SELECT 1 FROM library_verified_file f
                JOIN download_job j ON j.job_id=r.job_id AND j.attempt_id=r.revision
                WHERE f.file_id=r.file_id AND f.path=r.path AND f.stamp=r.stamp AND f.track_id=r.track_id),
             r.manifest_hash
             FROM import_receipt r WHERE r.job_id=?1 AND r.revision=?2 ORDER BY r.slot",
        )?;
        let mut rows = stmt.query(params![job, revision])?;
        let mut receipts = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(expected) = hash
                && row.get::<_, String>(8)? != expected
            {
                return Err(StoreError::LocalChangeRejected);
            }
            let mut item = ImportReceipt {
                slot: row.get(0)?,
                file_id: row.get(1)?,
                track_id: row.get::<_, Option<i64>>(2)?.map(TrackId),
                path: PathBuf::from(row.get::<_, String>(3)?),
                reason: row.get(4)?,
                stamp: row.get(5)?,
                sha256: row.get(6)?,
            };
            if item.verified()
                && (!row.get::<_, bool>(7)?
                    || !item
                        .stamp
                        .as_ref()
                        .is_some_and(|s| native_inventory::path_matches_stamp(&item.path, s)))
            {
                item.reason = Some("stale".into());
            }
            receipts.push(item);
        }
        Ok(receipts)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn import_manifest_generation(
        &self,
        job: &str,
        revision: i64,
        attempt: i64,
        generation: i64,
        root: &Path,
        items: &[ManifestItem],
        cancelled: &AtomicBool,
    ) -> Result<Vec<ImportReceipt>> {
        check(cancelled)?;
        if revision != attempt
            || revision <= 0
            || !safe_relative(Path::new(job))
            || Path::new(job).components().count() != 1
            || items.is_empty()
        {
            return Err(StoreError::InvalidData);
        }
        let profile = self.directory().canonicalize()?;
        let expected = profile
            .join("downloads")
            .join(job)
            .join(attempt.to_string());
        if playlists::display_path(&std::path::absolute(root)?)
            != playlists::display_path(&expected)
        {
            return Err(StoreError::LocalChangeRejected);
        }
        let mut ordered: Vec<_> = items.iter().collect();
        ordered.sort_unstable_by_key(|i| i.slot);
        let mut paths = HashSet::new();
        let mut digest = Sha256::new();
        let mut previous = None;
        for i in &ordered {
            let key = i.relative_path.to_str().ok_or(StoreError::InvalidData)?;
            if i.slot < 0
                || previous == Some(i.slot)
                || !safe_relative(&i.relative_path)
                || !paths.insert(if cfg!(windows) {
                    key.replace('/', "\\").to_lowercase()
                } else {
                    key.to_owned()
                })
            {
                return Err(StoreError::InvalidData);
            }
            previous = Some(i.slot);
            digest.update(i.slot.to_le_bytes());
            digest.update(i.bytes.to_le_bytes());
            digest.update((key.len() as u64).to_le_bytes());
            digest.update(key.as_bytes());
            digest.update([u8::from(i.sha256.is_some())]);
            if let Some(value) = &i.sha256 {
                if value.len() != 64 || !value.bytes().all(|v| v.is_ascii_hexdigit()) {
                    return Err(StoreError::InvalidData);
                }
                digest.update(value.as_bytes());
            }
        }
        let hash = format!("{:x}", digest.finalize());
        let mut db = self.connect()?;
        active(&db, job, attempt, generation)?;
        let previous = Self::read_receipts(&db, job, revision, Some(&hash))?;
        let mut prepared = Vec::with_capacity(items.len());
        let display = playlists::display_path(&expected);
        for item in ordered {
            check(cancelled)?;
            let path = display.join(&item.relative_path);
            let saved = previous
                .binary_search_by_key(&item.slot, |r| r.slot)
                .ok()
                .map(|i| &previous[i]);
            if saved.is_some_and(|r| r.path == path && r.verify_bytes(cancelled)) {
                continue;
            }
            let result = verify(&expected, &path, item, cancelled);
            check(cancelled)?;
            if let Some(digest) = saved.and_then(|r| r.sha256.as_ref())
                && !result.as_ref().is_ok_and(|e| &e.sha256 == digest)
            {
                return Err(StoreError::LocalChangeRejected);
            }
            prepared.push((item.slot, path, result));
        }
        check(cancelled)?;
        let files: Vec<_> = prepared
            .iter()
            .filter(|(_, _, e)| e.is_ok())
            .map(|(_, p, _)| p.as_path())
            .collect();
        let inventory = if files.is_empty() {
            None
        } else {
            playlists::stage_manifest(&mut db, &files, cancelled)?;
            let scan = native_inventory::prepare(&db, &expected, None, cancelled)?;
            if scan.incomplete {
                return Err(StoreError::LocalChangeRejected);
            }
            Some(scan)
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        active(&tx, job, attempt, generation)?;
        let current = Self::read_receipts(&tx, job, revision, Some(&hash))?;
        if current != previous || prepared.is_empty() {
            return Ok(current);
        }
        let mut playlist = None;
        if let Some(scan) = inventory {
            let key = expected.to_str().ok_or(StoreError::InvalidData)?;
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT playlist_id FROM local_playlist_folder WHERE path=?1",
                    [key],
                    |r| r.get(0),
                )
                .optional()?;
            let id = if let Some(id) = existing {
                if previous.is_empty() || !native_inventory::root_matches(&tx, id, &expected)? {
                    return Err(StoreError::LocalChangeRejected);
                }
                id
            } else {
                tx.execute(
                    "INSERT INTO local_playlist(name) VALUES (?1)",
                    [crate::tr!("settings.storage.downloads")],
                )?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO local_playlist_folder(playlist_id,path) VALUES (?1,?2)",
                    params![id, key],
                )?;
                id
            };
            let changed = playlists::upsert_staged(&tx, id)?;
            let indexed: i64 = tx.query_row(
                "SELECT count(*) FROM temp.import_track t WHERE EXISTS(
                     SELECT 1 FROM local_playlist_track p WHERE p.playlist_id=?1 AND p.path=t.path COLLATE BINARY
                 )",
                [id],
                |row| row.get(0),
            )?;
            if usize::try_from(indexed).ok() != Some(files.len()) {
                return Err(StoreError::LocalChangeRejected);
            }
            if existing.is_some() && changed > 0 {
                tx.execute(
                    "UPDATE local_playlist SET revision=revision+1 WHERE id=?1",
                    [id],
                )?;
            }
            native_inventory::reconcile(&tx, id, &scan, cancelled)?;
            if files.len() == prepared.len() {
                native_inventory::mark_complete(&tx, id)?;
            }
            playlist = Some(id);
        }
        for (slot, path, result) in prepared {
            check(cancelled)?;
            let key = path.to_str().ok_or(StoreError::InvalidData)?;
            tx.execute(
                "DELETE FROM import_receipt WHERE job_id=?1 AND revision=?2 AND slot=?3",
                params![job, revision, slot],
            )?;
            match result {
                Err(reason) => {
                    tx.execute(
                        "INSERT INTO import_receipt(job_id,revision,slot,manifest_hash,path,reason)
                        VALUES (?1,?2,?3,?4,?5,?6)",
                        params![job, revision, slot, hash, key, reason],
                    )?;
                }
                Ok(e) => {
                    if !native_inventory::path_matches_stamp(&path, &e.stamp) {
                        return Err(StoreError::LocalChangeRejected);
                    }
                    let file_id: i64 = tx.query_row(
                        "SELECT file_id FROM native_file
                         WHERE path=?1 AND stamp=?2 AND current=1 AND available=1",
                        params![key, e.stamp],
                        |r| r.get(0),
                    )?;
                    let track =
                        file_binding::bind_verified(&tx, file_id, &e.stamp, Some(&e.metadata))?;
                    if let Some(cover) = e.cover {
                        tx.execute(
                            "UPDATE local_playlist_track SET embedded_cover_sha256=?1
                             WHERE playlist_id=?2 AND path=?3",
                            params![cover, playlist, key],
                        )?;
                    }
                    tx.execute(
                        "INSERT INTO import_receipt(job_id,revision,slot,manifest_hash,path,file_id,track_id,stamp,sha256)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                        params![job, revision, slot, hash, key, file_id, track.0, e.stamp, e.sha256],
                    )?;
                }
            }
        }
        check(cancelled)?;
        active(&tx, job, attempt, generation)?;
        tx.commit()?;
        self.import_receipts(job, revision)
    }
}
