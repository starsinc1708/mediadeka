use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use crate::{
    model::ContentVersion,
    playback::{
        ExternalPlayback, ListeningEvent, ListeningStart, PlaybackMode, QueueEntry, SoundDetails,
        SoundSource, SourcePreference, SourceStart, relay::Relay,
    },
    storage::{Account, Store},
};

use super::{
    Driver, Failure, MeasuredPlay, Message, Mpv, MpvFile, Resolved, Status,
    dlna_output::DeferredOpen,
    listening::playback_id,
    resolve::{self, Candidate, Input, Resolve, Resolver, Ticket},
};

const LOAD_TIMEOUT: Duration = Duration::from_secs(35);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(75);
const UNCENSORED_LOAD_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone)]
pub(super) struct HistoryStartStamp {
    id: String,
    at: chrono::DateTime<chrono::Utc>,
}

pub(super) struct Pending {
    entry: QueueEntry,
    position: f64,
    started_at: Instant,
    published_start: Option<HistoryStartStamp>,
    room_account: Option<Account>,
    selected: Option<Selected>,
    rejected: Vec<(Candidate, String)>,
    setup_failed: bool,
    prefetched: Option<Ticket>,
    uncensored_deadline: Option<Instant>,
    downloading: bool,
    source_start: SourceStart,
}

struct Selected {
    candidate: Candidate,
    source: SoundSource,
    prepared_remote: bool,
    account: Option<Account>,
    metadata_account: Option<Account>,
    statistics_eligible: bool,
    content_version: ContentVersion,
}

impl Driver {
    pub(super) fn publish_history_start(
        &self,
        entry: QueueEntry,
        source: SoundSource,
        details: SoundDetails,
        repeated: bool,
    ) -> HistoryStartStamp {
        let stamp = HistoryStartStamp {
            id: playback_id(),
            at: chrono::Utc::now(),
        };
        self.signals
            .publish_history(ListeningEvent::Started(Box::new(ListeningStart {
                id: stamp.id.clone(),
                entry,
                source,
                details,
                started_at: stamp.at,
                repeated,
            })));
        stamp
    }

    pub(super) fn transition_source(
        &mut self,
        entry: QueueEntry,
        source: Resolved,
        published_start: Option<HistoryStartStamp>,
        preference: SourcePreference,
    ) {
        let started_at = Instant::now();
        let source_start = SourceStart {
            preference,
            paused: false,
        };
        self.dlna.local_entry = (source.source == SoundSource::LocalFile).then(|| entry.clone());
        self.frame.soloist_setup_required = false;
        self.frame.sound.reason = Some(source.reason);
        self.frame.sound.source_fallback = source.fallback;
        self.frame.sound.strict_source = source_start.strict_retry();
        self.opening = Some(started_at);
        self.pending = Some(Pending {
            entry,
            position: self.frame.position,
            started_at,
            published_start,
            room_account: None,
            selected: Some(Selected {
                candidate: source.candidate,
                source: source.source,
                prepared_remote: false,
                account: source.account,
                metadata_account: source.metadata_account,
                statistics_eligible: source.statistics_eligible,
                content_version: source.content_version,
            }),
            rejected: Vec::new(),
            setup_failed: false,
            prefetched: None,
            uncensored_deadline: None,
            downloading: false,
            source_start,
        });
    }

    pub(super) fn open(
        &mut self,
        entry: QueueEntry,
        position: f64,
        started_at: Instant,
        sender: &mpsc::Sender<Message>,
        source_start: SourceStart,
    ) -> Result<(), String> {
        self.frame.completed = false;
        self.frame.status = Status::Loading;
        self.frame.duration = None;
        self.frame.position = position;
        self.frame.seekable = false;
        self.frame.output = None;
        self.frame.mode = None;
        self.frame.source = None;
        self.frame.paused_source = None;
        self.frame.uncensored = false;
        self.frame.sound = Default::default();
        self.frame.soloist_setup_required = false;
        let direct_local =
            source_start.preference.uses_direct_local_file() && !self.prefer_uncensored;
        self.frame.sound.strict_source = source_start.strict_retry();
        if self.dlna.active.as_ref().is_some_and(|active| {
            active.returning
                || !direct_local
                || !matches!(&entry.track.media, Some(crate::playlist::Media::File(_)))
        }) {
            self.opening = None;
            self.pending = None;
            self.request_cast_stop()?;
            self.dlna.after_stop = Some(DeferredOpen {
                entry,
                position,
                started_at,
                sender: sender.clone(),
                source_start,
            });
            return Ok(());
        }
        self.stop()?;
        self.opening = Some(Instant::now());
        let local = if direct_local {
            resolve::local_file(&entry)
        } else {
            Ok(None)
        };
        self.dlna.local_entry = if matches!(local, Ok(Some(_))) {
            Some(entry.clone())
        } else {
            self.frame.renderer = None;
            None
        };
        let prefetched = if source_start.preference.allows_prefetch() {
            self.prefetch
                .as_mut()
                .and_then(|prefetch| prefetch.take(&entry, &source_start.preference))
        } else {
            None
        };
        self.pending = Some(Pending {
            entry,
            position,
            started_at,
            published_start: None,
            room_account: None,
            selected: None,
            rejected: Vec::new(),
            setup_failed: false,
            prefetched,
            uncensored_deadline: None,
            downloading: false,
            source_start,
        });
        if let Some(local) = local? {
            if let Some(renderer) = self.frame.renderer.clone()
                && let Err(error) = self.start_selected_cast(&renderer, position, false, sender)
            {
                self.frame.renderer = None;
                self.frame.error = Some(error);
            } else if self.dlna.active.is_some() {
                if let Some(pending) = &mut self.pending {
                    pending.selected = Some(Selected {
                        candidate: local.candidate,
                        source: local.source,
                        prepared_remote: false,
                        account: local.account,
                        metadata_account: local.metadata_account,
                        statistics_eligible: local.statistics_eligible,
                        content_version: local.content_version,
                    });
                }
                self.frame.sound.reason = Some(local.reason);
                return Ok(());
            }
            return self.load(local);
        }
        if self.resolver.is_none() {
            self.resolver = Some(Resolver::spawn(sender.clone())?);
        }
        self.resolve()
    }

    pub(super) fn open_room(
        &mut self,
        entry: QueueEntry,
        account: Account,
        position: f64,
        sender: &mpsc::Sender<Message>,
    ) -> Result<(), String> {
        self.frame.status = Status::Loading;
        self.frame.position = position;
        self.pending = Some(Pending {
            entry,
            position,
            started_at: Instant::now(),
            published_start: None,
            room_account: Some(account),
            selected: None,
            rejected: Vec::new(),
            setup_failed: false,
            prefetched: None,
            uncensored_deadline: None,
            downloading: false,
            source_start: SourceStart::default(),
        });
        if self.resolver.is_none() {
            self.resolver = Some(Resolver::spawn(sender.clone())?);
        }
        self.resolve()
    }

    fn resolve(&mut self) -> Result<(), String> {
        let pending = self
            .pending
            .as_mut()
            .ok_or("Не выбрана запись для воспроизведения.")?;
        let resolver = self
            .resolver
            .as_ref()
            .ok_or("Выбор источника звука недоступен.")?;
        let cancelled = Arc::new(AtomicBool::new(false));
        resolver.request(Resolve {
            generation: self.frame.generation,
            entry: pending.entry.clone(),
            room_account: pending.room_account.clone(),
            rejected: pending.rejected.clone(),
            setup_failed: pending.setup_failed,
            prefetched: pending.prefetched.clone(),
            prefer_uncensored: self.prefer_uncensored,
            preference: pending.source_start.preference.clone(),
            cancelled: Arc::clone(&cancelled),
        })?;
        self.cancelled = Some(cancelled);
        self.opening = Some(Instant::now());
        Ok(())
    }

    pub(super) fn load(&mut self, mut input: Resolved) -> Result<(), String> {
        let volume = Self::percent(self.frame.volume);
        let internal_volume = self.internal_volume();
        let strict = self
            .pending
            .as_ref()
            .and_then(|pending| pending.source_start.preference.strict_target());
        let binding = input.revalidate_account(strict.is_some(), |account| {
            if strict.is_some_and(|(provider, profile)| {
                provider != account.provider || profile != Some(account.profile.id.as_str())
            }) {
                return false;
            }
            Store::open_default()
                .and_then(|store| store.account_binding_is_current(account))
                .unwrap_or(false)
        });
        if self.frame.generation != self.signals.requested.load(Ordering::Acquire) {
            return Ok(());
        }
        let prepared_remote = self
            .pending
            .as_ref()
            .and_then(|pending| pending.prefetched.as_ref())
            .is_some_and(|ticket| ticket.matches_remote(&input));
        let account = input.account;
        let file_guard = input.file_guard;
        let started_at = Instant::now();
        #[cfg(all(test, windows))]
        let failed_stream = self
            .direct_failure_url
            .as_deref()
            .filter(|_| matches!(input.source, SoundSource::Stream(_)))
            .map(str::to_owned);
        if let Some(pending) = &mut self.pending {
            self.dlna.local_entry = match &input.candidate {
                Candidate::File => self
                    .dlna
                    .local_entry
                    .take()
                    .or_else(|| Some(pending.entry.clone())),
                Candidate::MatchedFile(path) => {
                    let mut entry = pending.entry.clone();
                    entry.track.media = Some(crate::playlist::Media::File(path.clone()));
                    Some(entry)
                }
                _ => None,
            };
            pending.uncensored_deadline = input
                .candidate
                .is_uncensored()
                .then(|| started_at + UNCENSORED_LOAD_TIMEOUT);
            pending.selected = Some(Selected {
                candidate: input.candidate,
                source: input.source,
                prepared_remote,
                account: account.clone(),
                metadata_account: input.metadata_account,
                statistics_eligible: input.statistics_eligible,
                content_version: input.content_version,
            });
            pending.downloading = false;
        }
        binding?;
        self.frame.sound.reason = Some(input.reason);
        self.frame.sound.source_fallback = input.fallback;
        self.opening = Some(started_at);
        let position = self.frame.position;
        let paused = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.source_start.paused);
        if self.mpv.as_ref().is_some_and(Mpv::has_staged_audio) {
            self.mpv = None;
        }
        let (id, relay) = match input.input {
            Input::Mpv { url, headers } => {
                #[cfg(all(test, windows))]
                let (url, headers) = failed_stream
                    .map(|failure| (failure, Vec::new()))
                    .unwrap_or((url, headers));
                let paused = std::mem::take(&mut self.dlna.restore_paused) || paused;
                let mpv = self.mpv()?;
                mpv.set(c"volume", &internal_volume.to_string())?;
                mpv.retain_staged_audio(input.lease);
                let id = if paused {
                    mpv.command(&["stop"])?;
                    mpv.set(c"pause", "yes")?;
                    mpv.enqueue_with_headers(&url, position, &headers)?
                } else {
                    mpv.load_with_headers(&url, position, &headers)?
                };
                (id, None)
            }
            Input::OpenSubsonic(stream) => {
                let account = account.ok_or("Профиль потока OpenSubsonic отсутствует.")?;
                let relay = Relay::opensubsonic(stream, account)
                    .map_err(|_| "Не удалось открыть локальный канал OpenSubsonic.")?;
                let paused =
                    std::mem::take(&mut self.dlna.restore_paused) || self.room.active || paused;
                let mpv = self.mpv()?;
                mpv.set(c"volume", &internal_volume.to_string())?;
                (mpv.load_relay(&relay, position, paused)?, Some(relay))
            }
            Input::Soloist(audio) => {
                self.signals.soloist.store(true, Ordering::SeqCst);
                let result = if self.signals.closing.load(Ordering::SeqCst) {
                    Err("Воспроизведение завершено при закрытии Mediadeka.".into())
                } else {
                    audio.start(volume, position, paused)
                };
                if result.is_err() {
                    self.signals.soloist.store(false, Ordering::SeqCst);
                }
                self.soloist = Some(result?);
                self.frame.mode = Some(PlaybackMode::External(ExternalPlayback::Delegated));
                return Ok(());
            }
        };
        self.file = Some(MpvFile {
            id,
            started: false,
            loaded: false,
            paused: false,
            buffering: false,
            relay,
            quality_hint: input.quality,
            file_guard,
        });
        self.frame.mode = Some(PlaybackMode::Internal);
        Ok(())
    }

    pub(super) fn start_failed(&mut self, error: Failure) {
        if !self.room.active
            && self.frame.handoff.is_none()
            && self.frame.sound.time_to_sound_ms.is_none()
            && let Some(pending) = &mut self.pending
            && let Some(Selected {
                candidate,
                source,
                prepared_remote,
                ..
            }) = pending.selected.take()
            && (candidate != Candidate::File
                || matches!(pending.source_start.preference.without_version(), crate::playback::SourcePreference::Ranked {settings, ..} if settings.fallback))
        {
            let setup_required = matches!(error, Failure::SoloistSetup(_));
            pending.published_start = None;
            pending.setup_failed |= setup_required;
            pending.uncensored_deadline = None;
            self.frame.seekable = false;
            self.frame.output = None;
            self.frame.sound.quality = None;
            if candidate.is_uncensored() {
                self.frame.position = pending.position;
                self.frame.duration = None;
            }
            let reason = format!("{}: {}", source.label(), error.into_message());
            if !prepared_remote || pending.prefetched.take().is_none() {
                pending.rejected.push((candidate, reason.clone()));
            }
            match self.stop_input().and_then(|_| self.resolve()) {
                Ok(()) => {
                    self.frame.status = Status::Loading;
                    self.frame.sound.reason = Some(reason);
                }
                Err(error) if setup_required => self.fail(Failure::SoloistSetup(error)),
                Err(error) => self.fail(error.into()),
            }
            return;
        }
        self.fail(error);
    }

    pub(super) fn download_started(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.downloading = true;
            self.opening = Some(Instant::now());
            self.frame.sound.reason = Some("Поиск и проверка оригиналов".into());
        }
    }

    pub(super) fn opening_expired(&self) -> bool {
        if self.frame.status == Status::Loading
            && self
                .pending
                .as_ref()
                .and_then(|pending| pending.uncensored_deadline)
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return true;
        }
        let timeout = if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.downloading)
        {
            DOWNLOAD_TIMEOUT
        } else {
            LOAD_TIMEOUT
        };
        self.opening.is_some_and(|start| start.elapsed() > timeout)
    }

    pub(super) fn mark_started(&mut self) {
        self.frame.paused_source = self
            .pending
            .as_ref()
            .and_then(|pending| pending.selected.as_ref())
            .filter(|_| self.frame.status == Status::Paused)
            .map(|selected| selected.source);
        if matches!(self.frame.status, Status::Paused | Status::Playing)
            && let Some(selected) = self
                .pending
                .as_ref()
                .and_then(|pending| pending.selected.as_ref())
        {
            self.frame.sound.audio_profile = selected
                .account
                .as_ref()
                .map(|account| account.profile.name.clone());
        }
        if self.frame.status == Status::Playing
            && let Some(pending) = self.pending.take()
            && let Some(Selected {
                candidate,
                source,
                account,
                metadata_account,
                statistics_eligible,
                content_version,
                ..
            }) = pending.selected
        {
            self.frame.source = Some(source);
            self.frame.uncensored = content_version == ContentVersion::Explicit;
            #[cfg(all(test, windows, feature = "capture"))]
            resolve::tim36_live::observe_start(self.frame.generation, &candidate, content_version);
            self.frame.sound.time_to_sound_ms = Some(
                pending
                    .started_at
                    .elapsed()
                    .as_millis()
                    .try_into()
                    .unwrap_or(u64::MAX),
            );
            self.measured_play = statistics_eligible.then(|| {
                MeasuredPlay::new(
                    pending.entry.clone(),
                    account,
                    metadata_account,
                    Instant::now(),
                )
            });
            let stamp = pending.published_start.unwrap_or_else(|| {
                self.publish_history_start(
                    pending.entry,
                    source,
                    self.frame.sound.clone(),
                    self.history_repeated,
                )
            });
            self.frame.sound_started_at = Some(stamp.at);
            self.history_start = Some(stamp.id);
            if let Candidate::Cached(path) = candidate {
                let _ = crate::runtime::database().try_spawn(move || {
                    if let Err(error) =
                        Store::open_default().and_then(|store| store.touch_cached_audio(&path))
                    {
                        eprintln!("Не удалось обновить время использования аудиокэша: {error}");
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{playback::tests::entry, playlist::Media, providers::ProviderId};

    #[test]
    fn promoted_source_replaces_the_dlna_local_entry_and_clears_it_for_cache() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let track = entry(1, Some(Media::File(file.path().to_path_buf())));
        let mut source = resolve::local_file(&track).unwrap().unwrap();
        let mut driver = Driver::default();
        driver.dlna.local_entry = Some(entry(0, None));

        driver.transition_source(track, source.clone(), None, SourcePreference::default());
        assert_eq!(
            driver.dlna.local_entry.as_ref().map(|entry| entry.index),
            Some(1)
        );

        source.source = SoundSource::Cached;
        source.candidate = Candidate::Cached(file.path().to_path_buf());
        driver.transition_source(entry(2, None), source, None, SourcePreference::default());
        assert!(driver.dlna.local_entry.is_none());
    }

    #[test]
    fn promoted_play_preserves_the_resolved_account_after_a_rebind() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
        db.execute_batch(
            "INSERT INTO account VALUES ('jellyfin', 'one', 'Fixture',
                '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'binding-before');
             INSERT INTO account_source VALUES ('jellyfin', 'one');",
        ).unwrap();
        let provider = ProviderId::Jellyfin;
        let account = store.account(provider, "one").unwrap().unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut track = entry(0, Some(Media::File(file.path().to_path_buf())));
        let mut source = resolve::local_file(&track).unwrap().unwrap();
        track.track.media = Some(Media::Provider {
            provider,
            id: "track-id".into(),
        });
        source.source = SoundSource::Stream(provider);
        source.candidate = Candidate::Provider {
            provider,
            profile: "one".into(),
            id: "track-id".into(),
        };
        source.account = Some(account.clone());
        source.metadata_account = Some(account.clone());
        source.statistics_eligible = true;

        let mut driver = Driver::default();
        driver.transition_source(track, source, None, SourcePreference::default());
        db.execute("UPDATE account SET credential_ref = 'binding-after'", [])
            .unwrap();
        let rebound = store.account(provider, "one").unwrap().unwrap();

        driver.opening = None;
        driver.update_status(false, false);
        driver.frame.position = 1.;
        let now = Instant::now() + Duration::from_secs(1);
        driver.sample_listening(now);
        driver.publish_listening(now, true);

        let checkpoints = driver.signals.listening.lock().unwrap();
        assert!(!checkpoints.is_empty());
        for checkpoint in checkpoints.values() {
            let measured = checkpoint.account.as_ref().unwrap();
            assert!(measured.same_binding(&account));
            assert!(!measured.same_binding(&rebound));
            assert!(
                checkpoint
                    .metadata_account
                    .as_ref()
                    .unwrap()
                    .same_binding(&account)
            );
        }
    }

    #[test]
    fn playback_with_unverified_provenance_does_not_create_statistics() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let track = entry(0, Some(Media::File(file.path().to_path_buf())));
        let mut source = resolve::local_file(&track).unwrap().unwrap();
        source.statistics_eligible = false;

        let mut driver = Driver::default();
        driver.transition_source(track, source, None, SourcePreference::default());
        driver.opening = None;
        driver.update_status(false, false);

        assert_eq!(driver.frame.status, Status::Playing);
        assert_eq!(driver.frame.source, Some(SoundSource::LocalFile));
        assert!(driver.measured_play.is_none());
    }

    #[test]
    fn journal_keeps_every_confirmed_occurrence_in_order_before_a_transport_poll() {
        let profile = tempfile::tempdir().unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        let track = entry(0, Some(Media::File(file.path().to_path_buf())));
        let source = resolve::local_file(&track).unwrap().unwrap();
        let mut driver = Driver::default();
        for index in 1..=3 {
            driver.frame.generation += 1;
            driver.frame.clear_track();
            let mut occurrence = track.clone();
            occurrence.index = index;
            let published_start = (index == 3).then(|| {
                driver.publish_history_start(
                    occurrence.clone(),
                    source.source,
                    Default::default(),
                    true,
                )
            });
            driver.transition_source(
                occurrence,
                source.clone(),
                published_start.clone(),
                SourcePreference::default(),
            );
            driver.opening = None;
            driver.update_status(true, false);
            assert!(driver.frame.sound_started_at.is_none());
            if index == 2 {
                continue;
            }
            driver.update_status(false, false);
            let confirmed = driver.frame.sound_started_at.unwrap();
            if let Some(published_start) = published_start {
                assert_eq!(confirmed, published_start.at);
                assert_eq!(
                    driver.history_start.as_deref(),
                    Some(published_start.id.as_str())
                );
            }
            driver.update_status(true, false);
            driver.update_status(false, false);
            assert_eq!(driver.frame.sound_started_at, Some(confirmed));
        }

        let starts = std::mem::take(&mut *driver.signals.history.lock().unwrap())
            .into_iter()
            .filter_map(|event| match event {
                ListeningEvent::Started(start) => Some(*start),
                ListeningEvent::Finished { .. } => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            starts
                .iter()
                .map(|start| start.entry.index)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert!(starts[0].started_at <= starts[1].started_at);
        Store::open(profile.path())
            .unwrap()
            .record_sounds(&starts)
            .unwrap();
        let rows = Store::open(profile.path())
            .unwrap()
            .listening_history()
            .unwrap();
        assert_eq!(rows.len(), 2);
        for (row, start) in rows.iter().rev().zip(&starts) {
            assert_eq!(row.started, start.started_at.timestamp());
            assert_eq!(row.source, SoundSource::LocalFile);
            assert_eq!(row.track, track.track);
        }
        assert!(rows[0].id > rows[1].id);
    }
}
