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

pub(crate) struct Journal {
    db: Connection,
    accounts: [Account; 2],
}

impl Journal {
    pub fn open(store: &Store, accounts: [Account; 2]) -> Result<Self> {
        let db = store.connect()?;
        let journal = Self { db, accounts };
        journal.check()?;
        Ok(journal)
    }

    pub fn check(&self) -> Result<()> {
        check(&self.db, &self.accounts)
    }

    pub fn get<T: DeserializeOwned>(&self, kind: &str, item: &str) -> Result<Option<T>> {
        let [a, b] = &self.accounts;
        let raw:Option<String>=self.db.query_row(
            "SELECT payload FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4
             AND (kind!='search' OR updated>unixepoch()-86400)",
             params![a.profile.id,b.profile.id,kind,item],|row|row.get(0)).optional()?;
        Ok(raw.map(|v| serde_json::from_str(&v)).transpose()?)
    }

    pub fn recent(&self, kind: &str, item: &str) -> Result<bool> {
        let [a, b] = &self.accounts;
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_journal
             WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4 AND updated>unixepoch()-60)",
            params![a.profile.id, b.profile.id, kind, item],
            |row| row.get(0),
        )?)
    }

    pub fn remove(&mut self, kind: &str, item: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check(&tx, &self.accounts)?;
        let [a, b] = &self.accounts;
        tx.execute(
            "DELETE FROM transfer_journal WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4",
            params![a.profile.id, b.profile.id, kind, item],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn put<T: Serialize + ?Sized>(&mut self, kind: &str, item: &str, value: &T) -> Result<()> {
        self.save(kind, [(item, serde_json::to_string(value)?)])
    }

    pub fn save<'a>(
        &mut self,
        kind: &str,
        values: impl IntoIterator<Item = (&'a str, String)>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check(&tx, &self.accounts)?;
        let [a, b] = &self.accounts;
        {
            let mut statement=tx.prepare_cached("INSERT INTO transfer_journal VALUES(?1,?2,?3,?4,?5,unixepoch())
                ON CONFLICT(spotify,yandex,kind,item) DO UPDATE SET payload=excluded.payload,updated=excluded.updated")?;
            for (item, value) in values {
                statement.execute(params![a.profile.id, b.profile.id, kind, item, value])?;
            }
        }
        tx.commit()?;
        Ok(())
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
