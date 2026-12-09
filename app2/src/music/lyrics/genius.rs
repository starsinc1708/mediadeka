use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    music::shared_reads::{SharedReads, check_cancelled},
    providers::{ErrorKind, ProviderError, genius as api},
    runtime,
    storage::{GeniusSession, GeniusSnapshot, GeniusSnapshotKind as Kind, Store},
};

use super::{Lyrics, Recording, Source};

pub(crate) use api::Annotation;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Credits {
    pub writers: Vec<String>,
    pub producers: Vec<String>,
}

#[derive(Clone, Eq, PartialEq)]
struct DetailScope {
    profile: PathBuf,
    epoch: i64,
    recording: String,
}

static DETAILS: SharedReads<DetailScope, Option<api::Details>> = SharedReads::new();

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(i64)]
pub(crate) enum Access {
    #[default]
    Link = 0,
    Read = 1,
    Save = 2,
}

#[derive(Clone, Debug)]
pub(crate) struct Song {
    pub url: Option<String>,
    pub title: String,
    pub artist: String,
    pub writers: Vec<String>,
    pub producers: Vec<String>,
    pub annotations: Vec<Annotation>,
    pub lyrics: Option<Lyrics>,
    pub access: Access,
    pub revoked: bool,
    pub issue: Option<String>,
    epoch: i64,
}

#[cfg(test)]
impl Song {
    pub(crate) fn is_current(&self, store: &Store) -> bool {
        store.genius_epoch_current(self.epoch).unwrap_or(false)
    }
}

pub(crate) fn set_access(store: &Store, song: &Song, access: Access) -> Result<(), String> {
    let url = song
        .url
        .as_deref()
        .and_then(api::song_url)
        .ok_or("Genius не вернул ссылку на песню.")?;
    store
        .set_genius_access(song.epoch, url.as_str(), access as i64)
        .map_err(|error| format!("Не удалось изменить разрешение Genius. {error}"))
}

#[cfg(test)]
pub(crate) fn connect(store: &Store, token: &str) -> Result<(), String> {
    runtime::wait(connect_async(store, token.to_owned()))
}

pub(crate) async fn connect_async(store: &Store, token: String) -> Result<(), String> {
    let token = runtime::network()
        .spawn(move || {
            api::validate_token(token.trim(), &AtomicBool::new(false))?;
            Ok::<_, String>(token)
        })
        .await?;
    let store = store.clone();
    runtime::database()
        .spawn(move || {
            store
                .set_genius_token(Some(token.trim()))
                .map_err(store_error)
        })
        .await
}

#[cfg(test)]
pub(crate) fn load(
    store: &Store,
    recording: &Recording,
    cancelled: &AtomicBool,
    publish_cached: impl FnMut(Song),
) -> Result<Option<Song>, String> {
    runtime::wait(load_async(
        store,
        recording,
        Arc::new(AtomicBool::new(cancelled.load(Ordering::Acquire))),
        publish_cached,
    ))
}

pub(crate) async fn load_async(
    store: &Store,
    recording: &Recording,
    cancelled: Arc<AtomicBool>,
    mut publish_cached: impl FnMut(Song),
) -> Result<Option<Song>, String> {
    let Some(request) = Request::open(store, recording, cancelled, "lyrics").await? else {
        return Ok(None);
    };
    let Some((cached, mut prepared)) = request
        .database(|request| {
            if !request.current() {
                return Ok(None);
            }
            request
                .store
                .prune_genius_snapshots()
                .map_err(store_error)?;
            let cached = request.snapshot::<api::Details>(Kind::Details)?;
            let prepared = cached
                .as_ref()
                .map(|details| request.prepare(&details.value))
                .transpose()?;
            Ok::<_, String>(request.current().then_some((cached, prepared)))
        })
        .await?
    else {
        return Ok(None);
    };
    if request.cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let fresh = cached.as_ref().is_some_and(|value| value.fresh);
    if let Some(cached) = &prepared {
        if fresh && !cached.need_annotations && !cached.need_lyrics {
            return Ok(Some(cached.song.clone()));
        }
        publish_cached(cached.song.clone());
    }
    let details = if let Some(details) = cached.filter(|value| value.fresh) {
        details.value
    } else {
        match request.fetch_details(recording).await {
            Ok(Some(fetched)) => {
                prepared = None;
                fetched
            }
            Ok(None) => return Ok(None),
            Err(error) if request.is_current().await => {
                let Some(mut cached) = prepared else {
                    return Err(error);
                };
                cached.song.issue = Some(error);
                return Ok(Some(cached.song));
            }
            Err(_) => return Ok(None),
        }
    };
    let Some(mut result) = (match prepared {
        Some(cached) => request.is_current().await.then_some(cached),
        None => {
            let details = details.clone();
            request
                .database(move |request| {
                    request
                        .current()
                        .then(|| request.prepare(&details))
                        .transpose()
                })
                .await?
        }
    }) else {
        return Ok(None);
    };
    if result.need_annotations && request.is_current().await {
        let id = details.id;
        let fetched = request
            .network(move |session, cancelled| api::annotations(&session.token, id, cancelled))
            .await;
        match fetched {
            Ok(fetched) => {
                let url = details.url.clone();
                let annotations = request
                    .database(move |request| {
                        if !request.current() {
                            return None;
                        }
                        request.save(Kind::Annotations, &url, &fetched.value, fetched.max_age);
                        Some(fetched.value)
                    })
                    .await;
                let Some(annotations) = annotations else {
                    return Ok(None);
                };
                result.song.annotations = annotations;
            }
            Err(error) => result.song.issue = Some(error),
        }
    }
    if result.need_lyrics && request.is_current().await {
        let url = details.url.clone();
        let fetched = request
            .network(move |_, cancelled| api::lyric_page(&url, cancelled))
            .await;
        match fetched {
            Ok(fetched) => {
                if let Some(text) = fetched.value {
                    let mut lyrics = Lyrics::plain(Source::Genius, &text);
                    lyrics.attribution = Some(details.url.clone());
                    if result.song.access == Access::Save {
                        let url = details.url;
                        let saved = request
                            .database(move |request| {
                                if !request.current() {
                                    return None;
                                }
                                request.save(Kind::Lyrics, &url, &lyrics, fetched.max_age);
                                Some(lyrics)
                            })
                            .await;
                        let Some(saved) = saved else { return Ok(None) };
                        lyrics = saved;
                    }
                    result.song.lyrics = Some(lyrics);
                } else {
                    result.song.issue = Some("Genius не вернул текст песни.".into());
                }
            }
            Err(error) => result.song.issue = Some(error),
        }
    }
    Ok(request.is_current().await.then_some(result.song))
}

#[cfg(all(test, windows, feature = "capture"))]
pub(crate) fn load_credits(
    store: &Store,
    recording: &Recording,
    cancelled: &AtomicBool,
) -> Result<Option<Credits>, String> {
    runtime::wait(load_credits_async(
        store,
        recording,
        Arc::new(AtomicBool::new(cancelled.load(Ordering::Acquire))),
        "page_metadata",
    ))
}

pub(crate) async fn load_credits_async(
    store: &Store,
    recording: &Recording,
    cancelled: Arc<AtomicBool>,
    cause: &'static str,
) -> Result<Option<Credits>, String> {
    let Some(request) = Request::open(store, recording, cancelled, cause).await? else {
        return Ok(None);
    };
    let cached = request
        .database(|request| request.snapshot::<api::Details>(Kind::Details))
        .await?;
    let details = if let Some(value) = cached.as_ref().filter(|value| value.fresh) {
        Some(value.value.clone())
    } else {
        match request.fetch_details(recording).await {
            Ok(details) => details,
            Err(error) if request.is_current().await => Some(cached.ok_or(error)?.value),
            Err(_) => return Ok(None),
        }
    };
    if !request.is_current().await {
        return Ok(None);
    }
    Ok(details.map(|details| Credits {
        writers: details.writers,
        producers: details.producers,
    }))
}

struct Prepared {
    song: Song,
    need_annotations: bool,
    need_lyrics: bool,
}

#[derive(Clone)]
struct Request {
    cause: &'static str,
    store: Store,
    session: Arc<GeniusSession>,
    key: String,
    cancelled: Arc<AtomicBool>,
}

impl Request {
    async fn open(
        store: &Store,
        recording: &Recording,
        cancelled: Arc<AtomicBool>,
        cause: &'static str,
    ) -> Result<Option<Self>, String> {
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let key = serde_json::to_string(recording).map_err(|error| error.to_string())?;
        let store = store.clone();
        runtime::database()
            .spawn(move || {
                if cancelled.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let Some(session) = store.genius_session().map_err(store_error)? else {
                    return Ok(None);
                };
                Ok(Some(Self {
                    cause,
                    store,
                    session: Arc::new(session),
                    key,
                    cancelled,
                }))
            })
            .await
    }

    fn database<T: Send + 'static>(
        &self,
        work: impl FnOnce(Self) -> T + Send + 'static,
    ) -> impl Future<Output = T> + Send + 'static {
        let request = self.clone();
        runtime::database().spawn(move || work(request))
    }

    fn network<T: Send + 'static>(
        &self,
        work: impl FnOnce(&GeniusSession, &AtomicBool) -> T + Send + 'static,
    ) -> impl Future<Output = T> + Send + 'static {
        let session = Arc::clone(&self.session);
        let cancelled = Arc::clone(&self.cancelled);
        let cause = self.cause;
        runtime::network().spawn(move || {
            let _cause = crate::telemetry::diagnostics::reason(cause);
            work(&session, &cancelled)
        })
    }

    async fn fetch_details(&self, recording: &Recording) -> Result<Option<api::Details>, String> {
        let scope = DetailScope {
            profile: self.store.directory().to_owned(),
            epoch: self.session.epoch,
            recording: self.key.clone(),
        };
        let unavailable = |message| ProviderError {
            kind: ErrorKind::Unavailable,
            message,
        };
        DETAILS
            .read_async(&scope, &self.cancelled, || async {
                let cached = self
                    .database(|request| {
                        request
                            .current()
                            .then(|| request.snapshot::<api::Details>(Kind::Details))
                            .transpose()
                    })
                    .await
                    .map_err(unavailable)?;
                let Some(cached) = cached else {
                    return Ok(None);
                };
                if let Some(cached) = cached.filter(|cached| cached.fresh) {
                    return Ok(Some(cached.value));
                }
                let recording = recording.clone();
                let details = self
                    .network(move |session, cancelled| {
                        api::details(&session.token, &recording, cancelled)
                    })
                    .await;
                check_cancelled(&self.cancelled)?;
                self.database(move |request| {
                    if !request.current() {
                        return Ok(None);
                    }
                    Ok(details.map_err(unavailable)?.map(|fetched| {
                        request.save(
                            Kind::Details,
                            &fetched.value.url,
                            &fetched.value,
                            fetched.max_age,
                        );
                        fetched.value
                    }))
                })
                .await
            })
            .await
            .map_err(|error| error.message)
    }

    async fn is_current(&self) -> bool {
        self.database(|request| request.current()).await && !self.cancelled.load(Ordering::Acquire)
    }

    fn current(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
            && self
                .store
                .genius_epoch_current(self.session.epoch)
                .unwrap_or(false)
    }

    fn snapshot<T: serde::de::DeserializeOwned>(
        &self,
        kind: Kind,
    ) -> Result<Option<GeniusSnapshot<T>>, String> {
        self.store
            .genius_snapshot(self.session.epoch, &self.key, kind)
            .map_err(store_error)
    }

    fn save(&self, kind: Kind, url: &str, value: &impl serde::Serialize, max_age: Option<i64>) {
        if let Err(error) = self.store.save_genius_snapshot(
            self.session.epoch,
            &self.key,
            kind,
            url,
            value,
            max_age,
        ) {
            eprintln!("Не удалось сохранить снимок Genius: {error}");
        }
    }

    fn prepare(&self, details: &api::Details) -> Result<Prepared, String> {
        let grant = self
            .store
            .genius_access(self.session.epoch, &details.url)
            .map_err(store_error)?;
        let access = match grant {
            Some(1) => Access::Read,
            Some(2) => Access::Save,
            _ => Access::Link,
        };
        let revoked = grant == Some(Access::Link as i64);
        let annotations = if revoked {
            None
        } else {
            self.snapshot::<Vec<Annotation>>(Kind::Annotations)?
                .filter(|value| value.url == details.url)
        };
        let lyrics = if access == Access::Save {
            self.snapshot::<Lyrics>(Kind::Lyrics)?
                .filter(|value| value.url == details.url)
        } else {
            None
        };
        let need_annotations = !revoked && !annotations.as_ref().is_some_and(|value| value.fresh);
        let need_lyrics =
            access != Access::Link && !lyrics.as_ref().is_some_and(|value| value.fresh);
        Ok(Prepared {
            need_annotations,
            need_lyrics,
            song: Song {
                url: Some(details.url.clone()),
                title: details.title.clone(),
                artist: details.artist.clone(),
                writers: details.writers.clone(),
                producers: details.producers.clone(),
                annotations: annotations.map(|value| value.value).unwrap_or_default(),
                lyrics: lyrics.map(|value| value.value),
                access,
                revoked,
                issue: None,
                epoch: self.session.epoch,
            },
        })
    }
}

fn store_error(error: crate::storage::StoreError) -> String {
    format!("Не удалось открыть данные Genius. {error}")
}
