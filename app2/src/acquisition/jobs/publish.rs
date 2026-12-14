use super::{JobLease, JobStore, MAX_QUALITY_BYTES, changed, error, files};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

fn copy_hash(input: &mut File, mut output: impl Write, expected: u64) -> Result<[u8; 32], String> {
    if input.metadata().map_err(error)?.len() != expected {
        return Err("Acquisition file length changed".into());
    }
    input.rewind().map_err(error)?;
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0u64;
    let mut hash = Sha256::new();
    loop {
        let n = input.read(&mut buffer).map_err(error)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > expected {
            return Err("Acquisition file grew during publication".into());
        }
        hash.update(&buffer[..n]);
        output.write_all(&buffer[..n]).map_err(error)?;
    }
    if bytes != expected {
        return Err("Acquisition file is incomplete".into());
    }
    Ok(hash.finalize().into())
}

pub(super) fn matches_file(path: &Path, digest: &[u8; 32], expected: u64) -> Result<bool, String> {
    if !files::regular_if_present(path)? {
        return Ok(false);
    }
    let mut f = File::open(path).map_err(error)?;
    if f.metadata().map_err(error)?.len() != expected {
        return Ok(false);
    }
    Ok(&copy_hash(&mut f, std::io::sink(), expected)? == digest)
}

impl JobStore {
    pub(in crate::acquisition) fn copy_verified_download(
        &self,
        id: i64,
        folder: &Path,
        check_current: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let job = self.get(id)?;
        let (source, digest) = job.published.ok_or("No verified download to save")?;
        if folder.canonicalize().map_err(error)? != folder {
            return Err("The selected download folder changed".into());
        }
        let name = source
            .file_name()
            .ok_or("Missing verified audio filename")?;
        let target = folder.join(name);
        if matches_file(&target, &digest, job.expected_bytes)? {
            return Ok(());
        }
        if !files::regular_if_present(&source)? {
            return Err("The verified file is no longer available".into());
        }
        let mut input = File::open(source).map_err(error)?;
        let mut candidate = tempfile::NamedTempFile::new_in(folder).map_err(error)?;
        if copy_hash(&mut input, candidate.as_file_mut(), job.expected_bytes)? != digest {
            return Err("The file no longer matches the verified download".into());
        }
        candidate.as_file().sync_all().map_err(error)?;
        check_current()?;
        match candidate.persist_noclobber(&target) {
            Ok(_) => Ok(()),
            Err(failure)
                if failure.error.kind() == std::io::ErrorKind::AlreadyExists
                    && matches_file(&target, &digest, job.expected_bytes)? =>
            {
                Ok(())
            }
            Err(failure) => Err(error(failure.error)),
        }
    }

    pub(crate) fn already_published(&self, digest: &[u8; 32]) -> Result<Option<PathBuf>, String> {
        let ext: Option<String> = self
            .connect()?
            .query_row(
                "SELECT extension FROM assets WHERE digest=?1",
                [digest],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        let Some(ext) = ext else {
            return Ok(None);
        };
        let path = files::destination(&self.library, digest, &ext)?;
        Ok(files::regular_if_present(&path)?.then_some(path))
    }

    #[cfg(test)]
    pub(crate) fn reuse_published(
        &self,
        lease: &JobLease,
        digest: &[u8; 32],
        path: &Path,
    ) -> Result<(), String> {
        self.reuse_published_checked(lease, digest, path, || Ok(()))
    }

    pub(crate) fn reuse_published_checked(
        &self,
        lease: &JobLease,
        digest: &[u8; 32],
        path: &Path,
        check_authorized: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        self.check_owner(lease)?;
        if self.already_published(digest)?.as_deref() != Some(path)
            || !matches_file(path, digest, lease.expected)?
        {
            return Err("Existing acquisition does not match the approved file".into());
        }
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .ok_or("Missing published file extension")?;
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        changed(tx.execute("UPDATE jobs SET state='published',received=expected,digest=?1,extension=?2,discard_part=1,pending_quality=NULL WHERE id=?3 AND generation=?4 AND state IN ('downloading','verifying')",params![digest,ext,lease.id,lease.generation]).map_err(error)?)?;
        check_authorized()?;
        tx.commit().map_err(error)
    }

    #[cfg(test)]
    pub(crate) fn publish_verified(
        &self,
        lease: &JobLease,
        digest: &[u8; 32],
        extension: &str,
        quality: &[u8],
    ) -> Result<PathBuf, String> {
        self.publish_verified_checked(lease, digest, extension, quality, || Ok(()))
    }

    pub(crate) fn publish_verified_checked(
        &self,
        lease: &JobLease,
        digest: &[u8; 32],
        extension: &str,
        quality: &[u8],
        check_authorized: impl Fn() -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        self.check_owner(lease)?;
        if quality.is_empty() || quality.len() > MAX_QUALITY_BYTES {
            return Err("Invalid acquisition quality evidence".into());
        }
        let dest = files::destination(&self.library, digest, extension)?;
        if let Some(old) = self.already_published(digest)? {
            self.reuse_published_checked(lease, digest, &old, check_authorized)?;
            return Ok(old);
        }
        let mut db = self.connect()?;
        changed(db.execute("UPDATE jobs SET digest=?1,extension=?2,pending_quality=?3 WHERE id=?4 AND generation=?5 AND state='verifying'",params![digest,extension,quality,lease.id,lease.generation]).map_err(error)?)?;
        let temp = self.stage.join("publishing.tmp");
        let mut copy = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(error)?;
        let result = (|| {
            let mut input = lease.data.try_clone().map_err(error)?;
            if copy_hash(&mut input, &mut copy, lease.expected)? != *digest {
                return Err("Staged audio no longer matches its verification".into());
            }
            copy.sync_all().map_err(error)?;
            drop(copy);
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(error)?;
            changed(tx.execute("UPDATE jobs SET state='published',received=expected,discard_part=1,pending_quality=NULL WHERE id=?1 AND generation=?2 AND state='verifying' AND digest=?3 AND extension=?4",params![lease.id,lease.generation,digest,extension]).map_err(error)?)?;
            check_authorized()?;
            let created = match fs::hard_link(&temp, &dest) {
                Ok(()) => true,
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        && matches_file(&dest, digest, lease.expected)? =>
                {
                    false
                }
                Err(e) => return Err(error(e)),
            };
            tx.execute(
                "INSERT OR IGNORE INTO assets(digest,extension,size,quality) VALUES (?1,?2,?3,?4)",
                params![digest, extension, lease.expected as i64, quality],
            )
            .map_err(error)?;
            files::remove_if_present(&temp)?;
            files::sync_dir(&self.library)?;
            if let Err(denial) = check_authorized() {
                if created {
                    files::remove_if_present(&dest)?;
                    files::sync_dir(&self.library)?;
                }
                return Err(denial);
            }
            tx.commit().map_err(error)?;
            Ok(dest)
        })();
        let cleanup = files::remove_if_present(&temp);
        let path = result?;
        cleanup?;
        Ok(path)
    }

    pub(crate) fn fail_import(&self, id: i64) -> Result<(), String> {
        changed(
            self.connect()?
                .execute(
                    "UPDATE jobs SET state='failed' WHERE id=?1 AND state='published'",
                    [id],
                )
                .map_err(error)?,
        )
    }

    pub(crate) fn requeue_import(&self, id: i64, digest: &[u8; 32]) -> Result<(), String> {
        self.connect()?
            .execute(
                "UPDATE jobs SET state='published' WHERE id=?1 AND digest=?2 AND state='imported'",
                params![id, digest],
            )
            .map_err(error)?;
        Ok(())
    }

    pub(crate) fn mark_imported(&self, id: i64) -> Result<(), String> {
        changed(self.connect()?.execute("UPDATE jobs SET state='imported' WHERE id=?1 AND state IN ('published','imported')",[id]).map_err(error)?)
    }
}
