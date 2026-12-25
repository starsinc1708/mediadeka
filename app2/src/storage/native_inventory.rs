mod fingerprint;
mod references;
pub(in crate::storage) mod stamp;

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use rusqlite::{Connection, OptionalExtension, params};

use super::{Result, Store, StoreError};

pub(in crate::storage) const MIGRATION: &str = "
CREATE TABLE native_inventory_root (
    playlist_id INTEGER PRIMARY KEY REFERENCES local_playlist_folder(playlist_id) ON DELETE CASCADE,
    generation INTEGER NOT NULL DEFAULT 0, complete_generation INTEGER NOT NULL DEFAULT 0, volume TEXT NOT NULL, online INTEGER NOT NULL CHECK(online IN (0,1))
) STRICT;
CREATE TABLE native_file (
    file_id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, fingerprint TEXT NOT NULL,
    stamp TEXT NOT NULL, shared INTEGER NOT NULL DEFAULT 0 CHECK(shared IN (0,1)), available INTEGER NOT NULL CHECK(available IN (0,1)),
    current INTEGER NOT NULL DEFAULT 1 CHECK(current IN (0,1))
) STRICT;
CREATE UNIQUE INDEX native_file_path ON native_file(path) WHERE current=1;
CREATE INDEX native_file_fingerprint ON native_file(fingerprint);
CREATE TABLE native_file_member (
    root_id INTEGER NOT NULL REFERENCES native_inventory_root(playlist_id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES native_file(file_id), generation INTEGER NOT NULL,
    PRIMARY KEY (root_id,file_id)
) STRICT;
CREATE INDEX native_file_roots ON native_file_member(file_id,root_id);
CREATE INDEX local_playlist_folder_case_lookup ON local_playlist_track(playlist_id,path COLLATE NOCASE);
CREATE INDEX local_playlist_folder_exact_lookup ON local_playlist_track(playlist_id,path COLLATE BINARY);";

#[derive(Clone, Debug)]
pub(crate) struct NativeInventoryFile {
    pub(crate) file_id: i64,
    pub(crate) path: PathBuf,
    pub(crate) available: bool,
    pub(crate) root_online: bool,
}

impl Store {
    #[cfg(test)]
    pub(crate) fn native_inventory_files(&self) -> Result<Vec<NativeInventoryFile>> {
        files(&self.connect()?)
    }

    pub(crate) fn native_root_offline(&self, id: i64) -> Result<()> {
        self.connect()?.execute(
            "UPDATE native_inventory_root SET online=0 WHERE playlist_id=?1 AND online<>0",
            [id],
        )?;
        Ok(())
    }
}

pub(crate) fn files(db: &Connection) -> Result<Vec<NativeInventoryFile>> {
    Ok(db.prepare("SELECT f.file_id,f.path,f.available AND max(r.online AND EXISTS (
        SELECT 1 FROM local_playlist_track t WHERE t.playlist_id=m.root_id AND t.path=f.path COLLATE BINARY)),max(r.online)
        FROM native_file f JOIN native_file_member m USING(file_id)
        JOIN native_inventory_root r ON r.playlist_id=m.root_id
        WHERE f.current=1 GROUP BY f.file_id ORDER BY f.file_id")?
        .query_map([],|r|Ok(NativeInventoryFile{file_id:r.get(0)?,path:PathBuf::from(r.get::<_,String>(1)?),
            available:r.get(2)?,root_online:r.get(3)?}))?.collect::<rusqlite::Result<_>>()?)
}

struct Observed {
    path: String,
    stamp: String,
    hash: String,
    unchanged: bool,
    shared: bool,
}

#[derive(Default)]
pub(in crate::storage) struct Scan {
    files: Vec<Observed>,
    pub(in crate::storage) incomplete: bool,
}

pub(crate) fn path_matches_stamp(path: &Path, saved_stamp: &str) -> bool {
    if !path.is_absolute() || !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    if path
        .ancestors()
        .skip(1)
        .any(|p| fs::symlink_metadata(p).map_or(true, |m| m.file_type().is_symlink()))
    {
        return false;
    }
    stamp::path(path).is_ok_and(|(stamp, _)| stamp == saved_stamp)
}

fn inside(root: &Path, file: &Path) -> bool {
    fs::canonicalize(file).is_ok_and(|p| p.starts_with(root) && p != root)
}

pub(in crate::storage) fn prepare(
    db: &Connection,
    root: &Path,
    root_id: Option<i64>,
    cancel: &AtomicBool,
) -> Result<Scan> {
    let root = fs::canonicalize(root)?;
    let mut scan = Scan::default();
    let mut paths=db.prepare("SELECT DISTINCT t.path,f.stamp,f.fingerprint,f.available AND m.root_id IS NOT NULL
        FROM temp.import_track t LEFT JOIN native_file f ON f.path=t.path COLLATE BINARY AND f.current=1
        LEFT JOIN native_file_member m ON m.file_id=f.file_id AND m.root_id=?1 ORDER BY t.path")?;
    let mut skips = Vec::new();
    for row in paths.query_map([root_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<bool>>(3)?.unwrap_or(false),
        ))
    })? {
        if cancel.load(Ordering::Relaxed) {
            return Err(StoreError::ImportCancelled);
        }
        let (path, saved_stamp, saved_hash, member) = row?;
        let file = Path::new(&path);
        if !inside(&root, file) {
            skips.push(path);
            scan.incomplete = true;
            continue;
        }
        let observation = (|| -> Result<Option<(String, String, bool, bool)>> {
            let (stamp, shared) = stamp::path(file)?;
            if saved_stamp.as_ref() == Some(&stamp)
                && let Some(h) = saved_hash
            {
                return Ok(Some((stamp, h, member, shared)));
            }
            let hash = fingerprint::read(file, &stamp, cancel)?;
            Ok(hash.map(|hash| (stamp, hash, false, shared)))
        })();
        match observation {
            Ok(Some((stamp, hash, unchanged, shared))) => scan.files.push(Observed {
                path,
                stamp,
                hash,
                unchanged,
                shared,
            }),
            Ok(None) | Err(StoreError::Io(_)) => {
                scan.incomplete = true;
                skips.push(path);
            }
            Err(e) => return Err(e),
        }
    }
    for path in skips {
        db.execute("DELETE FROM temp.import_track WHERE path=?1", [path])?;
    }
    Ok(scan)
}

pub(in crate::storage) fn root_matches(db: &Connection, id: i64, root: &Path) -> Result<bool> {
    let identity = volume(root)?;
    let saved: Option<String> = db
        .query_row(
            "SELECT volume FROM native_inventory_root WHERE playlist_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(saved.is_none_or(|v| v == identity))
}

fn volume(root: &Path) -> Result<String> {
    #[cfg(not(windows))]
    let meta = fs::metadata(root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        use std::{
            mem::MaybeUninit,
            os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        };
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
        };
        let folder = fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(root)?;
        let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        let info = unsafe {
            if GetFileInformationByHandle(folder.as_raw_handle(), info.as_mut_ptr()) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            info.assume_init()
        };
        Ok(format!(
            "{}:{}:{}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(format!("{:?}", meta.created()))
    }
}

fn same_letter_form(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    left.eq_ignore_ascii_case(right)
        || left
            .to_str()
            .zip(right.to_str())
            .is_some_and(|(a, b)| a.to_lowercase() == b.to_lowercase())
}

fn case_rename(from: &Path, to: &Path) -> bool {
    if from == to || !same_letter_form(from.as_os_str(), to.as_os_str()) {
        return false;
    }
    let mut parent = PathBuf::new();
    for (old, new) in from.iter().zip(to.iter()) {
        if old != new {
            let Ok(entries) = fs::read_dir(&parent) else {
                return false;
            };
            let mut observed = false;
            for entry in entries {
                let Ok(entry) = entry else {
                    return false;
                };
                let name = entry.file_name();
                if same_letter_form(&name, new) {
                    if observed || name != new {
                        return false;
                    }
                    observed = true;
                }
            }
            if !observed {
                return false;
            }
        }
        parent.push(new);
    }
    true
}

fn absent_or_replaced(path: &str, current: bool, destination: &str) -> bool {
    !current
        || fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        || case_rename(Path::new(path), Path::new(destination))
}

fn unique_previous(
    db: &Connection,
    hash: &str,
    destination: &str,
) -> Result<Option<(i64, String, bool)>> {
    let mut q = db.prepare_cached(
        "SELECT file_id,path,current,shared FROM native_file WHERE fingerprint=?1 LIMIT 2",
    )?;
    let mut rows = q.query([hash])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let candidate = (r.get(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?);
    let shared: bool = r.get(3)?;
    if shared
        || rows.next()?.is_some()
        || !absent_or_replaced(&candidate.1, candidate.2, destination)
    {
        return Ok(None);
    }
    let mut roots=db.prepare_cached("SELECT folder.path,r.volume FROM native_file_member m
        JOIN native_inventory_root r ON r.playlist_id=m.root_id JOIN local_playlist_folder folder USING(playlist_id)
        WHERE m.file_id=?1 AND r.online=1")?;
    for root in roots.query_map([candidate.0], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (root, saved) = root?;
        if volume(Path::new(&root)).is_ok_and(|v| v == saved)
            && fs::read_dir(&root).is_ok_and(|mut dir| matches!(dir.next(), Some(Ok(_))))
        {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

pub(in crate::storage) fn reconcile(
    db: &Connection,
    root: i64,
    scan: &Scan,
    cancel: &AtomicBool,
) -> Result<bool> {
    let was_online: Option<bool> = db
        .query_row(
            "SELECT online FROM native_inventory_root WHERE playlist_id=?1",
            [root],
            |r| r.get(0),
        )
        .optional()?;
    let root_path: String = db.query_row(
        "SELECT path FROM local_playlist_folder WHERE playlist_id=?1",
        [root],
        |r| r.get(0),
    )?;
    let volume = volume(Path::new(&root_path))?;
    let generation:i64=db.query_row("INSERT INTO native_inventory_root(playlist_id,generation,online,volume) VALUES(?1,1,1,?2)
        ON CONFLICT(playlist_id) DO UPDATE SET generation=generation+1,online=1 RETURNING generation",params![root,volume],|r|r.get(0))?;
    let mut counts = HashMap::<&str, usize>::new();
    let mut changed = was_online.is_none();
    for o in &scan.files {
        if cancel.load(Ordering::Relaxed) {
            return Err(StoreError::ImportCancelled);
        }
        *counts.entry(&o.hash).or_default() += 1;
        if o.unchanged {
            continue;
        }
        let displaced: Option<i64> = db
            .prepare_cached(
                "SELECT file_id FROM native_file WHERE path=?1 AND current=1 AND fingerprint<>?2",
            )?
            .query_row(params![o.path, o.hash], |r| r.get(0))
            .optional()?;
        if let Some(id) = displaced {
            references::rebind(db, &o.path, &format!("missing:native:{id}"), false)?;
            db.execute(
                "UPDATE native_file SET current=0,available=0 WHERE file_id=?1",
                [id],
            )?;
            changed = true;
        }
    }
    for o in &scan.files {
        if cancel.load(Ordering::Relaxed) {
            return Err(StoreError::ImportCancelled);
        }
        if o.unchanged {
            continue;
        }
        let existing: Option<(i64, bool)> = db
            .prepare_cached(
                "SELECT file_id,available FROM native_file WHERE path=?1 AND current=1",
            )?
            .query_row([&o.path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let id = if let Some((id, present)) = existing {
            changed |= !present;
            db.prepare_cached("UPDATE native_file SET available=1,stamp=?2,shared=?3 WHERE file_id=?1 AND (available=0 OR stamp<>?2 OR shared<>?3)")?
                .execute(params![id,o.stamp,o.shared])?;
            id
        } else if !o.shared
            && counts[o.hash.as_str()] == 1
            && let Some((id, old, current)) = unique_previous(db, &o.hash, &o.path)?
            && !references::occupied(db, &o.path)?
        {
            let from = if current {
                old
            } else {
                format!("missing:native:{id}")
            };
            references::rebind(db, &from, &o.path, true)?;
            db.execute(
                "UPDATE native_file SET available=1,current=1,path=?2,stamp=?3 WHERE file_id=?1",
                params![id, o.path, o.stamp],
            )?;
            db.execute("DELETE FROM native_file_member WHERE file_id=?1", [id])?;
            changed = true;
            id
        } else {
            db.prepare_cached(
                "INSERT INTO native_file(path,fingerprint,stamp,available,shared) VALUES(?1,?2,?3,1,?4)",
            )?
            .execute(params![o.path, o.hash, o.stamp,o.shared])?;
            changed = true;
            db.last_insert_rowid()
        };
        db.prepare_cached(
            "INSERT INTO native_file_member(root_id,file_id,generation) VALUES(?1,?2,?3)
            ON CONFLICT(root_id,file_id) DO NOTHING",
        )?
        .execute(params![root, id, generation])?;
    }
    Ok(changed)
}

pub(in crate::storage) fn reconcile_absence(db: &Connection, root: i64) -> Result<()> {
    db.execute("UPDATE native_file SET available=0 WHERE available=1 AND current=1 AND file_id IN (
        SELECT m.file_id FROM native_file_member m
        JOIN native_file f USING(file_id) WHERE m.root_id=?1
        AND NOT EXISTS(SELECT 1 FROM native_file_member m2
            JOIN local_playlist_track t ON t.playlist_id=m2.root_id AND t.path=f.path WHERE m2.file_id=f.file_id)
    )",[root])?;
    Ok(())
}

pub(in crate::storage) fn mark_complete(db: &Connection, root: i64) -> Result<()> {
    db.execute(
        "UPDATE native_inventory_root SET complete_generation=generation WHERE playlist_id=?1",
        [root],
    )?;
    Ok(())
}
