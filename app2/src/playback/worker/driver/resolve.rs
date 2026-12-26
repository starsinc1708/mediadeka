mod album;
mod download;
mod file_guard;
mod local_original;
mod prefetch;
mod ranked;
#[cfg(all(test, windows))]
mod tests;
#[cfg(all(test, windows, feature = "capture"))]
pub(super) mod tim36_live;
#[cfg(all(test, windows, feature = "capture"))]
mod uncensored_native;
mod version;
#[cfg(test)]
mod version_fallback_tests;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use async_channel::Sender;
use librespot_core::SpotifyUri;

use crate::{
    model::ContentVersion,
    music::sound::{self, AlternateStream},
    playback::{
        AudioQuality, ExternalPlayback, PlaybackMode, QueueEntry, SoundSource, SourceFallback,
        SourceKey, SourceOption, SourcePreference, SourcePriority, is_opensubsonic_track,
        soloist::{Preparation, SoloistAudio},
        source_choice::SourceReadiness,
    },
    playlist::Media,
    providers::{self, OpenSubsonicStream, ProviderId, StreamOffer},
    storage::{Account, AudioStaging, Store, StoreError, listening_metadata_scope},
};

use super::{Failure, Message};

pub(super) use file_guard::PreparedFileGuard;

use album::sources as known_sources;
pub(super) use prefetch::{Prefetch, Ticket};

const UNCENSORED_RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(in crate::playback::worker) enum Input {
    Mpv {
        url: String,
        headers: Vec<(String, String)>,
    },
    OpenSubsonic(Box<OpenSubsonicStream>),
    Soloist(SoloistAudio),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Candidate {
    File,
    MatchedFile(PathBuf),
    Cached(PathBuf),
    Link,
    Download(ProviderId),
    AlbumDownload {
        provider: ProviderId,
        profile: String,
        id: String,
    },
    UncensoredYandex {
        profile: String,
        id: String,
    },
    Provider {
        provider: ProviderId,
        profile: String,
        id: String,
    },
}

impl Candidate {
    pub(super) fn is_uncensored(&self) -> bool {
        matches!(self, Self::UncensoredYandex { .. })
    }
}

#[derive(Clone)]
pub(in crate::playback::worker) struct Resolved {
    pub(super) input: Input,
    pub(super) source: SoundSource,
    pub(super) candidate: Candidate,
    pub(super) reason: String,
    pub(super) lease: Option<Arc<AudioStaging>>,
    pub(super) file_guard: Option<PreparedFileGuard>,
    pub(super) account: Option<Account>,
    pub(super) metadata_account: Option<Account>,
    pub(super) statistics_eligible: bool,
    pub(super) quality: Option<AudioQuality>,
    pub(super) content_version: ContentVersion,
    pub(super) fallback: Option<SourceFallback>,
}

impl Resolved {
    pub(super) fn stabilize_file(mut self, guard: PreparedFileGuard) -> Result<Self, String> {
        let Input::Mpv { url, headers } = &mut self.input else {
            return Err(crate::tr!("playback.source-file-unavailable").into());
        };
        if !headers.is_empty() || !guard.matches_path(Path::new(url)).unwrap_or(false) {
            return Err(crate::tr!("playback.source-file-unavailable").into());
        }
        let stable_path = guard
            .path()
            .to_str()
            .ok_or(crate::tr!("playback.source-file-unavailable"))?;
        *url = stable_path.to_owned();
        self.file_guard = Some(guard);
        Ok(self)
    }

    pub(super) fn revalidate_account(
        &mut self,
        strict: bool,
        current: impl FnOnce(&Account) -> bool,
    ) -> Result<(), String> {
        let Some(account) = self.account.as_ref() else {
            if strict {
                return Err(crate::tr!("playback.source-binding-changed").into());
            }
            return Ok(());
        };
        if current(account) {
            return Ok(());
        }
        if self.source == SoundSource::Cached && !strict {
            self.account = None;
            self.statistics_eligible = false;
            Ok(())
        } else {
            Err(crate::tr!("playback.source-binding-changed").into())
        }
    }
}

pub(super) struct Resolve {
    pub generation: u64,
    pub entry: QueueEntry,
    pub room_account: Option<Account>,
    pub cancelled: Arc<AtomicBool>,
    pub rejected: Vec<(Candidate, String)>,
    pub setup_failed: bool,
    pub prefetched: Option<Ticket>,
    pub prefer_uncensored: bool,
    pub preference: SourcePreference,
}

pub(super) struct Resolver(Sender<Resolve>);

impl Resolver {
    pub(super) fn spawn(sender: mpsc::Sender<Message>) -> Result<Self, String> {
        let (requests, receiver) = async_channel::unbounded::<Resolve>();
        let downloader = download::Downloader::spawn(sender.clone())?;
        thread::Builder::new()
            .name("mediadeka-audio-source".into())
            .spawn(move || {
                while let Ok(request) = receiver.recv_blocking() {
                    if request.cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    let input = match resolve(&request, Store::open_default, || {
                        let _ = sender.send(Message::Downloading {
                            generation: request.generation,
                        });
                    }) {
                        Ok(Route::Ready(input)) => Ok(input),
                        Ok(Route::AlbumReady(input, cache)) => {
                            if let Some(cache) = cache {
                                let (store, file) = *cache;
                                album::publish(
                                    store,
                                    request.entry.clone(),
                                    Arc::clone(&request.cancelled),
                                    file,
                                    sender.clone(),
                                );
                            }
                            Ok(input)
                        }
                        Ok(Route::Download(plan)) => {
                            if sender
                                .send(Message::Downloading {
                                    generation: request.generation,
                                })
                                .is_err()
                            {
                                break;
                            }
                            match downloader.request(*plan) {
                                Ok(()) => continue,
                                Err(error) => Err(error),
                            }
                        }
                        Err(error) => Err(error),
                    };
                    if !request.cancelled.load(Ordering::Acquire)
                        && sender
                            .send(Message::Resolved {
                                generation: request.generation,
                                input,
                            })
                            .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| crate::tr!("playback.resolver-start-failed"))?;
        Ok(Self(requests))
    }

    pub(super) fn request(&self, request: Resolve) -> Result<(), String> {
        self.0
            .try_send(request)
            .map_err(|_| crate::tr!("playback.resolver-stopped").into())
    }
}

pub(super) fn local_file(entry: &QueueEntry) -> Result<Option<Resolved>, String> {
    let Some(Media::File(path)) = &entry.track.media else {
        return Ok(None);
    };
    if local_original::requires_current_profile_proof(None, path) {
        return Ok(None);
    }
    local_selection(entry, path, Candidate::File, None).map(Some)
}

fn local_selection(
    entry: &QueueEntry,
    path: &std::path::Path,
    candidate: Candidate,
    store: Option<&Store>,
) -> Result<Resolved, String> {
    Ok(Resolved {
        input: Input::Mpv {
            url: file_input(path)?,
            headers: Vec::new(),
        },
        source: SoundSource::LocalFile,
        candidate,
        reason: crate::tr!("playback.source-user-file").into(),
        lease: None,
        file_guard: None,
        account: None,
        metadata_account: metadata_account(entry, store),
        statistics_eligible: true,
        quality: None,
        content_version: ContentVersion::Unknown,
        fallback: None,
    })
}

fn file_input(path: &std::path::Path) -> Result<String, String> {
    path.to_str()
        .filter(|_| path.is_absolute() && path.is_file())
        .map(str::to_owned)
        .ok_or_else(|| crate::tr!("playback.source-file-unavailable").into())
}

enum Route {
    Ready(Box<Resolved>),
    AlbumReady(Box<Resolved>, Option<Box<(Store, download::Verified)>>),
    Download(Box<download::Plan>),
}

pub(crate) fn available_sources(entry: &QueueEntry) -> Vec<SourceOption> {
    let store = Store::open_default().ok();
    source_options(entry, store.as_ref())
}

fn source_options(entry: &QueueEntry, store: Option<&Store>) -> Vec<SourceOption> {
    let cancelled = AtomicBool::new(false);
    let mut decision = Decision::new(&cancelled, &[], false, Preparation::Prefetch);
    let mut options = Vec::new();
    if let Some(Media::File(path)) = &entry.track.media
        && let Some(option) = local_option(path.clone(), store)
    {
        options.push(option);
    }
    if let Some(store) = store {
        options.extend(
            decision
                .matching_files(store, entry)
                .into_iter()
                .filter_map(|path| local_option(path, Some(store))),
        );
        if !is_opensubsonic_track(&entry.playlist, &entry.track)
            && let Ok(Some(cache)) = store.cached_audio(entry)
            && cache.path.is_absolute()
            && cache.path.to_str().is_some()
        {
            options.push(SourceOption {
                key: SourceKey::Cached(cache.path),
                source: SoundSource::Cached,
                quality: Some(cache.quality),
                label_detail: Some(version::label(ContentVersion::Unknown).into()),
                readiness: SourceReadiness::Standard,
            });
        }
        options.extend(
            selectable_sources(store, entry, &mut decision)
                .into_iter()
                .filter_map(|(candidate, _)| {
                    let Candidate::Provider {
                        provider,
                        profile,
                        id,
                    } = candidate
                    else {
                        return None;
                    };
                    if provider == ProviderId::YouTubeMusic {
                        return None;
                    }
                    let account = active_account(store, provider, &profile)?;
                    let rating =
                        version::label(version::catalog_version(store, provider, &profile, &id));
                    Some(SourceOption {
                        key: SourceKey::Provider {
                            provider,
                            profile,
                            id,
                            binding: Box::new(account.clone()),
                        },
                        source: provider_source(provider),
                        quality: None,
                        label_detail: Some(format!("{} · {rating}", account.profile.name)),
                        readiness: SourceReadiness::Standard,
                    })
                }),
        );
    }
    if matches!(&entry.track.media, Some(Media::Url(url)) if valid_url(url).is_ok()) {
        options.push(SourceOption {
            key: SourceKey::Link,
            source: SoundSource::Link,
            quality: None,
            label_detail: Some(version::label(ContentVersion::Unknown).into()),
            readiness: SourceReadiness::Standard,
        });
    }
    options
}

fn selectable_sources(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
) -> Vec<(Candidate, &'static str)> {
    let mut sources = known_sources(store, entry, decision);
    for (candidate, evidence) in version::reviewed_sources(store, entry) {
        if !sources.iter().any(|(known, _)| *known == candidate) {
            sources.push((candidate, evidence));
        }
    }
    sources
}

fn local_option(path: PathBuf, store: Option<&Store>) -> Option<SourceOption> {
    file_input(&path).ok()?;
    let readiness = if local_original::requires_current_profile_proof(store, &path) {
        crate::acquisition::import::original_evidence(store?, &path)?;
        SourceReadiness::NeedsVerification
    } else {
        SourceReadiness::Standard
    };
    let rating = version::label(version::file_version(store, &path));
    let label_detail = path
        .file_name()
        .map(|name| format!("{} · {rating}", name.to_string_lossy()));
    Some(SourceOption {
        key: SourceKey::Local(path),
        source: SoundSource::LocalFile,
        quality: None,
        label_detail,
        readiness,
    })
}

fn resolve(
    request: &Resolve,
    open_store: impl FnOnce() -> Result<Store, StoreError>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    let _priority = crate::providers::playback_priority();
    let mut decision = Decision::new(
        &request.cancelled,
        &request.rejected,
        request.setup_failed,
        Preparation::Playback,
    );
    if let SourcePreference::Priority(priority) = request.preference {
        decision.priority = priority;
    }
    if let Some(account) = request.room_account.as_ref() {
        decision.check_cancelled()?;
        if account.provider != ProviderId::OpenSubsonic
            || !is_opensubsonic_track(&request.entry.playlist, &request.entry.track)
        {
            return Err(crate::tr!("shared-room.exact-opensubsonic-track-required").into());
        }
        let store =
            open_store().map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        decision.room_account = Some(account);
        if let Some(stream) = decision.streams(&store, &request.entry, None)? {
            return Ok(Route::Ready(Box::new(decision.accept(stream))));
        }
        return Err(crate::tr!("shared-room.exact-source-unavailable").into());
    }
    if let SourcePreference::Only(key) = &request.preference {
        let store = open_store().ok();
        if let SourceKey::Provider {
            binding: account, ..
        } = key
        {
            if !store
                .as_ref()
                .is_some_and(|store| store.account_binding_is_current(account).unwrap_or(false))
            {
                return Err(crate::tr!("playback.source-binding-changed").into());
            }
            decision.explicit_account = Some(account.as_ref());
        }
        if let Some(selection) = explicit_selection(
            &mut decision,
            store.as_ref(),
            &request.entry,
            key,
            request.prefetched.as_ref().and_then(Ticket::ready),
        )? {
            let selection = match key {
                SourceKey::Provider {
                    provider,
                    profile,
                    id,
                    ..
                } => version::record(
                    selection,
                    store.as_ref().map_or(ContentVersion::Unknown, |store| {
                        version::catalog_version(store, *provider, profile, id)
                    }),
                ),
                SourceKey::Local(path) => version::selected_file(selection, store.as_ref(), path)?,
                SourceKey::Cached(_) | SourceKey::Link => {
                    version::record(selection, ContentVersion::Unknown)
                }
            };
            return Ok(Route::Ready(Box::new(decision.accept(selection))));
        }
        decision.check_cancelled()?;
        if let Some(store) = store
            && !decision.downloads.is_empty()
        {
            return Ok(Route::Download(Box::new(download::Plan {
                store,
                entry: request.entry.clone(),
                generation: request.generation,
                cancelled: Arc::clone(&request.cancelled),
                candidates: decision.downloads,
                notes: decision.notes,
                setup_failure: decision.setup_failure,
                explicit_account: decision.explicit_account.cloned(),
                fallback: None,
            })));
        }
        decision.note(crate::tr!("playback.selected-source-unavailable").into());
        return Err(if decision.setup_failure {
            Failure::SoloistSetup(decision.notes.join(" · "))
        } else {
            Failure::Track(decision.notes.join(" · "))
        });
    }
    decision.check_cancelled()?;
    let store = open_store();
    if request.prefer_uncensored
        || request.preference.prefers_explicit()
        || store.as_ref().is_ok_and(|store| {
            version::cached_recording_version(store, &request.entry) == ContentVersion::Explicit
        })
    {
        let store = store.map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        return version::resolve(request, &store, decision, download_started);
    }
    if let Some((provider, profile)) = request.preference.strict_target() {
        return strict_route(
            request,
            decision,
            || store,
            provider,
            profile,
            download_started,
        );
    }
    if matches!(request.preference, SourcePreference::Ranked { .. }) {
        let store = store.map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        let prepared = request.prefetched.as_ref().and_then(Ticket::ready);
        if let Some(route) = decision.ranked(
            &store,
            &request.entry,
            &request.preference,
            prepared,
            download_started,
        )? {
            return Ok(route);
        }
        return decision.no_source();
    }
    if let Some(Media::File(path)) = &request.entry.track.media
        && local_original::requires_current_profile_proof(store.as_ref().ok(), path)
    {
        let store = store.map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        let file = local_original::select(
            &store,
            &request.entry,
            path,
            Candidate::File,
            &request.cancelled,
        )?;
        return Ok(Route::Ready(Box::new(file)));
    }
    if let Ok(Some(file)) = local_file(&request.entry) {
        return Ok(Route::Ready(Box::new(file)));
    }
    let preferred_account = match &request.preference {
        SourcePreference::ProfilePriority(provider, profile) => {
            let account = if SourcePriority::supports_provider(*provider) {
                store
                    .as_ref()
                    .ok()
                    .zip(profile.as_deref())
                    .and_then(|(store, profile)| active_account(store, *provider, profile))
            } else {
                None
            };
            if account.is_some() {
                decision.priority = SourcePriority::PreferProvider(*provider);
            } else {
                decision.preferred_profile_unavailable(*provider);
            }
            account
        }
        _ => None,
    };
    decision.preferred_account = preferred_account.as_ref();
    let local_first = matches!(
        decision.priority,
        SourcePriority::Automatic | SourcePriority::PreferLocal
    );
    if local_first
        && let Ok(store) = &store
        && let Some(local) = decision
            .matching_selection(store, &request.entry)
            .or_else(|| cached_selection(store, &request.entry, &mut decision))
    {
        return Ok(Route::Ready(Box::new(decision.accept(local))));
    }
    if is_opensubsonic_track(&request.entry.playlist, &request.entry.track) {
        if let Some(preferred) = decision.preferred_account.take()
            && !matches!(request.entry.playlist.connected_source(),
                Some((provider, Some(profile))) if provider == preferred.provider && profile == preferred.profile.id)
        {
            decision.preferred_profile_unavailable(preferred.provider);
        }
        let store = store.map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        if let Some(stream) = decision.streams(
            &store,
            &request.entry,
            request.prefetched.as_ref().and_then(Ticket::ready),
        )? {
            return Ok(Route::Ready(Box::new(decision.accept(stream))));
        }
        decision.note(crate::tr!("playback.opensubsonic-original-unavailable").into());
        return Err(Failure::Track(decision.notes.join(" · ")));
    }
    let mut download_notification = Some(download_started);
    let mut notify_download = || {
        if let Some(notify) = download_notification.take() {
            notify();
        }
    };
    let prefetched = request.prefetched.as_ref().and_then(Ticket::ready);
    if matches!(
        decision.priority,
        SourcePriority::PreferQuality | SourcePriority::PreferProvider(_)
    ) && let Ok(store) = &store
    {
        let route = album::compare_sources(
            store,
            &request.entry,
            &mut decision,
            prefetched.as_ref(),
            &mut notify_download,
        )?;
        if let Some(route) = route {
            return Ok(route);
        }
        if let Some(account) = decision.preferred_account.take() {
            decision.preferred_profile_unavailable(account.provider);
            decision.priority = SourcePriority::Automatic;
            decision.tried.clear();
        }
    }
    if !local_first
        && let Ok(store) = &store
        && let Some(file) = decision.matching_selection(store, &request.entry)
    {
        return Ok(Route::Ready(Box::new(decision.accept(file))));
    }
    let compare_internal = decision.priority == SourcePriority::PreferInternal
        && sound::recording(&request.entry.playlist, &request.entry.track)
            .is_some_and(|track| provider_mode(track.provider) != PlaybackMode::Internal);
    if let Ok(store) = &store
        && album::is_entry(&request.entry)
        && !compare_internal
    {
        return album::resolve(store, request, decision, notify_download);
    }
    if !local_first
        && let Ok(store) = &store
        && let Some(cached) = cached_selection(store, &request.entry, &mut decision)
    {
        return Ok(Route::Ready(Box::new(decision.accept(cached))));
    }

    if let Some(link) = decision.link(&request.entry, store.as_ref().ok()) {
        return Ok(Route::Ready(Box::new(decision.accept(link))));
    }
    if compare_internal
        && let Ok(store) = &store
        && let Some(route) = album::compare_sources(
            store,
            &request.entry,
            &mut decision,
            prefetched.as_ref(),
            notify_download,
        )?
    {
        return Ok(route);
    }
    provider_route(request, decision, store, prefetched)
}

fn strict_route(
    request: &Resolve,
    decision: Decision<'_>,
    open_store: impl FnOnce() -> Result<Store, StoreError>,
    provider: ProviderId,
    profile: Option<&str>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    decision.check_cancelled()?;
    let unavailable = || {
        crate::trf!(
            "playback.strict-source-unavailable",
            provider = provider.display_name()
        )
    };
    let store = open_store().map_err(|error| format!("{} · {error}", unavailable()))?;
    let account = profile
        .filter(|_| SourcePriority::supports_provider(provider))
        .and_then(|profile| active_account(&store, provider, profile))
        .ok_or_else(unavailable)?;
    let mut decision = Decision {
        priority: SourcePriority::PreferProvider(provider),
        preferred_account: Some(&account),
        ..decision
    };
    if let Some(route) = album::compare_sources(
        &store,
        &request.entry,
        &mut decision,
        request.prefetched.as_ref().and_then(Ticket::ready).as_ref(),
        download_started,
    )? {
        return Ok(route);
    }
    decision.note(unavailable());
    let reason = decision.notes.join(" · ");
    if decision.setup_failure {
        Err(Failure::SoloistSetup(reason))
    } else {
        Err(Failure::Track(reason))
    }
}

fn explicit_selection(
    decision: &mut Decision<'_>,
    store: Option<&Store>,
    entry: &QueueEntry,
    key: &SourceKey,
    mut prefetched: Option<Resolved>,
) -> Result<Option<Resolved>, Failure> {
    decision.check_cancelled()?;
    Ok(match key {
        SourceKey::Local(path) if matches!(&entry.track.media, Some(Media::File(file)) if file == path) => {
            if decision.rejected(&Candidate::File) {
                None
            } else if local_original::requires_current_profile_proof(store, path) {
                let store = store.ok_or(crate::tr!("playback.local-original-unavailable"))?;
                Some(local_original::select(
                    store, entry, path, Candidate::File, decision.cancelled,
                )?)
            } else {
                local_file(entry)?
            }
        }
        SourceKey::Local(path) => {
            let candidate = Candidate::MatchedFile(path.clone());
            if let Some(store) = store
                && !decision.rejected(&candidate)
                && decision.matching_files(store, entry).contains(path)
            {
                Some(if local_original::requires_current_profile_proof(Some(store), path) {
                    local_original::select(store, entry, path, candidate, decision.cancelled)?
                } else {
                    local_selection(entry, path, candidate, Some(store))?
                })
            } else {
                None
            }
        }
        SourceKey::Cached(path) if !is_opensubsonic_track(&entry.playlist, &entry.track) => store
            .and_then(|store| cached_selection(store, entry, decision))
            .filter(|selection| {
                matches!(&selection.candidate, Candidate::Cached(known) if known == path)
            }),
        SourceKey::Cached(_) => None,
        SourceKey::Link => decision.link(entry, store),
        SourceKey::Provider { provider, profile, id, .. } => {
            let candidate = Candidate::Provider {
                provider: *provider,
                profile: profile.clone(),
                id: id.clone(),
            };
            if let Some(store) = store
                && let Some((_, reason)) = selectable_sources(store, entry, decision)
                    .into_iter()
                    .find(|(known, _)| known == &candidate)
            {
                decision.direct(store, entry, candidate, reason, &mut prefetched)?
            } else {
                None
            }
        }
    })
}

fn provider_source(provider: ProviderId) -> SoundSource {
    if provider_mode(provider) == PlaybackMode::External(ExternalPlayback::Delegated) {
        SoundSource::Soloist
    } else {
        SoundSource::Stream(provider)
    }
}

fn provider_mode(provider: ProviderId) -> PlaybackMode {
    match provider {
        ProviderId::Spotify => PlaybackMode::External(ExternalPlayback::Delegated),
        _ => PlaybackMode::Internal,
    }
}

fn provider_route(
    request: &Resolve,
    mut decision: Decision<'_>,
    store: Result<Store, StoreError>,
    prefetched: Option<Resolved>,
) -> Result<Route, Failure> {
    if let Ok(store) = &store
        && let Some(stream) = decision.streams(store, &request.entry, prefetched)?
    {
        return Ok(Route::Ready(Box::new(decision.accept(stream))));
    }
    match store {
        Ok(store) if !decision.downloads.is_empty() => {
            return Ok(Route::Download(Box::new(download::Plan {
                store,
                entry: request.entry.clone(),
                generation: request.generation,
                cancelled: Arc::clone(&request.cancelled),
                candidates: decision.downloads,
                notes: decision.notes,
                setup_failure: decision.setup_failure,
                explicit_account: None,
                fallback: decision.fallback,
            })));
        }
        Ok(_) => {}
        Err(error) => decision.note(crate::trf!("playback.source-profile-error", error)),
    }
    decision.no_source()
}

fn cached_selection(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
) -> Option<Resolved> {
    let cached = match store.cached_audio(entry) {
        Ok(Some(cached)) => cached,
        Ok(None) => return None,
        Err(error) => {
            decision.note(crate::trf!("playback.source-cache-error", error));
            return None;
        }
    };
    let candidate = Candidate::Cached(cached.path.clone());
    if decision.rejected(&candidate) {
        return None;
    }
    #[cfg(windows)]
    let input = cached.path.to_str()?.to_owned();
    #[cfg(not(windows))]
    let input = file_input(&cached.path).ok()?;
    let account = cached
        .owner
        .and_then(|(provider, profile)| active_account(store, provider, &profile));
    let selection = Resolved {
        input: Input::Mpv {
            url: input,
            headers: Vec::new(),
        },
        source: SoundSource::Cached,
        candidate,
        reason: crate::trf!(
            "playback.source-cached-file",
            quality = cached.quality.label()
        ),
        lease: None,
        file_guard: None,
        statistics_eligible: account.is_some(),
        account,
        metadata_account: metadata_account(entry, Some(store)),
        quality: Some(cached.quality),
        content_version: ContentVersion::Unknown,
        fallback: None,
    };
    #[cfg(windows)]
    {
        let result = PreparedFileGuard::open_cached(&cached.path, cached.byte_count)
            .map_err(|_| crate::tr!("playback.source-file-unavailable").to_owned())
            .and_then(|guard| selection.stabilize_file(guard));
        match result {
            Ok(selection) => Some(selection),
            Err(error) => {
                decision.note(error);
                None
            }
        }
    }
    #[cfg(not(windows))]
    Some(selection)
}

fn active_account(store: &Store, provider: ProviderId, profile: &str) -> Option<Account> {
    let account = store.account(provider, profile).ok().flatten()?;
    store
        .account_binding_is_current(&account)
        .ok()?
        .then_some(account)
}

fn metadata_account(entry: &QueueEntry, store: Option<&Store>) -> Option<Account> {
    let (provider, profile) = listening_metadata_scope(&entry.playlist, &entry.track)?;
    match store {
        Some(store) => active_account(store, provider, &profile),
        None => active_account(&Store::open_default().ok()?, provider, &profile),
    }
}

fn speculative(
    entry: &QueueEntry,
    cancelled: &AtomicBool,
    preference: &SourcePreference,
) -> Option<Resolved> {
    crate::telemetry::prefetch_body_bytes(|| {
        crate::providers::yield_to_playback(cancelled).ok()?;
        let store = Store::open_default().ok()?;
        let mut decision = Decision::new(cancelled, &[], false, Preparation::Prefetch);
        if preference.prefers_explicit()
            || version::cached_recording_version(&store, entry) == ContentVersion::Explicit
        {
            version::prepare(&store, entry, preference, decision)
        } else {
            decision.prepare(&store, entry, preference).ok().flatten()
        }
    })
    .0
}

struct Decision<'a> {
    cancelled: &'a AtomicBool,
    rejected: &'a [(Candidate, String)],
    tried: Vec<Candidate>,
    downloads: Vec<Candidate>,
    notes: Vec<String>,
    setup_failure: bool,
    preparation: Preparation,
    room_account: Option<&'a Account>,
    explicit_account: Option<&'a Account>,
    preferred_account: Option<&'a Account>,
    fallback: Option<SourceFallback>,
    priority: SourcePriority,
}

impl<'a> Decision<'a> {
    fn new(
        cancelled: &'a AtomicBool,
        rejected: &'a [(Candidate, String)],
        setup_failure: bool,
        preparation: Preparation,
    ) -> Self {
        Self {
            cancelled,
            rejected,
            tried: Vec::new(),
            downloads: Vec::new(),
            notes: rejected.iter().map(|(_, reason)| reason.clone()).collect(),
            setup_failure,
            preparation,
            room_account: None,
            explicit_account: None,
            preferred_account: None,
            fallback: None,
            priority: SourcePriority::Automatic,
        }
    }

    fn check_cancelled(&self) -> Result<(), Failure> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(crate::tr!("playback.source-selection-cancelled").into());
        }
        Ok(())
    }

    fn rejected(&self, candidate: &Candidate) -> bool {
        self.rejected.iter().any(|(key, _)| key == candidate) || self.tried.contains(candidate)
    }

    fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn preferred_profile_unavailable(&mut self, provider: ProviderId) {
        let fallback = self.fallback.get_or_insert_with(SourceFallback::default);
        fallback.preferred_profile = Some(provider);
        if let Some(label) = fallback.profile_label() {
            self.note(label);
        }
    }

    fn uncensored_unavailable(&mut self) {
        let fallback = self.fallback.get_or_insert_with(SourceFallback::default);
        fallback.uncensored_version = true;
        self.note(crate::tr!("playback.uncensored-version-unavailable").into());
    }

    fn matching_files(&mut self, store: &Store, entry: &QueueEntry) -> Vec<PathBuf> {
        if is_opensubsonic_track(&entry.playlist, &entry.track)
            && !matches!(
                self.priority,
                SourcePriority::Automatic | SourcePriority::PreferLocal
            )
        {
            return Vec::new();
        }
        match sound::confirmed_local_files(store, &entry.playlist, &entry.track) {
            Ok(files) => files,
            Err(error) => {
                self.note(error);
                Vec::new()
            }
        }
    }

    fn matching_selection(&mut self, store: &Store, entry: &QueueEntry) -> Option<Resolved> {
        self.matching_selections(store, entry, usize::MAX).next()
    }

    fn matching_selections<'b>(
        &'b mut self,
        store: &'b Store,
        entry: &'b QueueEntry,
        limit: usize,
    ) -> impl Iterator<Item = Resolved> + 'b {
        self.matching_files(store, entry)
            .into_iter()
            .take(limit)
            .filter_map(move |path| {
                let candidate = Candidate::MatchedFile(path.clone());
                if self.rejected(&candidate) || self.cancelled.load(Ordering::Acquire) {
                    return None;
                }
                if local_original::requires_current_profile_proof(Some(store), &path) {
                    return local_original::has_matching_edition(store, entry, &path)
                        .then(|| {
                            local_original::select(store, entry, &path, candidate, self.cancelled)
                        })
                        .and_then(Result::ok);
                }
                local_selection(entry, &path, candidate, Some(store)).ok()
            })
    }

    fn accept(&self, mut selection: Resolved) -> Resolved {
        if !self.notes.is_empty() {
            selection.reason = format!("{} · {}", selection.reason, self.notes.join(" · "));
        }
        selection.fallback = self.fallback;
        selection
    }

    fn no_source(mut self) -> Result<Route, Failure> {
        self.check_cancelled()?;
        self.note(crate::tr!("playback.source-no-cached-fallback").into());
        let reason = self.notes.join(" · ");
        if self.setup_failure {
            Err(Failure::SoloistSetup(reason))
        } else {
            Err(Failure::Track(reason))
        }
    }

    fn link(&mut self, entry: &QueueEntry, store: Option<&Store>) -> Option<Resolved> {
        let Some(Media::Url(url)) = &entry.track.media else {
            return None;
        };
        if self.rejected(&Candidate::Link) {
            return None;
        }
        match valid_url(url) {
            Ok(()) => Some(Resolved {
                input: Input::Mpv {
                    url: url.clone(),
                    headers: Vec::new(),
                },
                source: SoundSource::Link,
                candidate: Candidate::Link,
                reason: crate::tr!("playback.source-audio-link").into(),
                lease: None,
                file_guard: None,
                account: None,
                metadata_account: metadata_account(entry, store),
                statistics_eligible: true,
                quality: None,
                content_version: ContentVersion::Unknown,
                fallback: None,
            }),
            Err(error) => {
                self.note(error);
                None
            }
        }
    }

    fn uncensored(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        prepared: &mut Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        self.check_cancelled()?;
        let Some(recording) = sound::recording(&entry.playlist, &entry.track)
            .filter(|recording| recording.provider == ProviderId::YandexMusic)
        else {
            return Ok(None);
        };
        let version = match providers::yandex::uncensored_track_id(&recording.id) {
            Some(id) => match origin_account(store, entry, recording.provider) {
                Ok(Some(account)) => self.direct(
                    store,
                    entry,
                    Candidate::UncensoredYandex {
                        profile: account.profile.id,
                        id: id.into(),
                    },
                    crate::tr!("playback.source-original-stream"),
                    prepared,
                )?,
                _ => None,
            },
            None => None,
        };
        Ok(version)
    }

    fn streams(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        prefetched: Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        self.check_cancelled()?;
        let Some(recording) = sound::recording(&entry.playlist, &entry.track) else {
            return Ok(None);
        };
        let origin = recording.provider;
        let mut prefetched = prefetched.filter(|stream| !self.rejected(&stream.candidate));
        let explicit_profile = entry
            .playlist
            .connected_source()
            .filter(|(provider, _)| *provider == origin)
            .and_then(|(_, profile)| profile);
        if origin == ProviderId::OpenSubsonic {
            let Some(profile) = explicit_profile.filter(|profile| !profile.is_empty()) else {
                self.note(crate::tr!("playback.opensubsonic-profile-required").into());
                return Ok(None);
            };
            let candidate = Candidate::Provider {
                provider: origin,
                profile: profile.to_owned(),
                id: recording.id,
            };
            return self.direct(
                store,
                entry,
                candidate,
                crate::tr!("playback.source-original-stream"),
                &mut prefetched,
            );
        }
        if let Some(stream) = self.origin(store, entry, origin, &recording.id, &mut prefetched)? {
            return Ok(Some(stream));
        }
        self.check_cancelled()?;
        self.find_alternate(store, entry, &mut prefetched)
    }

    fn origin(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        provider: ProviderId,
        id: &str,
        prefetched: &mut Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        match origin_account(store, entry, provider) {
            Ok(Some(account)) => self.direct(
                store,
                entry,
                Candidate::Provider {
                    provider,
                    profile: account.profile.id,
                    id: id.into(),
                },
                crate::tr!("playback.source-original-stream"),
                prefetched,
            ),
            Ok(None) => {
                self.note(crate::trf!(
                    "playback.source-profile-not-connected",
                    provider = provider.display_name()
                ));
                Ok(None)
            }
            Err(error) => {
                self.note(format!("{}: {error}", provider.display_name()));
                Ok(None)
            }
        }
    }

    fn find_alternate(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        prefetched: &mut Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        match sound::confirmed_streams(store, &entry.playlist, &entry.track) {
            Ok(links) => {
                if let Some(stream) = self.alternates(store, entry, links, prefetched)? {
                    return Ok(Some(stream));
                }
            }
            Err(error) => self.note(error),
        }
        self.check_cancelled()?;
        let isrc = match sound::recording_isrc(store, &entry.playlist, &entry.track, self.cancelled)
        {
            Ok(Some(isrc)) => isrc,
            Ok(None) => return Ok(None),
            Err(error) => {
                self.note(error);
                return Ok(None);
            }
        };
        self.check_cancelled()?;
        match sound::alternate_streams(
            store,
            &entry.playlist,
            &entry.track,
            Some(&isrc),
            self.cancelled,
        ) {
            Ok(streams) => self.alternates(store, entry, streams, prefetched),
            Err(error) => {
                self.note(error);
                Ok(None)
            }
        }
    }

    fn alternates(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        mut streams: Vec<AlternateStream>,
        prefetched: &mut Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        match self.priority {
            SourcePriority::PreferInternal => streams
                .sort_by_key(|stream| provider_mode(stream.provider) != PlaybackMode::Internal),
            SourcePriority::PreferProvider(preferred) => {
                streams.sort_by_key(|stream| stream.provider != preferred)
            }
            _ => {}
        }
        for stream in streams {
            let candidate = Candidate::Provider {
                provider: stream.provider,
                profile: stream.profile,
                id: stream.id,
            };
            if let Some(selection) =
                self.direct(store, entry, candidate, stream.evidence, prefetched)?
            {
                return Ok(Some(selection));
            }
        }
        Ok(None)
    }

    fn direct(
        &mut self,
        store: &Store,
        entry: &QueueEntry,
        candidate: Candidate,
        reason: &str,
        prefetched: &mut Option<Resolved>,
    ) -> Result<Option<Resolved>, Failure> {
        self.check_cancelled()?;
        let (provider, profile, id) = match &candidate {
            Candidate::Provider {
                provider,
                profile,
                id,
            } => (*provider, profile, id),
            Candidate::UncensoredYandex { profile, id } => (ProviderId::YandexMusic, profile, id),
            _ => unreachable!("direct playback requires a provider"),
        };
        let uncensored = candidate.is_uncensored();
        if provider == ProviderId::OpenSubsonic
            && (!matches!(
                entry.playlist.connected_source(),
                Some((ProviderId::OpenSubsonic, Some(bound)))
                    if !bound.is_empty() && bound == profile
            ) || !sound::recording(&entry.playlist, &entry.track)
                .is_some_and(|track| track.provider == provider && track.id == *id))
        {
            return Ok(None);
        }
        if !uncensored
            && provider.capabilities().original_download
            && !self.downloads.contains(&candidate)
            && !self.rejected(&Candidate::Download(provider))
            && !self.rejected(&Candidate::AlbumDownload {
                provider,
                profile: profile.clone(),
                id: id.clone(),
            })
        {
            self.downloads.push(candidate.clone());
        }
        if self.rejected(&candidate) {
            return Ok(None);
        }
        let metadata_account = metadata_account(entry, Some(store));
        let result = (|| {
            let account = if let Some(account) = self.room_account {
                if account.provider != provider || account.profile.id != *profile {
                    return Err(crate::tr!("shared-room.track-binding-mismatch").into());
                }
                account.clone()
            } else if let Some(account) = self.explicit_account {
                if account.provider != provider || account.profile.id != *profile {
                    return Err(crate::tr!("playback.source-binding-changed").into());
                }
                account.clone()
            } else {
                store
                    .account(provider, profile)
                    .map_err(|error| error.to_string())?
                    .ok_or(crate::tr!("playback.source-profile-disconnected"))?
            };
            let credentials = bound_credentials(store, &account)?;
            if let Some(mut stream) = prefetched.take_if(|stream| {
                stream.candidate == candidate
                    && stream
                        .account
                        .as_ref()
                        .is_some_and(|prepared| account.same_binding(prepared))
            }) {
                stream.account = Some(account);
                stream.metadata_account = metadata_account;
                return Ok(stream);
            }
            let (input, declared_format, quality, source) = if provider == ProviderId::Spotify {
                let uri = SpotifyUri::from_uri(&format!("spotify:track:{id}"))
                    .map_err(|_| crate::tr!("playback.spotify-track-id-invalid"))?;
                let audio = SoloistAudio::prepare(
                    uri,
                    entry
                        .track
                        .duration
                        .map(|seconds| u64::from(seconds) * 1000),
                    profile.to_owned(),
                    self.cancelled,
                    self.preparation,
                )?;
                (Input::Soloist(audio), None, None, SoundSource::Soloist)
            } else {
                let offer = if uncensored {
                    providers::yandex::uncensored_stream(
                        &credentials,
                        &account.profile,
                        id,
                        Instant::now() + UNCENSORED_RESOLVE_TIMEOUT,
                        self.cancelled,
                    )
                } else {
                    let economical =
                        matches!(provider, ProviderId::YandexMusic | ProviderId::SoundCloud)
                            && store
                                .sound_preferences()
                                .is_ok_and(|settings| settings.playback.economical_streaming);
                    providers::direct_stream(
                        provider,
                        Some(&credentials),
                        id,
                        economical,
                        self.cancelled,
                    )
                }
                .map_err(|error| error.to_string())?;
                let (input, format, quality) = match offer {
                    StreamOffer::Full(stream) => {
                        valid_url(&stream.url)?;
                        let quality =
                            declared_stream_quality(stream.codec.as_deref(), stream.bitrate_kbps);
                        let mut format = stream.codec;
                        if let Some(kbps) = stream.bitrate_kbps {
                            let value = crate::localization::active().integer(u64::from(kbps));
                            let bitrate = crate::trf!("units.kilobits-per-second", value);
                            format =
                                Some(format.map_or(bitrate.clone(), |codec| {
                                    format!("{codec}, {bitrate}")
                                }));
                        }
                        (
                            Input::Mpv {
                                url: stream.url,
                                headers: stream.headers,
                            },
                            format,
                            quality,
                        )
                    }
                    StreamOffer::OpenSubsonic(stream) if !uncensored => {
                        (Input::OpenSubsonic(stream), None, None)
                    }
                    _ => return Err(crate::tr!("playback.source-preview-only").into()),
                };
                (input, format, quality, SoundSource::Stream(provider))
            };
            Ok(Resolved {
                input,
                source,
                candidate: candidate.clone(),
                reason: declared_format.map_or_else(
                    || reason.to_owned(),
                    |format| crate::trf!("playback.source-declared-format", reason, format),
                ),
                lease: None,
                file_guard: None,
                account: Some(account),
                metadata_account,
                statistics_eligible: true,
                quality,
                content_version: if uncensored {
                    ContentVersion::Explicit
                } else {
                    ContentVersion::Unknown
                },
                fallback: None,
            })
        })()
        .and_then(|resolved| {
            if resolved
                .account
                .as_ref()
                .is_some_and(|account| store.account_binding_is_current(account).unwrap_or(false))
            {
                Ok(resolved)
            } else {
                Err(crate::tr!("playback.source-binding-changed").into())
            }
        });
        self.check_cancelled()?;
        match result {
            Ok(resolved) => Ok(Some(resolved)),
            Err(_) if uncensored => Ok(None),
            Err(error) => {
                self.setup_failure |= matches!(error, Failure::SoloistSetup(_));
                self.note(format!(
                    "{}: {}",
                    provider.display_name(),
                    error.into_message()
                ));
                self.tried.push(candidate);
                Ok(None)
            }
        }
    }
}

fn origin_account(
    store: &Store,
    entry: &QueueEntry,
    provider: ProviderId,
) -> Result<Option<Account>, StoreError> {
    match entry.playlist.connected_source() {
        Some((source, Some(profile))) if source == provider => store.account(provider, profile),
        _ => store.preferred_account(provider),
    }
}

fn bound_credentials(store: &Store, account: &Account) -> Result<providers::Credentials, String> {
    let credentials = store
        .credentials(account)
        .map_err(|error| error.to_string())?
        .ok_or(crate::tr!("playback.source-profile-sign-in-required"))?;
    if !store
        .account_binding_is_current(account)
        .map_err(|error| error.to_string())?
    {
        return Err(crate::tr!("playback.source-binding-changed").into());
    }
    Ok(credentials)
}

fn declared_stream_quality(codec: Option<&str>, bitrate_kbps: Option<u32>) -> Option<AudioQuality> {
    let codec = codec
        .map(|codec| codec.trim().to_ascii_lowercase())
        .filter(|codec| {
            matches!(
                codec.as_str(),
                "aac" | "aac_latm" | "alac" | "flac" | "mp3" | "opus" | "vorbis" | "wavpack"
            )
        });
    let bitrate = bitrate_kbps
        .filter(|bitrate| *bitrate > 0)
        .and_then(|bitrate| bitrate.checked_mul(1000));
    if codec.is_none() && bitrate.is_none() {
        return None;
    }
    Some(AudioQuality::new(codec.unwrap_or_default(), bitrate, 0))
}

fn valid_url(value: &str) -> Result<(), String> {
    if !url::Url::parse(value)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
    {
        return Err(crate::tr!("playback.source-unsupported-url").into());
    }
    Ok(())
}
