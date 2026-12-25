use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use rusqlite::{Connection, params};

use super::{Result, Store, target_for_service, vault};

pub(super) const MIGRATION: &str = "CREATE TABLE credential_staging (
    provider TEXT NOT NULL,
    credential_ref TEXT NOT NULL,
    PRIMARY KEY (provider, credential_ref)
) STRICT;";

const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(25);
const REMOVE_STAGED: &str =
    "DELETE FROM credential_staging WHERE provider = ?1 AND credential_ref = ?2";
const REMOVE_RETIRED: &str =
    "DELETE FROM credential_cleanup WHERE provider = ?1 AND credential_ref = ?2";

#[cfg(all(test, windows))]
pub(crate) const CONNECTION_RESTORE_TEST_CHILD: &str = "MEDIADEKA_TEST_CONNECTION_RESTORE_POOLS";

#[cfg(all(test, windows))]
pub(crate) static CONNECTION_WRITE_BUSY_ATTEMPTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(all(test, windows))]
pub(super) fn observe_restore_contention(connection: &mut Connection) -> Result<()> {
    if std::env::var_os(CONNECTION_RESTORE_TEST_CHILD).is_some() {
        connection.busy_handler(Some(observe_busy))?;
    }
    Ok(())
}

#[cfg(all(test, windows))]
fn observe_busy(attempt: i32) -> bool {
    if attempt == 0 {
        CONNECTION_WRITE_BUSY_ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    thread::sleep(Duration::from_millis(5));
    attempt < 35
}

pub(super) struct CredentialChanges {
    _lock: File,
    profile: PathBuf,
}

impl CredentialChanges {
    fn acquire(store: &Store, wait: Duration) -> Result<Option<Self>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(store.database.with_file_name("credential-cleanup.lock"))?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(Some(Self {
                        _lock: file,
                        profile: store.directory().to_owned(),
                    }));
                }
                Err(TryLockError::Error(error)) => return Err(error.into()),
                Err(TryLockError::WouldBlock) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Ok(None);
                    }
                    thread::sleep(remaining.min(LOCK_POLL));
                }
            }
        }
    }

    pub(super) fn lock(store: &Store) -> Result<Self> {
        Self::acquire(store, LOCK_WAIT)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Хранилище учётных данных профиля занято.",
            )
            .into()
        })
    }

    pub(super) fn try_lock(store: &Store) -> Result<Option<Self>> {
        Self::acquire(store, Duration::ZERO)
    }

    fn target(&self, service: &str, reference: &str) -> Result<String> {
        if service == super::lidarr::SERVICE {
            super::lidarr::scoped_target(&self.profile, reference)
        } else {
            target_for_service(service, reference)
        }
    }

    pub(super) fn stage(
        &self,
        connection: &Connection,
        service: &str,
        credential: &[u8],
    ) -> Result<String> {
        let reference: String =
            connection.query_row("SELECT hex(randomblob(16))", [], |row| row.get(0))?;
        let target = self.target(service, &reference)?;
        connection.execute(
            "INSERT INTO credential_staging (provider, credential_ref) VALUES (?1, ?2)",
            params![service, reference],
        )?;
        if let Err(error) = vault::write(&target, credential) {
            self.discard_staged(connection, service, &reference);
            return Err(error.into());
        }
        Ok(reference)
    }

    pub(super) fn defer_cleanup(
        &self,
        connection: &Connection,
        service: &str,
        reference: &str,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO credential_cleanup (provider, credential_ref) VALUES (?1, ?2)
             ON CONFLICT DO NOTHING",
            params![service, reference],
        )?;
        Ok(())
    }

    pub(super) fn keep(
        &self,
        connection: &Connection,
        service: &str,
        reference: &str,
    ) -> Result<()> {
        connection.execute(REMOVE_STAGED, params![service, reference])?;
        Ok(())
    }

    pub(super) fn discard_staged(&self, connection: &Connection, service: &str, reference: &str) {
        report(self.delete(connection, service, reference, REMOVE_STAGED));
    }

    pub(super) fn discard_retired(&self, connection: &Connection, service: &str, reference: &str) {
        report(self.delete(connection, service, reference, REMOVE_RETIRED));
    }

    fn delete(
        &self,
        connection: &Connection,
        service: &str,
        reference: &str,
        remove: &str,
    ) -> Result<()> {
        vault::delete(&self.target(service, reference)?)?;
        connection.execute(remove, params![service, reference])?;
        Ok(())
    }

    pub(super) fn recover(&self, connection: &Connection) -> Result<()> {
        let entries = {
            let mut query = connection.prepare(
                "SELECT provider, credential_ref, TRUE FROM credential_staging
                 UNION ALL
                 SELECT provider, credential_ref, FALSE FROM credential_cleanup",
            )?;
            query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut failure = None;
        for (service, reference, staged) in entries {
            let remove = if staged {
                REMOVE_STAGED
            } else {
                REMOVE_RETIRED
            };
            if let Err(error) = self.delete(connection, &service, &reference, remove) {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

pub(super) fn report(result: Result<()>) {
    if let Err(error) = result {
        eprintln!("Не удалось убрать данные подключения Mediadeka: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        path::PathBuf,
        process::{Command, Stdio},
        sync::mpsc,
    };

    use super::*;
    use crate::storage::StoreError;

    #[test]
    fn credential_lock_wait_has_a_deadline_across_processes() {
        const PROFILE: &str = "MEDIADEKA_TEST_CREDENTIAL_LOCK_PROFILE";
        const READY: &str = "credential-lock-ready";
        if let Some(directory) = env::var_os(PROFILE).map(PathBuf::from) {
            let store = Store::open(&directory).unwrap();
            let _guard = CredentialChanges::lock(&store).unwrap();
            fs::write(directory.join(READY), []).unwrap();
            io::read_to_string(io::stdin()).unwrap();
            return;
        }

        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let name = concat!(
            module_path!(),
            "::credential_lock_wait_has_a_deadline_across_processes"
        );
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", name.split_once("::").unwrap().1])
            .env(PROFILE, directory.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let ready = directory.path().join(READY);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() && Instant::now() < deadline {
            assert!(child.try_wait().unwrap().is_none());
            thread::sleep(LOCK_POLL);
        }
        assert!(ready.exists(), "lock holder did not start");
        let (finished, result) = mpsc::channel();
        let outcome = thread::scope(|scope| {
            scope.spawn(|| finished.send(CredentialChanges::lock(&store)).unwrap());
            let outcome = result.recv_timeout(LOCK_WAIT + Duration::from_secs(3));
            drop(child.stdin.take());
            assert!(child.wait().unwrap().success());
            outcome.expect("lock acquisition did not time out while the holder was alive")
        });
        assert!(matches!(
            outcome,
            Err(StoreError::Io(error)) if error.kind() == io::ErrorKind::TimedOut
        ));
        let _guard = CredentialChanges::lock(&store).unwrap();
    }
}
