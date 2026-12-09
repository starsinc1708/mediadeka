use crate::tr;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use serde::{Deserialize, Serialize};

use crate::{
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{
        Credentials, ErrorKind, ProviderError, ProviderId, catalog, collections::Collection, likes,
    },
    storage::{Account, Store},
};

use super::{
    MusicPage, ObjectKind, ObjectRef, page_cache::PageQuery, region, service::cached_links,
    spotify_access,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct LikeIdentity {
    pub provider: Option<ProviderId>,
    pub profile: Option<String>,
    pub id: String,
}

impl LikeIdentity {
    pub(crate) fn from_track(key: &PlaylistKey, track: &PlaylistTrack) -> Option<Self> {
        if key.provider().is_none()
            && let Some(encoded) = track.id.strip_prefix("liked:")
        {
            return serde_json::from_str(encoded).ok();
        }
        let source = key.connected_source();
        let (provider, id) = match &track.media {
            Some(Media::Provider { provider, id }) => (Some(*provider), id.clone()),
            Some(Media::File(_)) => (None, track.id.clone()),
            _ => (source.map(|(provider, _)| provider), track.id.clone()),
        };
        let profile = source
            .filter(|(owner, _)| Some(*owner) == provider)
            .and_then(|(_, profile)| profile.map(str::to_owned));
        (!id.is_empty() && !id.starts_with("missing:")).then_some(Self {
            provider,
            profile,
            id,
        })
    }

    pub(super) fn reference(&self) -> Option<ObjectRef> {
        let reference = ObjectRef {
            provider: self.provider?,
            kind: ObjectKind::Track,
            id: self.id.clone(),
        };
        reference.is_valid().then_some(reference)
    }
}

#[derive(Clone)]
pub(crate) struct Subject {
    pub identity: LikeIdentity,
    pub track: PlaylistTrack,
}

impl Subject {
    pub(crate) fn new(key: &PlaylistKey, track: &PlaylistTrack) -> Option<Self> {
        Some(Self {
            identity: LikeIdentity::from_track(key, track)?,
            track: track.clone(),
        })
    }
}

#[derive(Clone)]
pub(crate) struct Match {
    reference: ObjectRef,
    pub track: PlaylistTrack,
}

#[derive(Clone)]
pub(crate) enum State {
    Local {
        liked: bool,
    },
    Ready {
        recording: Arc<Match>,
        liked: Option<bool>,
    },
    Unmatched,
    Error(String),
}

#[derive(Clone)]
pub(crate) struct Destination {
    pub provider: Option<ProviderId>,
    pub profile: Option<String>,
    pub state: State,
}

#[derive(Clone)]
pub(crate) struct RemoteIntent {
    target: LikeIdentity,
    recording: Match,
    liked: bool,
    written_at_ms: i64,
}

#[derive(Debug)]
pub(crate) struct RemoteWriteError {
    pub retry_at: Option<Instant>,
    pub message: String,
}

impl From<String> for RemoteWriteError {
    fn from(message: String) -> Self {
        Self {
            retry_at: None,
            message,
        }
    }
}

impl From<spotify_access::AccessError> for RemoteWriteError {
    fn from(error: spotify_access::AccessError) -> Self {
        let retry_at = match &error {
            spotify_access::AccessError::Provider(ProviderError {
                kind: ErrorKind::RateLimited { retry_at },
                ..
            }) => Some(*retry_at),
            _ => None,
        };
        Self {
            retry_at,
            message: error.to_string(),
        }
    }
}

pub(crate) fn timestamp_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn supports_like_write(provider: ProviderId) -> bool {
    provider.capabilities().like_write
}

pub(crate) fn destinations(store: &Store, subject: &Subject) -> Result<Vec<Destination>, String> {
    destinations_for_recordings(store, subject, &[])
}

pub(crate) fn destinations_for_recordings(
    store: &Store,
    subject: &Subject,
    recordings: &[Subject],
) -> Result<Vec<Destination>, String> {
    let local = store.local_like(&subject.identity).map_err(message)?;
    let mut destinations = vec![Destination {
        provider: None,
        profile: None,
        state: State::Local { liked: local },
    }];
    let links = store.confirmed_track_pairs().map_err(message)?;
    let region = region();
    let known = match subject.identity.reference() {
        Some(reference) if !reference.provider.is_profile_scoped() => {
            cached_links(store, &region, &reference).map_err(message)?
        }
        _ => Vec::new(),
    };
    for summary in store.accounts().map_err(message)? {
        let provider = summary.provider;
        if !supports_like_write(provider) {
            continue;
        }
        let profile = summary.profile.id;
        let state = (|| {
            let Some(account) = store.account(provider, &profile).map_err(message)? else {
                return Err(tr!("playlist-backend.account-changed").into());
            };
            let mut references = links.iter().filter_map(|(a, b)| {
                let other = if a == &subject.identity {
                    b
                } else if b == &subject.identity {
                    a
                } else {
                    return None;
                };
                (other.provider == Some(provider) && other.profile.as_deref() == Some(&profile))
                    .then(|| other.reference())
                    .flatten()
            });
            let native = subject.identity.reference().filter(|reference| {
                reference.provider == provider
                    && (!provider.is_profile_scoped()
                        || subject.identity.profile.as_deref() == Some(&profile))
            });
            let confirmed = || {
                known.iter().find_map(|link| {
                    if provider.as_str() != link.platform {
                        return None;
                    }
                    ObjectRef::from_url(&link.url).filter(|reference| {
                        reference.provider == provider && reference.kind == ObjectKind::Track
                    })
                })
            };
            let member = recordings.iter().find(|member| {
                member.identity.provider == Some(provider)
                    && member.identity.profile.as_deref() == Some(&profile)
                    && member.identity.reference().is_some()
            });
            let Some(reference) = member
                .and_then(|member| member.identity.reference())
                .or(native)
                .or_else(|| references.next())
                .or_else(confirmed)
            else {
                return Ok(State::Unmatched);
            };
            let snapshot = liked_snapshot(store, &account, &region).map_err(message)?;
            let native_saved = snapshot
                .as_ref()
                .and_then(|saved| saved.iter().find(|track| track.id == reference.id).cloned());
            let liked = store
                .remote_like_override(&account, &reference.id)
                .map_err(message)?
                .or_else(|| snapshot.as_ref().map(|_| native_saved.is_some()));
            let recording = Arc::new(Match {
                track: native_saved.unwrap_or_else(|| {
                    let mut track = member.unwrap_or(subject).track.clone();
                    track.id = reference.id.clone();
                    track.media = Some(Media::Provider {
                        provider,
                        id: reference.id.clone(),
                    });
                    track
                }),
                reference,
            });
            Ok(State::Ready { recording, liked })
        })()
        .unwrap_or_else(State::Error);
        destinations.push(Destination {
            provider: Some(provider),
            profile: Some(profile),
            state,
        });
    }
    Ok(destinations)
}

pub(crate) fn remote_liked_tracks(
    store: &Store,
    account: &Account,
    region: &str,
) -> Result<(Vec<PlaylistTrack>, bool), crate::storage::StoreError> {
    let snapshot = liked_snapshot(store, account, region)?;
    let has_snapshot = snapshot.is_some();
    let mut tracks = snapshot.unwrap_or_default();
    store.apply_liked_changes(account.provider, &account.profile.id, &mut tracks)?;
    Ok((tracks, has_snapshot))
}

fn liked_snapshot(
    store: &Store,
    account: &Account,
    region: &str,
) -> Result<Option<Vec<PlaylistTrack>>, crate::storage::StoreError> {
    Ok(
        match store.music_snapshot(account.provider, Some(account), region, "liked")? {
            Some(Collection::Liked(tracks)) => Some(tracks),
            _ => None,
        },
    )
}

pub(crate) fn candidates(
    store: &Store,
    subject: &Subject,
    provider: ProviderId,
    profile: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<Match>, String> {
    let (_, credentials) = account_access(store, provider, profile)?;
    let title = subject.track.title.trim();
    let query = format!("{title} {}", subject.track.artist);
    let initial = if provider == ProviderId::Jellyfin {
        title
    } else {
        &query
    };
    let search = |query: &str| {
        catalog::search(provider, &credentials, ObjectKind::Track, query, cancelled)
            .map(|pages| pages.into_iter().filter_map(candidate).collect::<Vec<_>>())
            .map_err(message)
    };
    let matches = search(initial)?;
    if matches.is_empty() && initial != title {
        return search(title);
    }
    Ok(matches)
}

pub(crate) fn check_remote(
    store: &Store,
    destination: &Destination,
    recording: &Match,
    cancelled: &AtomicBool,
) -> Result<bool, String> {
    let _cause = crate::telemetry::diagnostics::reason("like_check");
    let provider = destination
        .provider
        .ok_or(tr!("likes.backend.no-provider"))?;
    let profile = destination
        .profile
        .as_deref()
        .ok_or(tr!("likes.backend.no-profile"))?;
    let (account, credentials) = remote_account_access(store, provider, profile, cancelled)?;
    let recording = native_match(store, &account, recording, cancelled)?;
    let contains = |account: &Account, credentials: &Credentials| {
        likes::contains(
            credentials,
            &account.profile,
            &recording.reference,
            cancelled,
        )
    };
    match contains(&account, &credentials) {
        Err(error) if provider == ProviderId::Spotify && error.kind == ErrorKind::Expired => {
            let (renewed, fresh) =
                spotify_access::prepare_after_expired(store, profile, cancelled, &credentials)
                    .map_err(message)?;
            contains(&renewed, &fresh).map_err(message)
        }
        result => result.map_err(message),
    }
}

fn candidate(mut page: MusicPage) -> Option<Match> {
    let provider = page.reference.provider;
    let track = page.tracks.pop()?;
    let id = match &track.media {
        Some(Media::Provider {
            provider: owner,
            id,
        }) if *owner == provider => id.clone(),
        _ => track.id.clone(),
    };
    let reference = ObjectRef {
        id,
        ..page.reference
    };
    (reference.is_valid() && reference.kind == ObjectKind::Track)
        .then_some(Match { reference, track })
}

pub(crate) fn set_local(
    store: &Store,
    subject: &Subject,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<super::library::LikeChange, String> {
    store
        .set_local_like(&subject.identity, &subject.track, liked, cancelled)
        .map_err(message)?;
    super::library::local_like_change(store, &subject.identity).map_err(message)
}

pub(crate) fn stage_remote_intent(
    store: &Store,
    destination: &Destination,
    recording: &Match,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<RemoteIntent, String> {
    let provider = destination
        .provider
        .ok_or(tr!("likes.backend.no-provider"))?;
    let profile = destination
        .profile
        .as_deref()
        .ok_or(tr!("likes.backend.no-profile"))?;
    if recording.reference.provider != provider {
        return Err(tr!("likes.backend.wrong-provider").into());
    }
    let account = store
        .account(provider, profile)
        .map_err(message)?
        .ok_or(tr!("playlist-backend.account-changed"))?;
    let resolve = needs_native_match(recording);
    let mut recording = native_match(store, &account, recording, cancelled)?;
    if needs_native_match(&recording) {
        return Err(tr!("likes.backend.missing-soundcloud-id").into());
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(tr!("likes.backend.cancelled").into());
    }
    recording.track.id.clone_from(&recording.reference.id);
    let target = LikeIdentity {
        provider: Some(provider),
        profile: Some(profile.to_owned()),
        id: recording.reference.id.clone(),
    };
    let written_at_ms = if resolve {
        let track = recording.track.clone();
        database(store, move |store| {
            store.record_remote_like_intent(&account, &track, liked)
        })
    } else {
        store.record_remote_like_intent(&account, &recording.track, liked)
    }
    .map_err(message)?;
    Ok(RemoteIntent {
        target,
        recording,
        liked,
        written_at_ms,
    })
}

pub(crate) fn set_remote(
    store: &Store,
    subject: &Subject,
    intent: RemoteIntent,
    explicit_match: bool,
    cancelled: &AtomicBool,
) -> Result<Option<super::library::LikeChange>, RemoteWriteError> {
    let RemoteIntent {
        target,
        recording,
        liked,
        written_at_ms,
    } = intent;
    let provider = recording.reference.provider;
    let profile = target
        .profile
        .as_deref()
        .expect("a remote intent has a profile");
    let guard = store
        .lock_remote_like_send(&target, cancelled)
        .map_err(message)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(tr!("likes.backend.cancelled").to_owned().into());
    }
    let _guard = guard.ok_or_else(|| tr!("likes.backend.send-pending").to_owned())?;
    let (mut account, mut credentials) =
        remote_account_access(store, provider, profile, cancelled)?;
    if explicit_match {
        database(store, {
            let subject = subject.clone();
            let target = target.clone();
            let account = account.clone();
            move |store| store.remember_track_confirmation(&subject.identity, &target, &account)
        })
        .map_err(message)?;
    }
    if !send_pending_like(
        store,
        &mut account,
        &mut credentials,
        &recording.reference,
        written_at_ms,
        liked,
        cancelled,
    )? {
        return Ok(None);
    }
    if !explicit_match && target != subject.identity {
        database(store, {
            let subject = subject.clone();
            let target = target.clone();
            let account = account.clone();
            move |store| store.remember_track_confirmation(&subject.identity, &target, &account)
        })
        .map_err(message)?;
    }
    let mut track = recording.track;
    track.added = Some(chrono::Utc::now().to_rfc3339());
    Ok(Some(super::library::remote_like_change(
        target,
        &subject.identity,
        provider,
        &account.profile.id,
        track,
        liked,
    )))
}

pub(crate) struct SelectedSave {
    pub done: usize,
    pub changes: Vec<super::library::LikeChange>,
    pub failed: Vec<&'static str>,
}

pub(crate) fn save_selected(
    store: &Store,
    selected: &[(Subject, Vec<Subject>)],
    defaults: &[Option<ProviderId>],
    cancelled: &AtomicBool,
) -> Result<SelectedSave, String> {
    let mut done = 0;
    let mut changes = Vec::new();
    let mut failed = std::collections::BTreeSet::new();
    for (subject, recordings) in selected {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let destinations = destinations_for_recordings(store, subject, recordings)?;
        let (mut accepted, mut rejected) = (false, false);
        for destination in destinations
            .iter()
            .filter(|destination| defaults.contains(&destination.provider))
        {
            match &destination.state {
                State::Local { liked } => {
                    if *liked {
                        accepted = true;
                    } else {
                        match set_local(store, subject, true, cancelled) {
                            Ok(change) => {
                                changes.push(change);
                                accepted = true;
                            }
                            Err(_) => rejected = true,
                        }
                    }
                }
                State::Ready { recording, liked } => {
                    if *liked == Some(true) {
                        accepted = true;
                        continue;
                    }
                    let saved = stage_remote_intent(store, destination, recording, true, cancelled)
                        .and_then(|intent| {
                            set_remote(store, subject, intent, false, cancelled)
                                .map_err(|error| error.message)
                        });
                    match saved {
                        Ok(change) => {
                            changes.extend(change);
                            accepted = true;
                        }
                        Err(_) => {
                            rejected = true;
                            if let Some(provider) = destination.provider {
                                failed.insert(provider.display_name());
                            }
                        }
                    }
                }
                State::Unmatched | State::Error(_) => {
                    rejected = true;
                    if let Some(provider) = destination.provider {
                        failed.insert(provider.display_name());
                    }
                }
            }
        }
        if accepted && !rejected {
            done += 1;
        }
    }
    Ok(SelectedSave {
        done,
        changes,
        failed: failed.into_iter().collect(),
    })
}

pub(crate) fn needs_native_match(recording: &Match) -> bool {
    recording.reference.provider == ProviderId::SoundCloud
        && !recording.reference.id.bytes().all(|b| b.is_ascii_digit())
}

fn native_match(
    store: &Store,
    account: &Account,
    recording: &Match,
    cancelled: &AtomicBool,
) -> Result<Match, String> {
    if needs_native_match(recording) {
        let page = PageQuery::for_account(
            store,
            &recording.reference,
            Some(account.clone()),
            &region(),
        )
        .refresh(cancelled)
        .map_err(message)?;
        return candidate((*page).clone()).ok_or(tr!("likes.backend.soundcloud-no-track").into());
    }
    Ok(recording.clone())
}

fn account_access(
    store: &Store,
    provider: ProviderId,
    id: &str,
) -> Result<(Account, Credentials), String> {
    let account = store
        .account(provider, id)
        .map_err(message)?
        .ok_or(tr!("playlist-backend.account-changed"))?;
    let credentials = store
        .credentials(&account)
        .map_err(message)?
        .ok_or(tr!("likes.backend.sign-in-again"))?;
    Ok((account, credentials))
}

fn remote_account_access(
    store: &Store,
    provider: ProviderId,
    profile: &str,
    cancelled: &AtomicBool,
) -> Result<(Account, Credentials), String> {
    if provider == ProviderId::Spotify {
        spotify_access::prepare(store, profile, cancelled).map_err(message)
    } else {
        account_access(store, provider, profile)
    }
}

pub(crate) fn replay_pending(store: &Store, account: &Account, cancelled: &AtomicBool) {
    let Ok(pending) = store.pending_remote_likes(account) else {
        return;
    };
    for (id, payload, written_at_ms) in pending {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let target = LikeIdentity {
            provider: Some(account.provider),
            profile: Some(account.profile.id.clone()),
            id,
        };
        let Ok(Some(_guard)) = store.lock_remote_like_send(&target, cancelled) else {
            continue;
        };
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let Ok((mut account, mut credentials)) =
            account_access(store, account.provider, &account.profile.id)
        else {
            return;
        };
        let Some(reference) = target.reference() else {
            let _ = database(store, {
                move |store| store.discard_remote_like(&account, &target.id, written_at_ms)
            });
            continue;
        };
        if let Err(spotify_access::AccessError::Provider(error)) = send_pending_like(
            store,
            &mut account,
            &mut credentials,
            &reference,
            written_at_ms,
            payload.is_some(),
            cancelled,
        ) && retry_like_error(error.kind)
        {
            return;
        }
    }
}

fn send_pending_like(
    store: &Store,
    account: &mut Account,
    credentials: &mut Credentials,
    reference: &ObjectRef,
    written_at_ms: i64,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<bool, spotify_access::AccessError> {
    match store.remote_like_intent_confirmed(account, &reference.id, written_at_ms)? {
        None => return Ok(false),
        Some(true) => return Ok(true),
        Some(false) => {}
    }
    let sent = set_remote_like(store, account, credentials, reference, liked, cancelled);
    let account = account.clone();
    let id = reference.id.clone();
    if let Err(error) = sent {
        let current = if retry_like_error(error.kind) {
            store.remote_like_intent_confirmed(&account, &id, written_at_ms)? == Some(false)
        } else {
            database(store, move |store| {
                store.discard_remote_like(&account, &id, written_at_ms)
            })?
        };
        return if current {
            Err(spotify_access::AccessError::Provider(error))
        } else {
            Ok(false)
        };
    }
    database(store, move |store| {
        store.confirm_pending_like(&account, &id, written_at_ms)
    })
    .map_err(spotify_access::AccessError::Store)
}

fn set_remote_like(
    store: &Store,
    account: &mut Account,
    credentials: &mut Credentials,
    reference: &ObjectRef,
    liked: bool,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    match likes::set(credentials, &account.profile, reference, liked, cancelled) {
        Err(error)
            if account.provider == ProviderId::Spotify && error.kind == ErrorKind::Expired =>
        {
            let (fresh_account, fresh_credentials) = spotify_access::prepare_after_expired(
                store,
                &account.profile.id,
                cancelled,
                credentials,
            )
            .map_err(access_error)?;
            *account = fresh_account;
            *credentials = fresh_credentials;
            likes::set(credentials, &account.profile, reference, liked, cancelled)
        }
        result => result,
    }
}

fn access_error(error: spotify_access::AccessError) -> ProviderError {
    match error {
        spotify_access::AccessError::Provider(error) => error,
        spotify_access::AccessError::Store(error) => ProviderError {
            kind: ErrorKind::Unavailable,
            message: error.to_string(),
        },
    }
}

fn database<T: Send + 'static>(
    store: &Store,
    work: impl FnOnce(&Store) -> T + Send + 'static,
) -> T {
    let store = store.clone();
    crate::runtime::wait(
        crate::runtime::database()
            .spawn_with(crate::runtime::Priority::Interactive, move || work(&store)),
    )
}

fn retry_like_error(kind: crate::providers::ErrorKind) -> bool {
    use crate::providers::ErrorKind;

    matches!(
        kind,
        ErrorKind::Network | ErrorKind::RateLimited { .. } | ErrorKind::Cancelled
    )
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}
