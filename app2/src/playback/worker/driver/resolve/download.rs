#[cfg(test)]
mod tests;
mod transfer;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use async_channel::Sender;

use crate::{
    playback::{AudioQuality, QueueEntry, SoundSource, quality::validate},
    providers::{ProviderId, downloads},
    storage::{Account, AudioStaging, Store, StoreError},
};

use crate::playback::SourceFallback;

use super::{
    Candidate, Failure, Input, Message, PreparedFileGuard, Resolved, bound_credentials,
    local_original, metadata_account,
};

const IMPROVEMENT_WINDOW: Duration = Duration::from_secs(12);
const CANCEL_INTERVAL: Duration = Duration::from_millis(80);

pub(super) struct Plan {
    pub store: Store,
    pub entry: QueueEntry,
    pub generation: u64,
    pub cancelled: Arc<AtomicBool>,
    pub candidates: Vec<Candidate>,
    pub notes: Vec<String>,
    pub setup_failure: bool,
    pub explicit_account: Option<Account>,
    pub fallback: Option<SourceFallback>,
}

pub(super) struct Downloader(Sender<Plan>);

type Original = (downloads::DownloadCandidate, Option<Account>);

pub(super) fn original_for_connection(
    store: &Store,
    provider: ProviderId,
    profile: &str,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<Original, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Действие отменено.".into());
    }
    let account = store
        .account(provider, profile)
        .map_err(|error| error.to_string())?
        .ok_or("Профиль отключён.")?;
    original_for_binding(store, &account, provider, profile, id, cancelled)
}

pub(super) fn original_for_binding(
    store: &Store,
    account: &Account,
    provider: ProviderId,
    profile: &str,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<Original, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Действие отменено.".into());
    }
    if account.provider != provider || account.profile.id != profile {
        return Err(crate::tr!("playback.source-binding-changed").into());
    }
    let credentials = bound_credentials(store, account)?;
    let original = downloads::original(&credentials, profile, id, cancelled)?;
    if !store
        .account_binding_is_current(account)
        .map_err(|error| error.to_string())?
    {
        return Err(crate::tr!("playback.source-binding-changed").into());
    }
    Ok((original, Some(account.clone())))
}

impl Downloader {
    pub(super) fn spawn(sender: mpsc::Sender<Message>) -> Result<Self, String> {
        let (requests, receiver) = async_channel::unbounded::<Plan>();
        thread::Builder::new()
            .name("mediadeka-audio-downloads".into())
            .spawn(move || {
                while let Ok(plan) = receiver.recv_blocking() {
                    plan.run(&sender, original_for_connection);
                }
            })
            .map_err(|_| "Не удалось запустить загрузку звука.")?;
        Ok(Self(requests))
    }

    pub(super) fn request(&self, plan: Plan) -> Result<(), Failure> {
        self.0
            .try_send(plan)
            .map_err(|_| "Загрузки звука завершили работу.".into())
    }
}

pub(super) struct Verified {
    path: Arc<AudioStaging>,
    guard: Option<PreparedFileGuard>,
    pub(super) quality: AudioQuality,
    declared: Vec<String>,
    account: Option<Account>,
}

impl Verified {
    pub(super) fn selection(
        &self,
        provider: ProviderId,
        candidate: Candidate,
        description: &str,
        metadata_account: Option<Account>,
    ) -> Option<Resolved> {
        let path = self.path.path().to_str()?;
        let declared = if self.declared.is_empty() {
            String::new()
        } else {
            format!(" · Площадка сообщает {}", self.declared.join(", "))
        };
        let resolved = Resolved {
            input: Input::Mpv {
                url: path.to_owned(),
                headers: Vec::new(),
            },
            source: SoundSource::Download(provider),
            candidate,
            reason: format!("{description}{declared} · {}", self.quality.label()),
            lease: Some(Arc::clone(&self.path)),
            file_guard: None,
            account: self.account.clone(),
            metadata_account,
            statistics_eligible: self.account.is_some(),
            quality: Some(self.quality.clone()),
            content_version: crate::model::ContentVersion::Unknown,
            fallback: None,
        };
        local_original::stabilize(resolved, self.guard.clone()).ok()
    }

    pub(super) fn publish(&self, store: &Store, entry: &QueueEntry) -> Result<bool, StoreError> {
        store.publish_cached_audio(
            entry,
            self.guard
                .as_ref()
                .map_or_else(|| self.path.path(), PreparedFileGuard::path),
            &self.quality,
            self.account.as_ref(),
        )
    }
}

impl Plan {
    fn run(
        mut self,
        sender: &mpsc::Sender<Message>,
        original: impl Fn(&Store, ProviderId, &str, &str, &AtomicBool) -> Result<Original, String>
        + Sync,
    ) {
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        let result = self.download(sender, original);
        if let Err(error) = result
            && !self.cancelled.load(Ordering::Acquire)
        {
            self.notes.push(error);
            let reason = self.notes.join(" · ");
            let failure = if self.setup_failure {
                Failure::SoloistSetup(reason)
            } else {
                Failure::Track(reason)
            };
            let _ = sender.send(Message::Resolved {
                generation: self.generation,
                input: Err(failure),
            });
        }
    }

    fn download(
        &mut self,
        sender: &mpsc::Sender<Message>,
        original: impl Fn(&Store, ProviderId, &str, &str, &AtomicBool) -> Result<Original, String>
        + Sync,
    ) -> Result<(), String> {
        let directory = self
            .store
            .sound_partial_directory()
            .map_err(|error| error.to_string())?;
        let mut jobs = Vec::new();
        for provider in downloads::providers() {
            if !self
                .store
                .sound_download_enabled(provider)
                .map_err(|error| error.to_string())?
            {
                continue;
            }
            let candidates: Vec<_> = self
                .candidates
                .iter()
                .filter(|candidate| {
                    matches!(candidate,
                        Candidate::Provider { provider: owner, .. } if *owner == provider
                    )
                })
                .collect();
            if !candidates.is_empty() {
                jobs.push((provider, candidates));
            }
        }
        if jobs.is_empty() {
            return Err("Среди включённых источников загрузки нет подтверждённой записи.".into());
        }
        let notes = self.notes.join(" · ");
        let metadata_account = metadata_account(&self.entry, Some(&self.store));
        let (played, errors) = race(
            jobs,
            self.cancelled.as_ref(),
            IMPROVEMENT_WINDOW,
            |candidates, cancelled| {
                self.fetch(
                    candidates,
                    &directory,
                    cancelled,
                    |store, provider, profile, id, cancelled| {
                        let Some(account) = self.explicit_account.as_ref() else {
                            return original(store, provider, profile, id, cancelled);
                        };
                        original_for_binding(store, account, provider, profile, id, cancelled)
                    },
                )
            },
            |provider, file| {
                let Some(mut selection) = file.selection(
                    provider,
                    Candidate::Download(provider),
                    "Первый проверенный оригинал",
                    metadata_account,
                ) else {
                    return false;
                };
                if !notes.is_empty() {
                    selection.reason.push_str(&format!(" · {notes}"));
                }
                selection.fallback = self.fallback;
                sender
                    .send(Message::Resolved {
                        generation: self.generation,
                        input: Ok(Box::new(selection)),
                    })
                    .is_ok()
            },
            |file| match file.publish(&self.store, &self.entry) {
                Ok(true) => {
                    let _ = sender.send(Message::CacheChanged);
                }
                Ok(false) => {}
                Err(error) => eprintln!("Не удалось сохранить проверенный оригинал: {error}"),
            },
        );
        self.notes.extend(errors);
        if played {
            Ok(())
        } else {
            Err("Загрузка не дала проверенного аудиофайла.".into())
        }
    }

    fn fetch(
        &self,
        candidates: Vec<&Candidate>,
        directory: &Path,
        cancelled: &AtomicBool,
        original: impl Fn(&Store, ProviderId, &str, &str, &AtomicBool) -> Result<Original, String>,
    ) -> Result<Verified, String> {
        let mut failure = "Источник не подтвердил исходный файл.".to_owned();
        for candidate in candidates {
            if cancelled.load(Ordering::Acquire) {
                return Err("Загрузка звука отменена.".into());
            }
            let result = fetch_verified(
                &self.store,
                directory,
                candidate,
                self.entry.track.duration,
                cancelled,
                &original,
            );
            match result {
                Ok(ready) => return Ok(ready),
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }
}

pub(super) fn fetch_verified(
    store: &Store,
    directory: &Path,
    candidate: &Candidate,
    duration: Option<u32>,
    cancelled: &AtomicBool,
    original: impl Fn(&Store, ProviderId, &str, &str, &AtomicBool) -> Result<Original, String>,
) -> Result<Verified, String> {
    let Candidate::Provider {
        provider,
        profile,
        id,
    } = candidate
    else {
        return Err("Источник не подтвердил исходный файл.".into());
    };
    let (original, account) = original(store, *provider, profile, id, cancelled)?;
    let current = || {
        account
            .as_ref()
            .is_none_or(|account| store.account_binding_is_current(account).unwrap_or(false))
    };
    if !current() {
        return Err(crate::tr!("playback.source-binding-changed").into());
    }
    let mut declared: Vec<_> = original.format.iter().cloned().collect();
    if let Some(bitrate) = original.bitrate_bps {
        declared.push(format!("{} кбит/с", bitrate / 1000));
    }
    if let Some(rate) = original.sample_rate_hz {
        declared.push(format!("{rate} Гц"));
    }
    let identity =
        serde_json::to_string(&(*provider, profile, id)).map_err(|error| error.to_string())?;
    let (path, guard) = transfer::fetch(directory, &identity, &original, cancelled)?;
    let pinned = local_original::bound_path(path.path(), guard.as_ref())?;
    let quality = validate(pinned, duration, cancelled)?;
    if !current() {
        return Err(crate::tr!("playback.source-binding-changed").into());
    }
    Ok(Verified {
        path,
        guard,
        quality,
        declared,
        account,
    })
}

fn race<T: Send>(
    jobs: Vec<(ProviderId, T)>,
    cancelled: &AtomicBool,
    improvement_window: Duration,
    fetch: impl Fn(T, &AtomicBool) -> Result<Verified, String> + Sync,
    first: impl FnOnce(ProviderId, &Verified) -> bool,
    cache: impl Fn(&Verified),
) -> (bool, Vec<String>) {
    let (ready, results) = mpsc::channel();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        for (provider, job) in jobs {
            let ready = ready.clone();
            let (fetch, stop) = (&fetch, &stop);
            scope.spawn(move || {
                let result = fetch(job, stop);
                let _ = ready.send((provider, result));
            });
        }
        drop(ready);
        let mut start = Some(first);
        let mut deadline = None;
        let mut best_rank = None;
        let mut played = false;
        let mut errors = Vec::new();
        loop {
            if cancelled.load(Ordering::Acquire)
                || deadline.is_some_and(|end| Instant::now() >= end)
            {
                break;
            }
            match results.recv_timeout(CANCEL_INTERVAL) {
                Ok((provider, Ok(file))) => {
                    if cancelled.load(Ordering::Acquire)
                        || deadline.is_some_and(|end| Instant::now() >= end)
                    {
                        break;
                    }
                    if let Some(first) = start.take() {
                        played = first(provider, &file);
                        deadline = Some(Instant::now() + improvement_window);
                        if !played {
                            break;
                        }
                    }
                    let rank = file.quality.rank();
                    if !cancelled.load(Ordering::Acquire)
                        && best_rank.is_none_or(|best| rank > best)
                    {
                        best_rank = Some(rank);
                        cache(&file);
                    }
                }
                Ok((provider, Err(error))) => {
                    errors.push(format!("{}: {error}", provider.display_name()))
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        stop.store(true, Ordering::Release);
        (played, errors)
    })
}
