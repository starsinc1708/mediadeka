use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Transaction, TransactionBehavior, params};

use crate::{
    playlist::Playlist,
    providers::collections::Collection,
    storage::{Account, Result, Store, StoreError},
};

use super::{CatalogSave, account_binding_is_current, catalog_generation};

pub(in crate::storage) const SYNC_MIGRATION: &str = "
    CREATE TABLE sync_generation (
        scope_id INTEGER PRIMARY KEY AUTOINCREMENT,
        provider TEXT NOT NULL,
        profile_id TEXT NOT NULL,
        region TEXT NOT NULL,
        slot TEXT NOT NULL,
        attempt INTEGER NOT NULL DEFAULT 1,
        published INTEGER,
        UNIQUE (provider, profile_id, region, slot),
        FOREIGN KEY (provider, profile_id) REFERENCES account ON DELETE CASCADE
    ) STRICT;
    CREATE TABLE staged_item (
        scope_id INTEGER NOT NULL REFERENCES sync_generation ON DELETE CASCADE,
        generation INTEGER NOT NULL,
        ordinal INTEGER NOT NULL,
        native_id TEXT NOT NULL CHECK(length(trim(native_id)) > 0),
        PRIMARY KEY (scope_id, generation, ordinal)
    ) STRICT, WITHOUT ROWID;
    CREATE VIEW remote_membership AS
        SELECT provider,profile_id,region,slot,generation,ordinal,native_id
        FROM sync_generation JOIN staged_item USING(scope_id)
             JOIN account_source USING(provider,profile_id)
        WHERE generation=published;
    CREATE TRIGGER sync_revoke AFTER INSERT ON music_revoked BEGIN
        DELETE FROM sync_generation WHERE provider=NEW.provider AND profile_id=NEW.profile_id;
    END;
    CREATE TRIGGER sync_revoke_update AFTER UPDATE ON music_revoked BEGIN
        DELETE FROM sync_generation WHERE provider=NEW.provider AND profile_id=NEW.profile_id;
    END;
    CREATE TRIGGER sync_evict AFTER DELETE ON music_snapshot BEGIN
        DELETE FROM sync_generation WHERE provider=OLD.provider AND profile_id=OLD.profile_id
          AND region=OLD.region AND slot=OLD.slot;
    END;";

pub(crate) struct LibrarySync<'a> {
    store: &'a Store,
    account: &'a Account,
    region: &'a str,
    slot: &'a str,
    scope: i64,
    attempt: i64,
}

impl Store {
    pub(crate) fn begin_library_sync<'a>(
        &'a self,
        account: &'a Account,
        region: &'a str,
        slot: &'a str,
    ) -> Result<Option<LibrarySync<'a>>> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !account_binding_is_current(&tx, account)? {
            return Ok(None);
        }
        let (scope, attempt) = tx.query_row(
            "INSERT INTO sync_generation(provider,profile_id,region,slot) VALUES (?1,?2,?3,?4)
             ON CONFLICT(provider,profile_id,region,slot) DO UPDATE SET attempt=attempt+1
             RETURNING scope_id,attempt",
            params![account.provider.as_str(), account.profile.id, region, slot],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        tx.commit()?;
        Ok(Some(LibrarySync {
            store: self,
            account,
            region,
            slot,
            scope,
            attempt,
        }))
    }
}

impl LibrarySync<'_> {
    pub(super) fn current(&self, db: &rusqlite::Connection) -> Result<bool> {
        Ok(account_binding_is_current(db, self.account)?
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_generation WHERE scope_id=?1 AND attempt=?2)",
                params![self.scope, self.attempt],
                |row| row.get::<_, bool>(0),
            )?)
    }

    pub(crate) fn is_current(&self) -> Result<bool> {
        self.current(&self.store.connect()?)
    }

    pub(crate) fn revoke(&self) -> Result<bool> {
        self.store.revoke_binding(self.account, Some(self))
    }

    fn stage<'a>(
        &self,
        tx: &Transaction<'_>,
        ids: impl Iterator<Item = &'a str>,
        cancelled: &AtomicBool,
    ) -> Result<bool> {
        let mut put = tx.prepare(
            "INSERT INTO staged_item(scope_id,generation,ordinal,native_id) VALUES (?1,?2,?3,?4)",
        )?;
        for (ordinal, id) in ids.enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let ordinal = i64::try_from(ordinal).map_err(|_| StoreError::InvalidData)?;
            put.execute(params![self.scope, self.attempt, ordinal, id])?;
        }
        tx.execute(
            "UPDATE sync_generation SET published=?2 WHERE scope_id=?1 AND attempt=?2",
            params![self.scope, self.attempt],
        )?;
        tx.execute(
            "DELETE FROM staged_item WHERE scope_id=?1 AND generation<>?2",
            params![self.scope, self.attempt],
        )?;
        Ok(!cancelled.load(Ordering::Relaxed))
    }

    pub(crate) fn publish_collection(
        self,
        collection: &mut Collection,
        started: i64,
        cancelled: &AtomicBool,
    ) -> Result<bool> {
        let mut db = self.store.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cancelled.load(Ordering::Relaxed) || !self.current(&tx)? {
            return Ok(false);
        }
        let saved = Store::save_music_snapshot_in(
            &tx,
            self.account.provider,
            Some(self.account),
            self.region,
            self.slot,
            collection,
        )?;
        if !matches!(saved, CatalogSave::Stored { .. }) {
            return Err(StoreError::InvalidData);
        }
        let staged = match collection {
            Collection::Liked(items) => {
                self.stage(&tx, items.iter().map(|row| row.id.as_str()), cancelled)?
            }
            Collection::Albums(items) | Collection::Artists(items) => {
                self.stage(&tx, items.iter().map(|row| row.item.id.as_str()), cancelled)?
            }
            Collection::Playlists(items) => {
                self.stage(&tx, items.iter().map(|row| row.id.as_str()), cancelled)?
            }
        };
        if !staged {
            return Ok(false);
        }
        if let Collection::Liked(tracks) = collection {
            Store::settle_likes_in(&tx, self.account, started, tracks)?;
        }
        if cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn publish_playlist(
        self,
        playlist: &Playlist,
        generation: i64,
        cancelled: &AtomicBool,
    ) -> Result<CatalogSave> {
        let mut db = self.store.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if catalog_generation(&tx)? != generation {
            return Ok(CatalogSave::CacheCleared);
        }
        if !self.current(&tx)? || cancelled.load(Ordering::Relaxed) {
            return Ok(CatalogSave::AccountChanged);
        }
        let saved = Store::save_music_snapshot_in(
            &tx,
            self.account.provider,
            Some(self.account),
            self.region,
            self.slot,
            playlist,
        )?;
        if matches!(saved, CatalogSave::Stored { .. }) {
            if !self.stage(
                &tx,
                playlist.tracks.iter().map(|row| row.id.as_str()),
                cancelled,
            )? {
                return Ok(CatalogSave::AccountChanged);
            }
            tx.commit()?;
        }
        Ok(saved)
    }
}
