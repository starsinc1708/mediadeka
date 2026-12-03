use std::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

use sha2::{Digest, Sha256};

use crate::{
    model::{ObjectKind, ObjectRef, reference::scoped_key},
    music::sound,
    playback::QueueEntry,
    playlist::{Media, PlaylistKey},
    providers::{Credentials, ProviderId, catalog},
    storage::{Account, Store},
};

use super::{LibraryId, SongId};

const PROVIDER: ProviderId = ProviderId::OpenSubsonic;

#[derive(Clone)]
pub(crate) struct Catalog {
    binding: Account,
    library_id: LibraryId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CatalogError {
    BindingUnavailable,
    InvalidQueueEntry,
    SongUnavailable,
    Cancelled,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::BindingUnavailable => "Подключение OpenSubsonic недоступно или изменилось.",
            Self::InvalidQueueEntry => "Запись не принадлежит каталогу комнаты.",
            Self::SongUnavailable => "Запись недоступна в каталоге комнаты.",
            Self::Cancelled => "Запрос каталога отменён.",
        })
    }
}

impl std::error::Error for CatalogError {}

impl Catalog {
    pub(crate) fn open(store: &Store, profile: &str) -> Result<Self, CatalogError> {
        let binding = store
            .account(PROVIDER, profile)
            .ok()
            .flatten()
            .ok_or(CatalogError::BindingUnavailable)?;
        let credentials = current_credentials(store, &binding)?;
        let library_id = library_id(&credentials)?;
        Ok(Self {
            binding,
            library_id,
        })
    }

    pub(crate) fn binding(&self) -> &Account {
        &self.binding
    }

    pub(crate) fn library_id(&self) -> LibraryId {
        self.library_id
    }

    pub(crate) fn is_current(&self, store: &Store) -> bool {
        self.credentials(store).is_ok()
    }

    pub(crate) fn song_id(
        &self,
        store: &Store,
        entry: &QueueEntry,
    ) -> Result<SongId, CatalogError> {
        self.credentials(store)?;
        if entry.playlist.connected_source()
            != Some((PROVIDER, Some(self.binding.profile.id.as_str())))
        {
            return Err(CatalogError::InvalidQueueEntry);
        }
        let recording = sound::recording(&entry.playlist, &entry.track)
            .filter(|recording| recording.provider == PROVIDER)
            .ok_or(CatalogError::InvalidQueueEntry)?;
        SongId::new(recording.id).map_err(|_| CatalogError::InvalidQueueEntry)
    }

    pub(crate) fn queue_entry(
        &self,
        store: &Store,
        song: &SongId,
        cancelled: &AtomicBool,
    ) -> Result<QueueEntry, CatalogError> {
        check_cancelled(cancelled)?;
        let reference = ObjectRef::native(PROVIDER, ObjectKind::Track, song.as_str().into())
            .ok_or(CatalogError::SongUnavailable)?;
        let credentials = self.credentials(store)?;
        let has_access = || {
            current_credentials(store, &self.binding).is_ok_and(|current| current == credentials)
        };
        let result =
            catalog::read_bound_opensubsonic_song(&reference, &credentials, cancelled, &has_access);
        check_cancelled(cancelled)?;
        if !has_access() {
            return Err(CatalogError::BindingUnavailable);
        }
        let page = result.map_err(|_| CatalogError::SongUnavailable)?;
        let track = page
            .tracks
            .into_iter()
            .next()
            .filter(|track| {
                track.id == reference.id
                    && matches!(&track.media, Some(Media::Provider { provider: PROVIDER, id })
                        if id == &reference.id)
            })
            .ok_or(CatalogError::SongUnavailable)?;
        Ok(QueueEntry {
            playlist: PlaylistKey::Source {
                provider: PROVIDER,
                profile: Some(self.binding.profile.id.clone()),
                id: scoped_key(reference.kind, &reference.id),
            },
            playlist_revision: None,
            index: 0,
            track,
            recommendations: Vec::new(),
        })
    }

    fn credentials(&self, store: &Store) -> Result<Credentials, CatalogError> {
        let credentials = current_credentials(store, &self.binding)?;
        if library_id(&credentials)? != self.library_id {
            return Err(CatalogError::BindingUnavailable);
        }
        Ok(credentials)
    }
}

fn current_credentials(store: &Store, binding: &Account) -> Result<Credentials, CatalogError> {
    let credentials = store
        .credentials(binding)
        .ok()
        .flatten()
        .ok_or(CatalogError::BindingUnavailable)?;
    if !store.account_binding_is_current(binding).unwrap_or(false) {
        return Err(CatalogError::BindingUnavailable);
    }
    Ok(credentials)
}

fn library_id(credentials: &Credentials) -> Result<LibraryId, CatalogError> {
    let server = catalog::canonical_opensubsonic_server(credentials)
        .map_err(|_| CatalogError::BindingUnavailable)?;
    Ok(LibraryId(Sha256::digest(server.as_str().as_bytes()).into()))
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), CatalogError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(CatalogError::Cancelled)
    } else {
        Ok(())
    }
}
