use std::{collections::BTreeMap, path::PathBuf, sync::atomic::AtomicBool};

use crate::{
    music::{
        likes::{self, State, Subject},
        normalized, spotify_access,
    },
    playback::QueueEntry,
    playlist::{Media, PlaylistKey},
    providers::{Credentials, ProviderId, playlist_edit},
    storage::{Account, Store},
};

#[derive(Clone)]
pub(crate) struct Target {
    pub title: String,
    pub destination: Destination,
}

#[derive(Clone)]
pub(crate) enum Destination {
    Local {
        id: i64,
        file: PathBuf,
    },
    Remote {
        account: Account,
        playlist: String,
        track: String,
    },
}

impl Target {
    pub(crate) fn platform(&self) -> &'static str {
        match &self.destination {
            Destination::Local { .. } => "Mediadeka",
            Destination::Remote { account, .. } => account.provider.display_name(),
        }
    }
}

pub(crate) struct Choices {
    pub targets: Vec<Target>,
    pub unavailable: Vec<&'static str>,
}

pub(crate) fn choices(
    recordings: &[QueueEntry],
    cancelled: &AtomicBool,
) -> Result<Choices, String> {
    let store = Store::open_default().map_err(message)?;
    let mut targets = Vec::new();
    if let Some(file) = recordings
        .iter()
        .find_map(|entry| match &entry.track.media {
            Some(Media::File(file)) => Some(file),
            _ => None,
        })
    {
        let folders = store.connected_local_folders().map_err(message)?;
        targets.extend(
            store
                .local_playlists()
                .map_err(message)?
                .into_iter()
                .filter(|playlist| !folders.iter().any(|(id, _)| *id == playlist.id))
                .map(|playlist| Target {
                    title: playlist.name,
                    destination: Destination::Local {
                        id: playlist.id,
                        file: file.clone(),
                    },
                }),
        );
    }
    let mut matches = BTreeMap::new();
    for entry in recordings {
        let Some(subject) = Subject::new(&entry.playlist, &entry.track) else {
            continue;
        };
        for destination in likes::destinations(&store, &subject)? {
            if let (Some(provider), Some(profile), State::Ready { recording, .. }) =
                (destination.provider, destination.profile, destination.state)
                && playlist_edit::supports_append(provider)
            {
                let direct = subject.identity.provider == Some(provider)
                    && subject.identity.profile.as_ref() == Some(&profile);
                let track = match &recording.track.media {
                    Some(Media::Provider {
                        provider: source,
                        id,
                    }) if *source == provider => id.clone(),
                    _ => recording.track.id.clone(),
                };
                matches
                    .entry((provider, profile))
                    .or_insert_with(BTreeMap::new)
                    .entry(track)
                    .and_modify(|rank| *rank |= direct)
                    .or_insert(direct);
            }
        }
    }

    let mut unavailable = Vec::new();
    std::thread::scope(|scope| {
        let jobs = matches
            .into_iter()
            .filter_map(|((provider, profile), tracks)| {
                let priority = tracks.values().any(|direct| *direct);
                let mut candidates = tracks.into_iter().filter(|(_, direct)| *direct == priority);
                let (track, _) = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                let store = &store;
                Some((
                    provider,
                    scope.spawn(move || {
                        let (account, credentials) = access(store, provider, &profile, cancelled)?;
                        let playlists = playlist_edit::writable(
                            provider,
                            &credentials,
                            &account.profile,
                            cancelled,
                        )
                        .map_err(message)?;
                        Ok::<_, String>(
                            playlists
                                .into_iter()
                                .map(|playlist| Target {
                                    title: playlist.title,
                                    destination: Destination::Remote {
                                        account: account.clone(),
                                        playlist: playlist.id,
                                        track: track.clone(),
                                    },
                                })
                                .collect::<Vec<_>>(),
                        )
                    }),
                ))
            })
            .collect::<Vec<_>>();
        for (provider, job) in jobs {
            match job.join() {
                Ok(Ok(items)) => targets.extend(items),
                _ => unavailable.push(provider.display_name()),
            }
        }
    });
    targets.sort_by_cached_key(|target| (normalized(&target.title), target.platform()));
    Ok(Choices {
        targets,
        unavailable,
    })
}

pub(crate) fn append(target: &Target) -> Result<PlaylistKey, String> {
    let Destination::Remote {
        account,
        playlist,
        track,
    } = &target.destination
    else {
        return Err("Не удалось открыть выбранное назначение.".into());
    };
    let store = Store::open_default().map_err(message)?;
    let cancelled = AtomicBool::new(false);
    let (active, credentials) = access(&store, account.provider, &account.profile.id, &cancelled)?;
    let _guard = store
        .lock_connection(account.provider, &cancelled)
        .map_err(message)?
        .ok_or("Подключение занято. Повторите действие.")?;
    let current = store
        .account(account.provider, &account.profile.id)
        .map_err(message)?
        .ok_or("Подключение изменилось.")?;
    if !active.same_binding(account)
        || !current.same_binding(account)
        || store.credentials(&current).map_err(message)?.as_ref() != Some(&credentials)
    {
        return Err("Подключение изменилось.".into());
    }
    let cached = super::PlaylistScope::for_source(
        &store,
        account.provider,
        Some(current),
        playlist,
        &crate::music::region(),
    )
    .ok()
    .and_then(|scope| scope.cached().ok().flatten().map(|value| (scope, value)));
    playlist_edit::append(
        account.provider,
        &credentials,
        &account.profile,
        playlist,
        track,
        &cancelled,
    )
    .map_err(message)?;
    if let Some((scope, previous)) = cached {
        let _ = scope.remove_snapshot(&previous);
    }
    Ok(PlaylistKey::Source {
        provider: account.provider,
        profile: Some(account.profile.id.clone()),
        id: playlist.clone(),
    })
}

fn access(
    store: &Store,
    provider: ProviderId,
    profile: &str,
    cancelled: &AtomicBool,
) -> Result<(Account, Credentials), String> {
    if provider == ProviderId::Spotify {
        return spotify_access::prepare(store, profile, cancelled).map_err(message);
    }
    let account = store
        .account(provider, profile)
        .map_err(message)?
        .ok_or("Подключение изменилось.")?;
    let credentials = store
        .credentials(&account)
        .map_err(message)?
        .ok_or("Подключите площадку заново.")?;
    Ok((account, credentials))
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}
