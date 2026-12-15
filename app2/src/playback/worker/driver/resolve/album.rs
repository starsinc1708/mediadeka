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
        AudioQuality, PlaybackMode, QueueEntry, SoundSource, SourcePriority,
        mpv::{Event, Mpv},
        soloist::Preparation,
    },
    playlist::PlaylistKey,
    providers::ProviderId,
    storage::{Account, Store},
};

use super::{
    Candidate, Decision, Failure, Input, Message, Resolve, Resolved, Route, cached_selection,
    download, metadata_account, provider_mode, provider_route,
};

const COMPARISON_WINDOW: Duration = Duration::from_secs(3);
const PREFERRED_SOURCE_WINDOW: Duration = Duration::from_secs(12);
const STREAM_PROBE_WINDOW: Duration = Duration::from_secs(1);
const CANCEL_POLL: Duration = Duration::from_millis(40);
const LOCAL_PROBE_LIMIT: usize = 8;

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
    let candidates = sources(store, &request.entry, &mut decision);
    let prefetched = request.prefetched.as_ref().and_then(super::Ticket::ready);
    let jobs = source_jobs(store, candidates, &mut decision, prefetched.as_ref());
    let competition = run_jobs(
        store,
        &request.entry,
        &mut decision,
        initial,
        jobs,
        None,
        download_started,
    )?;
    let Some(route) = competition.route(store, &decision) else {
        return provider_route(request, decision, Ok(store.clone()), prefetched);
    };
    Ok(route)
}

fn source_jobs(
    store: &Store,
    candidates: impl IntoIterator<Item = (Candidate, &'static str)>,
    decision: &mut Decision<'_>,
    prefetched: Option<&Resolved>,
) -> Vec<Job> {
    let mut jobs = Vec::new();
    let mut directory = None;
    for (source, evidence) in candidates {
        jobs.extend(original_job(store, decision, &mut directory, &source));
        if !decision.rejected(&source) {
            let prepared = prefetched
                .filter(|ready| ready.candidate == source)
                .cloned();
            jobs.push(Job::Stream {
                source,
                evidence,
                prepared: prepared.map(Box::new),
                account: decision.preferred_account.cloned().map(Box::new),
            });
        }
    }
    jobs
}

fn original_job(
    store: &Store,
    decision: &mut Decision<'_>,
    directory: &mut Option<Result<PathBuf, String>>,
    source: &Candidate,
) -> Option<Job> {
    let Candidate::Provider {
        provider,
        profile,
        id,
    } = source
    else {
        return None;
    };
    if !provider.capabilities().original_download {
        return None;
    }
    let candidate = Candidate::AlbumDownload {
        provider: *provider,
        profile: profile.clone(),
        id: id.clone(),
    };
    if decision.rejected(&candidate) || decision.rejected(&Candidate::Download(*provider)) {
        return None;
    }
    let result = store
        .sound_download_enabled(*provider)
        .map_err(|error| error.to_string());
    match result {
        Ok(true) => match directory.get_or_insert_with(|| {
            store
                .sound_partial_directory()
                .map_err(|error| error.to_string())
        }) {
            Ok(directory) => Some(Job::Original {
                provider: *provider,
                source: source.clone(),
                candidate,
                directory: directory.clone(),
                account: decision.preferred_account.cloned().map(Box::new),
            }),
            Err(error) => {
                decision.note(format!("Загрузка оригинала: {error}"));
                None
            }
        },
        Ok(false) => None,
        Err(error) => {
            decision.note(format!("Загрузка оригинала: {error}"));
            None
        }
    }
}

fn run_jobs(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
    initial: Vec<Resolved>,
    jobs: Vec<Job>,
    no_source_deadline: Option<Duration>,
    download_started: impl FnOnce(),
) -> Result<Competition, Failure> {
    let store_for_jobs = store.clone();
    let entry_for_jobs = entry.clone();
    let originals: Vec<_> = jobs
        .iter()
        .filter_map(|job| match job {
            Job::Original {
                source, candidate, ..
            } => Some((source.clone(), candidate.clone())),
            Job::Stream { .. } | Job::Probe(_) => None,
        })
        .collect();
    if !originals.is_empty() {
        download_started();
    }
    let mut competition = compete(
        initial,
        jobs,
        decision.cancelled,
        COMPARISON_WINDOW,
        no_source_deadline,
        decision.priority,
        move |job, stop| job.run(&store_for_jobs, &entry_for_jobs, stop),
    );
    decision.check_cancelled()?;
    if no_source_deadline.is_some() {
        for (source, original) in originals {
            decision.downloads.retain(|candidate| candidate != &source);
            decision.tried.push(original);
        }
    }
    for problem in competition.problems.drain(..) {
        decision.setup_failure |= problem.setup_failure;
        if let Some(candidate) = problem.attempted {
            decision.tried.push(candidate);
        }
        decision.note(problem.reason);
    }
    Ok(competition)
}

pub(super) fn sources(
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
            None if provider == ProviderId::OpenSubsonic => Ok(None),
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
        if provider == ProviderId::OpenSubsonic {
            return sources;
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

pub(super) fn ranked_original(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
    download_started: impl FnOnce(),
) -> Result<Option<Route>, Failure> {
    let mut directory = None;
    let jobs: Vec<_> = std::mem::take(&mut decision.downloads)
        .iter()
        .filter_map(|source| original_job(store, decision, &mut directory, source))
        .collect();
    if jobs.is_empty() {
        return Ok(None);
    }
    let competition = run_jobs(
        store,
        entry,
        decision,
        Vec::new(),
        jobs,
        Some(PREFERRED_SOURCE_WINDOW),
        download_started,
    )?;
    Ok(competition.route(store, decision))
}

pub(super) fn compare_sources(
    store: &Store,
    entry: &QueueEntry,
    decision: &mut Decision<'_>,
    prefetched: Option<&Resolved>,
    download_started: impl FnOnce(),
) -> Result<Option<Route>, Failure> {
    let priority = decision.priority;
    let preferred = decision.preferred_account;
    let candidates = sources(store, entry, decision)
        .into_iter()
        .filter(|(candidate, _)| {
            let Candidate::Provider {
                provider, profile, ..
            } = candidate
            else {
                return false;
            };
            match priority {
                SourcePriority::PreferInternal => {
                    provider_mode(*provider) == PlaybackMode::Internal
                }
                SourcePriority::PreferProvider(provider_id) => {
                    *provider == provider_id
                        && preferred.is_none_or(|account| account.profile.id == *profile)
                }
                SourcePriority::PreferQuality => true,
                _ => false,
            }
        });
    let mut jobs = source_jobs(store, candidates, decision, prefetched);
    let mut initial = Vec::new();
    if priority == SourcePriority::PreferQuality {
        initial = decision
            .matching_selections(store, entry, LOCAL_PROBE_LIMIT)
            .collect();
        initial.extend(decision.link(entry, Some(store)));
        jobs.extend(
            initial
                .iter()
                .map(|selection| Job::Probe(Box::new(selection.clone()))),
        );
    }
    if matches!(
        priority,
        SourcePriority::PreferQuality | SourcePriority::PreferProvider(_)
    ) {
        initial.extend(cached_selection(store, entry, decision).filter(
            |selection| match priority {
                SourcePriority::PreferProvider(provider) => {
                    selection.account.as_ref().is_some_and(|account| {
                        account.provider == provider
                            && preferred.is_none_or(|preferred| preferred.same_binding(account))
                    })
                }
                _ => true,
            },
        ));
    }
    let competition = run_jobs(
        store,
        entry,
        decision,
        initial,
        jobs,
        Some(PREFERRED_SOURCE_WINDOW),
        download_started,
    )?;
    if let Some(preferred) = preferred
        && !store.account_binding_is_current(preferred).unwrap_or(false)
    {
        return Ok(None);
    }
    Ok(competition.route(store, decision))
}

enum Job {
    Probe(Box<Resolved>),
    Stream {
        source: Candidate,
        evidence: &'static str,
        prepared: Option<Box<Resolved>>,
        account: Option<Box<Account>>,
    },
    Original {
        provider: ProviderId,
        source: Candidate,
        candidate: Candidate,
        directory: PathBuf,
        account: Option<Box<Account>>,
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
            Self::Probe(selection) => selection.candidate.clone(),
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
            Self::Probe(mut selection) => {
                inspect_stream_quality(&mut selection, stop);
                Ok(Ready {
                    selection: *selection,
                    cache: None,
                })
            }
            Self::Stream {
                source,
                evidence,
                prepared,
                account,
            } => {
                let mut prepared = prepared.map(|resolved| *resolved);
                let mut decision = Decision::new(stop, &[], false, Preparation::Playback);
                decision.explicit_account = account.as_deref();
                match decision.direct(store, entry, source, evidence, &mut prepared) {
                    Ok(Some(mut selection)) => {
                        inspect_stream_quality(&mut selection, stop);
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
                account,
            } => {
                let metadata_account = metadata_account(entry, Some(store));
                let original = download::fetch_verified(
                    store,
                    &directory,
                    &source,
                    entry.track.duration,
                    stop,
                    |store, provider, profile, id, cancelled| {
                        if let Some(account) = account.as_deref() {
                            super::download::original_for_binding(
                                store, account, provider, profile, id, cancelled,
                            )
                        } else {
                            super::download::original_for_connection(
                                store, provider, profile, id, cancelled,
                            )
                        }
                    },
                )
                .map_err(|error| Problem::media(format!("{}: {error}", provider.display_name())))?;
                let selection = original
                    .selection(
                        provider,
                        candidate,
                        "Проверенный оригинал записи",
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

fn inspect_stream_quality(selection: &mut Resolved, stop: &AtomicBool) {
    if let Input::Mpv { url, headers } = &selection.input
        && let Some(quality) = stream_quality(url, headers, stop)
    {
        selection.quality = Some(quality);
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
    let mpv = Mpv::open_stream_probe(std::path::Path::new(url).is_absolute()).ok()?;
    let id = mpv.enqueue_with_headers(url, 0., headers).ok()?;
    while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
        match mpv.wait_event(0.025) {
            Some(Event::Loaded | Event::AudioChanged | Event::Restarted) => {
                if let Some(quality) = mpv.source_quality() {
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
    priority: SourcePriority,
    best: Option<(usize, Resolved)>,
    cache: Option<download::Verified>,
    problems: Vec<Problem>,
}

impl Competition {
    fn route(self, store: &Store, decision: &Decision<'_>) -> Option<Route> {
        let (_, selection) = self.best?;
        Some(Route::AlbumReady(
            Box::new(decision.accept(selection)),
            self.cache.map(|file| Box::new((store.clone(), file))),
        ))
    }

    fn ready(&mut self, order: usize, ready: Ready) {
        if self.best.as_ref().is_none_or(|(before, best)| {
            (
                rank(&ready.selection, self.priority),
                std::cmp::Reverse(order),
            ) > (rank(best, self.priority), std::cmp::Reverse(*before))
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

fn rank(source: &Resolved, priority: SourcePriority) -> (bool, Option<(bool, u32, u32)>, bool) {
    let preferred =
        priority == SourcePriority::PreferInternal && source.source != SoundSource::Soloist;
    let verified = matches!(
        source.source,
        SoundSource::Cached | SoundSource::Download(_)
    );
    (
        preferred,
        source.quality.as_ref().map(|quality| quality.rank()),
        verified,
    )
}

fn compete<T: Send + 'static>(
    initial: Vec<Resolved>,
    jobs: Vec<T>,
    cancelled: &AtomicBool,
    window: Duration,
    no_source_deadline: Option<Duration>,
    priority: SourcePriority,
    run: impl Fn(T, &AtomicBool) -> Result<Ready, Problem> + Send + Sync + 'static,
) -> Competition {
    let started = Instant::now();
    let deadline = started + window;
    let no_source_deadline = no_source_deadline.map(|window| started + window);
    let mut competition = Competition {
        priority,
        ..Competition::default()
    };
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
                .push(Problem::media("Не удалось проверить источник звука."));
        }
    }
    drop(send);
    while !cancelled.load(Ordering::Acquire) {
        let until = if competition.best.is_some() {
            Some(deadline)
        } else {
            no_source_deadline
        };
        let wait = until.map_or(CANCEL_POLL, |until| {
            until
                .saturating_duration_since(Instant::now())
                .min(CANCEL_POLL)
        });
        if wait.is_zero() {
            for (order, completed, result) in receive.try_iter() {
                if until.is_some_and(|until| completed <= until)
                    && let Ok(ready) = result
                {
                    competition.ready(order, ready);
                }
            }
            break;
        }
        match receive.recv_timeout(wait) {
            Ok((order, completed, Ok(ready))) => {
                if until.is_none_or(|until| completed <= until) {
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
