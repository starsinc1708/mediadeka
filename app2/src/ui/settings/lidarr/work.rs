use crate::{
    music::{independent, library::lidarr_sync},
    providers::lidarr::{Client, normalized_server},
    runtime,
    storage::{
        Store,
        lidarr::{LidarrConfig, LidarrSetup},
    },
};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) enum Work {
    Load,
    Save(i64, LidarrSetup),
    Forget(i64),
    Verify(i64),
    Sync(i64),
}

pub(super) struct Outcome {
    pub epoch: i64,
    pub config: Option<LidarrConfig>,
    pub message: Option<String>,
}

impl Work {
    pub(super) async fn run(self, stop: Arc<AtomicBool>) -> Result<Outcome, String> {
        let store = runtime::database()
            .spawn(Store::open_default)
            .await
            .map_err(|_| storage_error())?;
        let message = match self {
            Self::Load => None,
            Self::Forget(epoch) => {
                let db = store.clone();
                runtime::database()
                    .spawn(move || db.set_lidarr_connection(epoch, None))
                    .await
                    .map_err(|_| storage_error())?;
                independent::clear();
                None
            }
            Self::Save(epoch, mut setup) => {
                let server = normalized_server(&setup.server)
                    .map_err(|e| e.message)?
                    .to_string();
                if setup.api_key.is_empty() {
                    let db = store.clone();
                    let previous = runtime::database()
                        .spawn(move || db.lidarr_session())
                        .await
                        .map_err(|_| storage_error())?
                        .filter(|s| s.epoch == epoch && s.server == server)
                        .ok_or_else(|| crate::tr!("provider.lidarr.invalid-key").to_owned())?;
                    setup.api_key = previous.api_key;
                }
                setup.server = server;
                let (version, setup) = runtime::network()
                    .spawn(move || {
                        let client =
                            Client::new(&setup.server, &setup.api_key).map_err(|e| e.message)?;
                        let status = client.status(&stop).map_err(|_| unreachable_error())?;
                        Ok::<_, String>((status.version, setup))
                    })
                    .await?;
                let db = store.clone();
                runtime::database()
                    .spawn(move || db.set_lidarr_connection(epoch, Some(&setup)))
                    .await
                    .map_err(|_| storage_error())?;
                independent::clear();
                Some(crate::trf!("settings.lidarr.checked", version))
            }
            Self::Verify(epoch) | Self::Sync(epoch) => {
                let db = store.clone();
                let session = runtime::database()
                    .spawn(move || db.lidarr_session())
                    .await
                    .map_err(|_| storage_error())?
                    .filter(|s| s.epoch == epoch)
                    .ok_or_else(storage_error)?;
                let db = store.clone();
                let text = if matches!(self, Self::Sync(_)) {
                    runtime::network()
                        .spawn(move || {
                            let report = lidarr_sync::sync(&db, &session, &stop).map_err(
                                |error| match error {
                                    lidarr_sync::SyncError::Mapping
                                    | lidarr_sync::SyncError::TooLarge => error.to_string(),
                                    lidarr_sync::SyncError::Storage(
                                        crate::storage::StoreError::ImportCancelled,
                                    ) => crate::tr!("storage.import-canceled").to_owned(),
                                    _ => crate::tr!("settings.lidarr.sync-failed").to_owned(),
                                },
                            )?;
                            Ok::<_, String>(crate::trf!(
                                "settings.lidarr.report",
                                scanned = report.scanned,
                                imported = report.imported,
                                existing = report.existing,
                                skipped = report.skipped
                            ))
                        })
                        .await?
                } else {
                    runtime::network()
                        .spawn(move || {
                            let client = Client::new(&session.server, &session.api_key)
                                .map_err(|e| e.message)?;
                            let status = client.status(&stop).map_err(|_| unreachable_error())?;
                            Ok::<_, String>(crate::trf!(
                                "settings.lidarr.checked",
                                version = status.version
                            ))
                        })
                        .await?
                };
                let db = store.clone();
                if !runtime::database()
                    .spawn(move || db.lidarr_epoch_current(epoch))
                    .await
                    .map_err(|_| storage_error())?
                {
                    return Err(storage_error());
                }
                Some(text)
            }
        };
        let (epoch, config) = runtime::database()
            .spawn(move || store.lidarr_settings())
            .await
            .map_err(|_| storage_error())?;
        Ok(Outcome {
            epoch,
            config,
            message,
        })
    }
}

fn storage_error() -> String {
    crate::tr!("settings.lidarr.storage-error").to_owned()
}

fn unreachable_error() -> String {
    crate::tr!("settings.lidarr.verify-failed").to_owned()
}
