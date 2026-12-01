use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{ImportProgress, Result, Store, StoreError, date_added, imports};

pub(in crate::storage) const LOCAL_FOLDERS_MIGRATION: &str = "CREATE TABLE local_playlist_folder (
    playlist_id INTEGER PRIMARY KEY REFERENCES local_playlist(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE CHECK (length(path) > 0)
) STRICT;";

pub(crate) enum FolderScan {
    Changed,
    Unchanged,
    Retry,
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
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Музыкальная папка");
        let mut connection = self.connect()?;
        if let Some(playlist) = connected_playlist(&connection, key)? {
            return Ok(playlist);
        }
        imports::stage_folder(&mut connection, &root, cancelled, &mut progress)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        if let Some(playlist) = connected_playlist(&transaction, key)? {
            return Ok(playlist);
        }
        fs::read_dir(&root)?;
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
        imports::check_cancelled(cancelled)?;
        transaction.commit()?;
        Ok((id, name.to_owned()))
    }

    pub(crate) fn connected_local_folders(&self) -> Result<Vec<(i64, PathBuf)>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare("SELECT playlist_id, path FROM local_playlist_folder ORDER BY playlist_id")?;
        Ok(statement
            .query_map([], |row| {
                Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn rescan_local_folder(
        &self,
        id: i64,
        root: &Path,
        cancelled: &AtomicBool,
    ) -> Result<FolderScan> {
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let Some(revision) = folder_revision(&connection, id, key)? else {
            return Ok(FolderScan::Unchanged);
        };
        imports::stage_folder(&mut connection, root, cancelled, &mut |_| {})?;
        // An unreadable or detached folder must never publish an empty or partial scan.
        fs::read_dir(root)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        let Some(current) = folder_revision(&transaction, id, key)? else {
            return Ok(FolderScan::Unchanged);
        };
        if current != revision {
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
        if staged_empty && existing > 0 && fs::read_dir(root)?.next().is_none() {
            return Ok(FolderScan::Unchanged);
        }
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
            return Ok(FolderScan::Unchanged);
        }
        transaction.execute(
            "CREATE TEMP TABLE folder_tracks AS
             SELECT staged.*, COALESCE(old.added, ?2) AS added
             FROM temp.import_track staged
             LEFT JOIN local_playlist_track old ON old.playlist_id = ?1 AND old.path = staged.path",
            params![id, date_added()],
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
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
        imports::check_cancelled(cancelled)?;
        transaction.commit()?;
        Ok(FolderScan::Changed)
    }
}

fn connected_playlist(connection: &Connection, path: &str) -> Result<Option<(i64, String)>> {
    Ok(connection
        .query_row(
            "SELECT playlist.id, playlist.name FROM local_playlist_folder folder
             JOIN local_playlist playlist ON playlist.id = folder.playlist_id
             WHERE folder.path = ?1",
            [path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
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
