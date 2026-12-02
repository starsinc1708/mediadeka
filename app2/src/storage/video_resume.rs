use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "
CREATE TABLE local_video_resume (
    file_key BLOB PRIMARY KEY NOT NULL CHECK (length(file_key) = 32),
    position_ms INTEGER NOT NULL CHECK (position_ms > 0),
    saved_at_ms INTEGER NOT NULL
) STRICT;";

const LIMIT: i64 = 512;

impl Store {
    pub(crate) fn video_position(&self, key: &[u8; 32]) -> Result<u64> {
        let saved = self
            .connect()?
            .query_row(
                "SELECT position_ms FROM local_video_resume WHERE file_key=?1",
                [key.as_slice()],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        u64::try_from(saved.unwrap_or(0)).map_err(|_| StoreError::InvalidData)
    }

    pub(crate) fn save_video_position(&self, key: &[u8; 32], position_ms: u64) -> Result<()> {
        let position_ms = i64::try_from(position_ms).map_err(|_| StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if position_ms == 0 {
            transaction.execute(
                "DELETE FROM local_video_resume WHERE file_key=?1",
                [key.as_slice()],
            )?;
        } else {
            transaction.execute(
                "INSERT INTO local_video_resume(file_key,position_ms,saved_at_ms)
                 VALUES(?1,?2,CAST(unixepoch('subsec') * 1000 AS INTEGER))
                 ON CONFLICT(file_key) DO UPDATE SET
                    position_ms=excluded.position_ms,saved_at_ms=excluded.saved_at_ms",
                params![key.as_slice(), position_ms],
            )?;
            transaction.execute(
                "DELETE FROM local_video_resume WHERE file_key IN (
                    SELECT file_key FROM local_video_resume WHERE file_key<>?1
                    ORDER BY saved_at_ms DESC, rowid DESC LIMIT -1 OFFSET ?2
                 )",
                params![key.as_slice(), LIMIT - 1],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn local_video_resume_persists_per_file_and_clears_at_end() {
    let profile = tempfile::tempdir().unwrap();
    let file = [1; 32];
    let other = [2; 32];
    let store = Store::open(profile.path()).unwrap();
    assert_eq!(store.video_position(&file).unwrap(), 0);
    store.save_video_position(&file, 5500).unwrap();
    store.save_video_position(&other, 1200).unwrap();
    let reopened = Store::open(profile.path()).unwrap();
    assert_eq!(reopened.video_position(&file).unwrap(), 5500);
    reopened.save_video_position(&file, 0).unwrap();
    assert_eq!(reopened.video_position(&file).unwrap(), 0);
    assert_eq!(reopened.video_position(&other).unwrap(), 1200);
}
