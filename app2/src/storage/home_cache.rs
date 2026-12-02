use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::providers::{Home, ProviderId};

use super::{Account, Result, Store, commit_if_current};

#[cfg(test)]
pub(crate) static HOME_CACHE_BUSY_OBSERVED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) const CONNECTED_FEED_TEST_CHILD: &str = "MEDIADEKA_TEST_CONNECTED_FEED_POOLS";

#[cfg(test)]
fn observe_home_cache_busy(attempt: i32) -> bool {
    HOME_CACHE_BUSY_OBSERVED.store(true, std::sync::atomic::Ordering::Release);
    std::thread::sleep(Duration::from_millis(5));
    attempt < 500
}

const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;

pub(super) const SNAPSHOT_BUDGET_MIGRATION: &str = "DELETE FROM home_cache
    WHERE kind = 'account' AND NOT EXISTS (
        SELECT 1 FROM account_source
        WHERE provider = home_cache.provider AND profile_id = home_cache.profile_id
    )";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum CacheScope<'a> {
    Guest,
    Account(ProviderId, &'a str),
}

impl<'a> CacheScope<'a> {
    fn key(self) -> (&'static str, &'static str, &'a str) {
        match self {
            Self::Guest => ("guest", ProviderId::YouTubeMusic.as_str(), ""),
            Self::Account(provider, profile_id) => ("account", provider.as_str(), profile_id),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Snapshot {
    pub home: Home,
    pub received_at_ms: i64,
}

impl Snapshot {
    pub(crate) fn received(home: Home) -> Self {
        Self {
            home,
            received_at_ms: unix_time_ms(),
        }
    }

    pub(crate) fn is_recent(&self, max_age: Duration) -> bool {
        let now = unix_time_ms();
        let minimum = now.saturating_sub(max_age.as_millis().min(i64::MAX as u128) as i64);
        self.received_at_ms > 0 && (minimum..=now).contains(&self.received_at_ms)
    }
}

impl Store {
    pub(crate) fn cache(&self, scope: CacheScope<'_>) -> Result<Option<Snapshot>> {
        read_cache(&self.connect()?, scope)
    }

    pub(crate) fn save_session_cache<T>(
        &self,
        scope: CacheScope<'_>,
        snapshot: &Snapshot,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<()> {
        self.save_cache_inner(scope, snapshot, true, permit)
    }

    // Fixtures exercise cache isolation even for profiles that have not signed in.
    #[cfg(test)]
    pub(crate) fn save_cache<T>(
        &self,
        scope: CacheScope<'_>,
        snapshot: &Snapshot,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<()> {
        self.save_cache_inner(scope, snapshot, false, permit)
    }

    fn save_cache_inner<T>(
        &self,
        scope: CacheScope<'_>,
        snapshot: &Snapshot,
        require_connection: bool,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<()> {
        let payload = serde_json::to_string(&snapshot.home)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write_cache(&transaction, scope, snapshot, &payload, require_connection)?;
        commit_if_current(transaction, permit)?;
        Ok(())
    }

    pub(crate) fn save_bound_cache<T>(
        &self,
        account: &Account,
        snapshot: &Snapshot,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<bool> {
        let payload = serde_json::to_string(&snapshot.home)?;
        let mut connection = self.connect()?;
        #[cfg(test)]
        if std::env::var_os(CONNECTED_FEED_TEST_CHILD).is_some() {
            connection.busy_handler(Some(observe_home_cache_busy))?;
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !current_binding(&transaction, account)? {
            return Ok(false);
        }
        let scope = CacheScope::Account(account.provider, &account.profile.id);
        write_cache(&transaction, scope, snapshot, &payload, true)?;
        commit_if_current(transaction, permit)
    }

    pub(crate) fn merge_bound_cache<T, R>(
        &self,
        account: &Account,
        merge: impl FnOnce(Option<&Home>) -> (Home, R),
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<Option<(Snapshot, R)>> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !current_binding(&transaction, account)? {
            return Ok(None);
        }
        let scope = CacheScope::Account(account.provider, &account.profile.id);
        let previous = read_cache(&transaction, scope)?;
        let (home, result) = merge(previous.as_ref().map(|snapshot| &snapshot.home));
        let snapshot = Snapshot::received(home);
        let payload = serde_json::to_string(&snapshot.home)?;
        write_cache(&transaction, scope, &snapshot, &payload, true)?;
        if !commit_if_current(transaction, permit)? {
            return Ok(None);
        }
        Ok(Some((snapshot, result)))
    }

    pub(crate) fn merge_session_cache<T, R>(
        &self,
        scope: CacheScope<'_>,
        merge: impl FnOnce(Option<&Home>) -> (Home, R),
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<(Snapshot, R)> {
        let mut connection = self.connect()?;
        // Serialize the read and write so overlapping partial updates keep each other's shelves.
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = read_cache(&transaction, scope)?;
        let (home, result) = merge(previous.as_ref().map(|snapshot| &snapshot.home));
        let snapshot = Snapshot::received(home);
        let payload = serde_json::to_string(&snapshot.home)?;
        write_cache(&transaction, scope, &snapshot, &payload, true)?;
        commit_if_current(transaction, permit)?;
        Ok((snapshot, result))
    }
}

fn current_binding(connection: &Connection, account: &Account) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
         WHERE provider = ?1 AND profile_id = ?2 AND credential_ref = ?3 AND NOT EXISTS (
             SELECT 1 FROM music_revoked WHERE provider = ?1 AND profile_id = ?2 AND credential_ref = ?3))",
        params![account.provider.as_str(), account.profile.id, account.credential_ref],
        |row| row.get(0),
    )?)
}

fn read_cache(connection: &Connection, scope: CacheScope<'_>) -> Result<Option<Snapshot>> {
    let (kind, provider, profile_id) = scope.key();
    let snapshot = connection
        .query_row(
            "SELECT received_at_ms, payload FROM home_cache
             WHERE kind = ?1 AND provider = ?2 AND profile_id = ?3",
            params![kind, provider, profile_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    snapshot
        .map(|(received_at_ms, payload)| {
            Ok(Snapshot {
                home: serde_json::from_str(&payload)?,
                received_at_ms,
            })
        })
        .transpose()
}

fn write_cache(
    connection: &Connection,
    scope: CacheScope<'_>,
    snapshot: &Snapshot,
    payload: &str,
    require_connection: bool,
) -> Result<()> {
    let (kind, provider, profile_id) = scope.key();
    connection.execute(
        "INSERT INTO home_cache (kind, provider, profile_id, received_at_ms, payload)
         SELECT ?1, ?2, ?3, ?4, ?5
         WHERE NOT ?6 OR CASE WHEN ?1 = 'guest' THEN NOT EXISTS (
             SELECT 1 FROM account_source WHERE provider = ?2
         ) ELSE EXISTS (
             SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
             WHERE provider = ?2 AND profile_id = ?3 AND NOT EXISTS (
                 SELECT 1 FROM music_revoked
                 WHERE provider = ?2 AND profile_id = ?3 AND credential_ref = account.credential_ref
             )
         ) END
         ON CONFLICT (kind, provider, profile_id) DO UPDATE SET
            received_at_ms = excluded.received_at_ms, payload = excluded.payload
         WHERE excluded.received_at_ms >= home_cache.received_at_ms",
        params![
            kind,
            provider,
            profile_id,
            snapshot.received_at_ms,
            payload,
            require_connection
        ],
    )?;
    Ok(())
}

pub(super) fn install_home_snapshot_budget(connection: &Connection) -> Result<()> {
    let providers = ProviderId::ALL
        .map(|provider| format!("'{}'", provider.as_str()))
        .join(", ");
    let unsupported = format!("provider NOT IN ({providers})");
    let rejected = format!("octet_length(NEW.payload) > {MAX_SNAPSHOT_BYTES} OR NEW.{unsupported}");
    let retire = "DELETE FROM home_cache WHERE kind = 'account'
                  AND provider = OLD.provider AND profile_id = OLD.profile_id;";
    connection.execute_batch(&format!(
        "DELETE FROM home_cache WHERE octet_length(payload) > {MAX_SNAPSHOT_BYTES} OR {unsupported};
         CREATE TRIGGER home_snapshot_insert_budget BEFORE INSERT ON home_cache
         WHEN {rejected} BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER home_snapshot_update_budget BEFORE UPDATE OF payload, provider ON home_cache
         WHEN {rejected} BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER home_snapshot_rebind AFTER UPDATE OF profile_id ON account_source
         WHEN OLD.profile_id <> NEW.profile_id BEGIN {retire} END;
         CREATE TRIGGER home_snapshot_disconnect AFTER DELETE ON account_source
         BEGIN {retire} END;"
    ))?;
    Ok(())
}

fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |value| value.as_millis().min(i64::MAX as u128) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIND: &str = "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)
        ON CONFLICT (provider) DO UPDATE SET profile_id = excluded.profile_id";

    fn snapshot(title: String, received_at_ms: i64) -> Snapshot {
        Snapshot {
            home: Home {
                title,
                items: Vec::new(),
                sections: Vec::new(),
            },
            received_at_ms,
        }
    }

    #[test]
    fn migration_bounds_home_snapshots_for_open_legacy_writer() {
        let directory = tempfile::tempdir().unwrap();
        let version = super::super::MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&SNAPSHOT_BUDGET_MIGRATION))
            .unwrap();
        let previous = Store::versioned_fixture(directory.path(), version).unwrap();
        let legacy = previous.connect().unwrap();
        let guest = CacheScope::Guest;
        let live = snapshot(String::new(), 1);
        let payload = serde_json::to_string(&live.home).unwrap();
        let oversized = snapshot("я".repeat(MAX_SNAPSHOT_BYTES / 2), 2);
        let oversized_payload = serde_json::to_string(&oversized.home).unwrap();
        assert!(oversized.home.title.chars().count() < MAX_SNAPSHOT_BYTES);
        write_cache(&legacy, guest, &live, &payload, true).unwrap();

        for provider in ProviderId::ALL {
            legacy
                .execute(
                    "INSERT INTO account VALUES (?1, 'active', 'Fixture', '{}', 'test')",
                    [provider.as_str()],
                )
                .unwrap();
            legacy.execute(BIND, [provider.as_str(), "active"]).unwrap();
            let scope = CacheScope::Account(provider, "active");
            write_cache(&legacy, scope, &live, &payload, true).unwrap();
        }
        let spotify = ProviderId::Spotify;
        let active = CacheScope::Account(spotify, "active");
        let detached = CacheScope::Account(spotify, "detached");
        write_cache(&legacy, active, &oversized, &oversized_payload, true).unwrap();
        write_cache(&legacy, detached, &live, &payload, false).unwrap();
        legacy
            .execute_batch(
                "INSERT INTO account VALUES ('unsupported', 'active', 'Fixture', '{}', 'test');
                 INSERT INTO account_source VALUES ('unsupported', 'active');",
            )
            .unwrap();
        let unsupported =
            "INSERT INTO home_cache VALUES ('account', 'unsupported', 'active', 1, ?1)";
        legacy.execute(unsupported, [&payload]).unwrap();
        assert_eq!(previous.cache(active).unwrap(), Some(oversized.clone()));
        assert_eq!(previous.cache(detached).unwrap(), Some(live.clone()));

        let store = Store::open(directory.path()).unwrap();
        assert_eq!(store.cache(active).unwrap(), None);
        assert_eq!(store.cache(detached).unwrap(), None);
        assert_eq!(store.cache(guest).unwrap(), Some(live.clone()));
        assert_eq!(legacy.execute(unsupported, [&payload]).unwrap(), 0);

        let at_limit = snapshot("x".repeat(MAX_SNAPSHOT_BYTES - payload.len()), 1);
        let exact_payload = serde_json::to_string(&at_limit.home).unwrap();
        assert_eq!(exact_payload.len(), MAX_SNAPSHOT_BYTES);
        write_cache(&legacy, active, &at_limit, &exact_payload, true).unwrap();
        write_cache(&legacy, active, &oversized, &oversized_payload, true).unwrap();
        assert_eq!(legacy.execute(
            "UPDATE home_cache SET payload = ?1 WHERE kind = 'account' AND provider = 'spotify' AND profile_id = 'active'",
            [&oversized_payload],
        ).unwrap(), 0);
        assert_eq!(store.cache(active).unwrap(), Some(at_limit));
        let occupancy: (i64, i64, i64) = legacy
            .query_row(
                "SELECT COUNT(*), SUM(octet_length(payload)), MAX(octet_length(payload)) FROM home_cache",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let scopes = i64::try_from(ProviderId::ALL.len() + 1).unwrap();
        let limit = i64::try_from(MAX_SNAPSHOT_BYTES).unwrap();
        let fixture_bytes = i64::try_from(payload.len()).unwrap();
        assert_eq!(
            occupancy,
            (scopes, limit + (scopes - 1) * fixture_bytes, limit)
        );
        assert!(occupancy.1 <= scopes * limit);

        legacy
            .execute(
                "INSERT INTO account VALUES (?1, 'replacement', 'Fixture', '{}', 'test')",
                [spotify.as_str()],
            )
            .unwrap();
        legacy
            .execute(BIND, [spotify.as_str(), "replacement"])
            .unwrap();
        write_cache(&legacy, active, &live, &payload, true).unwrap();
        assert_eq!(store.cache(active).unwrap(), None);
        let replacement = CacheScope::Account(spotify, "replacement");
        write_cache(&legacy, replacement, &live, &payload, true).unwrap();
        assert_eq!(store.cache(replacement).unwrap(), Some(live.clone()));
        legacy
            .execute(
                "DELETE FROM account_source WHERE provider = ?1",
                [spotify.as_str()],
            )
            .unwrap();
        write_cache(&legacy, replacement, &live, &payload, true).unwrap();
        assert_eq!(store.cache(replacement).unwrap(), None);
        assert_eq!(store.cache(guest).unwrap(), Some(live.clone()));
        assert_eq!(
            store
                .cache(CacheScope::Account(ProviderId::YouTubeMusic, "active"))
                .unwrap(),
            Some(live)
        );
    }

    #[test]
    fn oversized_merge_returns_fresh_home_and_preserves_offline_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let initial = snapshot("offline".into(), 1);
        store
            .save_session_cache(CacheScope::Guest, &initial, || Some(()))
            .unwrap();
        let oversized = snapshot("я".repeat(MAX_SNAPSHOT_BYTES / 2), 2).home;
        let (fresh, ()) = store
            .merge_session_cache(
                CacheScope::Guest,
                |previous| {
                    assert_eq!(previous, Some(&initial.home));
                    (oversized.clone(), ())
                },
                || Some(()),
            )
            .unwrap();
        assert_eq!(fresh.home, oversized);
        let reopened = Store::open(directory.path()).unwrap();
        assert_eq!(reopened.cache(CacheScope::Guest).unwrap(), Some(initial));
    }
}
