use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};

use super::{Account, Result, Store, StoreError, music};

pub(super) const MIGRATION: &str = "
CREATE TABLE transfer_journal (
    spotify TEXT NOT NULL,
    yandex TEXT NOT NULL,
    kind TEXT NOT NULL,
    item TEXT NOT NULL,
    payload TEXT NOT NULL CHECK(json_valid(payload)),
    updated INTEGER NOT NULL,
    PRIMARY KEY (spotify,yandex,kind,item)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER transfer_disconnect AFTER DELETE ON account
WHEN OLD.provider IN ('spotify','yandex-music')
BEGIN
    DELETE FROM transfer_journal WHERE
      (OLD.provider='spotify' AND spotify=OLD.profile_id) OR
      (OLD.provider='yandex-music' AND yandex=OLD.profile_id);
END;";

impl Store {
    pub(crate) fn spotify_creation(&self, account: &Account, item: &str) -> Result<Option<String>> {
        let db = self.connect()?;
        if !music::account_binding_is_current(&db, account)? {
            return Err(StoreError::LocalChangeRejected);
        }
        Ok(db
            .query_row(
                "SELECT json_extract(payload,'$') FROM transfer_journal
             WHERE spotify=?1 AND yandex='' AND kind='spotify-create' AND item=?2",
                params![account.profile.id, item],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn save_spotify_creation(
        &self,
        account: &Account,
        item: &str,
        id: Option<&str>,
    ) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !music::account_binding_is_current(&tx, account)? {
            return Err(StoreError::LocalChangeRejected);
        }
        if let Some(id) = id {
            tx.execute(
                "INSERT INTO transfer_journal VALUES(?1,'','spotify-create',?2,json_quote(?3),unixepoch())
                 ON CONFLICT(spotify,yandex,kind,item) DO UPDATE SET payload=excluded.payload,updated=excluded.updated",
                params![account.profile.id, item, id]
            )?;
        } else {
            tx.execute("DELETE FROM transfer_journal WHERE spotify=?1 AND yandex='' AND kind='spotify-create' AND item=?2",
                params![account.profile.id, item])?;
        }
        tx.commit()?;
        Ok(())
    }
}

pub(crate) struct Journal {
    db: Connection,
    store: Store,
    accounts: [Account; 2],
}

impl Journal {
    pub fn open(store: &Store, accounts: [Account; 2]) -> Result<Self> {
        let db = store.connect()?;
        let journal = Self {
            db,
            accounts,
            store: store.clone(),
        };
        journal.check()?;
        Ok(journal)
    }

    pub fn check(&self) -> Result<()> {
        check(&self.db, &self.accounts)
    }

    pub fn get<T: DeserializeOwned>(&self, kind: &str, item: &str) -> Result<Option<T>> {
        let [a, b] = &self.accounts;
        let mut query=self.db.prepare_cached(
            "SELECT payload FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4
             AND (kind!='search' OR updated>unixepoch()-86400)")?;
        let raw: Option<String> = query
            .query_row(params![a.profile.id, b.profile.id, kind, item], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(raw.map(|v| serde_json::from_str(&v)).transpose()?)
    }

    pub fn cached_recordings(&self, region: &str) -> Result<Vec<(usize, String, String)>> {
        self.check()?;
        let mut query=self.db.prepare_cached(
            "SELECT substr(slot,7),json_extract(payload,'$.isrc')
             FROM music_snapshot WHERE provider=?1 AND profile_id=?2 AND region=?3
             AND slot GLOB 'track:*' AND json_valid(payload)
             AND json_type(payload,'$.isrc')='text' AND json_extract(payload,'$.reference.id')=substr(slot,7)
             AND EXISTS (SELECT 1 FROM account_source JOIN account USING(provider,profile_id)
             WHERE provider=?1 AND profile_id=?2 AND credential_ref=?4 AND NOT EXISTS
             (SELECT 1 FROM music_revoked WHERE provider=?1 AND profile_id=?2 AND credential_ref=?4))")?;
        let mut result = Vec::new();
        for (index, account) in self.accounts.iter().enumerate() {
            let rows = query.query_map(
                params![
                    account.provider.as_str(),
                    account.profile.id,
                    region,
                    account.credential_ref
                ],
                |row| Ok((index, row.get(0)?, row.get(1)?)),
            )?;
            for row in rows {
                result.push(row?);
            }
        }
        Ok(result)
    }

    pub fn records<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        self.check()?;
        let [a, b] = &self.accounts;
        let mut query = self.db.prepare_cached(
            "SELECT payload FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind=?3
             ORDER BY updated DESC, item DESC",
        )?;
        let rows = query.query_map(params![a.profile.id, b.profile.id, kind], |row| {
            row.get::<_, String>(0)
        })?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    #[cfg(all(test, windows, feature = "capture"))]
    pub(crate) fn age_pending_writes(&self) {
        self.db.execute("UPDATE transfer_journal SET updated=unixepoch()-86400 WHERE kind IN ('sending','creating')",[]).unwrap();
    }

    pub fn remove(&self, kind: &'static str, item: &str) -> Result<()> {
        self.write(kind, vec![(item.to_owned(), None)], false)
    }

    pub fn put<T: Serialize + ?Sized>(
        &self,
        kind: &'static str,
        item: &str,
        value: &T,
    ) -> Result<()> {
        self.save(kind, [(item, serde_json::to_string(value)?)])
    }

    pub fn save<'a>(
        &self,
        kind: &'static str,
        values: impl IntoIterator<Item = (&'a str, String)>,
    ) -> Result<()> {
        self.write(
            kind,
            values
                .into_iter()
                .map(|(item, payload)| (item.to_owned(), Some(payload)))
                .collect(),
            false,
        )
    }

    pub fn record_history<T: Serialize>(
        &self,
        item: &str,
        record: &T,
        clear_pending: bool,
    ) -> Result<()> {
        self.write(
            "history",
            vec![(item.to_owned(), Some(serde_json::to_string(record)?))],
            clear_pending,
        )
    }

    fn write(
        &self,
        kind: &'static str,
        values: Vec<(String, Option<String>)>,
        clear_pending: bool,
    ) -> Result<()> {
        if values.is_empty() {
            return Ok(());
        }
        let accounts = self.accounts.clone();
        let store = self.store.clone();
        let save = move || {
            let mut db = store.connect()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            check(&tx, &accounts)?;
            let [a, b] = &accounts;
            {
                let mut upsert=tx.prepare(
                    "INSERT INTO transfer_journal VALUES(?1,?2,?3,?4,?5,unixepoch())
                     ON CONFLICT(spotify,yandex,kind,item) DO UPDATE SET payload=excluded.payload,updated=excluded.updated
                     WHERE excluded.kind NOT IN ('spotify-web-resume','spotify-native-resume') OR CAST(excluded.payload AS INTEGER)>CAST(transfer_journal.payload AS INTEGER)")?;
                for (item, value) in values {
                    if let Some(payload) = value {
                        upsert.execute(params![a.profile.id, b.profile.id, kind, item, payload])?;
                    } else {
                        tx.execute("DELETE FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4",params![a.profile.id,b.profile.id,kind,item])?;
                    }
                }
            }
            if clear_pending {
                tx.execute(
                    "DELETE FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind='pending' AND item=''",
                    params![a.profile.id, b.profile.id],
                )?;
            }
            tx.commit()?;
            Ok(())
        };
        if matches!(kind, "sync" | "choice") {
            save()
        } else {
            crate::runtime::wait(crate::runtime::database().spawn(save))
        }
    }
}

fn check(db: &Connection, accounts: &[Account; 2]) -> Result<()> {
    for account in accounts {
        if !music::account_binding_is_current(db, account)? {
            return Err(StoreError::LocalChangeRejected);
        }
    }
    Ok(())
}

#[test]
fn transfer_upgrade_preserves_main_layout_and_reopens_pending_work() {
    for version in [68, 69, 70] {
        let dir = tempfile::tempdir().unwrap();
        let old = Store::versioned_fixture(dir.path(), version).unwrap();
        let db = old.connect().unwrap();
        db.execute(
            "INSERT INTO collection_layout VALUES('albums','compact',149)",
            [],
        )
        .unwrap();
        if version >= 69 {
            db.execute(
                "INSERT INTO collection_layout VALUES('artists','grid',198)",
                [],
            )
            .unwrap();
        }
        if version >= 70 {
            db.execute("INSERT INTO track_density(id,density,playlist_widths) VALUES(1,'compact','[123,234]')",[]).unwrap();
        }
        drop(db);
        drop(old);
        let db = Store::open(dir.path()).unwrap().connect().unwrap();
        let edge = |kind: &str| {
            db.query_row(
                "SELECT card_edge FROM collection_layout WHERE kind=?1",
                [kind],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(edge("albums"), 149);
        if version >= 69 {
            assert_eq!(edge("artists"), 198);
        }
        if version >= 70 {
            assert_eq!(
                db.query_row(
                    "SELECT playlist_widths FROM track_density WHERE id=1",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "[123,234]"
            );
        }
        db.execute(
            "INSERT INTO transfer_journal VALUES('s','y','pending','','{}',1)",
            [],
        )
        .unwrap();
        drop(db);
        let reopened = Store::open(dir.path()).unwrap().connect().unwrap();
        assert_eq!(
            reopened
                .query_row(
                    "SELECT COUNT(*) FROM transfer_journal WHERE kind='pending'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
    }
}
