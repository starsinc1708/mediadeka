use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{
    Result, Store, StoreError,
    credential_cleanup::{self, CredentialChanges},
    target_for_service, vault,
};
use crate::providers::lidarr::{Client, normalized_server};

pub(super) const SERVICE: &str = "lidarr";

pub(super) fn scoped_target(profile: &Path, reference: &str) -> Result<String> {
    target_for_service(SERVICE, reference)?;
    let mut digest = Sha256::new();
    digest.update(profile.canonicalize()?.as_os_str().as_encoded_bytes());
    digest.update([0]);
    digest.update(reference.as_bytes());
    let derived: String = digest.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    target_for_service(SERVICE, &derived)
}

pub(super) const MIGRATION: &str = "CREATE TABLE lidarr_connection (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    epoch INTEGER NOT NULL CHECK(epoch >= 0),
    server TEXT,
    credential_ref TEXT,
    remote_root TEXT,
    local_root TEXT,
    library_playlist_id INTEGER REFERENCES local_playlist(id) ON DELETE SET NULL,
    CHECK ((server IS NULL) = (credential_ref IS NULL)),
    CHECK ((remote_root IS NULL) = (local_root IS NULL)),
    CHECK (server IS NOT NULL OR local_root IS NULL)
) STRICT;
INSERT INTO lidarr_connection(singleton,epoch) VALUES (1,0);";

pub(crate) struct LidarrConfig {
    pub(crate) epoch: i64,
    pub(crate) server: String,
    pub(crate) remote_root: Option<String>,
    pub(crate) local_root: Option<PathBuf>,
}

pub(crate) struct LidarrSetup {
    pub(crate) server: String,
    pub(crate) api_key: String,
    pub(crate) remote_root: Option<String>,
    pub(crate) local_root: Option<PathBuf>,
}

pub(crate) struct LidarrSession {
    pub(crate) epoch: i64,
    pub(crate) server: String,
    pub(crate) api_key: String,
    pub(crate) remote_root: Option<String>,
    pub(crate) local_root: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
struct BoundCredential {
    server: String,
    profile: PathBuf,
    key: String,
}

struct Binding {
    epoch: i64,
    config: Option<(LidarrConfig, String)>,
}

fn binding(db: &Connection) -> Result<Binding> {
    Ok(db.query_row(
        "SELECT epoch,server,credential_ref,remote_root,local_root FROM lidarr_connection WHERE singleton=1",
        [],
        |row| {
            let epoch = row.get(0)?;
            let config = if let Some(server) = row.get::<_, Option<String>>(1)? {
                let remote_root = row.get(3)?;
                let local_root = row.get::<_, Option<String>>(4)?.map(PathBuf::from);
                Some((LidarrConfig { epoch, server, remote_root, local_root },row.get(2)?))
            } else {
                None
            };
            Ok(Binding {epoch,config})
        },
    )?)
}

pub(crate) fn epoch_current_in(db: &Connection, epoch: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lidarr_connection WHERE singleton=1 AND epoch=?1 AND credential_ref IS NOT NULL)",
        [epoch],
        |row| row.get(0),
    )?)
}

impl Store {
    pub(crate) fn lidarr_settings(&self) -> Result<(i64, Option<LidarrConfig>)> {
        let binding = binding(&self.connect()?)?;
        Ok((binding.epoch, binding.config.map(|(config, _)| config)))
    }

    pub(crate) fn lidarr_config(&self) -> Result<Option<LidarrConfig>> {
        self.lidarr_settings().map(|(_, config)| config)
    }

    pub(crate) fn lidarr_epoch_current(&self, epoch: i64) -> Result<bool> {
        epoch_current_in(&self.connect()?, epoch)
    }

    pub(crate) fn lidarr_session(&self) -> Result<Option<LidarrSession>> {
        let bound = binding(&self.connect()?)?;
        let Some((config, reference)) = bound.config else {
            return Ok(None);
        };
        let bytes = vault::read(&scoped_target(self.directory(), &reference)?)?;
        if !self.lidarr_epoch_current(bound.epoch)? {
            return Ok(None);
        }
        let bytes = bytes.ok_or(StoreError::InvalidData)?;
        let key: BoundCredential = serde_json::from_slice(&bytes)?;
        if key.profile != self.directory().canonicalize()? || key.server != config.server {
            return Err(StoreError::InvalidData);
        }
        Ok(Some(LidarrSession {
            epoch: bound.epoch,
            server: config.server,
            api_key: key.key,
            remote_root: config.remote_root,
            local_root: config.local_root,
        }))
    }

    pub(crate) fn set_lidarr_connection(
        &self,
        epoch: i64,
        setup: Option<&LidarrSetup>,
    ) -> Result<()> {
        let config = setup
            .map(|setup| -> Result<_> {
                Client::new(&setup.server, &setup.api_key).map_err(|_| StoreError::InvalidData)?;
                let server = normalized_server(&setup.server)
                    .map_err(|_| StoreError::InvalidData)?
                    .to_string();
                let local = match (&setup.remote_root, &setup.local_root) {
                    (Some(remote), Some(local))
                        if !remote.trim().is_empty()
                            && remote.len() <= 4096
                            && !remote.chars().any(char::is_control)
                            && local.is_absolute()
                            && local.is_dir() =>
                    {
                        Some(
                            local
                                .canonicalize()?
                                .to_str()
                                .ok_or(StoreError::InvalidData)?
                                .to_owned(),
                        )
                    }
                    (None, None) => None,
                    _ => return Err(StoreError::InvalidData),
                };
                let secret = serde_json::to_vec(&BoundCredential {
                    server: server.clone(),
                    profile: self.directory().canonicalize()?,
                    key: setup.api_key.clone(),
                })?;
                Ok((server, setup.remote_root.as_deref(), local, secret))
            })
            .transpose()?;
        let changes = CredentialChanges::lock(self)?;
        let mut db = self.connect()?;
        let old = binding(&db)?;
        if old.epoch != epoch {
            return Err(StoreError::LocalChangeRejected);
        }
        if old.config.is_none() && config.is_none() {
            return Ok(());
        }
        let staged = config
            .as_ref()
            .map(|(_, _, _, bytes)| changes.stage(&db, SERVICE, bytes))
            .transpose()?;
        let result = (|| -> Result<()> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.execute(
                "UPDATE lidarr_connection SET epoch=epoch+1,server=?1,credential_ref=?2,remote_root=?3,local_root=?4
                 WHERE singleton=1 AND epoch=?5",
                params![config.as_ref().map(|v| &v.0),staged,config.as_ref().and_then(|v| v.1),config.as_ref().and_then(|v| v.2.as_ref()), epoch],
            )? != 1 { return Err(StoreError::LocalChangeRejected); }
            if let Some((_, reference)) = &old.config {
                changes.defer_cleanup(&tx, SERVICE, reference)?;
            }
            if let Some(reference) = &staged {
                changes.keep(&tx, SERVICE, reference)?;
            }
            tx.commit()?;
            Ok(())
        })();
        if result.is_err()
            && let Some(reference) = staged
        {
            changes.discard_staged(&db, SERVICE, &reference);
        } else if result.is_ok() {
            credential_cleanup::report(changes.recover(&db));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_state_and_stale_settings_do_not_touch_vault_or_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.lidarr_session().unwrap().is_none());
        assert!(store.lidarr_config().unwrap().is_none());
        store.set_lidarr_connection(0, None).unwrap();
        assert_eq!(store.lidarr_settings().unwrap().0, 0);
        let invalid = LidarrSetup {
            server: "http://example.org".into(),
            api_key: "test-key".into(),
            remote_root: None,
            local_root: None,
        };
        assert!(store.set_lidarr_connection(0, Some(&invalid)).is_err());
        assert!(store.set_lidarr_connection(5, None).is_err());
        assert!(!store.lidarr_epoch_current(0).unwrap());
    }
    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "requires an unlocked disposable desktop keyring"
    )]
    fn verify_bound_secret_rotation_and_disconnect_preserve_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let source = Store::open(dir.path()).unwrap();
        let server = "http://127.0.0.1:8686/";
        let setup = LidarrSetup {
            server: server.into(),
            api_key: "fixture-lidarr-vault-token".into(),
            remote_root: Some("/music".into()),
            local_root: Some(dir.path().into()),
        };
        source.set_lidarr_connection(0, Some(&setup)).unwrap();
        let reopened = Store::open(dir.path()).unwrap();
        let session = reopened.lidarr_session().unwrap().unwrap();
        assert_eq!(session.epoch, 1);
        assert_eq!(session.api_key, setup.api_key);
        let db = source.connect().unwrap();
        let reference = binding(&db).unwrap().config.unwrap().1;
        let target = scoped_target(dir.path(), &reference).unwrap();
        assert_ne!(target, scoped_target(other.path(), &reference).unwrap());
        assert!(
            !std::fs::read(&source.database)
                .unwrap()
                .windows(setup.api_key.len())
                .any(|bytes| bytes == setup.api_key.as_bytes())
        );
        db.execute(
            "UPDATE lidarr_connection SET server='http://127.0.0.1:9999/' WHERE singleton=1",
            [],
        )
        .unwrap();
        assert!(source.lidarr_session().is_err());
        db.execute(
            "UPDATE lidarr_connection SET server=?1 WHERE singleton=1",
            [server],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_playlist(name) VALUES('Local fixture')",
            [],
        )
        .unwrap();
        let playlist = db.last_insert_rowid();
        db.execute(
            "UPDATE lidarr_connection SET library_playlist_id=?1",
            [playlist],
        )
        .unwrap();
        assert!(source.set_lidarr_connection(0, None).is_err());
        source.set_lidarr_connection(1, None).unwrap();
        assert!(source.lidarr_session().unwrap().is_none());
        assert!(!source.lidarr_epoch_current(1).unwrap());
        assert!(vault::read(&target).unwrap().is_none());
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM local_playlist WHERE id=?1",
                [playlist],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
