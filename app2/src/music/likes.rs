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
    account: Option<Arc<Account>>,
}

impl Destination {
    pub(crate) fn profile_name(&self) -> Option<&str> {
        self.account
            .as_ref()
            .map(|account| account.profile.name.as_str())
    }

    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        match (&self.account, &other.account) {
            (Some(a), Some(b)) => a.same_binding(b),
            (None, None) => self.provider == other.provider && self.profile == other.profile,
            _ => false,
        }
    }

    pub(crate) fn with_account(mut self, account: Account) -> Self {
        self.account = Some(Arc::new(account));
        self
    }

    pub(crate) fn adopt_binding(&mut self, other: &Self) {
        if self.provider == other.provider && self.profile == other.profile {
            self.account.clone_from(&other.account);
        }
    }

    pub(crate) fn can_retry(&self) -> bool {
        !matches!(self.state, State::Error(_))
    }

    fn account(&self) -> Result<&Account, String> {
        self.account
            .as_deref()
            .filter(|account| {
                Some(account.provider) == self.provider
                    && self.profile.as_deref() == Some(account.profile.id.as_str())
                    && supports_like_write(account.provider)
            })
            .ok_or_else(|| tr!("playlist-backend.account-changed").into())
    }
}

#[derive(Clone)]
pub(crate) struct RemoteIntent {
    target: LikeIdentity,
    account: Account,
    recording: Match,
    liked: bool,
    written_at_ms: i64,
}

impl RemoteIntent {
    pub(crate) fn retry_destination(&self, row: Destination) -> Destination {
        row.with_account(self.account.clone())
    }

    pub(crate) fn recording(&self) -> &Match {
        &self.recording
    }
}

#[derive(Debug)]
pub(crate) struct RemoteWriteError {
    pub retry_at: Option<Instant>,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug)]
pub(crate) enum StageError {
    Unavailable(String),
    Retryable(String),
}

impl StageError {
    pub(crate) fn into_failure(self) -> (String, bool) {
        match self {
            Self::Unavailable(message) => (message, false),
            Self::Retryable(message) => (message, true),
        }
    }
}

impl From<String> for RemoteWriteError {
    fn from(message: String) -> Self {
        Self {
            retry_at: None,
            message,
            retryable: true,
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
            retryable: match error {
                spotify_access::AccessError::Provider(error) => retry_like_error(error.kind),
                spotify_access::AccessError::Store(_) => true,
            },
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
        account: None,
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
        let account = store.account(provider, &profile).map_err(message);
        let state = (|| {
            let Some(account) = account.as_ref().map_err(|error| error.clone())? else {
                return Err(tr!("playlist-backend.account-changed").into());
            };
            current_binding(store, account).map_err(message)?;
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
            let snapshot = liked_snapshot(store, account, &region).map_err(message)?;
            let native_saved = snapshot
                .as_ref()
                .and_then(|saved| saved.iter().find(|track| track.id == reference.id).cloned());
            let liked = store
                .remote_like_override(account, &reference.id)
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
            account: account.ok().flatten().map(Arc::new),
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
    destination: &Destination,
    cancelled: &AtomicBool,
) -> Result<Vec<Match>, String> {
    let account = destination.account()?;
    let provider = account.provider;
    let credentials = credentials_for_account(store, account).map_err(message)?;
    let title = subject.track.title.trim();
    let query = format!("{title} {}", subject.track.artist);
    let initial = if provider == ProviderId::Jellyfin {
        title
    } else {
        &query
    };
    let search = |query: &str| {
        let matches = catalog::search(
            provider,
            &credentials,
            &account.profile,
            ObjectKind::Track,
            query,
            cancelled,
        )
        .map(|pages| pages.into_iter().filter_map(candidate).collect::<Vec<_>>())
        .map_err(message)?;
        current_binding(store, account).map_err(message)?;
        Ok::<_, String>(matches)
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
    let account = destination.account()?;
    let credentials = credentials_for_account(store, account).map_err(message)?;
    let recording = native_match(store, account, recording, cancelled)?;
    let saved = likes::contains(
        &credentials,
        &account.profile,
        &recording.reference,
        cancelled,
    )
    .map_err(message)?;
    current_binding(store, account).map_err(message)?;
    Ok(saved)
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
) -> Result<RemoteIntent, StageError> {
    let account = destination
        .account()
        .map_err(StageError::Unavailable)?
        .clone();
    current_binding(store, &account).map_err(|error| StageError::Unavailable(message(error)))?;
    let provider = account.provider;
    if recording.reference.provider != provider {
        return Err(StageError::Unavailable(
            tr!("likes.backend.wrong-provider").into(),
        ));
    }
    let resolve = needs_native_match(recording);
    let mut recording =
        native_match(store, &account, recording, cancelled).map_err(StageError::Retryable)?;
    if needs_native_match(&recording) {
        return Err(StageError::Unavailable(
            tr!("likes.backend.missing-soundcloud-id").into(),
        ));
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(StageError::Unavailable(
            tr!("likes.backend.cancelled").into(),
        ));
    }
    recording.track.id.clone_from(&recording.reference.id);
    let target = LikeIdentity {
        provider: Some(provider),
        profile: Some(account.profile.id.clone()),
        id: recording.reference.id.clone(),
    };
    let written_at_ms = if resolve {
        let track = recording.track.clone();
        let account = account.clone();
        database(store, move |store| {
            store.record_remote_like_intent(&account, &track, liked)
        })
    } else {
        store.record_remote_like_intent(&account, &recording.track, liked)
    }
    .map_err(|error| StageError::Retryable(message(error)))?;
    Ok(RemoteIntent {
        target,
        account,
        recording,
        liked,
        written_at_ms,
    })
}

pub(crate) fn set_remote(
    store: &Store,
    subject: &Subject,
    intent: &mut RemoteIntent,
    explicit_match: bool,
    cancelled: &AtomicBool,
) -> Result<Option<super::library::LikeChange>, RemoteWriteError> {
    let RemoteIntent {
        target,
        account,
        recording,
        liked,
        written_at_ms,
    } = intent;
    let provider = recording.reference.provider;
    let guard = store
        .lock_remote_like_send(target, cancelled)
        .map_err(message)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(tr!("likes.backend.cancelled").to_owned().into());
    }
    let _guard = guard.ok_or_else(|| tr!("likes.backend.send-pending").to_owned())?;
    current_binding(store, account)?;
    let (ready, mut credentials) = remote_account_access(store, account, cancelled)?;
    *account = ready;
    if explicit_match {
        database(store, {
            let subject = subject.clone();
            let target = target.clone();
            let account = account.clone();
            move |store| {
                store.remember_reviewed_track_confirmation(&subject.identity, &target, &account)
            }
        })
        .map_err(message)?;
    }
    let sent = send_pending_like(
        store,
        account,
        &mut credentials,
        &recording.reference,
        *written_at_ms,
        *liked,
        cancelled,
    )?;
    if !sent {
        current_binding(store, account)?;
        return Ok(None);
    }
    if !explicit_match && *target != subject.identity {
        database(store, {
            let subject = subject.clone();
            let target = target.clone();
            let account = account.clone();
            move |store| store.remember_track_confirmation(&subject.identity, &target, &account)
        })
        .map_err(message)?;
    }
    current_binding(store, account)?;
    let mut track = recording.track.clone();
    track.added = Some(chrono::Utc::now().to_rfc3339());
    Ok(Some(super::library::remote_like_change(
        target.clone(),
        &subject.identity,
        provider,
        &account.profile.id,
        track,
        *liked,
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
                        .map_err(|error| error.into_failure().0)
                        .and_then(|mut intent| {
                            set_remote(store, subject, &mut intent, false, cancelled)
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

fn current_binding(store: &Store, account: &Account) -> Result<(), spotify_access::AccessError> {
    if store.account_binding_is_current(account)? {
        Ok(())
    } else {
        Err(spotify_access::AccessError::Provider(ProviderError {
            kind: ErrorKind::InvalidInput,
            message: tr!("playlist-backend.account-changed").into(),
        }))
    }
}

fn credentials_for_account(
    store: &Store,
    account: &Account,
) -> Result<Credentials, spotify_access::AccessError> {
    current_binding(store, account)?;
    let credentials = store.credentials(account)?;
    current_binding(store, account)?;
    credentials.ok_or_else(|| {
        spotify_access::AccessError::Provider(ProviderError {
            kind: ErrorKind::Expired,
            message: tr!("likes.backend.sign-in-again").into(),
        })
    })
}

pub(crate) fn remote_account_access(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
) -> Result<(Account, Credentials), spotify_access::AccessError> {
    if account.provider == ProviderId::Spotify {
        spotify_access::prepare_for_account(store, account, cancelled, None)
    } else {
        credentials_for_account(store, account).map(|credentials| (account.clone(), credentials))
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
        let Ok(Some(mut account)) = store.account(account.provider, &account.profile.id) else {
            return;
        };
        let Ok(mut credentials) = credentials_for_account(store, &account) else {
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
    current_binding(store, account)?;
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
            let (fresh_account, fresh_credentials) =
                spotify_access::prepare_for_account(store, account, cancelled, Some(credentials))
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

pub(crate) fn database<T: Send + 'static>(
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
