mod cast;
mod dlna_output;
mod equalizer;
mod listening;
mod resolve;
pub(crate) use resolve::available_sources;
mod room;
#[cfg(test)]
mod sleep_tests;
mod source;
#[cfg(all(test, windows))]
mod tests;
mod transition;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant, SystemTime},
};

use async_channel::Sender;

use super::super::{
    AudioQuality, AudioSupport, DEFAULT_AUDIO_DEVICE, ListeningEvent, ListeningLaunch,
    ListeningOutcome, Normalization, OutputMode, PreparationRevision, SignalFormat, dlna,
    mpv::{Event, Mpv},
    output::exclusive_backend,
    relay::Relay,
    soloist::SoloistPlayback,
};
use super::{Command, Failure, Frame, Message, Signals, SleepTimer, SoundDetails, Status};
pub(super) use cast::CastEvent;
use dlna_output::DlnaOutput;
use listening::{ListeningClock, MeasuredPlay};
pub(super) use resolve::Resolved;
use resolve::{Prefetch, Resolver};
use source::Pending;
use transition::Transitions;

const TICK: Duration = Duration::from_millis(40);
#[derive(Default)]
struct Driver {
    frame: Frame,
    listening: ListeningClock,
    measured_play: Option<MeasuredPlay>,
    history_start: Option<String>,
    history_repeated: bool,
    closing_checkpoint: bool,
    mpv: Option<Mpv>,
    equalizer: super::super::EqualizerSettings,
    normalization: Normalization,
    opening: Option<Instant>,
    file: Option<MpvFile>,
    soloist: Option<SoloistPlayback>,
    resolver: Option<Resolver>,
    prefetch: Option<Prefetch>,
    prefer_uncensored: bool,
    output_mode: OutputMode,
    skip_audio_change: bool,
    cancelled: Option<Arc<AtomicBool>>,
    pending: Option<Pending>,
    signals: Arc<Signals>,
    dlna: DlnaOutput,
    transition: Transitions,
    room: room::RoomPlayback,
    #[cfg(all(test, windows))]
    direct_failure_url: Option<String>,
}

struct MpvFile {
    id: i64,
    started: bool,
    loaded: bool,
    paused: bool,
    buffering: bool,
    relay: Option<Relay>,
    quality_hint: Option<AudioQuality>,
    file_guard: Option<resolve::PreparedFileGuard>,
}

impl MpvFile {
    fn mark_loaded(&mut self) {
        self.loaded = true;
        self.file_guard = None;
    }
}

pub(super) fn run(
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    output: Sender<Frame>,
    signals: Arc<Signals>,
    volume: f64,
) {
    let driver = Driver {
        frame: Frame {
            volume,
            ..Frame::default()
        },
        signals,
        ..Driver::default()
    };
    run_driver(driver, sender, receiver, output);
}

fn run_driver(
    mut driver: Driver,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    output: Sender<Frame>,
) {
    let signals = Arc::clone(&driver.signals);
    let mut previous = driver.frame.clone();
    loop {
        let message = if let Some(wait) = driver.next_poll_wait(Instant::now()) {
            match receiver.recv_timeout(wait) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match receiver.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            }
        };
        let mut checkpoint_reply = None;
        match message {
            Some(Message::Shutdown) => break,
            _ if signals.closing.load(Ordering::SeqCst) => break,
            Some(Message::Request {
                sequence,
                generation,
                command,
            }) => {
                let current = generation == signals.requested.load(Ordering::Acquire);
                let global = matches!(
                    &command,
                    Command::Volume(_)
                        | Command::Devices
                        | Command::SetSleepTimer(_)
                        | Command::OutputMode(_)
                        | Command::Normalization(_)
                        | Command::Equalizer(_)
                ) || matches!(&command, Command::Device(id) if !id.starts_with("dlna:"));
                if !current && !global {
                    continue;
                }
                driver.frame.sequence = sequence;
                if current {
                    driver.frame.generation = generation;
                }
                driver.handle(command, &sender);
            }
            Some(Message::Resolved { generation, input })
                if generation == signals.requested.load(Ordering::Acquire)
                    && generation == driver.frame.generation
                    && driver.opening.is_some() =>
            {
                let result = input.and_then(|input| driver.load(*input).map_err(Failure::from));
                if let Err(error) = result {
                    driver.start_failed(error);
                }
            }
            Some(Message::CacheChanged) => {
                driver.frame.cache_revision = driver.frame.cache_revision.wrapping_add(1);
            }
            Some(Message::CheckpointListening(reply)) => checkpoint_reply = Some(reply),
            Some(Message::ReleaseListeningCheckpoint) => driver.closing_checkpoint = false,
            Some(Message::Renderers(renderers)) => driver.renderers_discovered(renderers),
            Some(Message::Cast { epoch, event })
                if driver.frame.generation == signals.requested.load(Ordering::Acquire) =>
            {
                driver.cast_event(epoch, event);
            }
            Some(Message::Downloading { generation })
                if generation == signals.requested.load(Ordering::Acquire)
                    && generation == driver.frame.generation =>
            {
                driver.download_started();
            }
            _ => {}
        }
        driver.poll_sleep_deadline(Instant::now());
        driver.poll();
        if driver.frame.generation == signals.requested.load(Ordering::Acquire) {
            driver.poll_room(Instant::now());
        }
        driver.poll_preparation();
        let checkpoint_result =
            checkpoint_reply.map(|reply| (reply, driver.stop_for_listening_checkpoint()));
        if checkpoint_result.is_none() {
            let now = Instant::now();
            driver.sample_listening(now);
            driver.publish_listening(now, false);
        }
        let sent = if driver.frame != previous {
            previous = driver.frame.clone();
            output.force_send(previous.clone()).is_ok()
        } else {
            true
        };
        if let Some((reply, result)) = checkpoint_result {
            let _ = reply.try_send(result);
        }
        if !sent {
            break;
        }
    }
    driver.clear_preparation();
    let _ = driver.stop();
}

impl Driver {
    fn sample_listening(&mut self, now: Instant) {
        if let Some(progress) = self.listening.sample(&mut self.frame, now)
            && let Some(play) = &mut self.measured_play
        {
            play.observe(progress, SystemTime::now());
        }
    }

    fn publish_listening(&mut self, now: Instant, force: bool) {
        if let Some(play) = &mut self.measured_play {
            self.signals.publish_listening(play.checkpoint(now, force));
        }
    }

    fn separate_listening(&mut self, now: Instant) {
        self.sample_listening(now);
        self.publish_listening(now, true);
        self.listening.clear_anchor();
    }

    fn finish_history(&mut self, outcome: ListeningOutcome) {
        if let Some(id) = self.history_start.take() {
            self.signals
                .publish_history(ListeningEvent::Finished { id, outcome });
        }
    }

    fn stop_for_listening_checkpoint(&mut self) -> Result<(), String> {
        self.closing_checkpoint = true;
        if self.frame.status == Status::Playing
            && self.dlna.active.is_none()
            && !self.listening.mpv_seek_pending()
            && let Some(file) = &self.file
            && file.started
            && file.loaded
            && let Some(mpv) = &self.mpv
            && mpv.current_playlist_id() == Some(file.id)
            && mpv.set(c"pause", "yes").is_ok()
            && let Some(position) = mpv.double(c"time-pos")
        {
            self.frame.position = position.max(0.);
        }
        let remote_stop = self.stop_cast_for_shutdown();
        let stopped = self.stop();
        self.measured_play = None;
        self.listening.discontinuity();
        self.mpv = None;
        self.clear_preparation();
        self.frame.checkpoint_stopped |= self.frame.completed
            || matches!(
                self.frame.status,
                Status::Playing | Status::Paused | Status::Loading
            );
        if self.frame.checkpoint_stopped {
            self.frame.status = Status::Idle;
            self.frame.seekable = false;
            self.frame.output = None;
            self.frame.renderer = None;
        }
        let remote = self.wait_for_cast_shutdown(remote_stop);
        stopped.and(remote)
    }

    fn next_poll_wait(&self, now: Instant) -> Option<Duration> {
        let sleep = self.frame.sleep_timer.and_then(|timer| timer.wait(now));
        let room = self.room_wait(now);
        let deadline = match (sleep, room) {
            (Some(sleep), Some(room)) => Some(sleep.min(room)),
            (sleep, room) => sleep.or(room),
        };
        if self.opening.is_some() || self.file.is_some() || self.soloist.is_some() {
            Some(deadline.map_or(TICK, |wait| wait.min(TICK)))
        } else {
            deadline
        }
    }

    fn set_preparation_revision(&mut self, revision: PreparationRevision) {
        if self.frame.preparation_revision != revision {
            self.clear_preparation();
            self.frame.preparation_revision = revision;
        }
    }

    fn clear_preparation(&mut self) {
        if let Some(prefetch) = &mut self.prefetch {
            prefetch.set_enabled(false);
            prefetch.clear();
        }
        self.frame.preparation = Arc::default();
    }

    fn poll_preparation(&mut self) {
        if self.frame.sleep_halted || matches!(self.frame.status, Status::Failed(_)) {
            self.clear_preparation();
            return;
        }
        if let Some(prefetch) = &mut self.prefetch {
            prefetch.set_enabled(
                self.opening.is_none()
                    && !self.room.active
                    && self.frame.generation == self.signals.requested.load(Ordering::Acquire)
                    && matches!(self.frame.status, Status::Playing | Status::Paused),
            );
            prefetch.publish(&mut self.frame.preparation);
        }
    }

    fn set_sleep_timer(&mut self, timer: Option<SleepTimer>) {
        let generation = self.signals.requested.load(Ordering::Acquire);
        self.frame.sleep_timer = timer.filter(|timer| {
            timer.for_generation(generation)
                && !(matches!(self.frame.status, Status::Failed(_))
                    && matches!(timer, SleepTimer::TrackEnd { .. }))
        });
        if self.end_sleep_armed() {
            self.cancel_transition();
            if self.frame.completed {
                self.frame.sleep_timer = None;
                self.frame.sleep_halted = true;
            }
        }
    }

    pub(super) fn end_sleep_armed(&self) -> bool {
        self.frame
            .sleep_timer
            .is_some_and(|timer| timer.stops_at_end(self.frame.generation))
    }

    fn poll_sleep_deadline(&mut self, now: Instant) {
        if !self
            .frame
            .sleep_timer
            .is_some_and(|timer| timer.elapsed(now))
        {
            return;
        }
        self.frame.sleep_timer = None;
        self.frame.sleep_halted = true;
        self.cancel_transition();
        self.clear_preparation();
        if self.frame.completed || matches!(self.frame.status, Status::Idle | Status::Failed(_)) {
            return;
        }
        if let Err(error) = self.stop() {
            self.fail(error.into());
            return;
        }
        self.frame.status = Status::Idle;
        self.frame.seekable = false;
        self.frame.output = None;
        self.frame.renderer = None;
    }

    fn handle(&mut self, command: Command, sender: &mpsc::Sender<Message>) {
        if command.updates_transition() {
            self.ack_transition_configuration();
        }
        if !matches!(
            &command,
            Command::Prefetch { .. } | Command::TransitionPlan(_)
        ) {
            self.frame.error = None;
        }
        if matches!(&command, Command::Seek(_) | Command::Device(_)) {
            self.cancel_transition();
        }
        let result = match command {
            Command::Load {
                entry,
                position,
                requested_at,
                transition_preferences,
                prefer_uncensored,
                output_mode,
                automatic,
                launch,
                source_start,
                preparation_revision,
            } => {
                self.set_preparation_revision(preparation_revision);
                if let Some(prefetch) = &mut self.prefetch {
                    prefetch.set_enabled(false);
                }
                if self.closing_checkpoint {
                    self.frame.clear_track();
                    self.frame.position = position;
                    self.frame.checkpoint_stopped = true;
                    return;
                }
                self.room = Default::default();
                self.frame.room_ready = false;
                self.frame.room_paused = true;
                self.frame.room_seeking = false;
                self.frame.room_buffering = false;
                self.poll_sleep_deadline(Instant::now());
                self.frame.sleep_blocked_load = automatic && self.frame.sleep_halted;
                if self.frame.sleep_blocked_load {
                    if let Some(handoff) = self.frame.handoff.take() {
                        self.frame.position = handoff.outgoing_position;
                        self.frame.duration =
                            Some(handoff.outgoing_position).filter(|time| *time > 0.);
                        self.frame.listened = handoff.outgoing_listened;
                        self.frame.completed = true;
                        self.frame.source = None;
                        self.frame.sound = SoundDetails::default();
                    }
                    self.reset_transition();
                    return;
                }
                self.frame.sleep_timer = self
                    .frame
                    .sleep_timer
                    .filter(|timer| timer.for_generation(self.frame.generation));
                self.frame.sleep_halted = false;
                self.frame.checkpoint_stopped = false;
                if matches!(launch, ListeningLaunch::Skip) {
                    self.finish_history(ListeningOutcome::Skipped);
                }
                self.history_start = None;
                self.history_repeated = matches!(launch, ListeningLaunch::Repeat);
                self.separate_listening(Instant::now());
                self.listening = ListeningClock::default();
                self.frame.listened = Duration::ZERO;
                self.frame.seek_revision = 0;
                self.frame.sound.strict_source = source_start.strict_retry();
                self.reset_transition();
                self.measured_play = None;
                self.prefer_uncensored = prefer_uncensored;
                if let Err(error) = self
                    .set_output_mode(output_mode)
                    .and_then(|()| self.set_transition_preferences(transition_preferences))
                    .and_then(|()| self.open(*entry, position, requested_at, sender, source_start))
                {
                    self.fail(error.into());
                }
                return;
            }
            Command::PrepareRoom {
                entry,
                account,
                position,
            } => {
                self.history_repeated = false;
                if let Err(error) = self.prepare_room(*entry, *account, position, sender) {
                    self.fail(error.into());
                }
                return;
            }
            Command::ApplyRoom {
                timeline,
                position,
                paused,
                at,
            } => {
                self.set_room_action(timeline, position, paused, at);
                return;
            }
            Command::StopRoom => {
                if let Err(error) = self.stop_room() {
                    self.fail(error.into());
                }
                return;
            }
            Command::TransitionPreferences(preferences) => {
                self.set_transition_preferences(preferences)
            }
            Command::TransitionPlan(plan) => {
                self.replace_transition_plan(plan);
                return;
            }
            Command::AdoptTransition => {
                self.frame.handoff = None;
                self.frame.sleep_timer = self
                    .frame
                    .sleep_timer
                    .filter(|timer| timer.for_generation(self.frame.generation));
                return;
            }
            Command::RejectTransition => {
                self.clear_preparation();
                self.reset_transition();
                self.frame.status = Status::Idle;
                self.frame.completed = true;
                self.frame.seekable = false;
                self.frame.output = None;
                self.frame.source = None;
                self.stop()
            }
            Command::Prefetch {
                entries,
                near_end,
                preference,
                revision,
            } => {
                self.set_preparation_revision(revision);
                if self.frame.sleep_halted || self.room.active {
                    return;
                }
                if self.prefetch.is_none() && !entries.is_empty() {
                    self.prefetch = Prefetch::spawn().ok();
                }
                if let Some(prefetch) = &mut self.prefetch {
                    prefetch.replace(entries, near_end, preference);
                }
                return;
            }
            Command::Pause(paused) => self.pause(paused),
            Command::SetSleepTimer(timer) => {
                self.set_sleep_timer(timer);
                return;
            }
            Command::StopForVideo(reply) => {
                self.clear_preparation();
                self.frame.sleep_timer = None;
                self.frame.sleep_halted = false;
                let handoff = self.frame.handoff.take();
                let position = handoff
                    .map(|handoff| handoff.outgoing_position)
                    .or_else(|| {
                        (self.opening.is_some()
                            || self.file.is_some()
                            || self.soloist.is_some()
                            || self.dlna.active.is_some())
                        .then_some(self.frame.position)
                    });
                let stopped_remotely = self.stop_cast_for_video(reply.clone(), position);
                let stopped = self.stop();
                if let Some(handoff) = handoff {
                    self.frame.position = handoff.outgoing_position;
                    self.frame.duration = Some(handoff.outgoing_position).filter(|time| *time > 0.);
                    self.frame.listened = handoff.outgoing_listened;
                }
                self.frame.renderer = None;
                self.mpv = None;
                self.frame.status = Status::Idle;
                self.frame.completed = false;
                self.frame.seekable = false;
                self.frame.output = None;
                self.frame.source = None;
                if !stopped_remotely {
                    let _ = reply.try_send(stopped.map(|()| position));
                }
                return;
            }
            Command::Equalizer(settings) => self.set_equalizer(*settings),
            Command::Normalization(normalization) => self.set_normalization(normalization),
            Command::OutputMode(mode) => self.set_output_mode(mode),
            Command::Seek(seconds) if self.frame.handoff.is_none() => self.seek(seconds),
            Command::Seek(_) => Ok(()),
            Command::Volume(volume) => self.volume(volume),
            Command::Devices => {
                self.discover_renderers(sender);
                self.devices()
            }
            Command::Device(device) if device.starts_with("dlna:") => {
                self.select_renderer(&device, sender)
            }
            Command::Device(device) if self.dlna.active.is_some() => self.return_from_cast(&device),
            Command::Device(device) => {
                self.separate_listening(Instant::now());
                self.frame.renderer = None;
                self.select_device(&device)
            }
        };
        if let Err(error) = result {
            self.frame.error = Some(error);
        }
    }

    fn mpv(&mut self) -> Result<&Mpv, String> {
        if self.mpv.is_none() {
            let mpv = Mpv::open()?;
            let _ = mpv.set_option(c"audio-exclusive", self.output_mode.mpv_exclusive());
            mpv.set_option(c"gapless-audio", self.output_mode.mpv_gapless())?;
            mpv.set(c"volume", &self.internal_volume().to_string())?;
            if self.frame.device != DEFAULT_AUDIO_DEVICE {
                let selected = mpv
                    .devices()?
                    .iter()
                    .any(|device| device.id == self.frame.device)
                    && mpv.set(c"audio-device", &self.frame.device).is_ok();
                if !selected {
                    mpv.set(c"audio-device", DEFAULT_AUDIO_DEVICE)?;
                }
                self.frame.device = mpv
                    .string(c"audio-device")
                    .ok_or("libmpv не подтвердил устройство вывода.")?;
            }
            if let Err(error) = self.apply_equalizer(&mpv) {
                self.frame.error = Some(error);
            }
            if let Err(error) = self.apply_level_processing(&mpv) {
                self.frame.error = Some(error);
            }
            self.mpv = Some(mpv);
        }
        self.mpv
            .as_ref()
            .ok_or_else(|| crate::tr!("playback.mpv-unavailable").into())
    }

    fn stop(&mut self) -> Result<(), String> {
        self.history_start = None;
        self.separate_listening(Instant::now());
        self.pending = None;
        self.stop_input()
    }

    fn stop_input(&mut self) -> Result<(), String> {
        self.cancel_transition();
        self.frame.sound.decoded_signal = None;
        self.frame.sound.output_signal = None;
        self.frame.sound.audio_profile = None;
        self.frame.mode = None;
        self.frame.exclusive = AudioSupport::Unknown;
        self.frame.bit_perfect = AudioSupport::Unknown;
        self.frame.paused_source = None;
        self.opening = None;
        if let Some(cancelled) = self.cancelled.take() {
            cancelled.store(true, Ordering::Release);
        }
        let cast_stopped = self.stop_cast();
        if let Some(soloist) = &mut self.soloist {
            soloist.stop_and_wait()?;
            self.soloist = None;
            self.signals.soloist.store(false, Ordering::SeqCst);
        }
        if self.mpv.as_ref().is_some_and(Mpv::has_staged_audio) {
            self.mpv = None;
        }
        if let Some(file) = self.file.take()
            && let Some(mpv) = &self.mpv
        {
            if let Err(error) = mpv.command(&["stop"]) {
                self.mpv = None;
                return Err(error);
            }
            drop(file);
        }
        cast_stopped
    }

    fn fail(&mut self, error: Failure) {
        self.clear_room_action();
        self.frame.room_ready = false;
        self.frame.room_paused = true;
        self.frame.room_seeking = false;
        self.frame.room_buffering = false;
        self.frame.sleep_timer = self
            .frame
            .sleep_timer
            .filter(|timer| matches!(timer, SleepTimer::Deadline { .. }));
        let shutdown = self.stop().err();
        self.frame.soloist_setup_required = matches!(error, Failure::SoloistSetup(_));
        let error = error.into_message();
        self.frame.sound.reason = Some(error.clone());
        self.frame.status = Status::Failed(error.clone());
        if let Some(shutdown) = shutdown.filter(|shutdown| shutdown != &error) {
            self.frame.error = Some(shutdown);
        }
        self.frame.seekable = false;
        self.frame.output = None;
        self.frame.source = None;
        self.frame.sound.quality = None;
    }

    fn finish(&mut self) {
        self.finish_history(ListeningOutcome::Completed);
        let now = Instant::now();
        if self.end_sleep_armed()
            || self
                .frame
                .sleep_timer
                .is_some_and(|timer| timer.elapsed(now))
        {
            self.frame.sleep_timer = None;
            self.frame.sleep_halted = true;
        }
        self.clear_room_action();
        self.frame.room_paused = true;
        self.frame.room_seeking = false;
        self.frame.room_buffering = false;
        self.frame.status = Status::Idle;
        if let Err(error) = self.stop() {
            self.fail(error.into());
            return;
        }
        self.frame.position = self.frame.duration.unwrap_or(self.frame.position);
        self.frame.completed = true;
        self.frame.seekable = false;
        self.frame.output = None;
    }

    fn poll(&mut self) {
        if self
            .file
            .as_ref()
            .and_then(|file| file.relay.as_ref())
            .is_some_and(Relay::stopped)
        {
            self.start_failed(crate::tr!("playback.changed-opensubsonic").into());
            return;
        }
        while let Some(event) = self.mpv.as_ref().and_then(Mpv::next_event) {
            let result = self.event(event);
            if let Err(error) = result {
                self.start_failed(error.into());
            }
        }
        self.poll_transition();
        if let Some(soloist) = &mut self.soloist {
            match soloist.poll() {
                Ok(Some(state)) => {
                    self.listening
                        .soloist_position(state.seek_sequence, Instant::now());
                    self.opening = None;
                    self.frame.duration = Some(state.duration);
                    self.frame.position = state.position;
                    self.frame.volume = f64::from(state.volume) / 100.;
                    self.frame.seekable = true;
                    self.frame.output = Some("soloist".into());
                    if state.at_end {
                        self.finish();
                    } else {
                        self.update_status(state.paused, state.buffering);
                    }
                }
                Ok(None) => {}
                Err(error) => self.start_failed(error),
            }
        }
        if self.opening_expired() {
            self.start_failed(crate::tr!("playback.start-timeout").into());
        }
    }

    fn event(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::StartHook(hook) => self.guard_transition_start(hook)?,
            Event::Volume(value) if self.soloist.is_none() && self.dlna.active.is_none() => {
                self.frame.volume = (value / 100.).clamp(0., 1.);
            }
            Event::Devices => {
                let devices = self.mpv.as_ref().and_then(|mpv| mpv.devices().ok());
                if let Some(devices) = devices {
                    self.update_devices(devices);
                }
            }
            Event::Device => {
                if let Some(device) = self
                    .mpv
                    .as_ref()
                    .and_then(|mpv| mpv.string(c"audio-device"))
                {
                    if device != self.frame.device {
                        self.separate_listening(Instant::now());
                        self.cancel_transition();
                        self.frame.exclusive = AudioSupport::Unknown;
                        self.frame.bit_perfect = AudioSupport::Unknown;
                        self.skip_audio_change = true;
                    }
                    self.sync_equalizer_for_output(device);
                }
            }
            Event::UnexpectedStop => {
                self.mpv = None;
                self.frame.device = DEFAULT_AUDIO_DEVICE.into();
                self.update_devices(Vec::new());
                if self.file.take().is_some() {
                    return Err(crate::tr!("playback.mpv-stopped").into());
                }
            }
            Event::Overflow => {
                return Err(crate::tr!("playback.mpv-lost-state").into());
            }
            _ => self.file_event(event)?,
        }
        Ok(())
    }

    fn file_event(&mut self, event: Event) -> Result<(), String> {
        if let Event::Start(id) = event
            && self.transition_start(id)?
        {
            return Ok(());
        }
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        match event {
            Event::Start(id) => file.started = id == file.id,
            Event::End { id, result } if id == file.id => {
                if let Some(mpv) = &self.mpv {
                    mpv.staged_audio_ended();
                }
                result?;
                if self.opening.is_some() {
                    return Err(crate::tr!("playback.source-ended").into());
                }
                if !self.transition_end()? {
                    self.finish();
                }
            }
            Event::Loaded if file.started => file.mark_loaded(),
            Event::Restarted
                if file.loaded
                    && self.opening.is_some()
                    && (!self.room.active
                        || self.mpv.as_ref().and_then(Mpv::current_playlist_id)
                            == Some(file.id)) =>
            {
                let mpv = self
                    .mpv
                    .as_ref()
                    .ok_or(crate::tr!("playback.mpv-unavailable"))?;
                let output = mpv
                    .playback_output()
                    .ok_or(crate::tr!("playback.no-active-output"))?;
                update_audio_observation(
                    &mut self.frame,
                    Some(output),
                    mpv.source_quality(),
                    mpv.decoded_signal(),
                    mpv.output_signal(),
                    file.quality_hint.as_ref(),
                );
                // A replacement can leave the observed properties unchanged.
                // Read initial values explicitly after the new entry has started.
                self.frame.duration = mpv.double(c"duration").filter(|value| *value > 0.);
                self.frame.seekable = mpv.flag(c"seekable").unwrap_or(false);
                self.frame.position = mpv.double(c"time-pos").unwrap_or_default().max(0.);
                file.paused = mpv.flag(c"pause").unwrap_or(false);
                file.buffering = mpv.flag(c"paused-for-cache").unwrap_or(false);
                #[cfg(test)]
                {
                    self.frame.test_audio_format = mpv
                        .string(c"audio-codec-name")
                        .zip(mpv.double(c"audio-params/samplerate"))
                        .zip(mpv.double(c"audio-out-params/samplerate"))
                        .map(|((codec, decoded), output)| (codec, decoded, output));
                }
                self.opening = None;
                let (paused, buffering) = (file.paused, file.buffering);
                self.update_status(paused, buffering);
                self.confirm_output();
                if self.room.active {
                    self.frame.room_ready = true;
                }
            }
            Event::Seek if file.started && file.loaded && self.opening.is_none() => {
                self.begin_local_seek();
            }
            Event::Restarted
                if file.loaded
                    && self.listening.mpv_seek_pending()
                    && (!self.room.active
                        || self.mpv.as_ref().and_then(Mpv::current_playlist_id)
                            == Some(file.id)) =>
            {
                if let Some(position) = self.mpv.as_ref().and_then(|mpv| mpv.double(c"time-pos")) {
                    self.frame.position = position.max(0.);
                }
                self.listening.landed();
                self.frame.room_seeking = false;
            }
            Event::AudioChanged if file.loaded && self.opening.is_none() => {
                if let Some(mpv) = &self.mpv {
                    update_audio_observation(
                        &mut self.frame,
                        mpv.playback_output(),
                        mpv.source_quality(),
                        mpv.decoded_signal(),
                        mpv.output_signal(),
                        file.quality_hint.as_ref(),
                    );
                }
                self.transition_audio_changed();
                if std::mem::take(&mut self.skip_audio_change) {
                    return Ok(());
                }
                self.confirm_output();
            }
            Event::Position(position) if file.started && !self.frame.room_seeking => {
                self.frame.position = position.max(0.);
            }
            Event::Duration(duration) if file.started => {
                self.frame.duration = duration.filter(|value| *value > 0.)
            }
            Event::Seekable(seekable) if file.started => self.frame.seekable = seekable,
            Event::Paused(paused) if file.started => {
                file.paused = paused;
                let buffering = file.buffering;
                if paused
                    && !self.frame.room_seeking
                    && let Some(position) =
                        self.mpv.as_ref().and_then(|mpv| mpv.double(c"time-pos"))
                {
                    self.frame.position = position.max(0.);
                }
                if self.dlna.active.is_none() {
                    self.update_status(paused, buffering);
                }
            }
            Event::Buffering(buffering) if file.started => {
                file.buffering = buffering;
                let paused = file.paused;
                if self.dlna.active.is_none() {
                    self.update_status(paused, buffering);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn update_status(&mut self, paused: bool, buffering: bool) {
        let was_playing = self.frame.status == Status::Playing;
        self.frame.status = if self.opening.is_some() || buffering {
            Status::Loading
        } else if paused {
            Status::Paused
        } else {
            Status::Playing
        };
        self.mark_started();
        if was_playing != (self.frame.status == Status::Playing) {
            let now = Instant::now();
            self.sample_listening(now);
            if was_playing {
                self.publish_listening(now, true);
            }
        }
    }

    fn pause(&mut self, paused: bool) -> Result<(), String> {
        if self.dlna.active.is_some() {
            self.cast_action(cast::Action::Pause(paused))
        } else if let Some(soloist) = &self.soloist {
            soloist.set_paused(paused)
        } else if self.file.is_some() {
            self.mpv()?
                .set(c"pause", if paused { "yes" } else { "no" })?;
            self.pause_transition(paused)
        } else {
            Ok(())
        }
    }

    fn begin_local_seek(&mut self) {
        self.listening.mpv_seeking();
        self.cancel_transition();
    }

    fn seek(&mut self, seconds: f64) -> Result<(), String> {
        if self.dlna.active.is_some() {
            self.cast_action(cast::Action::Seek(seconds))?;
            self.listening.cast_seek(Instant::now());
        } else if let Some(soloist) = &self.soloist {
            soloist.seek(seconds, self.frame.sequence)?;
            self.listening
                .soloist_seek(self.frame.sequence, Instant::now());
        } else if self.file.is_some() {
            self.mpv()?
                .command(&["seek", &seconds.to_string(), "absolute+exact"])?;
            self.begin_local_seek();
        }
        Ok(())
    }

    fn volume(&mut self, volume: f64) -> Result<(), String> {
        if self.output_mode.bypasses_dsp() && self.soloist.is_none() && self.dlna.active.is_none() {
            self.frame.volume = 1.;
            return Ok(());
        }
        let volume = Self::percent(volume);
        if self.dlna.active.is_some() {
            self.cast_action(cast::Action::Volume(volume))
        } else if let Some(soloist) = &self.soloist {
            soloist.set_volume(volume)
        } else {
            let volume = volume.to_string();
            let mpv = self.mpv()?;
            mpv.set(c"volume", &volume)?;
            let confirmed = mpv
                .double(c"volume")
                .ok_or("libmpv не подтвердил громкость.")?;
            self.frame.volume = (confirmed / 100.).clamp(0., 1.);
            self.transition_volume(&volume)
        }
    }

    fn set_output_mode(&mut self, mode: OutputMode) -> Result<(), String> {
        self.frame.output_mode = mode;
        if self.output_mode == mode {
            return Ok(());
        }
        self.output_mode = mode;
        self.frame.exclusive = AudioSupport::Unknown;
        self.frame.bit_perfect = AudioSupport::Unknown;
        self.cancel_transition();
        if self.file.is_some() {
            self.skip_audio_change = true;
        }
        if let Some(mpv) = &self.mpv {
            self.apply_output_mode(mpv)?;
        }
        Ok(())
    }

    fn apply_output_mode(&self, mpv: &Mpv) -> Result<(), String> {
        let _ = mpv.set_option(c"audio-exclusive", self.output_mode.mpv_exclusive());
        mpv.set_option(c"gapless-audio", self.output_mode.mpv_gapless())?;
        if self.output_mode.bypasses_dsp() {
            mpv.set(c"volume", "100")?;
        } else {
            mpv.set(c"volume", &Self::percent(self.frame.volume).to_string())?;
        }
        let level = self.apply_level_processing(mpv);
        let equalizer = self.apply_equalizer(mpv);
        level.and(equalizer)
    }

    fn replaygain_option(&self) -> &'static std::ffi::CStr {
        if self.output_mode.bypasses_dsp() {
            c"no"
        } else {
            self.transition.preferences.replay_gain.mpv_option()
        }
    }

    fn confirm_output(&mut self) {
        let Some(mpv) = &self.mpv else {
            self.frame.exclusive = AudioSupport::Unknown;
            self.frame.bit_perfect = AudioSupport::Unknown;
            return;
        };
        let Some(output) = self.frame.output.clone() else {
            self.frame.exclusive = AudioSupport::Unknown;
            self.frame.bit_perfect = AudioSupport::Unknown;
            return;
        };
        let Some(backend) = exclusive_backend(&output) else {
            self.frame.exclusive = AudioSupport::Unknown;
            self.frame.bit_perfect = AudioSupport::Unknown;
            return;
        };
        self.frame.exclusive = if backend {
            AudioSupport::known(
                !self.output_mode.exclusive() || mpv.flag(c"audio-exclusive") == Some(true),
            )
        } else {
            AudioSupport::Unavailable
        };
        let bypassed = self.output_mode.bypasses_dsp()
            && mpv.flag(c"mute") == Some(false)
            && mpv.double(c"volume") == Some(100.)
            && mpv
                .string(c"af")
                .is_some_and(|filters| filters.trim().is_empty())
            && mpv.string(c"replaygain").as_deref() == Some("no");
        self.frame.bit_perfect = match self.frame.exclusive {
            AudioSupport::Available if bypassed => SignalFormat::software_match(
                self.frame.sound.decoded_signal.as_ref(),
                self.frame.sound.output_signal.as_ref(),
            ),
            AudioSupport::Available | AudioSupport::Unavailable => AudioSupport::Unavailable,
            AudioSupport::Unknown => AudioSupport::Unknown,
        };
    }

    fn devices(&mut self) -> Result<(), String> {
        let devices = self.mpv()?.devices()?;
        self.update_devices(devices);
        Ok(())
    }

    fn select_device(&mut self, id: &str) -> Result<(), String> {
        if self.soloist.is_some() {
            return Err(crate::tr!("playback.soloist-system-output").into());
        }
        let mpv = self.mpv()?;
        if !mpv.devices()?.iter().any(|device| device.id == id) {
            return Err(crate::tr!("playback.output-unavailable").into());
        }
        mpv.set(c"audio-device", id)?;
        let device = mpv
            .string(c"audio-device")
            .ok_or("libmpv не подтвердил устройство вывода.")?;
        self.frame.exclusive = AudioSupport::Unknown;
        self.frame.bit_perfect = AudioSupport::Unknown;
        self.skip_audio_change = true;
        self.sync_equalizer_for_output(device);
        Ok(())
    }

    fn percent(volume: f64) -> u32 {
        (volume * 100.).round() as u32
    }

    fn internal_volume(&self) -> u32 {
        if self.output_mode.bypasses_dsp() {
            100
        } else {
            Self::percent(self.frame.volume)
        }
    }
}

fn update_audio_observation(
    frame: &mut Frame,
    output: Option<String>,
    quality: Option<AudioQuality>,
    decoded_signal: Option<SignalFormat>,
    output_signal: Option<SignalFormat>,
    quality_hint: Option<&AudioQuality>,
) {
    frame.sound.quality = quality.map(|quality| quality.with_provenance(quality_hint));
    frame.sound.decoded_signal = decoded_signal;
    frame.sound.output_signal = if output.is_some() {
        output_signal
    } else {
        None
    };
    frame.output = output;
}

#[cfg(test)]
#[test]
fn audio_observation_drops_unavailable_values_and_accepts_recovery() {
    let mut frame = Frame::default();
    let lossless = AudioQuality::new("flac".into(), Some(800_000), 96_000);
    let lossy = AudioQuality::new("aac".into(), Some(256_000), 48_000);
    let signal = SignalFormat {
        sample_format: "s16".into(),
        sample_rate_hz: 48_000,
        channels: 2,
        channel_layout: Some("stereo".into()),
    };

    update_audio_observation(
        &mut frame,
        Some("wasapi".into()),
        Some(lossless.clone()),
        Some(signal.clone()),
        Some(signal.clone()),
        None,
    );
    assert_eq!(frame.sound.quality.as_ref(), Some(&lossless));

    update_audio_observation(
        &mut frame,
        None,
        None,
        None,
        Some(signal.clone()),
        Some(&lossless),
    );
    assert_eq!(frame.sound.quality, None);
    assert_eq!(frame.sound.decoded_signal, None);
    assert_eq!(frame.sound.output_signal, None);
    assert_eq!(frame.output, None);

    update_audio_observation(
        &mut frame,
        None,
        Some(lossy.clone()),
        None,
        Some(signal.clone()),
        None,
    );
    assert_eq!(frame.sound.quality.as_ref(), Some(&lossy));
    assert_eq!(frame.sound.output_signal, None);
    assert_eq!(frame.output, None);

    update_audio_observation(
        &mut frame,
        Some("wasapi".into()),
        Some(lossy.clone()),
        Some(signal.clone()),
        Some(signal.clone()),
        None,
    );
    assert_eq!(frame.sound.quality, Some(lossy));
    assert_eq!(frame.sound.decoded_signal.as_ref(), Some(&signal));
    assert_eq!(frame.sound.output_signal, Some(signal));
    assert_eq!(frame.output.as_deref(), Some("wasapi"));
}

#[cfg(test)]
#[test]
fn video_stop_returns_the_position_of_the_adopted_occurrence() {
    use crate::playback::transitions::TransitionHandoff;

    for (adopted, expected) in [(true, 3.5), (false, 20.)] {
        let mut driver = Driver {
            frame: Frame {
                handoff: Some(TransitionHandoff {
                    entry_id: 2,
                    outgoing_position: 20.,
                    outgoing_listened: Duration::from_secs(12),
                    source_revision: 0,
                }),
                position: 3.5,
                duration: Some(90.),
                ..Frame::default()
            },
            opening: Some(Instant::now()),
            ..Driver::default()
        };
        let (commands, _) = mpsc::channel();
        if adopted {
            driver.handle(Command::AdoptTransition, &commands);
        }
        let (reply, stopped) = async_channel::bounded(1);
        driver.handle(Command::StopForVideo(reply), &commands);

        assert_eq!(
            stopped.try_recv().unwrap().unwrap(),
            Some(expected),
            "adopted={adopted}"
        );
        assert!(driver.frame.handoff.is_none());
        assert_eq!(driver.frame.position, expected);
        assert_eq!(driver.frame.duration, Some(if adopted { 90. } else { 20. }));
    }
}

#[cfg(test)]
#[test]
fn bit_perfect_forces_unity_internal_volume_for_new_files() {
    let mut driver = Driver::default();
    driver.frame.volume = 0.42;
    assert_eq!(driver.internal_volume(), 42);
    driver.set_output_mode(OutputMode::BitPerfect).unwrap();
    assert_eq!(driver.internal_volume(), 100);
    driver.set_output_mode(OutputMode::Shared).unwrap();
    assert_eq!(driver.internal_volume(), 42);
}

#[cfg(test)]
#[test]
fn output_mode_updates_state_without_starting_the_engine() {
    let mut driver = Driver::default();
    driver.frame.volume = 0.42;
    driver.set_output_mode(OutputMode::BitPerfect).unwrap();
    assert_eq!(driver.frame.output_mode, OutputMode::BitPerfect);
    assert_eq!(driver.frame.exclusive, AudioSupport::Unknown);
    assert_eq!(driver.frame.bit_perfect, AudioSupport::Unknown);
    assert!((driver.frame.volume - 0.42).abs() < 1e-9);
    assert!(driver.mpv.is_none());
    driver.set_output_mode(OutputMode::Shared).unwrap();
    assert_eq!(driver.frame.output_mode, OutputMode::Shared);
    assert!(driver.mpv.is_none());
}

#[cfg(test)]
#[test]
fn repeating_the_same_output_mode_does_not_reset_confirmation() {
    let mut driver = Driver::default();
    driver.set_output_mode(OutputMode::BitPerfect).unwrap();
    driver.frame.exclusive = AudioSupport::Available;
    driver.frame.bit_perfect = AudioSupport::Available;
    driver.skip_audio_change = false;
    driver.set_output_mode(OutputMode::BitPerfect).unwrap();
    assert_eq!(driver.frame.output_mode, OutputMode::BitPerfect);
    assert_eq!(driver.frame.exclusive, AudioSupport::Available);
    assert_eq!(driver.frame.bit_perfect, AudioSupport::Available);
    assert!(!driver.skip_audio_change);
}

#[cfg(test)]
#[test]
fn rapid_plays_keep_both_final_checkpoints_before_the_player_reads_them() {
    use std::collections::BTreeMap;

    use crate::{
        playback::{SoundSource, tests::entry},
        playlist::Media,
    };

    let now = Instant::now();
    let (sender, _receiver) = mpsc::channel();
    let first = entry(0, None);
    let second = entry(1, Some(Media::File("missing-fixture.mp3".into())));
    let mut driver = Driver {
        measured_play: Some(MeasuredPlay::new(first, None, None, now)),
        frame: Frame {
            source: Some(SoundSource::LocalFile),
            status: Status::Playing,
            ..Frame::default()
        },
        ..Driver::default()
    };

    driver.sample_listening(now - Duration::from_secs(2));
    driver.frame.position = 0.25;
    driver.sample_listening(now - Duration::from_secs(1));
    driver.publish_listening(now, true);
    driver.frame.position = 0.5;
    driver.handle(
        Command::Load {
            entry: Box::new(second),
            position: 0.,
            requested_at: now,
            transition_preferences: Default::default(),
            prefer_uncensored: false,
            output_mode: crate::playback::OutputMode::Shared,
            automatic: false,
            launch: ListeningLaunch::Ordinary,
            source_start: Default::default(),
            preparation_revision: Default::default(),
        },
        &sender,
    );

    let file = tempfile::NamedTempFile::new().unwrap();
    let second = entry(1, Some(Media::File(file.path().to_path_buf())));
    let source = resolve::local_file(&second).unwrap().unwrap();
    driver.transition_source(second, source, None, Default::default());
    driver.opening = None;
    driver.update_status(false, false);
    driver.frame.position = 0.75;
    driver.sample_listening(now + Duration::from_secs(1));
    driver.finish();

    let pending = driver.signals.listening.lock().unwrap();
    let mut totals: BTreeMap<_, u64> = BTreeMap::new();
    for (key, checkpoint) in pending.iter() {
        *totals.entry((&key.0, &checkpoint.track.title)).or_default() += checkpoint.listened_ms;
    }
    assert_eq!(totals.len(), 2);
    assert!(
        totals
            .iter()
            .any(|((_, title), time)| *title == "Recording 0" && *time >= 499 && *time <= 500)
    );
    assert!(
        totals
            .iter()
            .any(|((_, title), time)| *title == "Recording 1" && *time >= 749 && *time <= 750)
    );
}

#[cfg(test)]
#[test]
fn listening_checkpoint_acknowledges_after_the_final_frame_and_measurement() {
    use super::Worker;
    use crate::playback::{SoundSource, tests::entry};

    let worker = Worker::spawn_with_driver(1., |sender, receiver, output, signals, volume| {
        let now = Instant::now();
        let mut driver = Driver {
            signals,
            measured_play: Some(MeasuredPlay::new(entry(0, None), None, None, now)),
            frame: Frame {
                source: Some(SoundSource::LocalFile),
                output: Some("fixture".into()),
                status: Status::Playing,
                volume,
                ..Frame::default()
            },
            ..Driver::default()
        };
        driver.sample_listening(now - Duration::from_secs(1));
        driver.frame.position = 0.75;
        run_driver(driver, sender, receiver, output);
    })
    .unwrap();

    assert!(matches!(
        worker.checkpoint_listening().unwrap().recv_blocking(),
        Ok(Ok(()))
    ));
    let stopped = worker.frames.try_recv().unwrap();
    assert!(stopped.checkpoint_stopped);
    assert_eq!(stopped.status, Status::Idle);
    assert_eq!(stopped.position, 0.75);
    assert_eq!(stopped.output, None);
    let measured: u64 = worker
        .take_listening_checkpoints()
        .iter()
        .map(|sample| sample.listened_ms)
        .sum();
    assert!((749..=750).contains(&measured));

    worker
        .send(
            1,
            1,
            Command::Load {
                entry: Box::new(entry(1, None)),
                position: 0.,
                requested_at: Instant::now(),
                transition_preferences: Default::default(),
                prefer_uncensored: false,
                output_mode: crate::playback::OutputMode::Shared,
                automatic: false,
                launch: ListeningLaunch::Ordinary,
                source_start: Default::default(),
                preparation_revision: Default::default(),
            },
        )
        .unwrap();
    assert!(matches!(
        worker.checkpoint_listening().unwrap().recv_blocking(),
        Ok(Ok(()))
    ));
    let still_stopped = worker.frames.try_recv().unwrap();
    assert_eq!(still_stopped.generation, 1);
    assert_eq!(still_stopped.status, Status::Idle);
    assert!(worker.take_listening_checkpoints().is_empty());
}
