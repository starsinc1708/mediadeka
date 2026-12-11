use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use super::{JobStore, MAX_FILES, MAX_RESERVED_BYTES, STORAGE_RESERVATION, error};

const GIB: u64 = 1024 * 1024 * 1024;
const QUOTA_ERROR: &str = "Acquisition storage or queue quota reached";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StorageQuota {
    Two,
    Four,
    Eight,
    #[default]
    Sixteen,
}

impl StorageQuota {
    pub(crate) const OPTIONS: [Self; 4] = [Self::Two, Self::Four, Self::Eight, Self::Sixteen];

    pub(crate) const fn gib(self) -> u64 {
        match self {
            Self::Two => 2,
            Self::Four => 4,
            Self::Eight => 8,
            Self::Sixteen => 16,
        }
    }

    fn max_bytes(self) -> u64 {
        (self.gib() * GIB).min(MAX_RESERVED_BYTES)
    }

    fn allowed_reservation(self) -> u64 {
        self.max_bytes().saturating_sub(STORAGE_RESERVATION)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StorageQuotaError {
    BelowCurrentReservation,
    Journal(String),
}

fn selected_quota(db: &Connection) -> Result<StorageQuota, String> {
    let present: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='storage_quota')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !present {
        return Ok(StorageQuota::default());
    }
    let choice: Option<i64> = db
        .query_row("SELECT gib FROM storage_quota WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(error)?;
    match choice {
        Some(gib) => StorageQuota::OPTIONS
            .into_iter()
            .find(|quota| quota.gib() as i64 == gib)
            .ok_or_else(|| "Invalid acquisition storage quota".to_owned()),
        None => Ok(StorageQuota::default()),
    }
}

fn current_reservation(db: &Connection) -> Result<(u64, u64), String> {
    let counts: (i64, i64) = db
        .query_row(
            "SELECT count(*),
                coalesce((SELECT sum(size) FROM assets), 0) +
                coalesce(sum(CASE
                    WHEN state IN ('cancelled', 'published', 'imported')
                        THEN expected*discard_part
                    WHEN state='failed' AND digest IS NOT NULL
                        THEN expected*discard_part
                    ELSE 2*expected
                END), 0)
         FROM jobs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(error)?;
    Ok((
        u64::try_from(counts.0).map_err(error)?,
        u64::try_from(counts.1).map_err(error)?,
    ))
}

impl JobStore {
    pub(super) fn budget(tx: &Transaction<'_>) -> Result<(), String> {
        let quota = selected_quota(tx)?;
        let (count, bytes) = current_reservation(tx)?;
        if count > MAX_FILES as u64 || bytes > quota.allowed_reservation() {
            return Err(QUOTA_ERROR.to_owned());
        }
        Ok(())
    }
}

pub(crate) fn load_storage_quota(profile: &Path) -> Result<StorageQuota, String> {
    let jobs = JobStore::open_without_recovery(profile)?;
    selected_quota(&jobs.connect()?)
}

pub(crate) fn save_storage_quota(
    profile: &Path,
    quota: StorageQuota,
) -> Result<(), StorageQuotaError> {
    let jobs = JobStore::open_without_recovery(profile).map_err(StorageQuotaError::Journal)?;
    let mut db = jobs.connect().map_err(StorageQuotaError::Journal)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| StorageQuotaError::Journal(error(err)))?;
    let (_, bytes) = current_reservation(&tx).map_err(StorageQuotaError::Journal)?;
    if bytes > quota.allowed_reservation() {
        return Err(StorageQuotaError::BelowCurrentReservation);
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS storage_quota (
            id INTEGER PRIMARY KEY CHECK(id=1),
            gib INTEGER NOT NULL CHECK(gib IN (2,4,8,16))
        ) STRICT;",
    )
    .map_err(|err| StorageQuotaError::Journal(error(err)))?;
    tx.execute(
        "INSERT INTO storage_quota(id,gib) VALUES (1,?1)
         ON CONFLICT(id) DO UPDATE SET gib=excluded.gib",
        [quota.gib() as i64],
    )
    .map_err(|err| StorageQuotaError::Journal(error(err)))?;
    tx.commit()
        .map_err(|err| StorageQuotaError::Journal(error(err)))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::acquisition::jobs::{JobState, MAX_FILE_BYTES};

    fn enqueue(jobs: &JobStore, marker: u8, selection: &[(u32, u64)]) -> Result<Vec<i64>, String> {
        let packet = [marker; 32];
        jobs.enqueue_approved(
            [marker; 20],
            Sha256::digest(packet).into(),
            selection,
            &packet,
            &[],
        )
    }

    #[test]
    fn lower_quota_is_transactional_enforced_after_reopen_and_profile_local() {
        let profile = tempfile::tempdir().unwrap();
        let other_profile = tempfile::tempdir().unwrap();
        let max = MAX_FILE_BYTES;
        let jobs = JobStore::open(profile.path()).unwrap();
        let ids = enqueue(&jobs, 1, &[(0, max), (1, max)]).unwrap();
        let original = load_storage_quota(profile.path()).unwrap();
        assert_eq!(original, StorageQuota::Sixteen);
        assert_eq!(
            save_storage_quota(profile.path(), StorageQuota::Two),
            Err(StorageQuotaError::BelowCurrentReservation)
        );
        assert_eq!(jobs.list().unwrap().len(), ids.len());
        assert_eq!(load_storage_quota(profile.path()).unwrap(), original);
        jobs.cancel(ids[1]).unwrap();
        save_storage_quota(profile.path(), StorageQuota::Two).unwrap();

        let jobs = JobStore::open(profile.path()).unwrap();
        assert_eq!(
            load_storage_quota(profile.path()).unwrap(),
            StorageQuota::Two
        );
        assert_eq!(enqueue(&jobs, 2, &[(0, max)]), Err(QUOTA_ERROR.to_owned()));
        assert_eq!(jobs.get(ids[0]).unwrap().state, JobState::Queued);
        assert_eq!(jobs.get(ids[1]).unwrap().state, JobState::Cancelled);
        assert_eq!(
            load_storage_quota(other_profile.path()).unwrap(),
            StorageQuota::Sixteen
        );
        let other = JobStore::open(other_profile.path()).unwrap();
        assert!(enqueue(&other, 2, &[(0, max), (1, max)]).is_ok());
    }

    #[test]
    fn published_import_retry_at_full_quota_requires_the_same_local_file() {
        use std::{fs, io::Write as _};
        let profile = tempfile::tempdir().unwrap();
        let jobs = JobStore::open(profile.path()).unwrap();
        save_storage_quota(profile.path(), StorageQuota::Two).unwrap();
        let data = b"seed";
        let size = data.len() as u64;
        let hash = Sha256::digest(data).into();
        let id = enqueue(&jobs, 1, &[(0, size)]).unwrap()[0];
        let mut lease = jobs.claim(id).unwrap();
        lease.data.write_all(data).unwrap();
        jobs.verifying(&lease).unwrap();
        let file = jobs
            .publish_verified(&lease, &hash, "flac", b"fixture")
            .unwrap();
        drop(lease);
        jobs.recover_interrupted().unwrap();
        jobs.fail_import(id).unwrap();
        let mut remaining = (StorageQuota::Two.allowed_reservation() - size) / 2;
        let mut selection = Vec::new();
        while remaining != 0 {
            let bytes = remaining.min(MAX_FILE_BYTES);
            selection.push((selection.len() as u32, bytes));
            remaining -= bytes;
        }
        let filler = enqueue(&jobs, 2, &selection).unwrap();
        assert_eq!(enqueue(&jobs, 3, &[(0, 1)]), Err(QUOTA_ERROR.to_owned()));

        jobs.retry(id).unwrap();
        assert_eq!(jobs.get(id).unwrap().published, Some((file.clone(), hash)));
        jobs.fail_import(id).unwrap();
        fs::write(&file, b"else").unwrap();
        assert_eq!(
            jobs.retry(id),
            Err(super::super::RetryError::ChangedOriginal)
        );
        assert_eq!(jobs.get(id).unwrap().state, JobState::Failed);
        assert_eq!(fs::read(&file).unwrap(), b"else");
        fs::remove_file(&file).unwrap();
        assert_eq!(
            jobs.retry(id),
            Err(super::super::RetryError::Journal(QUOTA_ERROR.to_owned()))
        );
        jobs.cancel(filler[0]).unwrap();
        jobs.retry(id).unwrap();
        assert_eq!(jobs.get(id).unwrap().state, JobState::Queued);
    }

    #[test]
    fn stored_audio_and_temp_workspace_remain_in_the_quota_without_deleting_anything() {
        let profile = tempfile::tempdir().unwrap();
        let jobs = JobStore::open(profile.path()).unwrap();
        save_storage_quota(profile.path(), StorageQuota::Two).unwrap();
        let db = jobs.connect().unwrap();
        db.execute(
            "INSERT INTO assets(digest,extension,size,quality) VALUES(?1,'flac',?2,?3)",
            rusqlite::params![[0u8; 32], MAX_FILE_BYTES as i64, [0u8; 1]],
        )
        .unwrap();
        let remaining = StorageQuota::Two.allowed_reservation() - MAX_FILE_BYTES;
        let fits = remaining / 2;
        let first = fits.min(MAX_FILE_BYTES);
        let mut batch = vec![(0, first)];
        if fits > first {
            batch.push((1, fits - first));
        }
        assert!(enqueue(&jobs, 1, &batch).is_ok());
        assert_eq!(enqueue(&jobs, 2, &[(0, 1)]), Err(QUOTA_ERROR.to_owned()));
        assert_eq!(
            current_reservation(&db).unwrap().1,
            MAX_FILE_BYTES + 2 * fits
        );
        assert_eq!(StorageQuota::Sixteen.max_bytes(), MAX_RESERVED_BYTES);
    }
}
