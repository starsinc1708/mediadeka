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

use crate::{
    music::sound::{self, AlternateStream},
    playback::{
        AudioQuality, QueueEntry, SoundSource,
        mpv::{Event, Mpv},
        soloist::Preparation,
    },
    playlist::PlaylistKey,
    providers::{self, ProviderId},
    storage::Store,
};

use super::{
    Candidate, Decision, Failure, Input, Message, Resolve, Resolved, Route, cached_selection,
    download, metadata_account, provider_route,
};

const COMPARISON_WINDOW: Duration = Duration::from_secs(3);
const STREAM_PROBE_WINDOW: Duration = Duration::from_secs(1);
const CANCEL_POLL: Duration = Duration::from_millis(40);

#[cfg(test)]
mod tests;

pub(super) fn is_entry(entry: &QueueEntry) -> bool {
    matches!(
        &entry.playlist,
        PlaylistKey::Source { id, .. }
            if crate::model::parse_scoped_key(id)
                .is_some_and(|(kind, _)| kind == crate::model::ObjectKind::Album)
    )
}

pub(super) fn resolve(
    store: &Store,
    request: &Resolve,
    mut decision: Decision<'_>,
    download_started: impl FnOnce(),
) -> Result<Route, Failure> {
    let initial = [
        cached_selection(store, &request.entry, &mut decision),
        decision.link(&request.entry, Some(store)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let entry = &request.entry;
    let sources = sources(store, entry, &mut decision);
    let prefetched = request.prefetched.as_ref().and_then(super::Ticket::ready);
    let mut jobs = Vec::new();
    let mut directory = None;
    for (source, evidence) in sources {
        let Candidate::Provider {
            provider,
            profile,
            id,
        } = &source
        else {
            unreachable!("album sources require a provider");
        };
        let original = Candidate::AlbumDownload {
            provider: *provider,
            profile: profile.clone(),
            id: id.clone(),
        };
        if providers::downloads::PROVIDERS.contains(provider)
            && !decision.rejected(&original)
            && !decision.rejected(&Candidate::Download(*provider))
        {
            match store.sound_download_enabled(*provider) {
                Ok(true) => {
                    match directory.get_or_insert_with(|| {
                        store
                            .sound_partial_directory()
                            .map_err(|error| error.to_string())
                    }) {
                        Ok(path) => jobs.push(Job::Original {
                            provider: *provider,
                            source: source.clone(),
                            candidate: original,
                            directory: path.clone(),
                        }),
                        Err(error) => decision.note(format!("Загрузка оригинала: {error}")),
                    }
                }
                Ok(false) => {}
                Err(error) => decision.note(format!("Загрузка оригинала: {error}")),
            }
        }
        if !decision.rejected(&source) {
            let prepared = prefetched
                .as_ref()
                .filter(|ready| ready.candidate == source)
                .cloned();
            jobs.push(Job::Stream {
                source,
                evidence,
                prepared: prepared.map(Box::new),
            });
        }
    }
    let store_for_jobs = store.clone();
    let entry_for_jobs = entry.clone();
    if jobs.iter().any(|job| matches!(job, Job::Original { .. })) {
        download_started();
    }
    let competition = compete(
        initial,
        jobs,
        &request.cancelled,
        COMPARISON_WINDOW,
        move |job, stop| job.run(&store_for_jobs, &entry_for_jobs, stop),
    );
    decision.check_cancelled()?;
    for problem in competition.problems {
        decision.setup_failure |= problem.setup_failure;
        if let Some(candidate) = problem.attempted {
            decision.tried.push(candidate);
        }
        decision.note(problem.reason);
    }
    let Some((_, selection)) = competition.best else {
        return provider_route(request, decision, Ok(store.clone()), prefetched);
    };
    Ok(Route::AlbumReady(
        Box::new(decision.accept(selection)),
        competition.cache.map(|file| (store.clone(), file)),
    ))
}

fn sources(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
) -> Vec<(Candidate, &'static str)> {
    let mut sources = Vec::new();
    if let Some(recording) = sound::recording(&entry.playlist, &entry.track) {
        let provider = recording.provider;
        let profile = entry
            .playlist
            .connected_source()
            .filter(|(source, _)| *source == provider)
            .and_then(|(_, profile)| profile);
        let account = match profile {
            Some(profile) => store.account(provider, profile),
            None => store.preferred_account(provider),
        };
        match account {
            Ok(Some(account)) => sources.push((
                Candidate::Provider {
                    provider,
                    profile: account.profile.id,
                    id: recording.id,
                },
                "Полный поток исходной площадки",
            )),
            Ok(None) => decision.note(format!("{}: профиль не подключён", provider.display_name())),
            Err(error) => decision.note(format!("{}: {error}", provider.display_name())),
        }
    }
    let confirmed = [
        sound::album_streams(store, &entry.playlist, &entry.track, entry.index),
        sound::confirmed_streams(store, &entry.playlist, &entry.track),
    ];
    for group in confirmed {
        match group {
            Ok(group) => {
                for AlternateStream {
                    provider,
                    profile,
                    id,
                    evidence,
                } in group
                {
                    let candidate = Candidate::Provider {
                        provider,
                        profile,
                        id,
                    };
                    if !sources.iter().any(|(source, _)| *source == candidate) {
                        sources.push((candidate, evidence));
                    }
                }
            }
            Err(error) => decision.note(error),
        }
    }
    sources
}

enum Job {
    Stream {
        source: Candidate,
        evidence: &'static str,
        prepared: Option<Box<Resolved>>,
    },
    Original {
        provider: ProviderId,
        source: Candidate,
        candidate: Candidate,
        directory: PathBuf,
    },
}

struct Ready {
    selection: Resolved,
    cache: Option<download::Verified>,
}

struct Problem {
    reason: String,
    setup_failure: bool,
    attempted: Option<Candidate>,
}

impl Problem {
    fn media(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            setup_failure: false,
            attempted: None,
        }
    }
}

impl Job {
    fn run(self, store: &Store, entry: &QueueEntry, stop: &AtomicBool) -> Result<Ready, Problem> {
        let attempted = match &self {
            Self::Stream { source, .. } => source.clone(),
            Self::Original { candidate, .. } => candidate.clone(),
        };
        self.open(store, entry, stop).map_err(|mut problem| {
            problem.attempted = Some(attempted);
            problem
        })
    }

    fn open(self, store: &Store, entry: &QueueEntry, stop: &AtomicBool) -> Result<Ready, Problem> {
        match self {
            Self::Stream {
                source,
                evidence,
                prepared,
            } => {
                let mut prepared = prepared.map(|resolved| *resolved);
                let mut decision = Decision::new(stop, &[], false, Preparation::Playback);
                match decision.direct(store, entry, source, evidence, &mut prepared) {
                    Ok(Some(mut selection)) => {
                        if let Input::Mpv { url, headers } = &selection.input
                            && let Some(quality) = stream_quality(url, headers, stop)
                        {
                            selection.quality = Some(quality);
                        }
                        Ok(Ready {
                            selection,
                            cache: None,
                        })
                    }
                    Ok(None) => Err(Problem {
                        reason: decision.notes.join(" · "),
                        setup_failure: decision.setup_failure,
                        attempted: None,
                    }),
                    Err(error) => Err(Problem::media(error.into_message())),
                }
            }
            Self::Original {
                provider,
                source,
                candidate,
                directory,
            } => {
                let metadata_account = metadata_account(entry, Some(store));
                let original = download::fetch_verified(
                    store,
                    &directory,
                    &source,
                    entry.track.duration,
                    stop,
                    super::download::original_for_connection,
                )
                .map_err(|error| Problem::media(format!("{}: {error}", provider.display_name())))?;
                let selection = original
                    .selection(
                        provider,
                        candidate,
                        "Проверенный оригинал альбома",
                        metadata_account,
                    )
                    .ok_or_else(|| Problem::media("Путь проверенного оригинала недоступен."))?;
                Ok(Ready {
                    selection,
                    cache: Some(original),
                })
            }
        }
    }
}

fn stream_quality(
    url: &str,
    headers: &[(String, String)],
    stop: &AtomicBool,
) -> Option<AudioQuality> {
    if stop.load(Ordering::Acquire) {
        return None;
    }
    let deadline = Instant::now() + STREAM_PROBE_WINDOW;
    let mpv = Mpv::open_stream_probe().ok()?;
    let id = mpv.enqueue_with_headers(url, 0., headers).ok()?;
    while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
        match mpv.wait_event(0.025) {
            Some(Event::Loaded | Event::AudioChanged | Event::Restarted) => {
                if let Some(quality) = mpv.audio_quality() {
                    return Some(quality);
                }
            }
            Some(Event::End { id: finished, .. }) if finished == id => break,
            Some(Event::DecodeError | Event::Overflow | Event::UnexpectedStop) => break,
            _ => {}
        }
    }
    None
}

#[derive(Default)]
struct Competition {
    best: Option<(usize, Resolved)>,
    cache: Option<download::Verified>,
    problems: Vec<Problem>,
}

impl Competition {
    fn ready(&mut self, order: usize, ready: Ready) {
        if self.best.as_ref().is_none_or(|(before, best)| {
            (rank(&ready.selection), std::cmp::Reverse(order))
                > (rank(best), std::cmp::Reverse(*before))
        }) {
            self.best = Some((order, ready.selection));
        }
        if let Some(file) = ready.cache
            && self
                .cache
                .as_ref()
                .is_none_or(|best| file.quality.rank() > best.quality.rank())
        {
            self.cache = Some(file);
        }
    }
}

fn rank(source: &Resolved) -> (Option<(bool, u32, u32)>, bool) {
    let verified = matches!(
        source.source,
        SoundSource::Cached | SoundSource::Download(_)
    );
    (
        source.quality.as_ref().map(|quality| quality.rank()),
        verified,
    )
}

fn compete<T: Send + 'static>(
    initial: Vec<Resolved>,
    jobs: Vec<T>,
    cancelled: &AtomicBool,
    window: Duration,
    run: impl Fn(T, &AtomicBool) -> Result<Ready, Problem> + Send + Sync + 'static,
) -> Competition {
    let deadline = Instant::now() + window;
    let mut competition = Competition::default();
    let initial_count = initial.len();
    for (order, selection) in initial.into_iter().enumerate() {
        competition.ready(
            order,
            Ready {
                selection,
                cache: None,
            },
        );
    }
    let (send, receive) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let run = Arc::new(run);
    for (index, job) in jobs.into_iter().enumerate() {
        if cancelled.load(Ordering::Acquire) {
            break;
        }
        let send = send.clone();
        let stop = Arc::clone(&stop);
        let run = Arc::clone(&run);
        if thread::Builder::new()
            .name("mediadeka-album-audio".into())
            .spawn(move || {
                let result = run(job, &stop);
                let _ = send.send((initial_count + index, Instant::now(), result));
            })
            .is_err()
        {
            competition
                .problems
                .push(Problem::media("Не удалось проверить источник альбома."));
        }
    }
    drop(send);
    while !cancelled.load(Ordering::Acquire) {
        // Without a usable source, keep waiting through the transports' normal deadlines.
        // After a source is ready, completion time controls eligibility for comparison.
        let wait = if competition.best.is_some() {
            deadline
                .saturating_duration_since(Instant::now())
                .min(CANCEL_POLL)
        } else {
            CANCEL_POLL
        };
        if wait.is_zero() {
            for (order, completed, result) in receive.try_iter() {
                if completed <= deadline
                    && let Ok(ready) = result
                {
                    competition.ready(order, ready);
                }
            }
            break;
        }
        match receive.recv_timeout(wait) {
            Ok((order, completed, Ok(ready))) => {
                if completed <= deadline || competition.best.is_none() {
                    competition.ready(order, ready);
                }
            }
            Ok((_, _, Err(error))) => competition.problems.push(error),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    stop.store(true, Ordering::Release);
    competition
}

pub(super) fn publish(
    store: Store,
    entry: QueueEntry,
    cancelled: Arc<AtomicBool>,
    file: download::Verified,
    sender: mpsc::Sender<Message>,
) {
    let result = thread::Builder::new()
        .name("mediadeka-album-audio-cache".into())
        .spawn(move || {
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            match file.publish(&store, &entry) {
                Ok(true) => {
                    let _ = sender.send(Message::CacheChanged);
                }
                Ok(false) => {}
                Err(error) => eprintln!("Не удалось сохранить проверенный оригинал: {error}"),
            }
        });
    if result.is_err() {
        eprintln!("Не удалось запустить сохранение оригинала альбома.");
    }
}
