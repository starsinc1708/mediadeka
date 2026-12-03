use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::model::reference::{yandex_track_id, yandex_valid_track_id};

use super::{Result, Store};

pub(super) const MIGRATION: &str = "
    CREATE TABLE antislop_setting (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
    ) STRICT;
    CREATE TABLE antislop_track (
        ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
        track_id TEXT NOT NULL UNIQUE CHECK (
            length(track_id) BETWEEN 1 AND 20
            AND track_id NOT GLOB '*[^0-9]*'
            AND track_id GLOB '*[1-9]*'
        ),
        title TEXT NOT NULL,
        artist TEXT NOT NULL,
        restored INTEGER NOT NULL DEFAULT 0 CHECK (restored IN (0, 1))
    ) STRICT;
    CREATE INDEX antislop_exclusion_order ON antislop_track(ordinal) WHERE restored = 0;";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AntislopTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
}

impl Store {
    pub(crate) fn antislop_enabled(&self) -> Result<bool> {
        enabled(&self.connect()?)
    }

    pub(crate) fn set_antislop_enabled(&self, enabled: bool) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO antislop_setting (singleton, enabled) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET enabled = excluded.enabled",
            [enabled],
        )?;
        Ok(())
    }

    pub(crate) fn antislop_exclusions(&self) -> Result<Vec<AntislopTrack>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT track_id, title, artist FROM antislop_track
             WHERE restored = 0 ORDER BY ordinal DESC",
        )?;
        let rows = query.query_map([], |row| {
            Ok(AntislopTrack {
                id: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn restore_antislop_track(&self, id: &str) -> Result<bool> {
        if !valid_id(id) {
            return Ok(false);
        }
        let updated = self.connect()?.execute(
            "UPDATE antislop_track SET restored = 1 WHERE track_id = ?1 AND restored = 0",
            [id],
        )?;
        Ok(updated != 0)
    }

    pub(crate) fn record_antislop_exclusions(
        &self,
        tracks: &[AntislopTrack],
        cancelled: &AtomicBool,
    ) -> Result<HashSet<String>> {
        let mut suppressed = HashSet::new();
        if tracks.is_empty() || cancelled.load(Ordering::Relaxed) {
            return Ok(suppressed);
        }

        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cancelled.load(Ordering::Relaxed) || !enabled(&transaction)? {
            return Ok(suppressed);
        }

        {
            let mut upsert = transaction.prepare(
                "INSERT INTO antislop_track (track_id, title, artist) VALUES (?1, ?2, ?3)
                 ON CONFLICT (track_id) DO UPDATE SET
                    ordinal = excluded.ordinal, title = excluded.title, artist = excluded.artist
                 WHERE antislop_track.restored = 0",
            )?;
            for track in tracks.iter().filter(|track| valid_id(&track.id)) {
                if upsert.execute(params![track.id, track.title, track.artist])? != 0 {
                    suppressed.insert(track.id.clone());
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Ok(HashSet::new());
        }
        transaction.commit()?;
        Ok(suppressed)
    }
}

fn enabled(connection: &Connection) -> Result<bool> {
    Ok(connection
        .query_row("SELECT enabled FROM antislop_setting", [], |row| row.get(0))
        .optional()?
        .unwrap_or(false))
}

fn valid_id(id: &str) -> bool {
    yandex_track_id(id) == id && yandex_valid_track_id(id) && id.bytes().any(|byte| byte != b'0')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{MIGRATIONS, Startup};

    fn track(id: &str, title: &str) -> AntislopTrack {
        AntislopTrack {
            id: id.into(),
            title: title.into(),
            artist: "Artist".into(),
        }
    }

    #[test]
    fn antislop_migrates_disabled_and_persists_exact_track_restoration() {
        let directory = tempfile::tempdir().unwrap();
        let old_version = MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&MIGRATION))
            .unwrap();
        let previous = Store::versioned_fixture(directory.path(), old_version).unwrap();
        assert!(previous.use_guest(|| Some(())).unwrap());
        let store = Store::open(directory.path()).unwrap();
        assert!(matches!(store.startup().unwrap(), Startup::Guest));
        assert!(!store.antislop_enabled().unwrap());

        let first = track("123", "First");
        let second = track("1234", "Second");
        let qualified = track("123:45", "Invalid");
        let zero = track("0", "Invalid");
        let active = AtomicBool::new(false);
        assert!(
            store
                .record_antislop_exclusions(std::slice::from_ref(&first), &active)
                .unwrap()
                .is_empty()
        );
        assert!(store.antislop_exclusions().unwrap().is_empty());

        store.set_antislop_enabled(true).unwrap();
        let reopened = Store::open(directory.path()).unwrap();
        assert!(reopened.antislop_enabled().unwrap());
        assert!(
            reopened
                .record_antislop_exclusions(std::slice::from_ref(&first), &AtomicBool::new(true))
                .unwrap()
                .is_empty()
        );
        assert!(reopened.antislop_exclusions().unwrap().is_empty());
        assert_eq!(
            reopened
                .record_antislop_exclusions(
                    &[first.clone(), qualified, second.clone(), zero],
                    &active
                )
                .unwrap(),
            HashSet::from([first.id.clone(), second.id.clone()])
        );
        assert_eq!(
            reopened.antislop_exclusions().unwrap(),
            [second.clone(), first.clone()]
        );
        let updated = track(&first.id, "Updated");
        reopened
            .record_antislop_exclusions(std::slice::from_ref(&updated), &active)
            .unwrap();
        assert_eq!(
            reopened.antislop_exclusions().unwrap(),
            [updated, second.clone()]
        );
        assert!(!reopened.restore_antislop_track("123:45").unwrap());
        assert!(reopened.restore_antislop_track(&first.id).unwrap());
        assert!(!store.restore_antislop_track(&first.id).unwrap());

        reopened.set_antislop_enabled(false).unwrap();
        let reopened = Store::open(directory.path()).unwrap();
        assert!(!reopened.antislop_enabled().unwrap());
        assert_eq!(
            reopened.antislop_exclusions().unwrap().as_slice(),
            std::slice::from_ref(&second)
        );
        reopened.set_antislop_enabled(true).unwrap();
        assert_eq!(
            reopened
                .record_antislop_exclusions(&[first, second.clone()], &active)
                .unwrap(),
            HashSet::from([second.id.clone()])
        );
        assert_eq!(reopened.antislop_exclusions().unwrap(), [second]);

        let other_profile = tempfile::tempdir().unwrap();
        let other = Store::open(other_profile.path()).unwrap();
        assert!(!other.antislop_enabled().unwrap());
        assert!(other.antislop_exclusions().unwrap().is_empty());
    }
}
