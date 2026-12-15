use std::sync::{Arc, atomic::Ordering};
use std::time::{Duration, Instant};

use crate::{model::ContentVersion, playback::ListeningOutcome, storage::AudioStaging};

use super::super::super::transitions::{TransitionHandoff, TransitionPlan, TransitionPreferences};
use super::resolve::{Input, Resolved};
use super::source::HistoryStartStamp;
use super::{
    Driver, Event, Frame, ListeningClock, Mpv, MpvFile, Status, resolve, update_audio_observation,
};

const SEQUENTIAL_PREPARE_SECS: f64 = 20.;
const MIN_FADE_SECS: f64 = 0.3;
const INCOMING_TAIL_MARGIN_SECS: f64 = 0.15;
const INCOMING_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Transitions {
    pub(super) preferences: TransitionPreferences,
    plan: Option<Box<TransitionPlan>>,
    revision: u64,
    attempted: bool,
    prepared: Option<Prepared>,
}

enum Prepared {
    Sequential {
        id: i64,
        source: Resolved,
        handoff: Option<TransitionHandoff>,
    },
    Crossfade {
        incoming: Box<Incoming>,
        source: Resolved,
    },
}

struct Incoming {
    mpv: Mpv,
    file: MpvFile,
    stage: Stage,
    user_paused: bool,
    overlap_start: OverlapStart,
    confirmed_output: Option<BlendOutput>,
}

struct BlendOutput {
    backend: String,
    channels: String,
}

impl BlendOutput {
    fn read(mpv: &Mpv) -> Option<Self> {
        Some(Self {
            backend: mpv.playback_output()?,
            channels: mpv.string(c"audio-out-params/channels")?,
        })
    }
}

enum OverlapStart {
    Muted,
    WaitingForProgress(f64),
    Published(HistoryStartStamp),
}

impl Incoming {
    fn confirm_output(&mut self, outgoing: Option<&Mpv>) -> Result<(), String> {
        let output = BlendOutput::read(&self.mpv)
            .ok_or("Следующий трек не подтвердил параметры звукового выхода.")?;
        let observed = outgoing.and_then(BlendOutput::read);
        let reference = observed.as_ref().or_else(|| {
            outgoing
                .filter(|mpv| mpv.double(c"time-pos").is_none())
                .and(self.confirmed_output.as_ref())
        });
        let Some(reference) = reference.filter(|current| current.backend == output.backend) else {
            return Err("Следующий трек не подтвердил тот же звуковой выход.".into());
        };
        if reference.channels != output.channels {
            return Err("Не подтверждена одинаковая схема каналов для сведения.".into());
        }
        self.confirmed_output = Some(output);
        Ok(())
    }

    fn advanced_after_gain(&mut self, gain: f64) -> bool {
        match self.overlap_start {
            OverlapStart::Muted if gain > 0. => {
                if let Some(position) = self.mpv.double(c"time-pos").filter(|p| p.is_finite()) {
                    self.overlap_start = OverlapStart::WaitingForProgress(position.max(0.));
                }
                false
            }
            OverlapStart::WaitingForProgress(position) => {
                self.mpv.double(c"time-pos").is_some_and(|p| p > position)
            }
            _ => false,
        }
    }

    fn published_start(&self) -> Option<HistoryStartStamp> {
        match &self.overlap_start {
            OverlapStart::Published(stamp) => Some(stamp.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Stage {
    Warming(Instant),
    Ready,
    Mixing {
        start: f64,
        duration: f64,
        held: bool,
    },
}

impl Driver {
    pub(super) fn set_transition_preferences(
        &mut self,
        preferences: TransitionPreferences,
    ) -> Result<(), String> {
        let preferences = preferences.normalized();
        if self.transition.preferences == preferences {
            return Ok(());
        }
        self.cancel_transition();
        self.transition.preferences = preferences;
        if let Some(mpv) = &self.mpv {
            self.apply_level_processing(mpv)?;
        }
        Ok(())
    }

    pub(super) fn replace_transition_plan(&mut self, plan: Option<Box<TransitionPlan>>) {
        if self.transition.plan != plan {
            self.cancel_transition();
            self.transition.plan = plan;
        }
    }

    pub(super) fn ack_transition_configuration(&mut self) {
        self.transition.revision = self.frame.sequence;
    }

    pub(super) fn cancel_transition(&mut self) {
        self.record_overlap_start(0.);
        let mut ended = false;
        if let Some(prepared) = self.transition.prepared.take()
            && let Some(mpv) = &self.mpv
        {
            let result = match prepared {
                Prepared::Sequential { id, handoff, .. } => {
                    mpv.end_gapless_prefetch();
                    ended = handoff.is_some();
                    mpv.remove_audio(id)
                }
                Prepared::Crossfade { incoming, .. } => {
                    if matches!(incoming.stage, Stage::Mixing { .. }) {
                        drop(incoming);
                        mpv.set_blend_gain(1.)
                    } else {
                        Ok(())
                    }
                }
            };
            if let Err(error) = result {
                self.frame.error = Some(error);
            }
        }
        self.transition.attempted = false;
        if ended && self.frame.status != Status::Idle {
            self.finish();
        }
    }

    pub(super) fn reset_transition(&mut self) {
        self.cancel_transition();
        self.transition.plan = None;
        self.frame.handoff = None;
    }

    fn transition_current(&self) -> bool {
        self.frame.generation == self.signals.requested.load(Ordering::Acquire)
            && self.transition.revision == self.signals.transition_requested.load(Ordering::Acquire)
            && !self.listening.mpv_seek_pending()
            && !self.end_sleep_armed()
            && !self
                .frame
                .sleep_timer
                .is_some_and(|timer| timer.elapsed(Instant::now()))
    }

    fn record_overlap_start(&mut self, gain: f64) {
        let Some(plan) = self.transition.plan.as_deref() else {
            return;
        };
        let Some(Prepared::Crossfade { incoming, source }) = self.transition.prepared.as_mut()
        else {
            return;
        };
        if !incoming.advanced_after_gain(gain) {
            return;
        }
        let mut frame = Frame::default();
        update_audio_observation(
            &mut frame,
            incoming.mpv.playback_output(),
            incoming.mpv.source_quality(),
            incoming.mpv.decoded_signal(),
            incoming.mpv.output_signal(),
            source.quality.as_ref(),
        );
        frame.sound.reason = Some(source.reason.clone());
        frame.sound.source_fallback = source.fallback;
        frame.sound.audio_profile = source
            .account
            .as_ref()
            .map(|account| account.profile.name.clone());
        let sound_source = source.source;
        let started_at = self.publish_history_start(
            plan.entry.clone(),
            sound_source,
            frame.sound,
            plan.repeated,
        );
        if let Some(Prepared::Crossfade { incoming, .. }) = &mut self.transition.prepared {
            incoming.overlap_start = OverlapStart::Published(started_at);
        }
    }

    pub(super) fn guard_transition_start(&mut self, hook: u64) -> Result<(), String> {
        let Some(mpv) = &self.mpv else { return Ok(()) };
        let current = mpv.current_playlist_id();
        let planned = self.transition_current()
            && matches!(
                &self.transition.prepared,
                Some(Prepared::Sequential { id, handoff: Some(_), .. }) if Some(*id) == current
            );
        let allowed = planned
            || self
                .file
                .as_ref()
                .is_some_and(|file| Some(file.id) == current);
        let stop = if allowed {
            Ok(())
        } else {
            mpv.command(&["stop"])
        };
        let continued = mpv.continue_start(hook);
        stop.and(continued)?;
        if !allowed && self.file.is_some() {
            self.finish();
        }
        Ok(())
    }

    pub(super) fn poll_transition(&mut self) {
        if self.frame.handoff.is_some() {
            return;
        }
        if self.transition.prepared.is_some() {
            if !self.transition_current() {
                self.cancel_transition();
            } else if let Err(error) = self.poll_incoming() {
                self.cancel_failed_incoming(error);
            }
            return;
        }
        if self.transition.attempted
            || self.frame.status != Status::Playing
            || self.dlna.active.is_some()
            || self.frame.renderer.is_some()
            || !self.transition_current()
        {
            return;
        }
        let Some(duration) = self.frame.duration else {
            return;
        };
        let Some(plan) = self.transition.plan.as_deref() else {
            return;
        };
        let prepared_only = plan.source_preference.requires_prepared_transition_file();
        if !prepared_only && !plan.source_preference.uses_direct_local_file() {
            return;
        }
        let remaining = duration - self.frame.position;
        let fade_secs = if self.output_mode.exclusive() {
            0.
        } else {
            f64::from(self.transition.preferences.crossfade_secs)
        };
        let Some(mpv) = self.mpv.as_ref() else {
            return;
        };
        let local = self.frame.source == Some(super::super::super::SoundSource::LocalFile);
        let cached = self.frame.source == Some(super::super::super::SoundSource::Cached);
        let prefer_crossfade = !plan.preserve_boundary && fade_secs > 0.;
        let sequential = (local || (prepared_only && cached))
            && !prefer_crossfade
            && (0. ..=SEQUENTIAL_PREPARE_SECS).contains(&remaining);
        let crossfade = prefer_crossfade
            && (local || cached)
            && (MIN_FADE_SECS..=fade_secs + INCOMING_TIMEOUT.as_secs_f64()).contains(&remaining);
        if !sequential && !crossfade {
            return;
        }
        let prepared_file = || {
            self.prefetch
                .as_ref()?
                .ready_file(&plan.entry, &plan.source_preference)
        };
        let source = if prepared_only {
            prepared_file().filter(|source| {
                !plan.source_preference.prefers_explicit()
                    || source.content_version == ContentVersion::Explicit
            })
        } else {
            resolve::local_file(&plan.entry).ok().flatten().or_else(|| {
                if crossfade && plan.source_preference.allows_prepared_cache() {
                    prepared_file()
                        .filter(|source| source.source == super::super::super::SoundSource::Cached)
                } else {
                    None
                }
            })
        };
        let Some(mut source) = source else {
            return;
        };
        let Input::Mpv { url, headers } = &source.input else {
            return;
        };
        if !headers.is_empty() {
            return;
        }
        self.transition.attempted = true;
        let prepared = if sequential {
            mpv.append_audio(url).map(|id| Prepared::Sequential {
                id,
                source,
                handoff: None,
            })
        } else {
            self.prepare_incoming(url, source.lease.clone(), source.file_guard.take())
                .map(|incoming| Prepared::Crossfade {
                    incoming: Box::new(incoming),
                    source,
                })
        };
        match prepared {
            Ok(prepared) => self.transition.prepared = Some(prepared),
            Err(error) => self.frame.error = Some(error),
        }
    }

    pub(super) fn transition_end(&mut self) -> Result<bool, String> {
        if !self.transition_current() {
            return Ok(false);
        }
        match &self.transition.prepared {
            Some(Prepared::Sequential { .. }) => {
                let outgoing = self.outgoing_handoff();
                if outgoing.is_some() {
                    self.measured_play = None;
                }
                if let Some(Prepared::Sequential { handoff, .. }) = &mut self.transition.prepared {
                    *handoff = outgoing;
                }
                Ok(outgoing.is_some())
            }
            Some(Prepared::Crossfade { incoming, .. })
                if matches!(incoming.stage, Stage::Mixing { .. }) =>
            {
                self.promote_crossfade()
            }
            _ => Ok(false),
        }
    }

    pub(super) fn transition_start(&mut self, id: i64) -> Result<bool, String> {
        if !matches!(
            &self.transition.prepared,
            Some(Prepared::Sequential { id: staged, handoff: Some(_), .. }) if *staged == id
        ) {
            return Ok(false);
        }
        if !self.transition_current() {
            self.finish();
            return Ok(true);
        }
        let Some(Prepared::Sequential {
            mut source,
            handoff: Some(handoff),
            ..
        }) = self.transition.prepared.take()
        else {
            return Ok(false);
        };
        let file = MpvFile {
            id,
            started: true,
            loaded: false,
            paused: false,
            buffering: false,
            relay: None,
            quality_hint: None,
            file_guard: source.file_guard.take(),
        };
        if let Some(mpv) = &self.mpv {
            mpv.end_gapless_prefetch();
            mpv.retain_staged_audio(source.lease.clone());
            if let Some(outgoing) = &self.file
                && outgoing.id != id
                && mpv.current_playlist_id() == Some(id)
                && let Err(error) = mpv.remove_audio(outgoing.id)
            {
                self.frame.error = Some(error);
            }
        }
        self.promote(file, source, handoff, None);
        Ok(true)
    }

    pub(super) fn pause_transition(&mut self, paused: bool) -> Result<(), String> {
        let Some(Prepared::Crossfade { incoming, .. }) = &mut self.transition.prepared else {
            return Ok(());
        };
        if let Stage::Mixing { held, .. } = &mut incoming.stage {
            incoming.user_paused = paused;
            if paused && !*held {
                if let Err(error) = incoming.mpv.set_option(c"pause", c"yes") {
                    self.cancel_transition();
                    return Err(error);
                }
                *held = true;
            }
        } else if paused {
            self.cancel_transition();
        }
        Ok(())
    }

    pub(super) fn transition_volume(&mut self, volume: &str) -> Result<(), String> {
        if let Some(Prepared::Crossfade { incoming, .. }) = &self.transition.prepared
            && let Err(error) = incoming.mpv.set(c"volume", volume)
        {
            self.cancel_transition();
            return Err(error);
        }
        Ok(())
    }

    fn prepare_incoming(
        &self,
        input: &str,
        lease: Option<Arc<AudioStaging>>,
        file_guard: Option<resolve::PreparedFileGuard>,
    ) -> Result<Incoming, String> {
        let mpv = Mpv::open()?;
        let _ = mpv.set_option(c"audio-exclusive", self.output_mode.mpv_exclusive());
        mpv.set(c"audio-device", &self.frame.device)?;
        if mpv.string(c"audio-device").as_deref() != Some(self.frame.device.as_str()) {
            return Err("Не удалось использовать тот же аудиовыход для перехода.".into());
        }
        mpv.set(c"volume", &Self::percent(self.frame.volume).to_string())?;
        self.apply_equalizer(&mpv)?;
        self.apply_level_processing(&mpv)?;
        mpv.set_blend_gain(0.)?;
        mpv.retain_staged_audio(lease);
        mpv.set_option(c"pause", c"yes")?;
        let id = mpv.enqueue(input, 0.)?;
        Ok(Incoming {
            mpv,
            file: MpvFile {
                id,
                started: false,
                loaded: false,
                paused: false,
                buffering: false,
                relay: None,
                quality_hint: None,
                file_guard,
            },
            stage: Stage::Warming(Instant::now()),
            user_paused: false,
            overlap_start: OverlapStart::Muted,
            confirmed_output: None,
        })
    }

    fn cancel_failed_incoming(&mut self, error: String) {
        self.cancel_transition();
        self.transition.attempted = true;
        self.frame.error = Some(error);
    }

    pub(super) fn transition_audio_changed(&mut self) {
        let Some(Prepared::Crossfade { incoming, .. }) = &mut self.transition.prepared else {
            return;
        };
        if !matches!(incoming.stage, Stage::Warming(_))
            && let Err(error) = incoming.confirm_output(self.mpv.as_ref())
        {
            self.cancel_failed_incoming(error);
        }
    }

    fn poll_incoming_events(&mut self) -> Result<(), String> {
        let Some(Prepared::Crossfade { incoming, .. }) = self.transition.prepared.as_mut() else {
            return Ok(());
        };
        let mut audio_changed = false;
        while let Some(event) = incoming.mpv.next_event() {
            match event {
                Event::Start(id) => incoming.file.started = id == incoming.file.id,
                Event::Loaded if incoming.file.started => incoming.file.mark_loaded(),
                Event::Buffering(buffering) => incoming.file.buffering = buffering,
                Event::AudioChanged => audio_changed = true,
                Event::Restarted
                    if incoming.file.loaded && matches!(incoming.stage, Stage::Warming(_)) =>
                {
                    incoming.confirm_output(self.mpv.as_ref())?;
                    incoming.stage = Stage::Ready;
                    audio_changed = false;
                }
                Event::End { id, result } if id == incoming.file.id => {
                    return Err(result
                        .err()
                        .unwrap_or_else(|| "Следующий трек закончился во время сведения.".into()));
                }
                Event::UnexpectedStop | Event::Overflow => {
                    return Err("Движок следующего трека недоступен.".into());
                }
                _ => {}
            }
        }
        if incoming.file.buffering && matches!(incoming.stage, Stage::Mixing { .. }) {
            self.cancel_transition();
            self.transition.attempted = true;
        } else if audio_changed && !matches!(incoming.stage, Stage::Warming(_)) {
            incoming.confirm_output(self.mpv.as_ref())?;
        }
        Ok(())
    }

    fn poll_incoming(&mut self) -> Result<(), String> {
        self.poll_incoming_events()?;
        let Some(Prepared::Crossfade { incoming, .. }) = self.transition.prepared.as_mut() else {
            return Ok(());
        };
        let playing = self.frame.status == Status::Playing && !incoming.user_paused;
        let (start, duration) = match &mut incoming.stage {
            Stage::Warming(started) => {
                if started.elapsed() >= INCOMING_TIMEOUT {
                    return Err("Следующий трек не загрузился вовремя для сведения.".into());
                }
                return Ok(());
            }
            Stage::Ready => {
                let start = self.frame.position;
                let remaining = self.frame.duration.unwrap_or(start) - start;
                let configured = f64::from(self.transition.preferences.crossfade_secs);
                if !playing || incoming.file.buffering || remaining > configured {
                    return Ok(());
                }
                let enough_audio = incoming
                    .mpv
                    .double(c"duration")
                    .is_some_and(|duration| duration > remaining + INCOMING_TAIL_MARGIN_SECS);
                if !enough_audio || remaining < MIN_FADE_SECS {
                    self.cancel_transition();
                    self.transition.attempted = true;
                    return Ok(());
                }
                incoming.mpv.set_option(c"pause", c"no")?;
                incoming.stage = Stage::Mixing {
                    start,
                    duration: remaining,
                    held: false,
                };
                (start, remaining)
            }
            Stage::Mixing {
                start,
                duration,
                held,
            } => {
                if *held == playing {
                    incoming
                        .mpv
                        .set_option(c"pause", if playing { c"no" } else { c"yes" })?;
                    *held = !playing;
                }
                if !playing {
                    return Ok(());
                }
                (*start, *duration)
            }
        };
        let mix = ((self.frame.position - start) / duration).clamp(0., 1.);
        incoming.mpv.set_blend_gain(mix)?;
        if let Some(mpv) = &self.mpv {
            mpv.set_blend_gain(1. - mix)?;
        }
        self.record_overlap_start(mix);
        if mix >= 1. {
            self.promote_crossfade()?;
        }
        Ok(())
    }

    fn promote_crossfade(&mut self) -> Result<bool, String> {
        if !self.transition_current() {
            self.cancel_transition();
            return Ok(false);
        }
        if let Err(error) = self.poll_incoming_events() {
            self.cancel_failed_incoming(error);
            return Ok(false);
        }
        self.record_overlap_start(0.);
        let Some(Prepared::Crossfade { incoming, .. }) = &self.transition.prepared else {
            return Ok(false);
        };
        let published_start = incoming.published_start();
        if incoming.mpv.flag(c"paused-for-cache") == Some(true)
            || (published_start.is_none() && !incoming.user_paused)
        {
            self.cancel_transition();
            self.transition.attempted = true;
            return Ok(false);
        }
        let handoff_result = incoming.mpv.set_blend_gain(1.).and_then(|()| {
            if matches!(incoming.stage, Stage::Mixing { held: true, .. }) && !incoming.user_paused {
                incoming.mpv.set_option(c"pause", c"no")
            } else {
                Ok(())
            }
        });
        if let Err(error) = handoff_result {
            self.cancel_failed_incoming(error);
            return Ok(false);
        }
        let Some(handoff) = self.outgoing_handoff() else {
            return Ok(false);
        };
        if !self.transition_current() {
            self.cancel_transition();
            return Ok(false);
        }
        let Some(Prepared::Crossfade { incoming, source }) = self.transition.prepared.take() else {
            return Ok(false);
        };
        self.mpv = Some(incoming.mpv);
        self.promote(incoming.file, source, handoff, published_start);
        self.file_event(Event::Restarted)?;
        Ok(true)
    }

    fn outgoing_handoff(&mut self) -> Option<TransitionHandoff> {
        let plan = self.transition.plan.as_ref()?;
        let (entry_id, source_revision) = (plan.id, plan.source_revision);
        self.separate_listening(Instant::now());
        Some(TransitionHandoff {
            entry_id,
            outgoing_position: self.frame.duration.unwrap_or(self.frame.position),
            outgoing_listened: self.frame.listened,
            source_revision,
        })
    }

    fn promote(
        &mut self,
        mut file: MpvFile,
        source: Resolved,
        handoff: TransitionHandoff,
        published_start: Option<HistoryStartStamp>,
    ) {
        let Some(plan) = self.transition.plan.take() else {
            return;
        };
        self.finish_history(ListeningOutcome::Completed);
        self.history_repeated = plan.repeated;
        self.transition.attempted = false;
        self.frame.handoff = Some(handoff);
        self.measured_play = None;
        self.listening = ListeningClock::default();
        self.frame.listened = Duration::ZERO;
        self.frame.seek_revision = 0;
        self.frame.status = Status::Loading;
        self.frame.position = 0.;
        self.frame.duration = None;
        self.frame.seekable = false;
        self.frame.completed = false;
        self.frame.sleep_halted = false;
        self.frame.output = None;
        self.frame.source = None;
        self.frame.paused_source = None;
        self.frame.uncensored = false;
        self.frame.sound = Default::default();
        file.quality_hint.clone_from(&source.quality);
        self.file = Some(file);
        self.transition_source(plan.entry, source, published_start, plan.source_preference);
    }
}

#[cfg(test)]
#[test]
fn end_timer_blocks_an_uncommitted_transition_before_and_after_ack() {
    use crate::playback::SleepTimer;

    let mut driver = Driver::default();
    assert!(driver.transition_current());

    driver
        .signals
        .transition_requested
        .store(1, Ordering::Release);
    assert!(!driver.transition_current());

    driver.frame.sequence = 1;
    driver.ack_transition_configuration();
    driver.set_sleep_timer(Some(SleepTimer::TrackEnd { generation: 0 }));
    assert!(!driver.transition_current());
}

#[cfg(test)]
#[test]
fn observed_local_seek_cancels_staged_transition_before_poll() {
    use crate::{playback::tests::entry, playlist::Media};

    let folder = tempfile::tempdir().unwrap();
    let track = folder.path().canonicalize().unwrap().join("next.wav");
    std::fs::write(&track, []).unwrap();
    let source = resolve::local_file(&entry(1, Some(Media::File(track))))
        .unwrap()
        .unwrap();
    let mut driver = Driver::default();
    driver.frame.status = Status::Playing;
    driver.file = Some(MpvFile {
        id: 1,
        started: true,
        loaded: true,
        paused: false,
        buffering: false,
        relay: None,
        quality_hint: None,
        file_guard: None,
    });
    let staged = || Prepared::Sequential {
        id: 2,
        source: source.clone(),
        handoff: None,
    };
    driver.transition.prepared = Some(staged());
    driver.transition.attempted = true;

    driver.event(Event::Seek).unwrap();

    assert!(driver.transition.prepared.is_none());
    assert!(!driver.transition.attempted);
    assert!(!driver.transition_current());
    assert_eq!(driver.frame.status, Status::Playing);
    assert!(!driver.frame.completed);

    driver.transition.prepared = Some(staged());
    assert!(!driver.transition_end().unwrap());
    driver.poll_transition();
    assert!(driver.transition.prepared.is_none());

    driver.event(Event::Restarted).unwrap();
    assert!(driver.transition_current());
    assert!(driver.frame.handoff.is_none());
}

#[cfg(all(test, windows, feature = "capture"))]
#[test]
#[ignore = "requires libmpv null output and a local WAV fixture"]
fn windows_crossfade_eof_before_incoming_progress_falls_back_without_history() {
    use crate::{playback::tests::entry, playlist::Media};
    use std::{env, path::PathBuf};

    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let path = PathBuf::from(env::var_os("MEDIADEKA_CROSSFADE_INCOMING").unwrap());
    assert!(path.is_absolute() && path.is_file());
    let input = path.to_str().unwrap();
    let wait_restarted = |mpv: &Mpv| {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !matches!(mpv.wait_event(0.02), Some(Event::Restarted)) {
            assert!(
                Instant::now() < deadline,
                "libmpv did not prime the fixture"
            );
        }
        assert_eq!(mpv.playback_output().as_deref(), Some("null"));
    };

    let mut driver = Driver::default();
    let outgoing = Mpv::open().unwrap();
    outgoing.set_option(c"pause", c"yes").unwrap();
    outgoing.enqueue(input, 0.).unwrap();
    wait_restarted(&outgoing);
    driver.mpv = Some(outgoing);
    driver.frame.status = Status::Playing;
    let entry = entry(1, Some(Media::File(path.clone())));
    let mut source = resolve::local_file(&entry).unwrap().unwrap();
    let mut incoming = driver
        .prepare_incoming(input, source.lease.clone(), source.file_guard.take())
        .unwrap();
    wait_restarted(&incoming.mpv);
    incoming.file.started = true;
    incoming.file.mark_loaded();
    incoming.confirm_output(driver.mpv.as_ref()).unwrap();
    incoming.stage = Stage::Mixing {
        start: 3.,
        duration: 3.,
        held: true,
    };
    assert!(incoming.mpv.double(c"time-pos").unwrap_or(0.) <= 0.);
    driver.transition.prepared = Some(Prepared::Crossfade {
        incoming: Box::new(incoming),
        source,
    });
    driver.transition.plan = Some(Box::new(TransitionPlan {
        id: 2,
        entry,
        preserve_boundary: false,
        repeated: false,
        source_preference: Default::default(),
        source_revision: 0,
    }));

    assert!(!driver.transition_end().unwrap());
    assert!(driver.transition.prepared.is_none());
    assert!(driver.frame.handoff.is_none());
    assert!(driver.history_start.is_none());
    assert!(driver.signals.history.lock().unwrap().is_empty());
}
