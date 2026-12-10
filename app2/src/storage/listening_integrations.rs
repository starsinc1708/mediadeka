mod history_export;
mod outbox;
mod queue_status;
mod remote_history;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::integrations::{Preferences, Service};

use super::{
    Result, Store, StoreError,
    credential_cleanup::{self, CredentialChanges},
    target_for_service, vault,
};

pub(super) const MIGRATION: &str = "
    CREATE TABLE listening_preferences (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        payload TEXT NOT NULL
    ) STRICT;
    CREATE TABLE listening_connection (
        service TEXT PRIMARY KEY CHECK (service IN ('lastfm', 'listenbrainz')),
        credential_ref TEXT NOT NULL
    ) STRICT;";

pub(super) fn is_listening_service(service: &str) -> bool {
    Service::ALL.into_iter().any(|value| value.id() == service)
}

impl Store {
    pub(crate) fn listening_preferences(&self) -> Result<Preferences> {
        Self::listening_preferences_in(&self.connect()?)
    }

    fn listening_preferences_in(connection: &Connection) -> Result<Preferences> {
        let payload: Option<String> = connection
            .query_row("SELECT payload FROM listening_preferences", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(payload
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_listening_preferences(&self, preferences: &Preferences) -> Result<()> {
        Self::set_listening_preferences_in(&self.connect()?, preferences)
    }

    pub(super) fn set_listening_preferences_in(
        connection: &Connection,
        preferences: &Preferences,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO listening_preferences (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload",
            [serde_json::to_string(preferences)?],
        )?;
        outbox::purge_disallowed(connection, preferences)?;
        Ok(())
    }

    pub(crate) fn listening_account<T: DeserializeOwned>(
        &self,
        service: Service,
    ) -> Result<Option<T>> {
        Ok(self
            .bound_listening_account(service)?
            .map(|(_, account)| account))
    }

    pub(crate) fn bound_listening_account<T: DeserializeOwned>(
        &self,
        service: Service,
    ) -> Result<Option<(String, T)>> {
        let connection = self.connect()?;
        let mut reference: Option<String> = connection
            .query_row(
                "SELECT credential_ref FROM listening_connection WHERE service = ?1",
                [service.id()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(mut current) = reference.take() else {
            return Ok(None);
        };
        let mut bytes = vault::read(&target_for_service(service.id(), &current)?)?;
        if bytes.is_none() {
            let latest: Option<String> = connection
                .query_row(
                    "SELECT credential_ref FROM listening_connection WHERE service = ?1",
                    [service.id()],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(reference) = latest
                && reference != current
            {
                current = reference;
                bytes = vault::read(&target_for_service(service.id(), &current)?)?;
            }
        }
        let bytes = bytes.ok_or(StoreError::InvalidData)?;
        Ok(Some((current, serde_json::from_slice(&bytes)?)))
    }

    pub(crate) fn set_listening_account<T: Serialize>(
        &self,
        service: Service,
        account: Option<&T>,
    ) -> Result<()> {
        let payload = account.map(serde_json::to_vec).transpose()?;
        let changes = CredentialChanges::lock(self)?;
        let mut database = self.connect()?;
        let new = payload
            .as_deref()
            .map(|bytes| changes.stage(&database, service.id(), bytes))
            .transpose()?;
        let result = (|| -> Result<()> {
            let tx = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT OR IGNORE INTO credential_cleanup (provider, credential_ref)
                 SELECT service, credential_ref FROM listening_connection WHERE service = ?1",
                [service.id()],
            )?;
            if let Some(reference) = &new {
                tx.execute(
                    "INSERT INTO listening_connection (service, credential_ref) VALUES (?1, ?2)
                     ON CONFLICT (service) DO UPDATE SET credential_ref = excluded.credential_ref",
                    params![service.id(), reference],
                )?;
                changes.keep(&tx, service.id(), reference)?;
            } else {
                tx.execute(
                    "DELETE FROM listening_connection WHERE service = ?1",
                    [service.id()],
                )?;
            }
            if service == Service::ListenBrainz && outbox::installed(&tx)? {
                outbox::rebind(&tx, new.as_deref(), payload.as_deref())?;
            }
            tx.commit()?;
            credential_cleanup::report(changes.recover(&database));
            Ok(())
        })();
        if result.is_err()
            && let Some(reference) = new
        {
            changes.discard_staged(&database, service.id(), &reference);
        }
        result
    }
}
