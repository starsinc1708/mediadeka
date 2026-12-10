use rusqlite::{OptionalExtension, TransactionBehavior};

use super::{Result, Store, outbox};
use crate::integrations::{Service, personalization::RemoteListen};

impl Store {
    pub(crate) fn may_read_listenbrainz_history(&self, revision: &str) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        Ok(outbox::transfer_allowed(&tx, revision)?
            && Self::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .remote_reads)
    }

    pub(crate) fn cache_listenbrainz_history(
        &self,
        revision: &str,
        listens: &[RemoteListen],
    ) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !outbox::transfer_allowed(&tx, revision)?
            || !Self::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .remote_reads
        {
            return Ok(false);
        }
        let payload = serde_json::to_string(&listens[..listens.len().min(100)])?;
        tx.execute("INSERT INTO listenbrainz_remote_snapshot VALUES(1,unixepoch(),?1)
            ON CONFLICT(singleton) DO UPDATE SET fetched_at=excluded.fetched_at,payload=excluded.payload", [payload])?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn cached_listenbrainz_history(
        &self,
        revision: &str,
    ) -> Result<Option<Vec<RemoteListen>>> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        if !outbox::transfer_allowed(&tx, revision)?
            || !Self::listening_preferences_in(&tx)?
                .consent(Service::ListenBrainz)
                .remote_reads
        {
            return Ok(None);
        }
        let payload: Option<String> = tx
            .query_row(
                "SELECT payload FROM listenbrainz_remote_snapshot WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(payload.as_deref().map(serde_json::from_str).transpose()?)
    }
}
