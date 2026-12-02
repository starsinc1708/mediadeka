use std::fs::{File, OpenOptions, TryLockError};

use rusqlite::{Connection, params};

use super::{Result, Store, target_for_service, vault};

pub(super) struct CredentialChanges {
    _lock: File,
}

impl CredentialChanges {
    fn lock_file(store: &Store) -> Result<File> {
        Ok(OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(store.database.with_file_name("credential-cleanup.lock"))?)
    }

    pub(super) fn lock(store: &Store) -> Result<Self> {
        let file = Self::lock_file(store)?;
        file.lock()?;
        Ok(Self { _lock: file })
    }

    pub(super) fn try_lock(store: &Store) -> Result<Option<Self>> {
        let file = Self::lock_file(store)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _lock: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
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
        let target = target_for_service(service, &reference)?;
        self.defer_cleanup(connection, service, &reference)?;
        if let Err(error) = vault::write(&target, credential) {
            self.discard(connection, service, &reference);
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
        connection.execute(
            "DELETE FROM credential_cleanup WHERE provider = ?1 AND credential_ref = ?2",
            params![service, reference],
        )?;
        Ok(())
    }

    pub(super) fn discard(&self, connection: &Connection, service: &str, reference: &str) {
        report(self.delete(connection, service, reference));
    }

    fn delete(&self, connection: &Connection, service: &str, reference: &str) -> Result<()> {
        vault::delete(&target_for_service(service, reference)?)?;
        self.keep(connection, service, reference)
    }

    pub(super) fn recover(&self, connection: &Connection) -> Result<()> {
        let entries = {
            let mut query =
                connection.prepare("SELECT provider, credential_ref FROM credential_cleanup")?;
            query
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut failure = None;
        for (service, reference) in entries {
            if let Err(error) = self.delete(connection, &service, &reference) {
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
