use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};

use super::{Metadata, Result};
use crate::storage::native_inventory::stamp;

pub(super) const MIGRATION: &str = "CREATE TABLE local_tag_cache (
    path TEXT PRIMARY KEY,
    bytes INTEGER NOT NULL CHECK (bytes >= 0),
    modified TEXT NOT NULL,
    title TEXT,
    artist TEXT,
    album TEXT,
    duration INTEGER CHECK (duration > 0)
) STRICT;";

pub(in crate::storage) const BUDGET_MIGRATION: &str = "CREATE TABLE local_tag_cache_budget (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    used_bytes INTEGER NOT NULL CHECK (used_bytes >= 0),
    entries INTEGER NOT NULL CHECK (entries >= 0)
) STRICT;";

pub(in crate::storage) const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 128 * 1024;
const MAX_ENTRY_BYTES: usize = 256 * 1024;

fn entry_bytes(alias: &str, native: bool) -> String {
    let extra = if native {
        format!(
            "+ coalesce(octet_length({alias}.native_metadata),0) + coalesce(octet_length({alias}.native_stamp),0)"
        )
    } else {
        String::new()
    };
    format!(
        "(octet_length({alias}.path) + octet_length({alias}.modified)
          + coalesce(octet_length({alias}.title), 0)
          + coalesce(octet_length({alias}.artist), 0)
          + coalesce(octet_length({alias}.album), 0)
          + 8 + 8 * ({alias}.duration IS NOT NULL) {extra})"
    )
}

pub(in crate::storage) fn install_budget(connection: &Connection) -> Result<()> {
    install_budget_with_limits(
        connection,
        MAX_CACHE_BYTES,
        MAX_CACHE_ENTRIES,
        MAX_ENTRY_BYTES,
    )
}

fn install_budget_with_limits(
    connection: &Connection,
    max_bytes: usize,
    max_entries: usize,
    max_entry_bytes: usize,
) -> Result<()> {
    let native: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('local_tag_cache') WHERE name='native_metadata')", [], |row| row.get(0))?;
    let tag_bytes = entry_bytes("tag", native);
    let new_bytes = entry_bytes("NEW", native);
    let old_bytes = entry_bytes("OLD", native);
    let trim = format!(
        "DELETE FROM local_tag_cache WHERE rowid <= (
            WITH RECURSIVE evict(id, remaining_bytes, remaining_entries) AS (
                SELECT tag.rowid, budget.used_bytes - {tag_bytes}, budget.entries - 1
                FROM local_tag_cache_budget AS budget
                JOIN local_tag_cache AS tag ON tag.rowid = (SELECT min(rowid) FROM local_tag_cache)
                WHERE budget.singleton = 1 AND (budget.used_bytes > {max_bytes} OR budget.entries > {max_entries})
                UNION ALL
                SELECT tag.rowid, evict.remaining_bytes - {tag_bytes}, evict.remaining_entries - 1
                FROM evict JOIN local_tag_cache AS tag ON tag.rowid = (
                    SELECT rowid FROM local_tag_cache WHERE rowid > evict.id ORDER BY rowid LIMIT 1
                )
                WHERE evict.remaining_bytes > {max_bytes} OR evict.remaining_entries > {max_entries}
            )
            SELECT id FROM evict WHERE remaining_bytes <= {max_bytes} AND remaining_entries <= {max_entries} LIMIT 1
         );"
    );
    connection.execute_batch(&format!(
        "DELETE FROM local_tag_cache AS tag WHERE {tag_bytes} > {max_entry_bytes};
         INSERT INTO local_tag_cache_budget (singleton, used_bytes, entries)
         SELECT 1, coalesce(sum({tag_bytes}), 0), count(*) FROM local_tag_cache AS tag;
         CREATE TRIGGER local_tag_cache_limit_insert BEFORE INSERT ON local_tag_cache
         WHEN {new_bytes} > {max_entry_bytes} BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER local_tag_cache_limit_update BEFORE UPDATE ON local_tag_cache
         WHEN {new_bytes} > {max_entry_bytes} BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER local_tag_cache_budget_insert AFTER INSERT ON local_tag_cache BEGIN
             UPDATE local_tag_cache_budget SET used_bytes = used_bytes + {new_bytes}, entries = entries + 1
             WHERE singleton = 1;
             {trim}
         END;
         CREATE TRIGGER local_tag_cache_budget_update AFTER UPDATE ON local_tag_cache BEGIN
             UPDATE local_tag_cache_budget SET used_bytes = used_bytes + {new_bytes} - {old_bytes}
             WHERE singleton = 1;
             {trim}
         END;
         CREATE TRIGGER local_tag_cache_budget_delete AFTER DELETE ON local_tag_cache BEGIN
             UPDATE local_tag_cache_budget SET used_bytes = used_bytes - {old_bytes}, entries = entries - 1
             WHERE singleton = 1;
         END;
         {trim}"
    ))?;
    Ok(())
}

#[derive(Eq, PartialEq)]
pub(super) struct FileStamp {
    bytes: i64,
    modified: SystemTime,
    source: String,
}

impl FileStamp {
    pub(super) fn path(path: &Path, metadata: &fs::Metadata) -> Option<Self> {
        Self::new(metadata, stamp::path(path).ok()?.0)
    }

    pub(super) fn handle(file: &fs::File) -> Option<Self> {
        Self::new(&file.metadata().ok()?, stamp::handle(file).ok()?.0)
    }

    fn new(metadata: &fs::Metadata, source: String) -> Option<Self> {
        Some(Self {
            bytes: metadata.len().try_into().ok()?,
            modified: metadata.modified().ok()?,
            source,
        })
    }

    fn modified_key(&self) -> String {
        match self.modified.duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_nanos().to_string(),
            Err(before) => format!("-{}", before.duration().as_nanos()),
        }
    }
}

pub(super) struct Record {
    pub path: String,
    pub stamp: FileStamp,
    pub tags: Metadata,
}

pub(super) fn lookup_complete(
    connection: &Connection,
    path: &str,
    stamp: &FileStamp,
) -> Result<Option<Metadata>> {
    let mut statement = connection.prepare_cached(
        "SELECT title,artist,album,duration,native_metadata
         FROM local_tag_cache WHERE path=?1 AND bytes=?2 AND modified=?3
          AND native_metadata IS NOT NULL AND native_stamp=printf('%d:%s:%s',bytes,modified,?4)",
    )?;
    Ok(statement
        .query_row(
            params![path, stamp.bytes, stamp.modified_key(), stamp.source],
            |row| {
                Ok(Metadata {
                    title: row.get(0)?,
                    artist: row.get(1)?,
                    album: row.get(2)?,
                    duration: row.get(3)?,
                    native: Some(crate::storage::native_metadata::decode(row, 4)?),
                })
            },
        )
        .optional()?)
}

#[cfg(test)]
fn lookup(connection: &Connection, path: &str, stamp: &FileStamp) -> Result<Option<Metadata>> {
    Ok(connection
        .prepare_cached(
            "SELECT title, artist, album, duration FROM local_tag_cache
             WHERE path = ?1 AND bytes = ?2 AND modified = ?3",
        )?
        .query_row(params![path, stamp.bytes, stamp.modified_key()], |row| {
            Ok(Metadata {
                title: row.get(0)?,
                artist: row.get(1)?,
                album: row.get(2)?,
                duration: row.get(3)?,
                native: None,
            })
        })
        .optional()?)
}

pub(super) fn write(connection: &Connection, records: &[Record]) -> Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let mut statement = connection.prepare_cached(
        "INSERT INTO local_tag_cache (path, bytes, modified, title, artist, album, duration)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (path) DO UPDATE SET bytes = excluded.bytes, modified = excluded.modified,
                title = excluded.title, artist = excluded.artist, album = excluded.album,
                duration = excluded.duration",
    )?;
    for record in records {
        statement.execute(params![
            record.path,
            record.stamp.bytes,
            record.stamp.modified_key(),
            record.tags.title,
            record.tags.artist,
            record.tags.album,
            record.tags.duration,
        ])?;
        if let Some(native) = &record.tags.native {
            let mut details = connection.prepare_cached(
                "UPDATE local_tag_cache SET native_metadata=?4,native_stamp=printf('%d:%s:%s',bytes,modified,?5)
                 WHERE path=?1 AND bytes=?2 AND modified=?3"
            )?;
            details.execute(params![
                record.path,
                record.stamp.bytes,
                record.stamp.modified_key(),
                serde_json::to_string(native)?,
                record.stamp.source,
            ])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{MIGRATIONS, Store};

    fn record(path: &str, title: &str) -> Record {
        Record {
            path: path.into(),
            stamp: FileStamp {
                bytes: i64::MAX,
                modified: UNIX_EPOCH,
                source: "fixture".into(),
            },
            tags: Metadata {
                title: Some(title.into()),
                ..Metadata::default()
            },
        }
    }

    fn usage(connection: &Connection) -> (i64, i64) {
        let tally = connection
            .query_row(
                "SELECT entries, used_bytes FROM local_tag_cache_budget WHERE singleton = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .unwrap();
        let native: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('local_tag_cache') WHERE name='native_metadata')", [], |row| row.get(0)).unwrap();
        let bytes = entry_bytes("tag", native);
        assert_eq!(
            tally,
            connection
                .query_row(
                    &format!(
                        "SELECT count(*), coalesce(sum({bytes}), 0) FROM local_tag_cache AS tag"
                    ),
                    [],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                )
                .unwrap()
        );
        tally
    }

    #[test]
    fn budget_trims_insertions_and_updates_in_rowid_order() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(MIGRATION).unwrap();
        write(
            &connection,
            &[record("a", "a"), record("b", "b"), record("c", "c")],
        )
        .unwrap();
        let transaction = connection.transaction().unwrap();
        transaction.execute_batch(BUDGET_MIGRATION).unwrap();
        install_budget_with_limits(&transaction, 32, 2, 24).unwrap();
        transaction.commit().unwrap();
        assert_eq!(usage(&connection), (2, 22));
        assert!(
            lookup(&connection, "a", &record("a", "a").stamp)
                .unwrap()
                .is_none()
        );

        write(&connection, &[record("d", "d")]).unwrap();
        assert!(
            lookup(&connection, "b", &record("b", "b").stamp)
                .unwrap()
                .is_none()
        );
        write(&connection, &[record("d", "яяяяяя")]).unwrap();
        assert_eq!(usage(&connection), (1, 22));
        assert!(
            lookup(&connection, "c", &record("c", "c").stamp)
                .unwrap()
                .is_none()
        );
        write(&connection, &[record("d", "яяяяяяяя")]).unwrap();
        assert_eq!(
            lookup(&connection, "d", &record("d", "").stamp)
                .unwrap()
                .unwrap()
                .title
                .as_deref(),
            Some("яяяяяя")
        );
        assert_eq!(usage(&connection), (1, 22));

        let transaction = connection.transaction().unwrap();
        transaction
            .execute("DELETE FROM local_tag_cache WHERE path = 'd'", [])
            .unwrap();
        assert_eq!(usage(&transaction), (0, 0));
        transaction.rollback().unwrap();
        assert_eq!(usage(&connection), (1, 22));
    }

    #[test]
    fn extended_tag_cache_is_stamp_bound_bounded_and_rebuilt_from_old_rows() {
        use crate::storage::native_metadata::{self, NativeTrackMetadata};
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let db = store.connect().unwrap();
        let legacy = record("a", "Old title");
        write(&db, &[legacy]).unwrap();
        assert!(
            lookup_complete(&db, "a", &record("a", "").stamp)
                .unwrap()
                .is_none()
        );
        let mut now = record("a", "New title");
        now.tags.native = Some(NativeTrackMetadata {
            codec: Some("flac".into()),
            sample_rate_hz: Some(48000),
            ..Default::default()
        });
        write(&db, &[now]).unwrap();
        db.execute("INSERT INTO native_file(path,fingerprint,stamp,available) VALUES ('a','test','fixture',1)",[]).unwrap();
        assert_eq!(native_metadata::read_all(&db).unwrap().len(), 1);
        db.execute(
            "UPDATE native_file SET stamp='replacement' WHERE path='a'",
            [],
        )
        .unwrap();
        assert!(native_metadata::read_all(&db).unwrap().is_empty());
        db.execute("UPDATE native_file SET stamp='fixture' WHERE path='a'", [])
            .unwrap();
        assert_eq!(native_metadata::read_all(&db).unwrap().len(), 1);
        let mut replacement = record("a", "");
        replacement.stamp.source = "replacement".into();
        assert!(
            lookup_complete(&db, "a", &replacement.stamp)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            lookup_complete(&db, "a", &record("a", "").stamp)
                .unwrap()
                .unwrap()
                .native
                .unwrap()
                .sample_rate_hz,
            Some(48000)
        );
        assert!(usage(&db).1 > 128);
        db.execute(
            "UPDATE local_tag_cache SET bytes=44, modified='new' WHERE path='a'",
            [],
        )
        .unwrap();
        assert!(native_metadata::read_all(&db).unwrap().is_empty());
        db.execute("DELETE FROM local_tag_cache WHERE path='a'", [])
            .unwrap();
        assert_eq!(usage(&db), (0, 0));
    }

    #[test]
    fn migration_limits_preopened_legacy_writer_without_removing_imported_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let version = MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&BUDGET_MIGRATION))
            .unwrap();
        let previous = Store::versioned_fixture(directory.path(), version).unwrap();
        let legacy = previous.connect().unwrap();
        let oversized = record("long", &"я".repeat(MAX_ENTRY_BYTES / 2));
        write(&legacy, &[oversized]).unwrap();
        legacy.execute_batch(
            "INSERT INTO local_playlist (id, name) VALUES (1, 'Test');
             INSERT INTO local_playlist_track (playlist_id, ordinal, path, title, artist, duration, added)
             VALUES (1, 0, 'long', 'Imported title', 'Imported artist', 7, '2026-01-01');"
        ).unwrap();

        let store = Store::open(directory.path()).unwrap();
        let current = store.connect().unwrap();
        assert_eq!(usage(&current), (0, 0));
        write(&legacy, &[record("long", "cached title")]).unwrap();
        write(&legacy, &[record("long", &"я".repeat(MAX_ENTRY_BYTES / 2))]).unwrap();
        assert_eq!(
            lookup(&current, "long", &record("long", "").stamp)
                .unwrap()
                .unwrap()
                .title
                .as_deref(),
            Some("cached title")
        );
        assert_eq!(current.query_row(
            "SELECT title, artist, duration FROM local_playlist_track WHERE playlist_id = 1 AND ordinal = 0",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        ).unwrap(), ("Imported title".into(), "Imported artist".into(), 7));
        assert_eq!(usage(&current).0, 1);
    }
}
