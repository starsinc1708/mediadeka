use crate::tr;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};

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
    account: Account,
    playlist: String,
    track: String,
}

impl Target {
    pub(crate) fn platform(&self) -> &'static str {
        self.account.provider.display_name()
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
                                    account: account.clone(),
                                    playlist: playlist.id,
                                    track: track.clone(),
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
    let Target {
        account,
        playlist,
        track,
        ..
    } = target;
    let store = Store::open_default().map_err(message)?;
    let cancelled = AtomicBool::new(false);
    let (active, credentials) = access(&store, account.provider, &account.profile.id, &cancelled)?;
    let _guard = store
        .lock_connection(account.provider, &cancelled)
        .map_err(message)?
        .ok_or(tr!("playlist-backend.account-busy"))?;
    let current = store
        .account(account.provider, &account.profile.id)
        .map_err(message)?
        .ok_or(tr!("playlist-backend.account-changed"))?;
    if !active.same_binding(account)
        || !current.same_binding(account)
        || store.credentials(&current).map_err(message)?.as_ref() != Some(&credentials)
    {
        return Err(tr!("playlist-backend.account-changed").into());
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

#[derive(Clone)]
pub(crate) struct BatchTarget {
    pub title: String,
    account: Account,
    playlist: String,
    tracks: Vec<String>,
}

impl BatchTarget {
    pub(crate) fn platform(&self) -> &'static str {
        self.account.provider.display_name()
    }

    pub(crate) fn total(&self) -> usize {
        self.tracks.len()
    }
}

pub(crate) struct BatchChoices {
    pub targets: Vec<BatchTarget>,
    pub unavailable: Vec<&'static str>,
}

pub(crate) fn selection_choices(
    recordings: &[QueueEntry],
    cancelled: &AtomicBool,
) -> Result<BatchChoices, String> {
    let store = Store::open_default().map_err(message)?;
    let mut matches: BTreeMap<(ProviderId, String), BTreeSet<String>> = BTreeMap::new();
    for entry in recordings {
        let Some(subject) = Subject::new(&entry.playlist, &entry.track) else {
            continue;
        };
        for destination in likes::destinations(&store, &subject)? {
            let (Some(provider), Some(profile), State::Ready { recording, .. }) =
                (destination.provider, destination.profile, destination.state)
            else {
                continue;
            };
            if !playlist_edit::supports_append(provider) {
                continue;
            }
            let track = match &recording.track.media {
                Some(Media::Provider {
                    provider: source,
                    id,
                }) if *source == provider => id.clone(),
                _ => recording.track.id.clone(),
            };
            matches
                .entry((provider, profile))
                .or_default()
                .insert(track);
        }
    }

    let mut targets = Vec::new();
    let mut unavailable = Vec::new();
    std::thread::scope(|scope| {
        let jobs = matches
            .iter()
            .map(|((provider, profile), tracks)| {
                let provider = *provider;
                let profile = profile.clone();
                let tracks = tracks.iter().cloned().collect::<Vec<_>>();
                let store = &store;
                (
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
                        Ok::<_, String>((account, tracks, playlists))
                    }),
                )
            })
            .collect::<Vec<_>>();
        for (provider, job) in jobs {
            match job.join() {
                Ok(Ok((account, tracks, playlists))) => {
                    targets.extend(playlists.into_iter().map(|playlist| BatchTarget {
                        title: playlist.title,
                        account: account.clone(),
                        playlist: playlist.id,
                        tracks: tracks.clone(),
                    }));
                }
                _ => unavailable.push(provider.display_name()),
            }
        }
    });
    targets.sort_by_cached_key(|target| (normalized(&target.title), target.platform()));
    Ok(BatchChoices {
        targets,
        unavailable,
    })
}

pub(crate) fn append_selected(target: &BatchTarget) -> (usize, Option<String>) {
    let present = present_tracks(target);
    let mut done = 0;
    let mut error = None;
    for track in &target.tracks {
        if present
            .as_ref()
            .is_some_and(|tracks| tracks.contains(track))
        {
            done += 1;
            continue;
        }
        let one = Target {
            title: target.title.clone(),
            account: target.account.clone(),
            playlist: target.playlist.clone(),
            track: track.clone(),
        };
        match append(&one) {
            Ok(_) => done += 1,
            Err(message) => {
                error.get_or_insert(message);
            }
        }
    }
    (done, error)
}

fn present_tracks(target: &BatchTarget) -> Option<BTreeSet<String>> {
    let store = Store::open_default().ok()?;
    let cancelled = AtomicBool::new(false);
    let (account, credentials) = access(
        &store,
        target.account.provider,
        &target.account.profile.id,
        &cancelled,
    )
    .ok()?;
    if !account.same_binding(&target.account) {
        return None;
    }
    playlist_edit::present(
        target.account.provider,
        &credentials,
        &target.playlist,
        &cancelled,
    )
    .ok()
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
        .ok_or(tr!("playlist-backend.account-changed"))?;
    let credentials = store
        .credentials(&account)
        .map_err(message)?
        .ok_or(tr!("playlist-backend.reconnect"))?;
    Ok((account, credentials))
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}
