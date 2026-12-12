use sha2::{Digest, Sha256};

use super::spotify_playlists::Error;
use crate::{
    providers::{ErrorKind, ProviderError, SpotifyPlaylistAdapter},
    storage::{Account, Store},
};

pub(super) fn create(
    store: &Store,
    account: &Account,
    adapter: &SpotifyPlaylistAdapter<'_>,
    title: &str,
    description: Option<&str>,
) -> Result<String, Error> {
    let mut digest = Sha256::new();
    digest.update(title.len().to_le_bytes());
    digest.update(title);
    digest.update(description.unwrap_or_default());
    let key = format!("{:x}", digest.finalize());
    let allocated = store.spotify_creation(account, &key)?;
    let uncertain = || ProviderError {
        kind: ErrorKind::InvalidResponse,
        message: crate::tr!("transfer.uncertain").into(),
    };
    if allocated.as_deref() == Some("") {
        return Err(uncertain().into());
    }
    let result = adapter.create(title, description, allocated.as_deref(), |id| {
        store
            .save_spotify_creation(account, &key, Some(id))
            .map_err(|_| uncertain())
    });
    if result.is_ok()
        || (result.as_ref().is_err_and(|e| {
            matches!(
                e.kind,
                ErrorKind::Rejected
                    | ErrorKind::InvalidInput
                    | ErrorKind::Expired
                    | ErrorKind::Revoked
                    | ErrorKind::QuotaExceeded
                    | ErrorKind::RateLimited { .. }
            )
        }) && store.spotify_creation(account, &key)?.as_deref() == Some(""))
    {
        store.save_spotify_creation(account, &key, None)?;
    }
    Ok(result?)
}
