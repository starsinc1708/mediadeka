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

    pub fn recent(&self, kind: &str, item: &str) -> Result<bool> {
        let [a, b] = &self.accounts;
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM transfer_journal
             WHERE spotify=?1 AND yandex=?2 AND kind=?3 AND item=?4 AND updated>unixepoch()-60)",
            params![a.profile.id, b.profile.id, kind, item],
            |row| row.get(0),
        )?)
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
                     ON CONFLICT(spotify,yandex,kind,item) DO UPDATE SET payload=excluded.payload,updated=excluded.updated")?;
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
