use rusqlite::TransactionBehavior;
use super::{Result, Store, StoreError, outbox};

impl Store {
    pub(crate) fn listenbrainz_queue_counts(&self, revision: &str, discard: bool) -> Result<(usize,usize)> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(if discard { TransactionBehavior::Immediate } else { TransactionBehavior::Deferred })?;
        if !outbox::matches(&tx, revision)? { return Err(StoreError::LocalChangeRejected); }
        if discard {
            tx.execute("DELETE FROM listening_outbox WHERE service='listenbrainz' AND lease<=unixepoch()", [])?;
        }
        let counts = tx.query_row("SELECT COUNT(*) FILTER(WHERE state='pending'),COUNT(*) FILTER(WHERE state='blocked')
            FROM listening_outbox WHERE service='listenbrainz'", [], |row| Ok((super::super::listening_stats::unsigned_column::<usize>(row, 0)?, super::super::listening_stats::unsigned_column::<usize>(row, 1)?)))?;
        tx.commit()?;
        Ok(counts)
    }
}
