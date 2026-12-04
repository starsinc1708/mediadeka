use std::{
    cmp::Reverse,
    future::{Future, poll_fn},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    time::Duration,
};

use crate::{
    music::{ObjectKind, ObjectRef, links, region, service::cached_links, sound},
    playback::{QueueEntry, SoundSource},
    playlist::Media,
    providers::{Credentials, ProviderId, lrclib, lyrics as native},
    runtime::{self, Priority},
    storage::{Account, LyricsSnapshotSave, Store},
};

use super::{local, lrc_red};

use crate::model::{Lookup, LyricsVersions, Recording, Source, Timing};
use crate::providers::lyrics::{http_cache, youtube_song_title};

mod pending;
use pending::{ABSENCE_RETENTION, Key, LOCAL_RETENTION, Loaded, NETWORK};

#[cfg(test)]
mod acceptance;

const NATIVE_SOURCES: [Source; 3] = [Source::YandexMusic, Source::Spotify, Source::YouTubeMusic];

enum Request {
    Local(PathBuf),
    Lrclib {
        youtube_title: Option<String>,
    },
    LrcRed,
    PublicYouTube {
        id: String,
        legacy_account: Option<Account>,
    },
    Native {
        source: Source,
        reference: ObjectRef,
        account: Account,
    },
}

impl Request {
    fn source(&self) -> Source {
        match self {
            Self::Local(_) => Source::Local,
            Self::Lrclib { .. } => Source::Lrclib,
            Self::LrcRed => Source::LrcRed,
            Self::PublicYouTube { .. } => Source::YouTubeMusic,
            Self::Native { source, .. } => *source,
        }
    }

    fn account(&self) -> Option<&Account> {
        match self {
            Self::Native { account, .. } => Some(account),
            Self::Local(_) | Self::Lrclib { .. } | Self::LrcRed | Self::PublicYouTube { .. } => {
                None
            }
        }
    }

    fn cache_keys(&self, recording: &Recording) -> [Option<String>; 2] {
        match self {
            Self::Local(_) => [None, None],
            Self::Lrclib { youtube_title } => {
                let original = serde_json::to_string(&(Source::Lrclib, recording)).ok();
                match youtube_title {
                    Some(title) => [
                        serde_json::to_string(&(Source::Lrclib, recording, title)).ok(),
                        original,
                    ],
                    None => [original, None],
                }
            }
            Self::LrcRed => [
                serde_json::to_string(&(Source::LrcRed, recording)).ok(),
                None,
            ],
            Self::PublicYouTube { id, .. } => [native_key(Source::YouTubeMusic, id), None],
            Self::Native {
                source, reference, ..
            } => native_keys(*source, &reference.id, recording),
        }
    }

    fn fetch_remote(
        &self,
        credentials: Option<Credentials>,
        recording: &Recording,
        cancelled: &AtomicBool,
    ) -> Result<Lookup, String> {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Lookup::Indeterminate);
        }
        match self {
            Self::Local(_) => unreachable!("local lyrics use the disk pool"),
            Self::Lrclib { youtube_title } => {
                lrclib::fetch(recording, youtube_title.as_deref(), cancelled)
            }
            Self::LrcRed => lrc_red::fetch(recording, cancelled),
            Self::PublicYouTube { id, .. } => native::fetch_public_youtube(id, cancelled),
            Self::Native { reference, .. } => {
                let Some(credentials) = credentials else {
                    return Ok(Lookup::Indeterminate);
                };
                native::fetch(reference.provider, &credentials, &reference.id, cancelled).map(
                    |result| match result {
                        Some(versions) => {
                            let max_age = (!versions.needs_format_revalidation())
                                .then_some(http_cache::MAX_AGE);
                            Lookup::Found(versions, max_age)
                        }
                        None if reference.provider == ProviderId::Spotify => {
                            Lookup::Missing(Some(http_cache::MAX_AGE))
                        }
                        None => Lookup::Indeterminate,
                    },
                )
            }
        }
    }

    fn legacy_lyrics(
        &self,
        store: &Store,
        recording: &Recording,
        key: Option<&str>,
    ) -> Result<Option<Arc<LyricsVersions>>, String> {
        let Self::PublicYouTube {
            id,
            legacy_account: Some(account),
        } = self
        else {
            return Ok(None);
        };
        let now = http_cache::now();
        if let Some(key) = key
            && let Some(snapshot) = store.lyrics_snapshot(key, None, now).map_err(display)?
        {
            return Ok(Some(Arc::new(snapshot.versions)));
        }
        for key in native_keys(Source::YouTubeMusic, id, recording)
            .into_iter()
            .flatten()
        {
            if let Some(snapshot) = store
                .lyrics_snapshot(&key, Some(account), now)
                .map_err(display)?
            {
                return Ok(Some(Arc::new(snapshot.versions)));
            }
        }
        Ok(None)
    }
}

fn native_key(source: Source, id: &str) -> Option<String> {
    serde_json::to_string(&(source, id)).ok()
}

fn native_keys(source: Source, id: &str, recording: &Recording) -> [Option<String>; 2] {
    [
        native_key(source, id),
        serde_json::to_string(&(source, id, recording)).ok(),
    ]
}

#[cfg(test)]
pub(crate) fn load(
    store: &Store,
    entry: &QueueEntry,
    sound: Option<&SoundSource>,
    manual_source: Option<Source>,
    cancelled: &AtomicBool,
    emit: impl FnMut(LyricsVersions),
) -> Result<(), String> {
    runtime::wait(load_async(
        store,
        entry,
        sound,
        manual_source,
        Arc::new(AtomicBool::new(cancelled.load(Ordering::Relaxed))),
        emit,
    ))
}

pub(crate) async fn load_async(
    store: &Store,
    entry: &QueueEntry,
    sound: Option<&SoundSource>,
    manual_source: Option<Source>,
    cancelled: Arc<AtomicBool>,
    emit: impl FnMut(LyricsVersions),
) -> Result<(), String> {
    load_requested(
        store,
        entry,
        sound,
        manual_source,
        cancelled,
        Purpose::Current,
        emit,
    )
    .await
}

pub(crate) async fn reload(
    store: &Store,
    entry: &QueueEntry,
    sound: Option<&SoundSource>,
    manual_source: Option<Source>,
    cancelled: Arc<AtomicBool>,
    emit: impl FnMut(LyricsVersions),
) -> Result<(), String> {
    load_requested(
        store,
        entry,
        sound,
        manual_source,
        cancelled,
        Purpose::Retry,
        emit,
    )
    .await
}

pub(crate) async fn prefetch(
    store: &Store,
    entry: &QueueEntry,
    cancelled: Arc<AtomicBool>,
    emit: impl FnMut(LyricsVersions),
) -> Result<(), String> {
    load_requested(store, entry, None, None, cancelled, Purpose::Upcoming, emit).await
}

#[cfg(feature = "capture")]
pub(crate) fn seed_lrclib_versions_for_capture(
    store: &Store,
    entry: &QueueEntry,
    versions: &LyricsVersions,
) -> Result<(), String> {
    let origin = sound::recording(&entry.playlist, &entry.track);
    let requests = requests(store, entry, origin, Some(Source::Lrclib))?;
    let key = requests
        .first()
        .and_then(|request| request.cache_keys(&Recording::from_entry(entry))[0].clone())
        .ok_or("Не удалось построить ключ тестового текста.")?;
    store
        .save_lyrics_snapshot(&key, None, http_cache::now(), 600, versions)
        .map(|_| ())
        .map_err(display)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Current,
    Retry,
    Upcoming,
}

async fn load_requested(
    store: &Store,
    entry: &QueueEntry,
    sound: Option<&SoundSource>,
    manual_source: Option<Source>,
    cancelled: Arc<AtomicBool>,
    purpose: Purpose,
    mut emit: impl FnMut(LyricsVersions),
) -> Result<(), String> {
    if manual_source == Some(Source::Genius) || cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }
    let recording = Arc::new(Recording::from_entry(entry));
    let origin = sound::recording(&entry.playlist, &entry.track);
    let sounding_provider = sound
        .and_then(|sound| sound.provider())
        .or_else(|| origin.as_ref().map(|reference| reference.provider));
    let (cached, outstanding) = runtime::database()
        .spawn({
            let store = store.clone();
            let entry = entry.clone();
            let recording = Arc::clone(&recording);
            let cancelled = Arc::clone(&cancelled);
            move || {
                let mut cached = Vec::new();
                let outstanding = prepare_requests(
                    &store,
                    &entry,
                    &recording,
                    origin,
                    manual_source,
                    &cancelled,
                    &mut cached,
                );
                (cached, outstanding)
            }
        })
        .await;
    let mut selection = Selection::default();
    for hit in cached {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        let versions = hit.for_delivery(store).await?;
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(versions) = versions {
            selection.consider(versions, sounding_provider, &mut emit);
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }

    let mut pending: Vec<_> = outstanding?
        .into_iter()
        .map(|(request, key)| {
            let recording = Arc::clone(&recording);
            let cancelled = Arc::clone(&cancelled);
            Box::pin(async move {
                let source = request.source();
                let result = refresh(store, request, key, recording, &cancelled, purpose).await;
                (source, result)
            })
        })
        .collect();
    let mut error = None;
    while !pending.is_empty() && !cancelled.load(Ordering::Relaxed) {
        let (source, result) = poll_fn(|cx| {
            for (index, future) in pending.iter_mut().enumerate() {
                if let Poll::Ready(result) = future.as_mut().poll(cx) {
                    drop(pending.swap_remove(index));
                    return Poll::Ready(result);
                }
            }
            Poll::Pending
        })
        .await;
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        match result {
            Ok(Some(lyrics)) => {
                selection.consider(Arc::unwrap_or_clone(lyrics), sounding_provider, &mut emit);
            }
            Ok(None) => {}
            Err(message) if error.as_ref().is_none_or(|(other, _)| source < *other) => {
                error = Some((source, message));
            }
            Err(_) => {}
        }
    }
    if !cancelled.load(Ordering::Relaxed)
        && selection.best.is_none()
        && let Some((_, message)) = error
    {
        return Err(message);
    }
    Ok(())
}

struct CachedLyrics {
    account: Option<Account>,
    versions: LyricsVersions,
}

impl CachedLyrics {
    async fn for_delivery(self, store: &Store) -> Result<Option<LyricsVersions>, String> {
        let Self { account, versions } = self;
        let Some(account) = account else {
            return Ok(Some(versions));
        };
        let store = store.clone();
        runtime::database()
            .spawn(move || {
                let current = store.lyrics_account_is_current(&account).map_err(display)?;
                Ok(current.then_some(versions))
            })
            .await
    }
}

fn prepare_requests(
    store: &Store,
    entry: &QueueEntry,
    recording: &Recording,
    origin: Option<ObjectRef>,
    manual_source: Option<Source>,
    cancelled: &AtomicBool,
    cached: &mut Vec<CachedLyrics>,
) -> Result<Vec<(Request, Option<String>)>, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let requests = requests(store, entry, origin, manual_source)?;
    let now = http_cache::now();
    store.purge_expired_lyrics(now).map_err(display)?;
    let mut outstanding = Vec::with_capacity(requests.len());
    'request: for request in requests {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let [key, original] = request.cache_keys(recording);
        for lookup in [key.as_deref(), original.as_deref()].into_iter().flatten() {
            if let Some(snapshot) = store
                .lyrics_snapshot(lookup, request.account(), now)
                .map_err(display)?
            {
                let fresh = snapshot.fresh && !snapshot.versions.needs_format_revalidation();
                cached.push(CachedLyrics {
                    account: request.account().cloned(),
                    versions: snapshot.versions,
                });
                if fresh {
                    continue 'request;
                }
                break;
            }
        }
        outstanding.push((request, key));
    }
    Ok(outstanding)
}

async fn refresh(
    store: &Store,
    request: Request,
    key: Option<String>,
    recording: Arc<Recording>,
    cancelled: &Arc<AtomicBool>,
    purpose: Purpose,
) -> Result<Option<Arc<LyricsVersions>>, String> {
    let foreground = purpose != Purpose::Upcoming;
    let retry = purpose == Purpose::Retry;
    if let Request::Local(path) = request {
        return refresh_local(path, cancelled, foreground, retry).await;
    }
    let pending_key = key.as_ref().map(|key| Key::Remote {
        directory: store.directory().to_owned(),
        account: request.account().cloned(),
        key: key.clone(),
    });
    let request = Arc::new(request);
    let work =
        |foreground| fetch_and_save(store, &request, &key, &recording, cancelled, foreground);
    let loaded = match pending_key {
        Some(key) => pending::read(key, cancelled, foreground, retry, work).await,
        None => work(Arc::new(AtomicBool::new(foreground)))
            .await
            .map(|loaded| loaded.text),
    };
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let loaded = if loaded.is_err() || request.account().is_some() {
        let store = store.clone();
        let cancelled = Arc::clone(cancelled);
        runtime::database()
            .spawn(move || {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                let loaded = match loaded {
                    Err(message) => request
                        .legacy_lyrics(&store, &recording, key.as_deref())?
                        .ok_or(message)
                        .map(Some)?,
                    Ok(loaded) => loaded,
                };
                if let Some(account) = request.account()
                    && !store.lyrics_account_is_current(account).map_err(display)?
                {
                    return Ok(None);
                }
                Ok::<_, String>(loaded)
            })
            .await?
    } else {
        loaded?
    };
    Ok(loaded.filter(|_| !cancelled.load(Ordering::Relaxed)))
}

async fn refresh_local(
    path: PathBuf,
    cancelled: &Arc<AtomicBool>,
    foreground: bool,
    retry: bool,
) -> Result<Option<Arc<LyricsVersions>>, String> {
    let (path, revision) = runtime::disk()
        .spawn(move || {
            let revision = local::revision(&path);
            (path, revision)
        })
        .await;
    pending::read(
        Key::Local(path.clone(), revision),
        cancelled,
        foreground,
        retry,
        |_| {
            let cancelled = Arc::clone(cancelled);
            runtime::disk().spawn(move || {
                let text = if cancelled.load(Ordering::Relaxed) {
                    None
                } else {
                    local::read(&path)
                        .filter(|versions| versions.preferred().usable())
                        .map(|mut versions| {
                            versions.preferred.prepare();
                            Arc::new(versions)
                        })
                };
                let retain_for = revision
                    .filter(|revision| local::revision(&path) == Some(*revision))
                    .map(|_| LOCAL_RETENTION)
                    .filter(|_| text.is_some());
                Ok(Loaded { text, retain_for })
            })
        },
    )
    .await
}

enum Refresh {
    Ready(Loaded),
    Fetch(Option<Credentials>),
}

fn prepare_refresh(
    store: &Store,
    request: &Request,
    key: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Refresh, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Refresh::Ready(Loaded::empty()));
    }
    if let Some(key) = key
        && let Some(snapshot) = store
            .lyrics_snapshot(key, request.account(), http_cache::now())
            .map_err(display)?
        && snapshot.fresh
        && !snapshot.versions.needs_format_revalidation()
    {
        return Ok(Refresh::Ready(Loaded {
            text: Some(Arc::new(snapshot.versions)),
            retain_for: None,
        }));
    }
    let credentials = if let Some(account) = request.account() {
        let credentials = store.credentials(account).map_err(display)?;
        let Some(credentials) = credentials.filter(native::supports) else {
            return Ok(Refresh::Ready(Loaded::empty()));
        };
        if !store.lyrics_account_is_current(account).map_err(display)? {
            return Ok(Refresh::Ready(Loaded::empty()));
        }
        Some(credentials)
    } else {
        None
    };
    Ok(Refresh::Fetch(credentials))
}

async fn fetch_and_save(
    store: &Store,
    request: &Arc<Request>,
    key: &Option<String>,
    recording: &Arc<Recording>,
    cancelled: &Arc<AtomicBool>,
    foreground: Arc<AtomicBool>,
) -> Result<Loaded, String> {
    let prepared = runtime::database()
        .spawn({
            let store = store.clone();
            let request = Arc::clone(request);
            let key = key.clone();
            let cancelled = Arc::clone(cancelled);
            move || prepare_refresh(&store, &request, key.as_deref(), &cancelled)
        })
        .await?;
    let credentials = match prepared {
        Refresh::Ready(loaded) => return Ok(loaded),
        Refresh::Fetch(credentials) => credentials,
    };
    let Some(slot) = NETWORK
        .acquire(request.source(), &foreground, cancelled)
        .await
    else {
        return Ok(Loaded::empty());
    };
    let priority = if foreground.load(Ordering::Relaxed) {
        Priority::Interactive
    } else {
        Priority::Background
    };
    let found = runtime::network()
        .spawn_with(priority, {
            let request = Arc::clone(request);
            let recording = Arc::clone(recording);
            let cancelled = Arc::clone(cancelled);
            move || {
                let _slot = slot;
                request.fetch_remote(credentials, &recording, &cancelled)
            }
        })
        .await?;
    let (mut versions, max_age) = match found {
        Lookup::Found(versions, max_age) if versions.preferred().usable() => (versions, max_age),
        Lookup::Missing(age) => {
            let retain_for = age
                .and_then(|age| u64::try_from(age).ok())
                .map(|seconds| Duration::from_secs(seconds).min(ABSENCE_RETENTION));
            return Ok(Loaded {
                text: None,
                retain_for,
            });
        }
        _ => return Ok(Loaded::empty()),
    };
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Loaded::empty());
    }
    versions.preferred.prepare();
    let available = if let Some((key, age)) = key.clone().zip(max_age) {
        let store = store.clone();
        let account = request.account().cloned();
        let cancelled = Arc::clone(cancelled);
        let (available, prepared) = runtime::database()
            .spawn(move || {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok((false, versions));
                }
                let available = store
                    .save_lyrics_snapshot(&key, account.as_ref(), http_cache::now(), age, &versions)
                    .map_err(display)?
                    != LyricsSnapshotSave::AccountChanged;
                Ok::<_, String>((available, versions))
            })
            .await?;
        versions = prepared;
        available
    } else {
        true
    };
    Ok(Loaded {
        text: available.then(|| Arc::new(versions)),
        retain_for: None,
    })
}

fn requests(
    store: &Store,
    entry: &QueueEntry,
    origin: Option<ObjectRef>,
    manual: Option<Source>,
) -> Result<Vec<Request>, String> {
    let wanted = |source| manual.is_none_or(|selected| selected == source);
    if manual == Some(Source::LrcRed) {
        return Ok(vec![Request::LrcRed]);
    }
    let mut requests = Vec::new();
    if wanted(Source::Local)
        && let Some(Media::File(path)) = &entry.track.media
    {
        requests.push(Request::Local(path.clone()));
    }
    if wanted(Source::Lrclib) {
        let youtube_title = origin
            .as_ref()
            .filter(|origin| origin.provider == ProviderId::YouTubeMusic)
            .and_then(|_| youtube_song_title(&entry.track.title, &entry.track.artist))
            .map(str::to_owned);
        requests.push(Request::Lrclib { youtube_title });
    }
    let Some(origin) = origin else {
        return Ok(requests);
    };
    if !NATIVE_SOURCES.into_iter().any(wanted) {
        return Ok(requests);
    }
    let region = region();
    let mut confirmed = cached_links(store, &region, &origin).map_err(display)?;
    confirmed.sort_by(|a, b| a.url.cmp(&b.url));
    for source in NATIVE_SOURCES.into_iter().filter(|source| wanted(*source)) {
        let provider = source.provider().expect("native lyrics provider");
        let same_provider = origin.provider == provider;
        let reference = if same_provider {
            Some(origin.clone())
        } else {
            confirmed_reference(store, &region, provider, &confirmed)?
        };
        let Some(reference) = reference else { continue };
        if source == Source::YouTubeMusic {
            let legacy_account = match entry.playlist.connected_source() {
                Some((ProviderId::YouTubeMusic, Some(profile))) => store
                    .account(ProviderId::YouTubeMusic, profile)
                    .map_err(display)?,
                _ => None,
            };
            requests.push(Request::PublicYouTube {
                id: reference.id,
                legacy_account,
            });
            continue;
        }
        let account = match entry.playlist.connected_source() {
            Some((playlist_provider, Some(profile))) if playlist_provider == provider => {
                store.account(provider, profile)
            }
            _ => store.preferred_account(provider),
        }
        .map_err(display)?;
        if let Some(account) = account {
            requests.push(Request::Native {
                source,
                reference,
                account,
            });
        }
    }
    Ok(requests)
}

fn confirmed_reference(
    store: &Store,
    region: &str,
    provider: ProviderId,
    links: &[crate::music::ConfirmedLink],
) -> Result<Option<ObjectRef>, String> {
    let mut references = Vec::new();
    for link in links {
        let Some(public) = links::public_link(&link.url) else {
            continue;
        };
        let valid = |item: &ObjectRef| item.kind == ObjectKind::Track && item.provider == provider;
        let reference = store
            .native_music_alias(region, &public)
            .map_err(display)?
            .filter(valid)
            .or_else(|| ObjectRef::from_url(&link.url).filter(valid));
        if let Some(reference) = reference
            && !references.contains(&reference)
        {
            references.push(reference);
        }
    }
    Ok((references.len() == 1).then(|| references.remove(0)))
}

type Rank = (Timing, bool, bool, Reverse<Source>);

#[derive(Default)]
struct Selection {
    best: Option<(Rank, LyricsVersions)>,
}

impl Selection {
    fn consider(
        &mut self,
        versions: LyricsVersions,
        sounding: Option<ProviderId>,
        emit: &mut impl FnMut(LyricsVersions),
    ) {
        let lyrics = versions.preferred();
        let source = lyrics.source;
        if versions.needs_format_revalidation()
            && self.best.as_ref().is_some_and(|(_, previous)| {
                previous.preferred().source == source && previous.alternate_plain().is_some()
            })
        {
            return;
        }
        let rank = (
            lyrics.timing(),
            sounding.is_some() && source.provider() == sounding,
            source == Source::Local,
            Reverse(source),
        );
        if self
            .best
            .as_ref()
            .is_none_or(|(old, previous)| rank >= *old && versions != *previous)
        {
            emit(versions.clone());
            self.best = Some((rank, versions));
        }
    }
}

fn display(error: crate::storage::StoreError) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::lyrics::{Lyrics, parse_lrc};
    use crate::playlist::{PlaylistKey, PlaylistTrack};

    #[test]
    fn temporary_yandex_format_failure_preserves_a_previous_pair() {
        let mut selection = Selection::default();
        let source = Source::YandexMusic;
        let timed = parse_lrc(source, "[00:01.00]The older synchronized line").unwrap();
        let plain = Lyrics::plain(source, "Second provided format");
        let pair = LyricsVersions::from_source(timed, Some(plain));
        let refreshed = parse_lrc(source, "[00:01.00]Temporary single format").unwrap();
        let mut emitted = Vec::new();
        let mut emit = |versions| emitted.push(versions);
        selection.consider(pair.clone(), Some(ProviderId::YandexMusic), &mut emit);
        selection.consider(refreshed.into(), Some(ProviderId::YandexMusic), &mut emit);
        assert_eq!(emitted, vec![pair]);
    }

    #[test]
    fn youtube_lyrics_cache_reads_old_hits_and_scopes_short_title_hits() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let provider = ProviderId::YouTubeMusic;
        let mut entry = QueueEntry {
            playlist: PlaylistKey::Source {
                provider,
                profile: None,
                id: "liked".into(),
            },
            playlist_revision: None,
            index: 0,
            recommendations: Vec::new(),
            track: PlaylistTrack {
                id: "abcdefghijk".into(),
                title: "Artist - Track".into(),
                artist: "Artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: None,
                artwork: None,
                added: None,
                duration: Some(150),
                media: Some(Media::Provider {
                    provider,
                    id: "abcdefghijk".into(),
                }),
            },
        };
        let recording = Recording::from_entry(&entry);
        let origin = sound::recording(&entry.playlist, &entry.track);
        let requests = requests(&store, &entry, origin, Some(Source::Lrclib)).unwrap();
        let [youtube, original] = requests[0].cache_keys(&recording);
        let youtube = youtube.unwrap();
        let original = original.unwrap();
        assert_ne!(youtube, original);
        let save = |key: &str, words| {
            let lyrics = Lyrics::plain(Source::Lrclib, words);
            assert_eq!(
                store
                    .save_lyrics_snapshot(
                        key,
                        None,
                        http_cache::now(),
                        600,
                        &LyricsVersions::from_source(lyrics, None),
                    )
                    .unwrap(),
                LyricsSnapshotSave::Stored
            );
        };
        let load_cached = |entry: &QueueEntry| {
            let mut result = None;
            load(
                &store,
                entry,
                None,
                Some(Source::Lrclib),
                &AtomicBool::new(false),
                |lyrics| result = Some(lyrics),
            )
            .unwrap();
            result.unwrap().preferred().lines[0].text.clone()
        };
        save(&original, "Literal search");
        assert_eq!(load_cached(&entry), "Literal search");
        save(&youtube, "Short title search");
        assert_eq!(load_cached(&entry), "Short title search");
        entry.track.media = None;
        entry.playlist = PlaylistKey::Local(1);
        assert_eq!(load_cached(&entry), "Literal search");
    }

    #[test]
    fn private_snapshot_prepared_before_rebind_is_discarded_at_delivery() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let peer = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
        let provider = ProviderId::YandexMusic;
        peer.execute(
            "INSERT INTO account VALUES (?1, 'profile', 'Fixture', ?2, 'old')",
            [
                provider.as_str(),
                r#"{"home":true,"profile_selection":false,"device_code":false}"#,
            ],
        )
        .unwrap();
        peer.execute(
            "INSERT INTO account_source VALUES (?1, 'profile')",
            [provider.as_str()],
        )
        .unwrap();

        let source = Source::YandexMusic;
        let entry = QueueEntry {
            playlist: PlaylistKey::Source {
                provider,
                profile: Some("profile".into()),
                id: "liked".into(),
            },
            playlist_revision: None,
            index: 0,
            recommendations: Vec::new(),
            track: PlaylistTrack {
                id: "1234".into(),
                title: "Synthetic track".into(),
                artist: "Synthetic artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: None,
                artwork: None,
                added: None,
                duration: Some(60),
                media: None,
            },
        };
        let account = store.account(provider, "profile").unwrap().unwrap();
        let versions = LyricsVersions::from_source(
            parse_lrc(source, "[00:01.00]Private fixture").unwrap(),
            None,
        );
        assert_eq!(
            store
                .save_lyrics_snapshot(
                    &native_key(source, "1234").unwrap(),
                    Some(&account),
                    http_cache::now(),
                    600,
                    &versions,
                )
                .unwrap(),
            LyricsSnapshotSave::Stored
        );

        let prepare = || {
            let mut cached = Vec::new();
            let outstanding = prepare_requests(
                &store,
                &entry,
                &Recording::from_entry(&entry),
                sound::recording(&entry.playlist, &entry.track),
                Some(source),
                &AtomicBool::new(false),
                &mut cached,
            )
            .unwrap();
            assert!(outstanding.is_empty());
            assert_eq!(cached.len(), 1);
            cached.pop().unwrap()
        };
        assert_eq!(
            runtime::wait(prepare().for_delivery(&store)).unwrap(),
            Some(versions)
        );
        let hit = prepare();
        peer.execute(
            "UPDATE account SET credential_ref='new' WHERE provider=?1 AND profile_id='profile'",
            [provider.as_str()],
        )
        .unwrap();
        assert!(runtime::wait(hit.for_delivery(&store)).unwrap().is_none());
    }

    #[test]
    fn word_timing_wins_and_native_breaks_equal_ties() {
        let mut selection = Selection::default();
        let mut reported = Vec::new();
        let mut emit = |versions: LyricsVersions| reported.push(versions.preferred().source);
        let sounding = Some(ProviderId::YandexMusic);
        selection.consider(
            parse_lrc(Source::Lrclib, "[00:02]Public").unwrap().into(),
            sounding,
            &mut emit,
        );
        selection.consider(
            parse_lrc(Source::YandexMusic, "[00:03]Native")
                .unwrap()
                .into(),
            sounding,
            &mut emit,
        );
        selection.consider(
            parse_lrc(Source::Local, "[00:03]<00:03>Words<00:04>")
                .unwrap()
                .into(),
            sounding,
            &mut emit,
        );
        selection.consider(
            parse_lrc(Source::YandexMusic, "[00:04]Native")
                .unwrap()
                .into(),
            sounding,
            &mut emit,
        );
        assert_eq!(
            reported,
            vec![Source::Lrclib, Source::YandexMusic, Source::Local]
        );
    }
}
