use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};

use crate::music::lyrics::LyricsVersions;

use super::{Account, Result, Store};

const MAX_SNAPSHOT_ROWS: i64 = 128;
pub(super) const MAX_SNAPSHOT_BYTES: i64 = 8 * 1024 * 1024;

#[cfg(all(test, windows, feature = "capture"))]
static LYRICS_SNAPSHOT_BUSY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(all(test, windows, feature = "capture"))]
fn observe_lyrics_snapshot_busy(retries: i32) -> bool {
    LYRICS_SNAPSHOT_BUSY.store(true, std::sync::atomic::Ordering::Release);
    std::thread::sleep(std::time::Duration::from_millis(5));
    retries < 1600
}

pub(super) const MIGRATION: &str = "
CREATE TABLE lyrics_snapshot (
    key TEXT NOT NULL,
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    credential_ref TEXT NOT NULL,
    refresh_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (key, provider, profile_id, credential_ref)
) STRICT;
CREATE INDEX lyrics_snapshot_expiry ON lyrics_snapshot (expires_at);
CREATE TRIGGER remove_disconnected_lyrics AFTER DELETE ON account
BEGIN
    DELETE FROM lyrics_snapshot
    WHERE provider = old.provider AND profile_id = old.profile_id;
END;
CREATE TRIGGER remove_replaced_lyrics AFTER UPDATE OF credential_ref ON account
WHEN old.credential_ref <> new.credential_ref
BEGIN
    DELETE FROM lyrics_snapshot
    WHERE provider = old.provider AND profile_id = old.profile_id;
END;";

pub(super) const SNAPSHOT_BUDGET_MIGRATION: &str =
    "DELETE FROM lyrics_snapshot WHERE expires_at <= unixepoch()";

pub(crate) struct LyricsSnapshot {
    pub versions: LyricsVersions,
    pub fresh: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum LyricsSnapshotSave {
    Stored,
    Uncached,
    AccountChanged,
}

impl Store {
    #[cfg(all(test, windows, feature = "capture"))]
    pub(crate) fn lyrics_snapshot_busy_observed() -> bool {
        LYRICS_SNAPSHOT_BUSY.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn lyrics_snapshot(
        &self,
        key: &str,
        account: Option<&Account>,
        now: i64,
    ) -> Result<Option<LyricsSnapshot>> {
        let (provider, profile, credential) = scope(account);
        let data: Option<(String, bool)> = self.connect()?.query_row(
            "SELECT payload, refresh_at > ?5 FROM lyrics_snapshot
             WHERE key=?1 AND provider=?2 AND profile_id=?3 AND credential_ref=?4 AND expires_at > ?5
             AND (?2='' OR EXISTS (
                 SELECT 1 FROM account_source JOIN account USING(provider, profile_id)
                 WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4 AND NOT EXISTS (
                     SELECT 1 FROM music_revoked
                     WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4)))",
            params![key, provider, profile, credential, now],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        data.map(|(payload, fresh)| {
            Ok(LyricsSnapshot {
                versions: serde_json::from_str(&payload)?,
                fresh,
            })
        })
        .transpose()
    }

    pub(crate) fn save_lyrics_snapshot(
        &self,
        key: &str,
        account: Option<&Account>,
        now: i64,
        max_age: i64,
        versions: &LyricsVersions,
    ) -> Result<LyricsSnapshotSave> {
        let (provider, profile, credential) = scope(account);
        let expires_at = now.saturating_add(max_age);
        let refresh_at = expires_at.min(now.saturating_add(24 * 60 * 60));
        let payload = serde_json::to_string(versions)?;
        if payload.len() > MAX_SNAPSHOT_BYTES as usize {
            if let Some(account) = account
                && !self.lyrics_account_is_current(account)?
            {
                return Ok(LyricsSnapshotSave::AccountChanged);
            }
            return Ok(LyricsSnapshotSave::Uncached);
        }
        let mut connection = self.connect()?;
        #[cfg(all(test, windows, feature = "capture"))]
        if std::env::var_os("MEDIADEKA_TEST_LYRICS_PHASES").is_some() {
            connection.busy_handler(Some(observe_lyrics_snapshot_busy))?;
        }
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        purge_expired_lyrics(&tx, now)?;
        if expires_at <= now {
            if let Some(account) = account
                && !lyrics_account_is_current(&tx, account)?
            {
                return Ok(LyricsSnapshotSave::AccountChanged);
            }
            tx.execute(
                "DELETE FROM lyrics_snapshot
                 WHERE key=?1 AND provider=?2 AND profile_id=?3 AND credential_ref=?4",
                params![key, provider, profile, credential],
            )?;
            tx.commit()?;
            return Ok(LyricsSnapshotSave::Uncached);
        }
        let written = tx.execute(
            "INSERT OR REPLACE INTO lyrics_snapshot
                 (key, provider, profile_id, credential_ref, refresh_at, expires_at, payload)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 WHERE ?2='' OR EXISTS (
                 SELECT 1 FROM account_source JOIN account USING(provider, profile_id)
                 WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4 AND NOT EXISTS (
                     SELECT 1 FROM music_revoked
                     WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4))",
            params![
                key, provider, profile, credential, refresh_at, expires_at, payload
            ],
        )?;
        if written == 0 {
            if let Some(account) = account
                && !lyrics_account_is_current(&tx, account)?
            {
                return Ok(LyricsSnapshotSave::AccountChanged);
            }
            return Ok(LyricsSnapshotSave::Uncached);
        }
        let retained: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM lyrics_snapshot
             WHERE key=?1 AND provider=?2 AND profile_id=?3 AND credential_ref=?4)",
            params![key, provider, profile, credential],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(if retained {
            LyricsSnapshotSave::Stored
        } else {
            LyricsSnapshotSave::Uncached
        })
    }

    pub(crate) fn purge_expired_lyrics(&self, now: i64) -> Result<()> {
        purge_expired_lyrics(&self.connect()?, now)
    }

    pub(crate) fn lyrics_account_is_current(&self, account: &Account) -> Result<bool> {
        lyrics_account_is_current(&self.connect()?, account)
    }
}

fn lyrics_account_is_current(connection: &Connection, account: &Account) -> Result<bool> {
    let (provider, profile, credential) = scope(Some(account));
    Ok(connection.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM account_source JOIN account USING(provider, profile_id)
             WHERE provider=?1 AND profile_id=?2 AND credential_ref=?3 AND NOT EXISTS (
                 SELECT 1 FROM music_revoked
                 WHERE provider=?1 AND profile_id=?2 AND credential_ref=?3))",
        params![provider, profile, credential],
        |row| row.get(0),
    )?)
}

fn purge_expired_lyrics(connection: &Connection, now: i64) -> Result<()> {
    connection.execute("DELETE FROM lyrics_snapshot WHERE expires_at <= ?1", [now])?;
    Ok(())
}

pub(super) fn install_lyrics_snapshot_budget(connection: &Connection) -> Result<()> {
    let trim = format!(
        "DELETE FROM lyrics_snapshot WHERE rowid NOT IN (
            WITH recent AS (
                SELECT rowid, octet_length(payload) AS bytes FROM lyrics_snapshot
                WHERE octet_length(payload) <= {MAX_SNAPSHOT_BYTES}
                ORDER BY rowid DESC LIMIT {MAX_SNAPSHOT_ROWS}
            ), ranked AS (
                SELECT rowid, SUM(bytes) OVER (ORDER BY rowid DESC) AS bytes FROM recent
            )
            SELECT rowid FROM ranked WHERE bytes <= {MAX_SNAPSHOT_BYTES}
        );"
    );
    let enforce = format!("DELETE FROM lyrics_snapshot WHERE expires_at <= unixepoch(); {trim}");
    let max_rowid = i64::MAX;
    connection.execute_batch(&format!(
        "{trim}
         CREATE TRIGGER lyrics_snapshot_insert_size BEFORE INSERT ON lyrics_snapshot
         WHEN octet_length(NEW.payload) > {MAX_SNAPSHOT_BYTES}
         BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER lyrics_snapshot_update_size BEFORE UPDATE OF payload ON lyrics_snapshot
         WHEN octet_length(NEW.payload) > {MAX_SNAPSHOT_BYTES}
         BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER lyrics_snapshot_insert_budget AFTER INSERT ON lyrics_snapshot
         BEGIN {enforce} END;
         CREATE TRIGGER lyrics_snapshot_update_budget AFTER UPDATE OF payload ON lyrics_snapshot
         BEGIN
             UPDATE lyrics_snapshot SET rowid = (SELECT max(rowid) + 1 FROM lyrics_snapshot)
             WHERE rowid = NEW.rowid AND (SELECT max(rowid) FROM lyrics_snapshot) < {max_rowid};
             {enforce}
         END;"
    ))?;
    Ok(())
}

fn scope(account: Option<&Account>) -> (&str, &str, &str) {
    account.map_or(("", "", ""), |account| {
        (
            account.provider.as_str(),
            &account.profile.id,
            &account.credential_ref,
        )
    })
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::{
        music::lyrics::{Lyrics, Source, parse_lrc},
        providers::{Capabilities, ProviderId},
        storage::MIGRATIONS,
    };

    use super::*;

    fn pre_budget_schema() -> usize {
        MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&SNAPSHOT_BUDGET_MIGRATION))
            .unwrap()
    }

    fn unix_seconds() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    #[test]
    fn lyrics_snapshot_survives_reopen_and_expires() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let lyrics = Lyrics::plain(Source::Lrclib, "Контрольная строка");
        let limit = 2 * 24 * 60 * 60;
        let now = unix_seconds();
        assert_eq!(
            store
                .save_lyrics_snapshot("version A", None, now, limit, &lyrics.clone().into())
                .unwrap(),
            LyricsSnapshotSave::Stored
        );
        drop(store);
        let store = Store::open(profile.path()).unwrap();
        let cached = store
            .lyrics_snapshot("version A", None, now + 1)
            .unwrap()
            .unwrap();
        assert_eq!(cached.versions.preferred(), &lyrics);
        assert!(cached.fresh);
        assert!(
            !store
                .lyrics_snapshot("version A", None, now + limit - 1)
                .unwrap()
                .unwrap()
                .fresh
        );
        assert!(
            store
                .lyrics_snapshot("version B", None, now + 1)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .lyrics_snapshot("version A", None, now + limit)
                .unwrap()
                .is_none()
        );
        store.purge_expired_lyrics(now + limit).unwrap();
    }

    #[test]
    fn lyrics_snapshot_keeps_both_versions_and_reads_the_legacy_shape() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let synchronized = parse_lrc(Source::Lrclib, "[00:02.50]Строка с меткой").unwrap();
        let plain = Lyrics::plain(Source::Lrclib, "Отдельная строка без метки");
        let legacy = serde_json::to_string(&synchronized).unwrap();
        let now = unix_seconds();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO lyrics_snapshot VALUES ('old','','','',?1,?2,?3)",
                params![now + 10, now + 20, legacy],
            )
            .unwrap();
        let restored = store
            .lyrics_snapshot("old", None, now + 2)
            .unwrap()
            .unwrap()
            .versions;
        assert_eq!(restored.preferred(), &synchronized);
        assert!(restored.alternate_plain().is_none());

        let versions = LyricsVersions::from_source(synchronized.clone(), Some(plain.clone()));
        assert_eq!(
            store
                .save_lyrics_snapshot("both", None, now + 2, 20, &versions)
                .unwrap(),
            LyricsSnapshotSave::Stored
        );
        drop(store);
        let reopened = Store::open(profile.path()).unwrap();
        let restored = reopened
            .lyrics_snapshot("both", None, now + 3)
            .unwrap()
            .unwrap()
            .versions;
        assert_eq!(restored.preferred(), &synchronized);
        assert_eq!(restored.alternate_plain(), Some(&plain));
        let payload: String = reopened
            .connect()
            .unwrap()
            .query_row(
                "SELECT payload FROM lyrics_snapshot WHERE key='both'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Lyrics>(&payload).unwrap(),
            synchronized
        );
    }

    #[test]
    fn lyrics_snapshot_migration_trims_legacy_rows_and_refresh_moves_a_key_to_newest() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::versioned_fixture(profile.path(), pre_budget_schema()).unwrap();
        let versions: LyricsVersions = Lyrics::plain(Source::Lrclib, "Сохранённый текст").into();
        let payload = serde_json::to_string(&versions).unwrap();
        let now = unix_seconds();
        let mut connection = store.connect().unwrap();
        let transaction = connection.transaction().unwrap();
        for rank in 0..MAX_SNAPSHOT_ROWS + 3 {
            transaction
                .execute(
                    "INSERT INTO lyrics_snapshot VALUES (?1, '', '', '', ?2, ?3, ?4)",
                    params![rank.to_string(), now + 60, i64::MAX, payload],
                )
                .unwrap();
        }
        transaction
            .execute(
                "INSERT INTO lyrics_snapshot VALUES ('expired', '', '', '', ?1, ?1, ?2)",
                params![now - 1, payload],
            )
            .unwrap();
        transaction.commit().unwrap();
        drop(connection);

        let store = Store::open(profile.path()).unwrap();
        let count = store
            .connect()
            .unwrap()
            .query_row("SELECT count(*) FROM lyrics_snapshot", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        assert_eq!(count, MAX_SNAPSHOT_ROWS);
        assert!(store.lyrics_snapshot("2", None, now).unwrap().is_none());
        assert!(store.lyrics_snapshot("3", None, now).unwrap().is_some());
        for key in ["3", "fresh"] {
            assert_eq!(
                store
                    .save_lyrics_snapshot(key, None, now, 60, &versions)
                    .unwrap(),
                LyricsSnapshotSave::Stored
            );
        }
        assert!(store.lyrics_snapshot("4", None, now).unwrap().is_none());
        assert!(store.lyrics_snapshot("3", None, now).unwrap().is_some());
        assert!(store.lyrics_snapshot("fresh", None, now).unwrap().is_some());
        assert_eq!(
            store
                .save_lyrics_snapshot("already-expired", None, now, 0, &versions)
                .unwrap(),
            LyricsSnapshotSave::Uncached
        );
        assert!(store.lyrics_snapshot("5", None, now).unwrap().is_some());
        assert!(
            store
                .lyrics_snapshot("already-expired", None, now)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store
                .save_lyrics_snapshot("crossed-expiry", None, now - 2, 1, &versions)
                .unwrap(),
            LyricsSnapshotSave::Uncached
        );
        assert!(store.lyrics_snapshot("5", None, now).unwrap().is_some());
    }

    #[test]
    fn lyrics_snapshot_budget_applies_to_a_pre_migration_upsert_connection() {
        let profile = tempfile::tempdir().unwrap();
        let previous = Store::versioned_fixture(profile.path(), pre_budget_schema()).unwrap();
        let legacy = previous.connect().unwrap();
        let now = unix_seconds();
        legacy
            .pragma_update(None, "recursive_triggers", true)
            .unwrap();
        let mut upsert = legacy.prepare(
            "INSERT INTO lyrics_snapshot
                 (key, provider, profile_id, credential_ref, refresh_at, expires_at, payload)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 WHERE ?2='' OR EXISTS (
                 SELECT 1 FROM account_source JOIN account USING(provider, profile_id)
                 WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4 AND NOT EXISTS (
                     SELECT 1 FROM music_revoked
                     WHERE provider=?2 AND profile_id=?3 AND credential_ref=?4))
             ON CONFLICT(key, provider, profile_id, credential_ref) DO UPDATE SET
                 refresh_at=excluded.refresh_at, expires_at=excluded.expires_at, payload=excluded.payload",
        ).unwrap();
        let mut put = |key: &str, payload: &str, expires_at: i64| {
            let refresh_at = expires_at.min(now + 24 * 60 * 60);
            upsert
                .execute(params![key, "", "", "", refresh_at, expires_at, payload])
                .unwrap()
        };
        let base: LyricsVersions = Lyrics::plain(Source::Lrclib, "Первоначальный текст").into();
        let initial = serde_json::to_string(&base).unwrap();
        for rank in 0..MAX_SNAPSHOT_ROWS {
            assert_eq!(put(&rank.to_string(), &initial, i64::MAX), 1);
        }

        let store = Store::open(profile.path()).unwrap();
        let refreshed: LyricsVersions = Lyrics::plain(Source::Lrclib, "Обновлённый текст").into();
        assert_eq!(
            put("0", &serde_json::to_string(&refreshed).unwrap(), i64::MAX),
            1
        );
        assert_eq!(put("fresh", &initial, i64::MAX), 1);
        assert!(store.lyrics_snapshot("1", None, now).unwrap().is_none());
        assert_eq!(
            store
                .lyrics_snapshot("0", None, now)
                .unwrap()
                .unwrap()
                .versions,
            refreshed
        );

        let oversized = "я".repeat(MAX_SNAPSHOT_BYTES as usize / 2 + 1);
        assert_eq!(put("0", &oversized, i64::MAX), 0);
        assert_eq!(put("not-stored", &oversized, i64::MAX), 0);
        assert_eq!(
            legacy
                .execute(
                    "UPDATE lyrics_snapshot SET payload=?1 WHERE key='0'",
                    [&oversized]
                )
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .lyrics_snapshot("0", None, now)
                .unwrap()
                .unwrap()
                .versions,
            refreshed
        );
        assert!(
            store
                .lyrics_snapshot("not-stored", None, now)
                .unwrap()
                .is_none()
        );

        assert_eq!(put("expired-input", &initial, now - 1), 1);
        assert!(store.lyrics_snapshot("2", None, now).unwrap().is_some());
        legacy
            .execute(
                "UPDATE lyrics_snapshot SET expires_at=?1 WHERE key='0'",
                [now - 1],
            )
            .unwrap();
        assert_eq!(put("after-expiry", &initial, i64::MAX), 1);
        assert!(store.lyrics_snapshot("2", None, now).unwrap().is_some());
        let expired: i64 = legacy
            .query_row(
                "SELECT count(*) FROM lyrics_snapshot WHERE key IN ('0', 'expired-input')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(expired, 0);

        let large: LyricsVersions =
            Lyrics::plain(Source::Lrclib, &"я".repeat(MAX_SNAPSHOT_BYTES as usize / 4)).into();
        let payload = serde_json::to_string(&large).unwrap();
        for key in ["first-large", "second-large"] {
            assert_eq!(put(key, &payload, i64::MAX), 1);
        }
        assert!(
            store
                .lyrics_snapshot("first-large", None, now)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .lyrics_snapshot("second-large", None, now)
                .unwrap()
                .is_some()
        );
        let (rows, bytes): (i64, i64) = legacy
            .query_row(
                "SELECT count(*), sum(octet_length(payload)) FROM lyrics_snapshot",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(rows <= MAX_SNAPSHOT_ROWS && bytes <= MAX_SNAPSHOT_BYTES);
    }

    #[test]
    fn lyrics_snapshot_budget_measures_bytes_and_oversize_keeps_only_current_results() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let now = unix_seconds();
        let large: LyricsVersions =
            Lyrics::plain(Source::Lrclib, &"я".repeat(MAX_SNAPSHOT_BYTES as usize / 4)).into();
        for key in ["first", "second"] {
            assert_eq!(
                store
                    .save_lyrics_snapshot(key, None, now, 60, &large)
                    .unwrap(),
                LyricsSnapshotSave::Stored
            );
        }
        assert!(
            store
                .lyrics_snapshot("first", None, now + 1)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .lyrics_snapshot("second", None, now + 1)
                .unwrap()
                .is_some()
        );

        let capabilities = Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        };
        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO account VALUES ('spotify', 'fixture', 'Fixture', ?1, 'current')",
                [serde_json::to_string(&capabilities).unwrap()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO account_source VALUES ('spotify', 'fixture')",
                [],
            )
            .unwrap();
        let account = store
            .account(ProviderId::Spotify, "fixture")
            .unwrap()
            .unwrap();
        let retired = Account {
            credential_ref: "retired".into(),
            ..account.clone()
        };
        let small: LyricsVersions = Lyrics::plain(Source::Lrclib, "Записанный текст").into();
        assert_eq!(
            store
                .save_lyrics_snapshot("private", Some(&account), now, 60, &small)
                .unwrap(),
            LyricsSnapshotSave::Stored
        );
        let oversize: LyricsVersions =
            Lyrics::plain(Source::Lrclib, &"я".repeat(MAX_SNAPSHOT_BYTES as usize / 2)).into();
        let fresh = store
            .save_lyrics_snapshot("private", Some(&account), now + 1, 60, &oversize)
            .unwrap();
        assert_eq!(fresh, LyricsSnapshotSave::Uncached);
        let stale = store
            .save_lyrics_snapshot("retired", Some(&retired), now + 1, 60, &oversize)
            .unwrap();
        assert_eq!(stale, LyricsSnapshotSave::AccountChanged);
        assert_eq!(
            store
                .lyrics_snapshot("private", Some(&account), now + 1)
                .unwrap()
                .unwrap()
                .versions,
            small
        );
        assert!(
            store
                .lyrics_snapshot("private", None, now + 1)
                .unwrap()
                .is_none()
        );
    }
}
