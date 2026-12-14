mod plan;

use crate::{tr, trf};
use plan::{RecordingMatches, distinct_recordings, insert_match, is_present};

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    model::reference::valid_id,
    music::{
        ObjectKind, ObjectRef,
        likes::{LikeIdentity, Subject},
        normalized,
        service::cached_links,
        spotify_access,
    },
    playback::QueueEntry,
    playlist::PlaylistKey,
    providers::{Credentials, ProviderId, playlist_edit},
    storage::{Account, Store},
};

#[derive(Clone)]
pub(crate) struct Target {
    pub title: String,
    account: Account,
    playlist: String,
    track: String,
    aliases: Vec<String>,
}

impl Target {
    pub(crate) fn destination(&self) -> String {
        destination_name(&self.account)
    }

    pub(crate) fn same_target(&self, other: &Self) -> bool {
        self.account.same_binding(&other.account)
            && self.playlist == other.playlist
            && self.track == other.track
    }

    pub(crate) fn provider_profile(&self) -> (ProviderId, &str) {
        (self.account.provider, &self.account.profile.id)
    }

    pub(crate) fn is_playlist(&self, key: &PlaylistKey) -> bool {
        matches!(key, PlaylistKey::Source { provider, profile: Some(profile), id }
            if self.provider_profile() == (*provider, profile.as_str()) && &self.playlist == id)
    }
}

fn destination_name(account: &Account) -> String {
    let provider = account.provider.display_name();
    if account.profile.name.trim().is_empty() {
        return provider.to_owned();
    }
    format!("{provider} · {}", account.profile.name)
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
    let matches = recording_matches(&store, recordings, cancelled)?;

    let mut unavailable = Vec::new();
    std::thread::scope(|scope| {
        let jobs = matches
            .into_iter()
            .filter_map(|(account, tracks)| {
                let priority = tracks.values().any(|recording| recording.direct);
                let mut candidates = distinct_recordings(tracks, |id| {
                    playlist_edit::membership_id(account.provider, id)
                })
                .into_iter()
                .filter(|(_, recording)| recording.direct == priority);
                let (track, source) = candidates.next()?;
                if candidates.next().is_some() {
                    unavailable.push(account.provider.display_name());
                    return None;
                }
                let store = &store;
                let provider = account.provider;
                Some((
                    provider,
                    scope.spawn(move || {
                        let (account, playlists) =
                            writable(store, &account, cancelled).map_err(message)?;
                        Ok::<_, String>(
                            playlists
                                .into_iter()
                                .map(|playlist| Target {
                                    title: playlist.title,
                                    account: account.clone(),
                                    playlist: playlist.id,
                                    track: track.clone(),
                                    aliases: source.aliases.clone(),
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
    unavailable.sort_unstable();
    unavailable.dedup();
    targets.sort_by_cached_key(|target| (normalized(&target.title), target.destination()));
    Ok(Choices {
        targets,
        unavailable,
    })
}

fn recording_matches(
    store: &Store,
    recordings: &[QueueEntry],
    cancelled: &AtomicBool,
) -> Result<Vec<(Account, RecordingMatches)>, String> {
    let mut accounts = Vec::new();
    for summary in store.accounts().map_err(message)? {
        if playlist_edit::supports_append(summary.provider)
            && let Some(account) = store
                .account(summary.provider, &summary.profile.id)
                .map_err(message)?
            && store
                .account_binding_is_current(&account)
                .map_err(message)?
        {
            accounts.push((account, BTreeMap::new()));
        }
    }
    let region = crate::music::region();
    let pairs = store.confirmed_track_pairs().map_err(message)?;
    let mut confirmed_by_recording: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (source, target) in &pairs {
        confirmed_by_recording
            .entry(confirmation_key(source))
            .or_default()
            .push(target);
        confirmed_by_recording
            .entry(confirmation_key(target))
            .or_default()
            .push(source);
    }
    for (ordinal, entry) in recordings.iter().enumerate() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let Some(subject) = Subject::new(&entry.playlist, &entry.track) else {
            continue;
        };
        let reference = subject.identity.reference();
        let key = confirmation_key(&subject.identity);
        let links = match reference.as_ref() {
            Some(reference) if !reference.provider.is_profile_scoped() => {
                cached_links(store, &region, reference).map_err(message)?
            }
            _ => Vec::new(),
        };
        for (account, tracks) in &mut accounts {
            let provider = account.provider;
            let profile = account.profile.id.as_str();
            if let Some(native) = reference.as_ref().filter(|native| {
                native.provider == provider
                    && (!provider.is_profile_scoped()
                        || subject.identity.profile.as_deref() == Some(profile))
            }) {
                let direct = subject.identity.profile.as_deref() == Some(profile);
                let recording = insert_match(tracks, native.id.clone(), ordinal, direct);
                if provider == ProviderId::Spotify
                    && entry.playlist.provider() == Some(provider)
                    && entry.track.id != native.id
                    && valid_id(provider, ObjectKind::Track, &entry.track.id)
                    && !recording.aliases.contains(&entry.track.id)
                {
                    recording.aliases.push(entry.track.id.clone());
                }
                continue;
            }
            let mut candidates = BTreeSet::new();
            for other in confirmed_by_recording.get(&key).into_iter().flatten() {
                if other.provider == Some(provider)
                    && other.profile.as_deref() == Some(profile)
                    && let Some(reference) = other.reference()
                {
                    candidates.insert(reference.id);
                }
            }
            if candidates.is_empty() && !provider.is_profile_scoped() {
                for link in &links {
                    if let Some(reference) = ObjectRef::from_url(&link.url).filter(|reference| {
                        reference.provider == provider && reference.kind == ObjectKind::Track
                    }) {
                        candidates.insert(reference.id);
                    }
                }
            }
            if candidates.len() == 1
                && let Some(track) = candidates.into_iter().next()
            {
                insert_match(tracks, track, ordinal, false);
            }
        }
    }
    accounts.retain(|(_, tracks)| !tracks.is_empty());
    Ok(accounts)
}

pub(crate) fn confirmation_key(
    identity: &LikeIdentity,
) -> (Option<ProviderId>, Option<String>, String) {
    let profile = identity
        .provider
        .filter(|provider| provider.is_profile_scoped())
        .and(identity.profile.clone());
    (identity.provider, profile, identity.id.clone())
}

pub(crate) struct AppendOutcome {
    pub key: PlaylistKey,
    pub already_present: bool,
}

pub(crate) struct AppendFailure {
    pub message: String,
    pub retry: bool,
    binding: Option<Account>,
}

impl AppendFailure {
    pub(crate) fn retry_target(&self, mut target: Target) -> Target {
        if let Some(binding) = &self.binding {
            target.account = binding.clone();
        }
        target
    }
}

enum WriteError {
    Unavailable(String),
    Retryable(String),
    Provider(crate::providers::ProviderError),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Retryable(message) => formatter.write_str(message),
            Self::Provider(error) => std::fmt::Display::fmt(error, formatter),
        }
    }
}

impl From<WriteError> for AppendFailure {
    fn from(error: WriteError) -> Self {
        use crate::providers::ErrorKind;
        match error {
            WriteError::Unavailable(message) => Self {
                message,
                retry: false,
                binding: None,
            },
            WriteError::Retryable(message) => Self {
                message,
                retry: true,
                binding: None,
            },
            WriteError::Provider(error) => Self {
                retry: matches!(
                    error.kind,
                    ErrorKind::Network
                        | ErrorKind::RateLimited { .. }
                        | ErrorKind::InvalidResponse
                        | ErrorKind::Unavailable
                ),
                message: message(error),
                binding: None,
            },
        }
    }
}

pub(crate) fn append(target: &Target) -> Result<AppendOutcome, AppendFailure> {
    let store = Store::open_default().map_err(|error| WriteError::Retryable(message(error)))?;
    let cancelled = AtomicBool::new(false);
    let (active, credentials) = access(&store, &target.account, &cancelled)?;
    append_bound(&store, &active, &credentials, target, true, &cancelled).map_err(|error| {
        AppendFailure {
            binding: Some(active),
            ..error.into()
        }
    })
}

fn append_bound(
    store: &Store,
    active: &Account,
    credentials: &Credentials,
    target: &Target,
    verify_membership: bool,
    cancelled: &AtomicBool,
) -> Result<AppendOutcome, WriteError> {
    let Target {
        playlist,
        track,
        aliases,
        ..
    } = target;
    let provider = active.provider;
    let _guard = store
        .lock_connection(provider, cancelled)
        .map_err(|error| WriteError::Retryable(message(error)))?
        .ok_or_else(|| WriteError::Retryable(tr!("playlist-backend.account-busy").into()))?;
    let verify = || current_binding(store, active).map_err(WriteError::Unavailable);
    verify()?;
    let key = PlaylistKey::Source {
        provider,
        profile: Some(active.profile.id.clone()),
        id: playlist.clone(),
    };
    let already_present = if verify_membership {
        let tracks =
            playlist_edit::present(provider, credentials, &active.profile, playlist, cancelled)
                .map_err(|error| {
                    WriteError::Retryable(trf!("playlist.membership.check-failed", error = error))
                })?;
        verify()?;
        is_present(&tracks, track, aliases, |id| {
            playlist_edit::membership_id(provider, id)
        })
    } else {
        false
    };
    let cached = super::PlaylistScope::for_source(
        store,
        provider,
        Some(active.clone()),
        playlist,
        &crate::music::region(),
    )
    .ok()
    .and_then(|scope| scope.cached().ok().flatten().map(|value| (scope, value)));
    if already_present {
        playlist_edit::verify_writable(provider, credentials, &active.profile, playlist, cancelled)
            .map_err(WriteError::Provider)?;
        verify()?;
    } else {
        playlist_edit::append_guarded(
            provider,
            credentials,
            &active.profile,
            playlist,
            track,
            cancelled,
            || {
                current_binding(store, active).map_err(|message| crate::providers::ProviderError {
                    kind: crate::providers::ErrorKind::InvalidInput,
                    message,
                })
            },
        )
        .map_err(WriteError::Provider)?;
        verify()?;
    }
    if let Some((scope, previous)) = cached {
        let _ = scope.remove_snapshot(&previous);
    }
    Ok(AppendOutcome {
        key,
        already_present,
    })
}

#[derive(Clone)]
pub(crate) struct BatchTarget {
    pub title: String,
    account: Account,
    playlist: String,
    tracks: Vec<(String, Vec<String>)>,
}

impl BatchTarget {
    pub(crate) fn destination(&self) -> String {
        destination_name(&self.account)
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
    crate::providers::check_cancelled(cancelled).map_err(message)?;
    let store = Store::open_default().map_err(message)?;
    let matches = recording_matches(&store, recordings, cancelled)?;
    crate::providers::check_cancelled(cancelled).map_err(message)?;

    let mut targets = Vec::new();
    let mut unavailable = Vec::new();
    std::thread::scope(|scope| {
        let jobs = matches
            .into_iter()
            .map(|(account, tracks)| {
                let provider = account.provider;
                let tracks =
                    distinct_recordings(tracks, |id| playlist_edit::membership_id(provider, id))
                        .into_iter()
                        .map(|(track, recording)| (track, recording.aliases))
                        .collect::<Vec<_>>();
                let store = &store;
                (
                    provider,
                    scope.spawn(move || {
                        let (account, playlists) =
                            writable(store, &account, cancelled).map_err(message)?;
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
    crate::providers::check_cancelled(cancelled).map_err(message)?;
    targets.sort_by_cached_key(|target| (normalized(&target.title), target.destination()));
    Ok(BatchChoices {
        targets,
        unavailable,
    })
}

pub(crate) fn append_selected(target: &BatchTarget) -> (usize, Option<String>) {
    match apply_batch(target) {
        Ok(result) => result,
        Err(error) => (0, Some(error)),
    }
}

fn apply_batch(target: &BatchTarget) -> Result<(usize, Option<String>), String> {
    let store = Store::open_default().map_err(message)?;
    let cancelled = AtomicBool::new(false);
    let (active, credentials) = access(&store, &target.account, &cancelled).map_err(message)?;
    let present = playlist_edit::present(
        active.provider,
        &credentials,
        &active.profile,
        &target.playlist,
        &cancelled,
    )
    .map_err(|error| trf!("playlist.membership.check-failed", error = error))?;
    current_binding(&store, &active)?;
    playlist_edit::verify_writable(
        active.provider,
        &credentials,
        &active.profile,
        &target.playlist,
        &cancelled,
    )
    .map_err(message)?;
    if active.provider == ProviderId::Spotify {
        let _lock = store
            .lock_connection(active.provider, &cancelled)
            .map_err(message)?
            .ok_or_else(|| tr!("playlist-backend.account-busy").to_owned())?;
        let missing: Vec<_> = target
            .tracks
            .iter()
            .filter(|(track, aliases)| !is_present(&present, track, aliases, str::to_owned))
            .map(|(track, _)| track.clone())
            .collect();
        let mut done = target.tracks.len() - missing.len();
        let adapter = crate::providers::SpotifyPlaylistAdapter::new(
            &credentials,
            &active.profile,
            &cancelled,
        );
        let cached = super::PlaylistScope::for_source(
            &store,
            active.provider,
            Some(active.clone()),
            &target.playlist,
            &crate::music::region(),
        )
        .ok()
        .and_then(|scope| scope.cached().ok().flatten().map(|value| (scope, value)));
        let mut failure = None;
        for batch in missing.chunks(100) {
            let result = adapter.append_missing(&target.playlist, batch, || {
                current_binding(&store, &active).map_err(|message| {
                    crate::providers::ProviderError {
                        kind: crate::providers::ErrorKind::InvalidInput,
                        message,
                    }
                })
            });
            if let Err(error) = result {
                failure = Some(message(error));
                break;
            }
            done += batch.len();
        }
        if let Some((scope, previous)) = cached {
            let _ = scope.remove_snapshot(&previous);
        }
        current_binding(&store, &active)?;
        return Ok((done, failure));
    }
    let mut done = 0;
    let mut error = None;
    for (track, aliases) in &target.tracks {
        if let Err(failure) = current_binding(&store, &active) {
            error.get_or_insert(failure);
            break;
        }
        if is_present(&present, track, aliases, |id| {
            playlist_edit::membership_id(active.provider, id)
        }) {
            done += 1;
            continue;
        }
        let one = Target {
            title: target.title.clone(),
            account: target.account.clone(),
            playlist: target.playlist.clone(),
            track: track.clone(),
            aliases: aliases.clone(),
        };
        match append_bound(&store, &active, &credentials, &one, false, &cancelled) {
            Ok(_) => done += 1,
            Err(failure) => {
                error.get_or_insert(AppendFailure::from(failure).message);
            }
        }
    }
    Ok((done, error))
}

fn writable(
    store: &Store,
    selected: &Account,
    cancelled: &AtomicBool,
) -> Result<(Account, Vec<playlist_edit::Playlist>), WriteError> {
    let (account, credentials) = access(store, selected, cancelled)?;
    let playlists =
        playlist_edit::writable(account.provider, &credentials, &account.profile, cancelled)
            .map_err(WriteError::Provider)?;
    current_binding(store, &account).map_err(WriteError::Unavailable)?;
    Ok((account, playlists))
}

fn current_binding(store: &Store, account: &Account) -> Result<(), String> {
    if playlist_edit::supports_append(account.provider)
        && store.account_binding_is_current(account).map_err(message)?
    {
        Ok(())
    } else {
        Err(tr!("playlist-backend.account-changed").into())
    }
}

fn access(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
) -> Result<(Account, Credentials), WriteError> {
    current_binding(store, account).map_err(WriteError::Unavailable)?;
    if account.provider == ProviderId::Spotify {
        return spotify_access::playlist_access(store, account, cancelled).map_err(|error| {
            match error {
                spotify_access::AccessError::Provider(error) => WriteError::Provider(error),
                spotify_access::AccessError::Store(error) => WriteError::Retryable(message(error)),
            }
        });
    }
    let credentials = store
        .credentials(account)
        .map_err(|error| WriteError::Retryable(message(error)))?;
    current_binding(store, account).map_err(WriteError::Unavailable)?;
    Ok((
        account.clone(),
        credentials
            .ok_or_else(|| WriteError::Unavailable(tr!("playlist-backend.reconnect").into()))?,
    ))
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}
