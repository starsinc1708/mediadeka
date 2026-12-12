use super::{JobLease, JobStore, changed, error, files};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::fs::File;
#[cfg(not(windows))]
use std::fs::TryLockError;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::acquisition) enum RetryError {
    ChangedOriginal,
    Journal(String),
}

impl From<String> for RetryError {
    fn from(error: String) -> Self {
        Self::Journal(error)
    }
}

impl JobStore {
    fn try_runner(&self) -> Result<Option<File>, String> {
        files::check_dirs(&self.root, &self.stage, &self.library)?;
        let path = self.root.join("runner.lock");
        #[cfg(windows)]
        {
            files::try_open_runner(&path)
        }
        #[cfg(not(windows))]
        {
            let lock = files::open_private(&path)?;
            match lock.try_lock() {
                Ok(()) => Ok(Some(lock)),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(e)) => Err(error(e)),
            }
        }
    }

    pub(crate) fn claim(&self, id: i64) -> Result<JobLease, String> {
        let runner = self.try_runner()?.ok_or("Acquisition worker is busy")?;
        self.recover_locked()?;
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let (generation,expected):(i64,u32)=tx.query_row("UPDATE jobs SET state='downloading',generation=generation+1 WHERE id=?1 AND state='queued' AND discard_part=0 RETURNING generation,expected",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(error)?.ok_or("Acquisition job is not queued")?;
        let expected = u64::from(expected);
        let staging_path = self.part(id);
        let staged = files::open_private(&staging_path).and_then(|data| {
            if data.metadata().map_err(error)?.len() > expected {
                data.set_len(0).map_err(error)?;
            }
            Ok(data)
        });
        let data = match staged {
            Ok(data) => data,
            Err(cause) => {
                changed(tx.execute("UPDATE jobs SET state='failed' WHERE id=?1 AND generation=?2 AND state='downloading'",params![id,generation]).map_err(error)?)?;
                tx.commit().map_err(error)?;
                return Err(cause);
            }
        };
        tx.commit().map_err(error)?;
        Ok(JobLease {
            data,
            staging_path,
            owner: self.root.clone(),
            id,
            generation,
            expected,
            _runner: runner,
        })
    }

    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    pub(crate) fn prepare_worker_scratch(
        &self,
        lease: &JobLease,
        job: &super::Job,
    ) -> Result<std::path::PathBuf, String> {
        self.check_running(lease)?;
        if lease.id != job.id || lease.expected != job.expected_bytes {
            return Err("The native checkpoint does not match the acquisition lease".into());
        }
        let path = super::checkpoints::prepare(&self.stage, job)?;
        self.progress(lease, 0)?;
        lease.data.set_len(0).map_err(error)?;
        Ok(path)
    }

    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    pub(crate) fn finish_worker_scratch(
        &self,
        lease: &JobLease,
        job: &super::Job,
        completed: bool,
    ) -> Result<(), String> {
        self.check_owner(lease)?;
        if lease.id != job.id {
            return Err("The native checkpoint does not match the acquisition lease".into());
        }
        let state = self.get(job.id)?.state;
        if !completed && matches!(state, super::JobState::Paused | super::JobState::Queued) {
            return Ok(());
        }
        super::checkpoints::remove(&self.stage, job)
    }

    pub(crate) fn check_running(&self, lease: &JobLease) -> Result<(), String> {
        self.check_owner(lease)?;
        let running:bool=self.connect()?.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND generation=?2 AND state='downloading')",params![lease.id,lease.generation],|row|row.get(0)).map_err(error)?;
        if running {
            Ok(())
        } else {
            Err("Acquisition was paused, cancelled or superseded".into())
        }
    }

    pub(crate) fn progress(&self, lease: &JobLease, bytes: u64) -> Result<(), String> {
        self.check_owner(lease)?;
        if bytes > lease.expected {
            return Err("Acquisition exceeds reserved length".into());
        }
        changed(self.connect()?.execute("UPDATE jobs SET received=?1 WHERE id=?2 AND generation=?3 AND state='downloading'",params![bytes as i64,lease.id,lease.generation]).map_err(error)?)
    }

    pub(crate) fn verifying(&self, lease: &JobLease) -> Result<(), String> {
        self.check_owner(lease)?;
        if lease.data.metadata().map_err(error)?.len() != lease.expected {
            return Err("Incomplete acquisition file".into());
        }
        changed(self.connect()?.execute("UPDATE jobs SET received=expected,state='verifying' WHERE id=?1 AND generation=?2 AND state='downloading'",params![lease.id,lease.generation]).map_err(error)?)
    }

    pub(crate) fn fail(&self, lease: &JobLease) -> Result<(), String> {
        self.check_owner(lease)?;
        changed(self.connect()?.execute("UPDATE jobs SET state='failed',digest=NULL,extension=NULL,pending_quality=NULL WHERE id=?1 AND generation=?2 AND state IN ('downloading','verifying')",params![lease.id,lease.generation]).map_err(error)?)
    }

    pub(crate) fn pause(&self, id: i64) -> Result<(), String> {
        changed(self.connect()?.execute("UPDATE jobs SET state='paused',generation=generation+1,digest=NULL,extension=NULL,pending_quality=NULL WHERE id=?1 AND state IN ('queued','downloading','verifying')",[id]).map_err(error)?)
    }

    pub(crate) fn cancel(&self, id: i64) -> Result<(), String> {
        changed(self.connect()?.execute("UPDATE jobs SET state='cancelled',generation=generation+1,discard_part=1,received=0,digest=NULL,extension=NULL,pending_quality=NULL WHERE id=?1 AND state IN ('queued','downloading','verifying','failed','paused')",[id]).map_err(error)?)?;
        self.recover_interrupted()
    }

    pub(in crate::acquisition) fn retry(&self, id: i64) -> Result<(), RetryError> {
        let mut db = self.connect()?;
        let (generation, publication) = db
            .query_row(
                "SELECT j.generation,a.digest,a.extension,a.size FROM jobs j
                 LEFT JOIN assets a ON j.state='failed' AND a.digest=j.digest
                     AND a.extension=j.extension AND a.size=j.expected
                 WHERE j.id=?1 AND j.state IN ('paused','failed')",
                [id],
                |r| {
                    let publication = match r.get::<_, Option<[u8; 32]>>(1)? {
                        Some(digest) => Some((digest, r.get::<_, String>(2)?, r.get::<_, u32>(3)?)),
                        None => None,
                    };
                    Ok((r.get::<_, i64>(0)?, publication))
                },
            )
            .optional()
            .map_err(error)?
            .ok_or_else(|| "Acquisition job changed or is not in the requested state".to_owned())?;
        if let Some((digest, extension, size)) = publication {
            let path = files::destination(&self.library, &digest, &extension)?;
            if super::publish::matches_file(&path, &digest, u64::from(size))? {
                return changed(
                    db.execute(
                        "UPDATE jobs SET state='published',generation=generation+1
                         WHERE id=?1 AND generation=?2 AND state='failed' AND digest=?3
                           AND extension=?4 AND expected=?5 AND EXISTS(
                                SELECT 1 FROM assets WHERE digest=?3 AND extension=?4 AND size=?5)",
                        params![id, generation, digest, extension, size],
                    )
                    .map_err(error)?,
                )
                .map_err(RetryError::Journal);
            }
            if files::regular_if_present(&path)? {
                return Err(RetryError::ChangedOriginal);
            }
        }
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        changed(
            tx.execute(
                "UPDATE jobs SET state='queued',digest=NULL,extension=NULL,generation=generation+1
                 WHERE id=?1 AND generation=?2 AND state IN ('paused','failed')",
                params![id, generation],
            )
            .map_err(error)?,
        )?;
        Self::budget(&tx)?;
        tx.commit().map_err(error)?;
        Ok(())
    }

    pub(crate) fn recover_interrupted(&self) -> Result<(), String> {
        if let Some(_runner) = self.try_runner()? {
            self.recover_locked()?;
        }
        Ok(())
    }

    fn recover_locked(&self) -> Result<(), String> {
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        files::remove_if_present(&self.stage.join("publishing.tmp"))?;
        files::remove_if_present(&self.stage.join(super::PCM_SCRATCH))?;
        #[cfg(any(
            target_os = "linux",
            all(target_os = "windows", target_arch = "x86_64")
        ))]
        {
            files::clean_worker_scratch(&self.stage)?;
            super::checkpoints::recover(&self.stage, &tx)?;
        }
        let entries = {
            let mut rows=tx.prepare("SELECT id,state,expected,digest,extension,discard_part,pending_quality FROM jobs WHERE state IN ('downloading','verifying') OR discard_part=1").map_err(error)?;
            rows.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    u64::from(r.get::<_, u32>(2)?),
                    r.get::<_, Option<[u8; 32]>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, Option<Vec<u8>>>(6)?,
                ))
            })
            .map_err(error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(error)?
        };
        for (id, state, expected, digest, ext, discard, quality) in entries {
            if discard {
                if files::remove_if_present(&self.part(id)).is_err() {
                    continue;
                }
                tx.execute("UPDATE jobs SET discard_part=0 WHERE id=?1", [id])
                    .map_err(error)?;
            }
            if !matches!(state.as_str(), "downloading" | "verifying") {
                continue;
            }
            let mut next_state = "queued";
            if let (Some(hash), Some(ext), Some(quality)) = (digest, ext, quality) {
                let published = files::destination(&self.library, &hash, &ext)
                    .and_then(|dest| super::publish::matches_file(&dest, &hash, expected));
                match published {
                    Ok(true) => {
                        tx.execute(
                            "INSERT OR IGNORE INTO assets(digest,extension,size,quality) VALUES (?1,?2,?3,?4)",
                            params![hash, ext, expected as i64, quality],
                        )
                        .map_err(error)?;
                        tx.execute("UPDATE jobs SET state='published',received=expected,discard_part=1,pending_quality=NULL WHERE id=?1",[id]).map_err(error)?;
                        continue;
                    }
                    Ok(false) => {}
                    Err(_) => next_state = "failed",
                }
            }
            tx.execute("UPDATE jobs SET state=?2,digest=NULL,extension=NULL,pending_quality=NULL,generation=generation+1 WHERE id=?1",params![id,next_state]).map_err(error)?;
        }
        tx.commit().map_err(error)
    }
}
