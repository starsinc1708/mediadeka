mod album;
mod download;
mod prefetch;
#[cfg(all(test, windows))]
mod tests;
#[cfg(all(test, windows, feature = "capture"))]
mod uncensored_native;

use std::{
    path::PathBuf,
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
    music::sound::{self, AlternateStream},
    playback::{
        AudioQuality, QueueEntry, SoundSource, is_opensubsonic_track,
        soloist::{Preparation, SoloistAudio},
    },
    playlist::Media,
    providers::{self, OpenSubsonicStream, ProviderId, StreamOffer},
    storage::{Account, AudioStaging, Store, StoreError, listening_metadata_scope},
};

use super::{Failure, Message};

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
    pub(super) account: Option<Account>,
    pub(super) metadata_account: Option<Account>,
    pub(super) statistics_eligible: bool,
    quality: Option<AudioQuality>,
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
                            if let Some((store, file)) = cache {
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
    let input = file_input(path)?;
    Ok(Some(Resolved {
        input: Input::Mpv {
            url: input,
            headers: Vec::new(),
        },
        source: SoundSource::LocalFile,
        candidate: Candidate::File,
        reason: crate::tr!("playback.source-user-file").into(),
        lease: None,
        account: None,
        metadata_account: metadata_account(entry, None),
        statistics_eligible: true,
        quality: None,
    }))
}

fn file_input(path: &std::path::Path) -> Result<String, String> {
    path.to_str()
        .filter(|_| path.is_absolute() && path.is_file())
        .map(str::to_owned)
        .ok_or_else(|| crate::tr!("playback.source-file-unavailable").into())
}

enum Route {
    Ready(Box<Resolved>),
    AlbumReady(Box<Resolved>, Option<(Store, download::Verified)>),
    Download(Box<download::Plan>),
}

fn resolve(
    request: &Resolve,
    open_store: impl FnOnce() -> Result<Store, StoreError>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    let mut decision = Decision::new(
        &request.cancelled,
        &request.rejected,
        request.setup_failed,
        Preparation::Playback,
    );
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
    if let Ok(Some(file)) = local_file(&request.entry) {
        return Ok(Route::Ready(Box::new(file)));
    }
    decision.check_cancelled()?;
    let store = open_store();
    if is_opensubsonic_track(&request.entry.playlist, &request.entry.track) {
        let store = store.map_err(|error| crate::trf!("playback.source-profile-error", error))?;
        if let Some(stream) = decision.streams(&store, &request.entry, None)? {
            return Ok(Route::Ready(Box::new(decision.accept(stream))));
        }
        decision.note(crate::tr!("playback.opensubsonic-original-unavailable").into());
        return Err(Failure::Track(decision.notes.join(" · ")));
    }
    if request.prefer_uncensored
        && let Ok(store) = &store
        && let Some(stream) = decision.uncensored(store, &request.entry)?
    {
        return Ok(Route::Ready(Box::new(decision.accept(stream))));
    }
    if let Ok(store) = &store
        && album::is_entry(&request.entry)
    {
        return album::resolve(store, request, decision, download_started);
    }
    if let Ok(store) = &store
        && let Some(cached) = cached_selection(store, &request.entry, &mut decision)
    {
        return Ok(Route::Ready(Box::new(decision.accept(cached))));
    }

    let prefetched = request.prefetched.as_ref().and_then(Ticket::ready);
    if let Some(link) = decision.link(&request.entry, store.as_ref().ok()) {
        return Ok(Route::Ready(Box::new(decision.accept(link))));
    }
    provider_route(request, decision, store, prefetched)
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
    let input = file_input(&cached.path).ok()?;
    let account = cached
        .owner
        .and_then(|(provider, profile)| active_account(store, provider, &profile));
    Some(Resolved {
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
        statistics_eligible: account.is_some(),
        account,
        metadata_account: metadata_account(entry, Some(store)),
        quality: Some(cached.quality),
    })
}

fn active_account(store: &Store, provider: ProviderId, profile: &str) -> Option<Account> {
    let account = store.account(provider, profile).ok().flatten()?;
    (store.account_revoked(&account).ok() == Some(false)).then_some(account)
}

fn metadata_account(entry: &QueueEntry, store: Option<&Store>) -> Option<Account> {
    let (provider, profile) = listening_metadata_scope(&entry.playlist, &entry.track)?;
    match store {
        Some(store) => active_account(store, provider, &profile),
        None => active_account(&Store::open_default().ok()?, provider, &profile),
    }
}

fn speculative(entry: &QueueEntry, cancelled: &AtomicBool) -> Option<Resolved> {
    let store = Store::open_default().ok()?;
    if store.cached_audio(entry).ok().flatten().is_some() {
        return None;
    }
    let mut decision = Decision::new(cancelled, &[], false, Preparation::Prefetch);
    decision
        .streams(&store, entry, None)
        .ok()
        .flatten()
        .map(|stream| decision.accept(stream))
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

    fn accept(self, mut selection: Resolved) -> Resolved {
        if !self.notes.is_empty() {
            selection.reason = format!("{} · {}", selection.reason, self.notes.join(" · "));
        }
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
                account: None,
                metadata_account: metadata_account(entry, store),
                statistics_eligible: true,
                quality: None,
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
    ) -> Result<Option<Resolved>, Failure> {
        self.check_cancelled()?;
        let Some(recording) = sound::recording(&entry.playlist, &entry.track)
            .filter(|recording| recording.provider == ProviderId::YandexMusic)
        else {
            return Ok(None);
        };
        let Some(id) = providers::yandex::uncensored_track_id(&recording.id) else {
            return Ok(None);
        };
        let Ok(Some(account)) = origin_account(store, entry, recording.provider) else {
            return Ok(None);
        };
        self.direct(
            store,
            entry,
            Candidate::UncensoredYandex {
                profile: account.profile.id,
                id: id.into(),
            },
            crate::tr!("playback.source-original-stream"),
            &mut None,
        )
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
                &mut None,
            );
        }
        match origin_account(store, entry, origin) {
            Ok(Some(account)) => {
                let candidate = Candidate::Provider {
                    provider: origin,
                    profile: account.profile.id,
                    id: recording.id.clone(),
                };
                let reason = crate::tr!("playback.source-original-stream");
                if let Some(stream) =
                    self.direct(store, entry, candidate, reason, &mut prefetched)?
                {
                    return Ok(Some(stream));
                }
            }
            Ok(None) => self.note(crate::trf!(
                "playback.source-profile-not-connected",
                provider = origin.display_name()
            )),
            Err(error) => self.note(format!("{}: {error}", origin.display_name())),
        }
        self.check_cancelled()?;
        if let Some(mut stream) = prefetched.take()
            && let Candidate::Provider {
                provider, profile, ..
            } = &stream.candidate
            && *provider != origin
            && stream.account.as_ref().is_some_and(|prepared| {
                store.account(*provider, profile).is_ok_and(|account| {
                    account.is_some_and(|active| active.same_binding(prepared))
                })
            })
        {
            stream.metadata_account = metadata_account(entry, Some(store));
            return Ok(Some(stream));
        }

        match sound::confirmed_streams(store, &entry.playlist, &entry.track) {
            Ok(links) => {
                if let Some(stream) = self.alternates(store, entry, links)? {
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
            Ok(streams) => self.alternates(store, entry, streams),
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
        streams: Vec<AlternateStream>,
    ) -> Result<Option<Resolved>, Failure> {
        for stream in streams {
            let candidate = Candidate::Provider {
                provider: stream.provider,
                profile: stream.profile,
                id: stream.id,
            };
            if let Some(selection) =
                self.direct(store, entry, candidate, stream.evidence, &mut None)?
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
            && providers::downloads::PROVIDERS.contains(&provider)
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
            } else {
                store
                    .account(provider, profile)
                    .map_err(|error| error.to_string())?
                    .ok_or(crate::tr!("playback.source-profile-disconnected"))?
            };
            let credentials = bound_credentials(store, &account)?;
            if let Some(stream) = prefetched.take_if(|stream| {
                stream.candidate == candidate
                    && stream
                        .account
                        .as_ref()
                        .is_some_and(|prepared| account.same_binding(prepared))
            }) {
                return Ok((stream.input, None, stream.quality, account));
            }
            if provider == ProviderId::Spotify {
                let uri = SpotifyUri::from_uri(&format!("spotify:track:{id}"))
                    .map_err(|_| crate::tr!("playback.spotify-track-id-invalid"))?;
                return SoloistAudio::prepare(
                    uri,
                    entry
                        .track
                        .duration
                        .map(|seconds| u64::from(seconds) * 1000),
                    profile.to_owned(),
                    self.cancelled,
                    self.preparation,
                )
                .map(|audio| (Input::Soloist(audio), None, None, account));
            }
            let offer = if uncensored {
                providers::yandex::uncensored_stream(
                    &credentials,
                    &account.profile,
                    id,
                    Instant::now() + UNCENSORED_RESOLVE_TIMEOUT,
                    self.cancelled,
                )
            } else {
                providers::direct_stream(provider, Some(&credentials), id, self.cancelled)
            }
            .map_err(|error| error.to_string())?;
            if uncensored && !store.account_binding_is_current(&account).unwrap_or(false) {
                return Err(crate::tr!("playback.source-binding-changed").into());
            }
            match offer {
                StreamOffer::Full(stream) => {
                    valid_url(&stream.url)?;
                    let quality =
                        declared_stream_quality(stream.codec.as_deref(), stream.bitrate_kbps);
                    let mut format = stream.codec;
                    if let Some(kbps) = stream.bitrate_kbps {
                        let value = crate::localization::active().integer(u64::from(kbps));
                        let bitrate = crate::trf!("units.kilobits-per-second", value);
                        format = Some(
                            format.map_or(bitrate.clone(), |codec| format!("{codec}, {bitrate}")),
                        );
                    }
                    Ok((
                        Input::Mpv {
                            url: stream.url,
                            headers: stream.headers,
                        },
                        format,
                        quality,
                        account,
                    ))
                }
                StreamOffer::OpenSubsonic(stream) if !uncensored => {
                    Ok((Input::OpenSubsonic(stream), None, None, account))
                }
                _ => Err(crate::tr!("playback.source-preview-only").into()),
            }
        })();
        self.check_cancelled()?;
        let source = match &result {
            Ok((Input::Soloist(_), ..)) => SoundSource::Soloist,
            _ => SoundSource::Stream(provider),
        };
        match result {
            Ok((input, declared_format, quality, account)) => Ok(Some(Resolved {
                input,
                source,
                candidate,
                reason: declared_format.map_or_else(
                    || reason.to_owned(),
                    |format| crate::trf!("playback.source-declared-format", reason, format),
                ),
                lease: None,
                account: Some(account),
                metadata_account,
                statistics_eligible: true,
                quality,
            })),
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
    let current = if account.provider == ProviderId::OpenSubsonic {
        store.account_binding_is_current(account)
    } else {
        store
            .account(account.provider, &account.profile.id)
            .map(|active| active.is_some_and(|active| active.same_binding(account)))
    };
    if !current.map_err(|error| error.to_string())? {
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
