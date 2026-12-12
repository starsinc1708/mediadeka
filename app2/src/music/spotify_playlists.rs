use std::{fmt, sync::atomic::AtomicBool};

use crate::{
    model::{ObjectKind, scoped_key},
    music::spotify_access::{self, AccessError},
    playlist::{Playlist, PlaylistTrack},
    providers::{
        ErrorKind, ProviderError, ProviderId, SpotifyPlaylistAdapter, transfer::TransferPlaylist,
    },
    storage::{Account, MusicSnapshot, Store, StoreError},
    tr, trf,
};

const SPOTIFY: ProviderId = ProviderId::Spotify;

#[derive(Debug)]
pub(crate) enum Error {
    Store(StoreError),
    Provider(ProviderError),
    ChangedOrder,
    WriteAndCache(ProviderError, StoreError),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => fmt::Display::fmt(error, formatter),
            Self::Provider(error) => fmt::Display::fmt(error, formatter),
            Self::ChangedOrder => formatter.write_str(tr!("playlist.spotify.changed-order")),
            Self::WriteAndCache(error, cache) => {
                write!(formatter, "{error} {}", cache_failure(cache))
            }
        }
    }
}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<ProviderError> for Error {
    fn from(error: ProviderError) -> Self {
        Self::Provider(error)
    }
}

impl From<AccessError> for Error {
    fn from(error: AccessError) -> Self {
        match error {
            AccessError::Store(error) => Self::Store(error),
            AccessError::Provider(error) => Self::Provider(error),
        }
    }
}

pub(crate) struct Preview {
    pub(crate) account: Account,
    pub(crate) playlist: Option<TransferPlaylist>,
    pub(crate) revision: Option<String>,
}

pub(crate) fn preview(
    profile: &str,
    id: Option<&str>,
    displayed: Option<&Playlist>,
    cancelled: &AtomicBool,
) -> Result<Preview, Error> {
    crate::providers::check_cancelled(cancelled)?;
    let displayed = displayed
        .map(|playlist| {
            let revision = playlist
                .source_revision
                .as_deref()
                .filter(|revision| !revision.is_empty())
                .ok_or(Error::ChangedOrder)?;
            Ok::<_, Error>((revision, playlist.tracks.as_slice()))
        })
        .transpose()?;
    let store = Store::open_default()?;
    let account = bound_account(&store, profile, None)?;
    let (account, credentials) = spotify_access::playlist_access(&store, &account, cancelled)?;
    let (playlist, revision) = if let Some(id) = id {
        let adapter = SpotifyPlaylistAdapter::new(&credentials, &account.profile, cancelled);
        if displayed.is_some() && !SpotifyPlaylistAdapter::native(&credentials) {
            return Err(ProviderError {
                kind: ErrorKind::Unavailable,
                message: tr!("playlist.spotify.reconnect-to-edit").into(),
            }
            .into());
        }
        let (content, order) = adapter.inspect(id, displayed.is_some())?;
        if content.playlist.id != id || !content.playlist.owned {
            return Err(ProviderError {
                kind: ErrorKind::Rejected,
                message: tr!("playlist.spotify.owner-required").into(),
            }
            .into());
        }
        let revision = displayed
            .map(|(revision, rows)| verify_order(revision, content.revision, rows, &order))
            .transpose()?;
        (Some(content.playlist), revision)
    } else {
        (None, None)
    };
    bound_account(&store, profile, Some(&account))?;
    Ok(Preview {
        account,
        playlist,
        revision,
    })
}

fn verify_order(
    displayed: &str,
    current: Option<String>,
    rows: &[PlaylistTrack],
    order: &[(String, Option<String>)],
) -> Result<String, Error> {
    current
        .filter(|revision| revision == displayed && same_order(rows, order))
        .ok_or(Error::ChangedOrder)
}

fn same_order(rows: &[PlaylistTrack], order: &[(String, Option<String>)]) -> bool {
    rows.len() == order.len()
        && rows
            .iter()
            .zip(order)
            .all(|(track, (id, added))| &track.id == id && &track.added == added)
}

pub(crate) enum Change {
    Create {
        title: String,
        description: String,
    },
    Update {
        title: Option<String>,
        description: Option<String>,
    },
    Visibility(bool),
    Delete,
    Remove {
        revision: String,
        positions: Vec<usize>,
    },
    Move {
        revision: String,
        from: usize,
        to: usize,
    },
    Cover(Vec<u8>),
}

pub(crate) enum Changed {
    Created { id: String, title: String },
    Updated { title: Option<String> },
    Deleted,
}

pub(crate) struct Written {
    pub(crate) changed: Changed,
    pub(crate) cache_warning: Option<String>,
}

pub(crate) fn write(
    expected: &Account,
    id: Option<&str>,
    change: Change,
) -> Result<Written, Error> {
    let store = Store::open_default()?;
    let cancelled = AtomicBool::new(false);
    let (account, credentials) = spotify_access::playlist_access(&store, expected, &cancelled)?;
    let _lock = store
        .lock_connection(SPOTIFY, &cancelled)?
        .ok_or_else(|| ProviderError {
            kind: ErrorKind::Network,
            message: tr!("connection.busy").into(),
        })?;
    let account = bound_account(&store, &account.profile.id, Some(&account))?;
    let adapter = SpotifyPlaylistAdapter::new(&credentials, &account.profile, &cancelled);
    let region = crate::music::region();
    let slot = id.map(|id| scoped_key(ObjectKind::Playlist, id));
    let receipt = match &slot {
        Some(slot) => store.versioned_music_snapshot::<serde::de::IgnoredAny>(
            SPOTIFY,
            Some(&account),
            &region,
            slot,
            None,
        ),
        None => Ok(None),
    };
    let outcome = send_change(&store, &account, &adapter, id, change);
    let invalidate = matches!(
        &outcome,
        Ok(_)
            | Err(Error::Provider(ProviderError {
                kind: ErrorKind::Network | ErrorKind::InvalidResponse | ErrorKind::Unavailable,
                ..
            }))
    );
    let cache_error = if invalidate {
        receipt
            .and_then(|receipt| {
                if let (
                    Some(slot),
                    Some(MusicSnapshot::Changed {
                        saved_at_ms,
                        generation,
                        ..
                    }),
                ) = (slot, receipt)
                {
                    store.remove_catalog_snapshot_version(
                        &account,
                        &region,
                        &slot,
                        saved_at_ms,
                        generation,
                    )?;
                }
                Ok(())
            })
            .err()
    } else {
        None
    };
    match (outcome, cache_error) {
        (Ok(changed), cache) => Ok(Written {
            changed,
            cache_warning: cache.as_ref().map(cache_failure),
        }),
        (Err(Error::Provider(error)), Some(cache)) => Err(Error::WriteAndCache(error, cache)),
        (Err(error), _) => Err(error),
    }
}

fn cache_failure(error: &StoreError) -> String {
    trf!("playlist.spotify.cache-clear-failed", error)
}

fn send_change(
    store: &Store,
    account: &Account,
    adapter: &SpotifyPlaylistAdapter<'_>,
    id: Option<&str>,
    change: Change,
) -> Result<Changed, Error> {
    let id = || {
        id.ok_or_else(|| ProviderError {
            kind: ErrorKind::InvalidInput,
            message: trf!(
                "provider.catalog.invalid-item-id",
                service = SPOTIFY.display_name()
            ),
        })
    };
    match change {
        Change::Create { title, description } => {
            let description = (!description.is_empty()).then_some(description.as_str());
            let id = super::spotify_creation::create(store, account, adapter, &title, description)?;
            return Ok(Changed::Created { id, title });
        }
        Change::Update { title, description } => {
            adapter.update(id()?, title.as_deref(), description.as_deref())?;
            return Ok(Changed::Updated { title });
        }
        Change::Visibility(public) => adapter.set_public(id()?, public)?,
        Change::Delete => {
            adapter.delete(id()?)?;
            return Ok(Changed::Deleted);
        }
        Change::Remove {
            revision,
            positions,
        } => adapter.remove(id()?, &revision, &positions)?,
        Change::Move { revision, from, to } => adapter.move_item(id()?, &revision, from, to)?,
        Change::Cover(bytes) => adapter.upload_cover(id()?, &bytes)?,
    }
    Ok(Changed::Updated { title: None })
}

fn bound_account(
    store: &Store,
    profile: &str,
    expected: Option<&Account>,
) -> Result<Account, Error> {
    let account = store
        .account(SPOTIFY, profile)?
        .filter(|account| expected.is_none_or(|expected| account.same_binding(expected)))
        .ok_or_else(account_changed)?;
    if !store.account_binding_is_current(&account)? {
        return Err(account_changed().into());
    }
    Ok(account)
}

fn account_changed() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Rejected,
        message: tr!("playlist-backend.account-changed").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_order_keeps_all_occurrences_and_uses_native_ids() {
        let order = [
            ("a", Some("2026-12-11T12:05:32+00:00")),
            ("spotify:local:one", None),
            ("a", Some("2026-12-11T12:05:33+00:00")),
            ("b", None),
        ]
        .map(|(id, added)| (id.to_owned(), added.map(str::to_owned)));
        let rows = order.each_ref().map(|(id, added)| PlaylistTrack {
            id: id.clone(),
            title: String::new(),
            artist: String::new(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: None,
            album_ref: None,
            artwork: None,
            added: added.clone(),
            duration: None,
            media: None,
        });
        assert!(same_order(&rows, &order));
        assert!(!same_order(&rows[..3], &order));
        let repeated_rows = [rows[0].clone(), rows[0].clone()];
        let repeated_order = [order[0].clone(), order[0].clone()];
        assert!(
            verify_order(
                "displayed",
                Some("displayed".into()),
                &repeated_rows,
                &repeated_order
            )
            .is_ok()
        );
        assert!(matches!(
            verify_order(
                "displayed",
                Some("changed".into()),
                &repeated_rows,
                &repeated_order
            ),
            Err(Error::ChangedOrder)
        ));
        let mut reordered = order;
        reordered.swap(0, 2);
        assert!(!same_order(&rows, &reordered));
        reordered.swap(0, 2);
        reordered.swap(1, 2);
        assert!(!same_order(&rows, &reordered));
    }
}
