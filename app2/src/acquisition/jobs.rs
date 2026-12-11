#[cfg(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
))]
mod checkpoints;
mod files;
mod lifecycle;
pub(super) mod offline;
mod publish;
mod queue;
mod quota;

#[cfg(test)]
mod tests;

use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub(super) use lifecycle::RetryError;
pub(crate) use quota::{StorageQuota, StorageQuotaError, load_storage_quota, save_storage_quota};

const MAX_FILES: usize = 4096;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RESERVED_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub(crate) const PCM_RESERVATION: u64 = 384 * 1024 * 1024;
#[cfg(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
pub(super) const BUNDLED_MAX_TORRENT_BYTES: u64 = MAX_FILE_BYTES;
#[cfg(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
))]
const BUNDLED_WORKER_RESERVATION: u64 = MAX_FILE_BYTES + 16 * 1024 * 1024;
#[cfg(not(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
)))]
const BUNDLED_WORKER_RESERVATION: u64 = 0;
const STORAGE_RESERVATION: u64 = PCM_RESERVATION + BUNDLED_WORKER_RESERVATION;
const PCM_SCRATCH: &str = "validation.pcm";
const MAX_SELECTION: usize = 256;
const MAX_QUALITY_BYTES: usize = 4096;

pub(crate) type JobPresentation = (u32, String, Option<String>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AdmissionDisposition {
    Queued,
    Requeued,
    Existing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct JobAdmission {
    pub(super) id: i64,
    pub(super) disposition: AdmissionDisposition,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum JobState {
    Queued,
    Downloading,
    Paused,
    Verifying,
    Published,
    Imported,
    Failed,
    Cancelled,
}

impl JobState {
    fn decode(value: String) -> rusqlite::Result<Self> {
        Ok(match value.as_str() {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "verifying" => Self::Verifying,
            "published" => Self::Published,
            "imported" => Self::Imported,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return Err(rusqlite::Error::InvalidQuery),
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) id: i64,
    pub(crate) info_hash: [u8; 20],
    pub(crate) approval_sha256: [u8; 32],
    pub(crate) file_index: u32,
    pub(crate) expected_bytes: u64,
    pub(crate) received_bytes: u64,
    pub(crate) state: JobState,
    pub(crate) label: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) quality: Option<Vec<u8>>,
    pub(crate) published: Option<(PathBuf, [u8; 32])>,
}

pub(crate) struct JobLease {
    pub(crate) data: File,
    pub(crate) staging_path: PathBuf,
    owner: PathBuf,
    id: i64,
    generation: i64,
    expected: u64,
    _runner: File,
}

#[cfg(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
impl JobLease {
    pub(crate) fn worker_lock(&self) -> &File {
        &self._runner
    }
}

#[derive(Clone)]
pub(crate) struct JobStore {
    root: PathBuf,
    stage: PathBuf,
    library: PathBuf,
}

impl JobStore {
    pub(crate) fn open(profile_dir: &Path) -> Result<Self, String> {
        let store = Self::open_without_recovery(profile_dir)?;
        store.recover_interrupted()?;
        Ok(store)
    }

    pub(crate) fn open_without_recovery(profile_dir: &Path) -> Result<Self, String> {
        let root = files::private_dir(
            &profile_dir
                .canonicalize()
                .map_err(error)?
                .join("torrent-acquisition"),
        )?;
        let stage = files::private_dir(&root.join("stage"))?;
        let library = files::private_dir(&root.join("library"))?;
        let store = Self {
            root,
            stage,
            library,
        };
        let mut connection = store.connect()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let version: u32 = tx
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(error)?;
        match version {
            0 => tx
                .execute_batch(include_str!("jobs/schema.sql"))
                .map_err(error)?,
            1 => (),
            _ => return Err("Unsupported acquisition journal version".into()),
        }
        tx.commit().map_err(error)?;
        Ok(store)
    }

    pub(crate) fn library_root(&self) -> &Path {
        &self.library
    }

    fn connect(&self) -> Result<Connection, String> {
        files::check_dirs(&self.root, &self.stage, &self.library)?;
        for name in [
            "journal.sqlite3",
            "journal.sqlite3-wal",
            "journal.sqlite3-shm",
            "journal.sqlite3-journal",
        ] {
            files::regular_if_present(&self.root.join(name))?;
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let db =
            Connection::open_with_flags(self.root.join("journal.sqlite3"), flags).map_err(error)?;
        db.busy_timeout(Duration::from_secs(3)).map_err(error)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;").map_err(error)?;
        Ok(db)
    }

    pub(crate) fn validation_pcm(&self, lease: &JobLease) -> Result<PathBuf, String> {
        self.check_owner(lease)?;
        Ok(self.stage.join(PCM_SCRATCH))
    }

    fn part(&self, id: i64) -> PathBuf {
        self.stage.join(format!("{id}.part"))
    }

    fn check_owner(&self, lease: &JobLease) -> Result<(), String> {
        if self.root != lease.owner {
            return Err("Foreign acquisition lease".into());
        }
        Ok(())
    }
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn changed(n: usize) -> Result<(), String> {
    if n == 1 {
        Ok(())
    } else {
        Err("Acquisition job changed or is not in the requested state".into())
    }
}
