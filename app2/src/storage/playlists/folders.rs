#[cfg(target_os = "linux")]
pub(super) mod linux_paths;

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::storage::native_inventory;

use super::{ImportProgress, Result, Store, StoreError, date_added, imports};

macro_rules! folder_path_sql {
    ($prefix:literal $(+ $suffix:literal)+ $(,)?) => {{
        #[cfg(target_os = "linux")]
        const SQL: &str = concat!($prefix $(, " COLLATE BINARY", $suffix)+);
        #[cfg(not(target_os = "linux"))]
        const SQL: &str = concat!($prefix $(, " COLLATE NOCASE", $suffix)+);
        SQL
    }};
}
pub(super) use folder_path_sql;

pub(in crate::storage) const LOCAL_FOLDERS_MIGRATION: &str = "CREATE TABLE local_playlist_folder (
    playlist_id INTEGER PRIMARY KEY REFERENCES local_playlist(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE CHECK (length(path) > 0)
) STRICT;";

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum FolderChange {
    Updated,
    Removed,
}

pub(crate) enum FolderScan {
    Changed,
    Unchanged,
    Retry,
}

pub(in crate::storage) struct OfflineFolderQueue {
    profile_namespaces: Option<[PathBuf; 2]>,
    roots: HashMap<PathBuf, bool>,
}

impl OfflineFolderQueue {
    pub(in crate::storage) fn new(store: &Store) -> Self {
        let audio_directory = store.audio_directory();
        let profile_namespaces = super::acquired::protected_root(store)
            .ok()
            .zip(audio_directory.file_name())
            .map(|(acquisition, cache_name)| [acquisition.with_file_name(cache_name), acquisition]);
        Self {
            profile_namespaces,
            roots: HashMap::new(),
        }
    }

    pub(in crate::storage) fn retains(
        &mut self,
        connection: &Connection,
        playlist: i64,
        file: &Path,
    ) -> Result<bool> {
        let Some(namespaces) = &self.profile_namespaces else {
            return Ok(false);
        };
        let Some(path) = file.to_str().filter(|_| file.is_absolute()) else {
            return Ok(false);
        };
        if crate::acquisition::import::looks_like_managed_library_file(file) {
            return Ok(false);
        }
        let stored_root = connection
            .prepare_cached(
                "SELECT folder.path FROM local_playlist_folder AS folder
                 JOIN local_playlist_track AS track USING(playlist_id)
                 WHERE track.path=?1 COLLATE BINARY AND folder.playlist_id=?2
                 LIMIT 1",
            )?
            .query_row(params![path, playlist], |row| row.get::<_, String>(0))
            .optional()?;
        let Some(root) = stored_root.map(PathBuf::from) else {
            return Ok(false);
        };
        if !root.is_absolute()
            || namespaces.iter().any(|namespace| {
                in_profile_namespace(&root, namespace)
                    || in_profile_namespace(file, imports::display_path(namespace).as_ref())
            })
            || !file
                .strip_prefix(imports::display_path(&root).as_ref())
                .is_ok_and(|relative| {
                    let mut components = relative.components();
                    matches!(components.next(), Some(Component::Normal(_)))
                        && components.all(|part| matches!(part, Component::Normal(_)))
                })
        {
            return Ok(false);
        }
        Ok(*self
            .roots
            .entry(root)
            .or_insert_with_key(|root| folder_root_unavailable(root)))
    }
}

fn in_profile_namespace(path: &Path, namespace: &Path) -> bool {
    if path.starts_with(namespace) {
        return true;
    }
    #[cfg(windows)]
    if let Some((profile, name)) = namespace.parent().zip(namespace.file_name()) {
        return path
            .strip_prefix(profile)
            .ok()
            .and_then(|relative| relative.components().next())
            .is_some_and(|part| match part {
                Component::Normal(component) => component.eq_ignore_ascii_case(name),
                _ => false,
            });
    }
    false
}

fn folder_root_unavailable(root: &Path) -> bool {
    if fs::symlink_metadata(root).is_ok_and(|metadata| !metadata.is_dir()) {
        return false;
    }
    match fs::read_dir(root) {
        Ok(mut entries) => folder_is_empty(entries.next()).unwrap_or(true),
        Err(error) => !matches!(
            error.kind(),
            io::ErrorKind::InvalidInput | io::ErrorKind::NotADirectory
        ),
    }
}

fn folder_is_empty<T>(entry: Option<io::Result<T>>) -> io::Result<bool> {
    Ok(entry.transpose()?.is_none())
}

impl Store {
    pub(crate) fn connect_local_folder(
        &self,
        path: &Path,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(ImportProgress),
    ) -> Result<(i64, String)> {
        imports::check_cancelled(cancelled)?;
        let root = fs::canonicalize(path)?;
        if imports::managed_path(&root, &super::acquired::protected_root(self)?) {
            return Err(StoreError::LocalChangeRejected);
        }
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Музыкальная папка");
        let mut connection = self.connect()?;
        if let Some(playlist) = connected_playlist(&folder_candidates(&connection, key)?, key)? {
            return Ok(playlist);
        }
        let complete =
            imports::stage_folder(&mut connection, None, &root, cancelled, &mut progress)?;
        let inventory = native_inventory::prepare(&connection, &root, None, cancelled)?;
        let transaction = loop {
            imports::check_cancelled(cancelled)?;
            let candidates = folder_candidates(&connection, key)?;
            if let Some(playlist) = connected_playlist(&candidates, key)? {
                return Ok(playlist);
            }
            fs::read_dir(&root)?;
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if folder_candidates(&transaction, key)? == candidates {
                break transaction;
            }
        };
        transaction.execute("INSERT INTO local_playlist (name) VALUES (?1)", [name])?;
        let id = transaction.last_insert_rowid();
        transaction.execute(
            "INSERT INTO local_playlist_folder (playlist_id, path) VALUES (?1, ?2)",
            params![id, key],
        )?;
        transaction.execute(
            "INSERT INTO local_playlist_track
             (playlist_id, ordinal, path, title, artist, album, duration, added)
             SELECT ?1, ordinal, path, title, artist, album, duration, ?2
             FROM temp.import_track",
            params![id, date_added()],
        )?;
        native_inventory::reconcile(&transaction, id, &inventory, cancelled)?;
        if complete && !inventory.incomplete {
            native_inventory::mark_complete(&transaction, id)?;
        }
        imports::check_cancelled(cancelled)?;
        transaction.commit()?;
        Ok((id, name.to_owned()))
    }

    pub(crate) fn connected_local_folders(&self) -> Result<Vec<(i64, PathBuf)>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare("SELECT playlist_id, path FROM local_playlist_folder ORDER BY playlist_id")?;
        let protected = super::acquired::protected_root(self)?;
        let folders: Vec<(i64, PathBuf)> = statement
            .query_map([], |row| {
                Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(folders
            .into_iter()
            .filter(|(_, path)| !imports::managed_path(path, &protected))
            .collect())
    }

    pub(crate) fn rescan_local_folder(
        &self,
        id: i64,
        root: &Path,
        cancelled: &AtomicBool,
    ) -> Result<FolderScan> {
        if imports::managed_path(root, &super::acquired::protected_root(self)?) {
            return Ok(FolderScan::Unchanged);
        }
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let Some((key, revision)) = folder_snapshot(&connection, id, key)? else {
            return Ok(FolderScan::Unchanged);
        };
        let root = Path::new(&key);
        let first = fs::read_dir(root).and_then(|mut entries| folder_is_empty(entries.next()));
        if first.is_err() {
            self.native_root_offline(id)?;
        }
        first?;
        if !native_inventory::root_matches(&connection, id, root)? {
            self.native_root_offline(id)?;
            return Ok(FolderScan::Unchanged);
        }
        let complete =
            imports::stage_folder(&mut connection, Some(id), root, cancelled, &mut |_| {})?;
        let inventory = native_inventory::prepare(&connection, root, Some(id), cancelled)?;
        let complete = complete && !inventory.incomplete;
        // An unreadable or detached folder must never publish an empty or partial scan.
        fs::read_dir(root)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        let Some(current) = folder_revision(&transaction, id, &key)? else {
            return Ok(FolderScan::Unchanged);
        };
        if current != revision || !native_inventory::root_matches(&transaction, id, root)? {
            return Ok(FolderScan::Retry);
        }
        // A network share can disappear while its mount point stays readable
        // and empty. Do not turn that transient state into a playlist wipe;
        // a later scan with files republishes the real contents.
        let staged_empty: bool = transaction.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM temp.import_track)",
            [],
            |row| row.get(0),
        )?;
        let existing: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM local_playlist_track WHERE playlist_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        if staged_empty && existing > 0 && folder_is_empty(fs::read_dir(root)?.next())? {
            transaction.execute(
                "UPDATE native_inventory_root SET online=0 WHERE playlist_id=?1 AND online<>0",
                [id],
            )?;
            transaction.commit()?;
            return Ok(FolderScan::Unchanged);
        }
        let indexed = native_inventory::reconcile(&transaction, id, &inventory, cancelled)?;
        if !complete {
            let changed = upsert_staged(&transaction, id)? + usize::from(indexed);
            return finish_changes(transaction, id, changed, cancelled);
        }
        native_inventory::mark_complete(&transaction, id)?;
        let changed: bool = transaction.query_row(
            "SELECT (SELECT COUNT(*) FROM temp.import_track) <>
                    (SELECT COUNT(*) FROM local_playlist_track WHERE playlist_id = ?1)
                 OR EXISTS (
                    SELECT ordinal, path, title, artist, album, duration FROM temp.import_track
                    EXCEPT
                    SELECT ordinal, path, title, artist, album, duration
                    FROM local_playlist_track WHERE playlist_id = ?1
                 )",
            [id],
            |row| row.get(0),
        )?;
        if !changed {
            return finish_changes(transaction, id, usize::from(indexed), cancelled);
        }
        transaction.execute(
            folder_path_sql!(
                "CREATE TEMP TABLE folder_tracks AS
             SELECT staged.ordinal, staged.path, staged.title, staged.artist,
                    staged.album, staged.duration, COALESCE(old.added, ?2) AS added
             FROM temp.import_track staged
             LEFT JOIN (
                 SELECT path, MIN(added) AS added
                 FROM local_playlist_track WHERE playlist_id = ?1
                 GROUP BY path"
                    + "
             ) old ON old.path"
                    + " = staged.path"
                    + ""
            ),
            params![id, date_added()],
        )?;
        transaction.execute(
            folder_path_sql!("CREATE INDEX temp.folder_tracks_path ON folder_tracks(path" + ")"),
            [],
        )?;
        transaction.execute(
            "DELETE FROM local_playlist_track WHERE playlist_id = ?1",
            [id],
        )?;
        transaction.execute(
            "INSERT INTO local_playlist_track
             (playlist_id, ordinal, path, title, artist, album, duration, added)
             SELECT ?1, ordinal, path, title, artist, album, duration, added
             FROM temp.folder_tracks",
            [id],
        )?;
        transaction.execute(
            folder_path_sql!(
                "DELETE FROM local_tag_cache
             WHERE (path = ?1"
                    + "
                    OR substr(path, 1, length(?1) + 1) = ?1 || ?2"
                    + ")
               AND NOT EXISTS (
                   SELECT 1 FROM temp.folder_tracks AS staged
                   WHERE staged.path"
                    + " = local_tag_cache.path"
                    + ")"
            ),
            params![key, std::path::MAIN_SEPARATOR_STR],
        )?;
        native_inventory::reconcile_absence(&transaction, id)?;
        transaction.execute(
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
        imports::check_cancelled(cancelled)?;
        transaction.commit()?;
        Ok(FolderScan::Changed)
    }

    pub(crate) fn apply_local_folder_changes(
        &self,
        id: i64,
        root: &Path,
        changed: &HashMap<PathBuf, FolderChange>,
        cancelled: &AtomicBool,
    ) -> Result<FolderScan> {
        let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let protected = super::acquired::protected_root(self)?;
        if imports::managed_path(&root, &protected) {
            return Ok(FolderScan::Unchanged);
        }
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let Some((key, revision)) = folder_snapshot(&connection, id, key)? else {
            return Ok(FolderScan::Unchanged);
        };
        imports::check_cancelled(cancelled)?;
        let root_empty =
            fs::read_dir(&root).and_then(|mut entries| folder_is_empty(entries.next()));
        if root_empty.is_err() {
            self.native_root_offline(id)?;
        }
        let root_empty = root_empty?;
        if !native_inventory::root_matches(&connection, id, &root)? {
            self.native_root_offline(id)?;
            return Ok(FolderScan::Unchanged);
        }

        let mut missing = Vec::new();
        let mut directories = Vec::new();
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        for (path, change) in changed {
            #[cfg(target_os = "linux")]
            let rebased;
            #[cfg(target_os = "linux")]
            let path = if Path::new(&key) != root
                && let Ok(relative) = path.strip_prefix(&root)
            {
                rebased = Path::new(&key).join(relative);
                &rebased
            } else {
                path
            };
            let Some(safe) = fs::canonicalize(path)
                .ok()
                .or_else(|| canonical_missing_path(path))
            else {
                continue;
            };
            if (root_empty && !matches!(change, FolderChange::Removed))
                || !safe.starts_with(&root)
                || imports::managed_path(&safe, &protected)
            {
                continue;
            }
            match fs::metadata(path) {
                Ok(metadata) if metadata.is_dir() => {
                    if seen.insert(path.clone()) {
                        directories.push(path.clone());
                    }
                }
                Ok(metadata) if metadata.is_file() => {
                    if seen.insert(path.clone()) {
                        files.push(path.clone());
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if let Some(path) = stored_path(path, false)
                        && seen.insert(PathBuf::from(&path))
                    {
                        missing.push(path);
                    }
                }
                _ => {}
            }
        }
        if missing.is_empty() && directories.is_empty() && files.is_empty() {
            return Ok(FolderScan::Unchanged);
        }

        let mut prefixes = Vec::new();
        for directory in &directories {
            if let Some(path) = stored_path(directory, true) {
                prefixes.push(path);
            }
        }
        #[cfg(target_os = "linux")]
        if !root_empty
            && linux_paths::ambiguous_removal(&connection, id, missing.iter().chain(&prefixes))?
        {
            drop(connection);
            return self.rescan_local_folder(id, Path::new(&key), cancelled);
        }
        let staged = !directories.is_empty() || !files.is_empty();
        let mut complete = true;
        if staged {
            complete =
                imports::stage_changes(&mut connection, id, &directories, &files, cancelled)?;
            connection.execute(
                folder_path_sql!(
                    "DELETE FROM temp.import_track
                 WHERE rowid NOT IN (
                     SELECT MIN(rowid) FROM temp.import_track GROUP BY path"
                        + "
                 )"
                ),
                [],
            )?;
        }
        let inventory = if staged {
            native_inventory::prepare(&connection, &root, Some(id), cancelled)?
        } else {
            native_inventory::Scan::default()
        };
        complete &= !inventory.incomplete;
        imports::check_cancelled(cancelled)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        if folder_revision(&transaction, id, &key)? != Some(revision)
            || !native_inventory::root_matches(&transaction, id, &root)?
        {
            return Ok(FolderScan::Retry);
        }
        let mut changed_rows = usize::from(native_inventory::reconcile(
            &transaction,
            id,
            &inventory,
            cancelled,
        )?);
        if complete {
            for path in &missing {
                changed_rows += delete_path(&transaction, id, path)?;
            }
        }
        if staged {
            if complete {
                for prefix in &prefixes {
                    changed_rows += prune_staged(&transaction, id, prefix)?;
                }
            }
            changed_rows += upsert_staged(&transaction, id)?;
        }
        if complete {
            native_inventory::reconcile_absence(&transaction, id)?;
        }
        finish_changes(transaction, id, changed_rows, cancelled)
    }
}

fn finish_changes(
    transaction: Transaction<'_>,
    id: i64,
    changed_rows: usize,
    cancelled: &AtomicBool,
) -> Result<FolderScan> {
    if changed_rows > 0 {
        transaction.execute(
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
    }
    imports::check_cancelled(cancelled)?;
    transaction.commit()?;
    Ok(if changed_rows > 0 {
        FolderScan::Changed
    } else {
        FolderScan::Unchanged
    })
}

fn stored_path(path: &Path, existing: bool) -> Option<String> {
    let absolute = match fs::canonicalize(path) {
        Ok(absolute) => absolute,
        Err(error) if !existing && error.kind() == io::ErrorKind::NotFound => {
            canonical_missing_path(path)?
        }
        Err(_) => return None,
    };
    Some(
        imports::display_path(&absolute)
            .to_string_lossy()
            .into_owned(),
    )
}

fn canonical_missing_path(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    for ancestor in absolute.ancestors().skip(1) {
        match fs::canonicalize(ancestor) {
            Ok(resolved) => return Some(resolved.join(absolute.strip_prefix(ancestor).ok()?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

fn delete_path(transaction: &Transaction<'_>, id: i64, path: &str) -> Result<usize> {
    let tracks = transaction
        .prepare_cached(folder_path_sql!(
            "DELETE FROM local_playlist_track
         WHERE playlist_id = ?1
           AND (path = ?2"
                + "
                OR substr(path, 1, length(?2) + 1) = ?2 || ?3"
                + ")"
        ))?
        .execute(params![id, path, std::path::MAIN_SEPARATOR_STR])?;
    transaction
        .prepare_cached(folder_path_sql!(
            "DELETE FROM local_tag_cache
         WHERE path = ?1"
                + "
            OR substr(path, 1, length(?1) + 1) = ?1 || ?2"
                + ""
        ))?
        .execute(params![path, std::path::MAIN_SEPARATOR_STR])?;
    Ok(tracks)
}

fn prune_staged(transaction: &Transaction<'_>, id: i64, prefix: &str) -> Result<usize> {
    let tracks = transaction
        .prepare_cached(folder_path_sql!(
            "DELETE FROM local_playlist_track
         WHERE playlist_id = ?1
           AND (path = ?2"
                + "
                OR substr(path, 1, length(?2) + 1) = ?2 || ?3"
                + ")
           AND NOT EXISTS (
               SELECT 1 FROM temp.import_track AS staged
               WHERE staged.path"
                + " = local_playlist_track.path"
                + ")"
        ))?
        .execute(params![id, prefix, std::path::MAIN_SEPARATOR_STR])?;
    transaction
        .prepare_cached(folder_path_sql!(
            "DELETE FROM local_tag_cache
         WHERE (path = ?1"
                + "
                OR substr(path, 1, length(?1) + 1) = ?1 || ?2"
                + ")
           AND NOT EXISTS (
               SELECT 1 FROM temp.import_track AS staged
               WHERE staged.path"
                + " = local_tag_cache.path"
                + ")"
        ))?
        .execute(params![prefix, std::path::MAIN_SEPARATOR_STR])?;
    Ok(tracks)
}

pub(in crate::storage) fn upsert_staged(transaction: &Transaction<'_>, id: i64) -> Result<usize> {
    let updated = transaction.execute(
        folder_path_sql!(
            "UPDATE local_playlist_track
         SET title = staged.title, artist = staged.artist,
             album = staged.album, duration = staged.duration
         FROM temp.import_track AS staged
         WHERE local_playlist_track.playlist_id = ?1
           AND staged.path"
                + " = local_playlist_track.path"
                + "
           AND (local_playlist_track.title, local_playlist_track.artist,
                local_playlist_track.album, local_playlist_track.duration)
               IS NOT (staged.title, staged.artist, staged.album, staged.duration)"
        ),
        [id],
    )?;
    let base: i64 = transaction.query_row(
        "SELECT COALESCE(MAX(ordinal) + 1, 0) FROM local_playlist_track WHERE playlist_id = ?1",
        [id],
        |row| row.get(0),
    )?;
    let inserted = transaction.execute(
        folder_path_sql!(
            "INSERT INTO local_playlist_track
         (playlist_id, ordinal, path, title, artist, album, duration, added)
         SELECT ?1, ?2 + row_number() OVER (ORDER BY staged.path) - 1,
                staged.path, staged.title, staged.artist, staged.album,
                staged.duration, ?3
         FROM temp.import_track AS staged
         WHERE NOT EXISTS (
             SELECT 1 FROM local_playlist_track AS old
             WHERE old.playlist_id = ?1
               AND old.path"
                + " = staged.path"
                + ")"
        ),
        params![id, base, date_added()],
    )?;
    Ok(updated + inserted)
}

fn folder_candidates(connection: &Connection, path: &str) -> Result<Vec<(String, i64, String)>> {
    #[cfg(target_os = "linux")]
    let sql = "SELECT folder.path, playlist.id, playlist.name FROM local_playlist_folder folder
               JOIN local_playlist playlist ON playlist.id = folder.playlist_id
               WHERE folder.path = ?1 COLLATE NOCASE ORDER BY playlist.id";
    #[cfg(not(target_os = "linux"))]
    let sql = "SELECT folder.path, playlist.id, playlist.name FROM local_playlist_folder folder
               JOIN local_playlist playlist ON playlist.id = folder.playlist_id
               WHERE folder.path = ?1";
    Ok(connection
        .prepare_cached(sql)?
        .query_map([path], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn connected_playlist(
    candidates: &[(String, i64, String)],
    path: &str,
) -> Result<Option<(i64, String)>> {
    if let Some((_, id, name)) = candidates.iter().find(|(stored, _, _)| stored == path) {
        return Ok(Some((*id, name.clone())));
    }
    #[cfg(target_os = "linux")]
    for (stored, id, name) in candidates {
        if linux_paths::same_entry(Path::new(stored), Path::new(path))? {
            return Ok(Some((*id, name.clone())));
        }
    }
    Ok(None)
}

fn folder_snapshot(connection: &Connection, id: i64, path: &str) -> Result<Option<(String, i64)>> {
    if let Some(revision) = folder_revision(connection, id, path)? {
        return Ok(Some((path.to_owned(), revision)));
    }
    #[cfg(target_os = "linux")]
    if let Some(stored) = connection
        .query_row(
            "SELECT path FROM local_playlist_folder WHERE playlist_id = ?1",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        && linux_paths::same_entry(Path::new(&stored), Path::new(path))?
        && let Some(revision) = folder_revision(connection, id, &stored)?
    {
        return Ok(Some((stored, revision)));
    }
    Ok(None)
}

fn folder_revision(connection: &Connection, id: i64, path: &str) -> Result<Option<i64>> {
    Ok(connection
        .query_row(
            "SELECT playlist.revision FROM local_playlist_folder folder
             JOIN local_playlist playlist ON playlist.id = folder.playlist_id
             WHERE folder.playlist_id = ?1 AND folder.path = ?2",
            params![id, path],
            |row| row.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests;
