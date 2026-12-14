mod profile;
mod wire;

pub(crate) use profile::probe_managed_soloist;

use std::{
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use librespot_core::SpotifyUri;
use serde_json::json;

use crate::soloist::{PlaybackSession, pairing::check_paired_account};
use profile::{auth_status, sign_in_required};
use wire::{Client, Status, WireState};

use super::worker::Failure;

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(650);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
const START_TIMEOUT: Duration = Duration::from_secs(9);
const DURATION_TOLERANCE_MS: u64 = 2_000;
const START_POSITION_TOLERANCE: f64 = 2.0;
const SEEK_CONFIRMATION_TOLERANCE_MS: u64 = 50;

fn disconnected() -> &'static str {
    crate::tr!("soloist.playback-disconnected")
}
fn wire_error() -> &'static str {
    crate::tr!("soloist.playback-connection-lost")
}
fn command_error() -> &'static str {
    crate::tr!("soloist.playback-command-rejected")
}
fn unavailable() -> &'static str {
    crate::tr!("soloist.full-playback-unconfirmed")
}

static PLAYING: Mutex<()> = Mutex::new(());

fn lock_playing(
    cancelled: &dyn Fn() -> bool,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        if cancelled() {
            return Err(command_error().into());
        }
        match PLAYING.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(POLL_INTERVAL);
            }
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(_) => return Err(command_error().into()),
        }
    }
}

#[derive(Clone)]
pub(super) struct SoloistAudio {
    session: PlaybackSession,
    account: String,
    uri: String,
    expected_duration: Option<u64>,
}

#[derive(Clone, Copy)]
pub(super) enum Preparation {
    Playback,
    Prefetch,
}

#[derive(Clone, Copy)]
pub(super) struct SoloistState {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub at_end: bool,
    pub seek_sequence: Option<u64>,
    pub volume: u32,
}

type Update = Arc<Mutex<Option<Result<SoloistState, Failure>>>>;

#[derive(Clone, Default)]
struct Release {
    requested: bool,
    restore_volume: Option<(u32, String)>,
}

impl Release {
    fn pending(&self) -> bool {
        self.requested || self.restore_volume.is_some()
    }
}

pub(super) struct SoloistPlayback {
    audio: SoloistAudio,
    commands: SyncSender<Control>,
    stopped: Arc<AtomicBool>,
    update: Update,
    release: Arc<Mutex<Release>>,
    worker: Option<JoinHandle<Result<(), Failure>>>,
}

#[derive(Clone, Copy)]
enum Control {
    Paused(bool),
    Seek(f64, u64),
    Volume(u32),
}

#[cfg(all(test, windows, feature = "capture"))]
fn muted_live_test() -> bool {
    std::env::var("MEDIADEKA_MUTED_SOLOIST_TEST").as_deref() == Ok("1")
}

impl SoloistAudio {
    pub(super) fn prepare(
        uri: SpotifyUri,
        expected_duration: Option<u64>,
        account: String,
        cancelled: &AtomicBool,
        preparation: Preparation,
    ) -> Result<Self, Failure> {
        if !matches!(uri, SpotifyUri::Track { .. }) {
            return Err(crate::tr!("soloist.playback-track-id-required").into());
        }
        let session = profile::prepare(&account, cancelled, preparation)?;
        Ok(Self {
            session,
            account,
            uri: uri.to_uri(),
            expected_duration,
        })
    }

    pub(super) fn start(
        &self,
        volume: u32,
        position: f64,
        paused: bool,
    ) -> Result<SoloistPlayback, String> {
        #[cfg(all(test, windows, feature = "capture"))]
        if muted_live_test() && (volume != 0 || !self.session.owned_by_current_process()) {
            return Err("The muted test requires an owned Soloist and zero volume.".into());
        }
        let (commands, receiver) = mpsc::sync_channel(32);
        let stopped = Arc::new(AtomicBool::new(false));
        let update = Arc::new(Mutex::new(None));
        let release = Arc::new(Mutex::new(Release::default()));
        let worker_update = update.clone();
        let worker_stopped = stopped.clone();
        let worker_release = release.clone();
        let audio = self.clone();
        let worker = thread::Builder::new()
            .name("spotify-soloist".into())
            .spawn(move || {
                let cancelled = || worker_stopped.load(Ordering::Acquire);
                let result = audio.play(
                    Start {
                        volume: volume.min(100),
                        position: position.max(0.0),
                        paused,
                    },
                    &receiver,
                    &worker_update,
                    &worker_release,
                    &cancelled,
                );
                if let Err(error) = &result
                    && !cancelled()
                    && let Ok(mut update) = worker_update.lock()
                {
                    *update = Some(Err(error.clone()));
                }
                result
            })
            .map_err(|_| crate::tr!("soloist.playback-control-start-failed").to_owned())?;
        Ok(SoloistPlayback {
            audio: self.clone(),
            commands,
            stopped,
            update,
            release,
            worker: Some(worker),
        })
    }

    fn play(
        &self,
        start: Start,
        receiver: &Receiver<Control>,
        update: &Update,
        release: &Mutex<Release>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        let _guard = lock_playing(cancelled)?;
        if self.session.owned_exited() {
            return Err(Failure::SoloistSetup(disconnected().into()));
        }
        let mut client = Client::connect(self.session.endpoint).map_err(Failure::SoloistSetup)?;
        if !auth_status(&mut client, cancelled).map_err(Failure::SoloistSetup)? {
            return Err(Failure::SoloistSetup(sign_in_required().into()));
        }
        client.wait(CONNECT_TIMEOUT, cancelled, |state| {
            state.logged_in == Some(false) || state.complete
        })?;
        if client.state.logged_in != Some(true) {
            return Err(Failure::SoloistSetup(sign_in_required().into()));
        }
        check_paired_account(&self.session.data, &self.account)
            .map_err(|error| Failure::SoloistSetup(error.message().into()))?;
        let result = self
            .arm(&mut client, start, cancelled, release)
            .and_then(|()| self.monitor(&mut client, receiver, update, cancelled));
        self.release(Some(&mut client), release)?;
        result
    }

    fn release(&self, client: Option<&mut Client>, state: &Mutex<Release>) -> Result<(), String> {
        let pending = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if !pending.pending() {
            return Ok(());
        }
        let release = |client: &mut Client| -> Result<(), String> {
            client.refresh()?;
            client.wait(
                CONNECT_TIMEOUT,
                || false,
                |state| {
                    state.complete
                        && (state.released_track(&self.uri)
                            || state.logged_in == Some(true)
                                && state.status.advancing()
                                && state.uri == self.uri)
                },
            )?;
            if client.state.signed_out_and_idle() {
                return Ok(());
            }
            check_paired_account(&self.session.data, &self.account)
                .map_err(|error| error.message().to_owned())?;
            if pending.requested && client.state.uri == self.uri && client.state.status.advancing()
            {
                client.send("pause", json!({}))?;
                client.wait(
                    CONNECT_TIMEOUT,
                    || false,
                    |state| state.released_track(&self.uri),
                )?;
            }
            if let Some((volume, previous_uri)) = &pending.restore_volume
                && *volume != 0
                && client.state.volume == Some(0)
                && (client.state.uri == *previous_uri
                    || pending.requested && client.state.uri == self.uri)
            {
                client.send("set_volume", json!({"volume": volume}))?;
                client.wait(
                    CONNECT_TIMEOUT,
                    || false,
                    |state| state.volume == Some(*volume),
                )?;
            }
            Ok(())
        };
        if !self.session.owned_exited()
            && !client.is_some_and(|client| release(client).is_ok())
            && !self.session.owned_exited()
            && let Err(error) =
                Client::connect(self.session.endpoint).and_then(|mut client| release(&mut client))
            && !self.session.stop_owned()?
        {
            return Err(error);
        }
        *state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Release::default();
        Ok(())
    }

    fn arm(
        &self,
        client: &mut Client,
        start: Start,
        cancelled: &dyn Fn() -> bool,
        release: &Mutex<Release>,
    ) -> Result<(), Failure> {
        if cancelled() {
            return Err(command_error().into());
        }
        let volume = client.state.volume.ok_or(wire_error())?;
        #[cfg(all(test, windows, feature = "capture"))]
        if muted_live_test() && volume != 0 {
            return Err(Failure::Track(
                "The owned Soloist did not start at zero volume.".into(),
            ));
        }
        release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .restore_volume = Some((volume, client.state.uri.clone()));
        client.send("set_volume", json!({"volume": 0}))?;
        client.wait(COMMAND_TIMEOUT, cancelled, |state| state.volume == Some(0))?;
        if cancelled() {
            return Err(command_error().into());
        }
        release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .requested = true;
        client.send("play", json!({"uri": self.uri}))?;
        client
            .wait(START_TIMEOUT, cancelled, |state| {
                state.logged_in == Some(false)
                    || self.matches(state)
                        && state.status == Status::Playing
                        && state.position.speed > 0.0
                        && state.position.seconds() < START_POSITION_TOLERANCE
            })
            .map_err(|_| unavailable().to_owned())?;
        if client.state.logged_in != Some(true) {
            return Err(Failure::SoloistSetup(sign_in_required().into()));
        }

        if start.position > 0.0 {
            let target_ms = seek_ms(start.position, client.state.duration);
            client.send("seek", json!({"position_ms": target_ms}))?;
            client.wait(COMMAND_TIMEOUT, cancelled, |state| {
                self.matches(state) && state.position.milliseconds.abs_diff(target_ms) <= 500
            })?;
        }
        if start.paused {
            client.send("pause", json!({}))?;
            client.wait(COMMAND_TIMEOUT, cancelled, |state| {
                self.matches(state) && state.status == Status::Paused
            })?;
        }
        client.send("set_volume", json!({"volume": start.volume}))?;
        client.wait(COMMAND_TIMEOUT, cancelled, |state| {
            self.matches(state) && state.volume == Some(start.volume)
        })?;
        release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .restore_volume = None;
        Ok(())
    }

    fn monitor(
        &self,
        client: &mut Client,
        receiver: &Receiver<Control>,
        update: &Update,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        let mut previous = self.state(&client.state)?;
        let mut pending_seek: Option<(u64, u64, u64)> = None;
        let mut seek_sequence = None;
        publish(update, previous);
        while !cancelled() {
            client.tick()?;
            if client.state.logged_in != Some(true) {
                return Err(Failure::SoloistSetup(sign_in_required().into()));
            }
            if let Ok(mut state) = self.state(&client.state) {
                if let Some((sequence, revision, target)) = pending_seek
                    && client.state.position_revision != revision
                    && client.state.position.milliseconds.abs_diff(target)
                        <= SEEK_CONFIRMATION_TOLERANCE_MS
                {
                    seek_sequence = Some(sequence);
                    pending_seek = None;
                }
                state.seek_sequence = seek_sequence;
                if client.state.status == Status::Idle {
                    if state.at_end
                        || previous.duration - previous.position < START_POSITION_TOLERANCE
                    {
                        publish(
                            update,
                            SoloistState {
                                position: previous.position,
                                paused: true,
                                at_end: true,
                                ..state
                            },
                        );
                        return Ok(());
                    }
                    return Err(crate::tr!("soloist.playback-stopped").into());
                }
                previous = state;
                publish(update, state);
            } else if previous.duration - previous.position < START_POSITION_TOLERANCE {
                if client.state.status.advancing() {
                    client.send("pause", json!({}))?;
                }
                publish(
                    update,
                    SoloistState {
                        paused: true,
                        at_end: true,
                        ..previous
                    },
                );
                return Ok(());
            } else {
                return Err(crate::tr!("soloist.playback-track-changed").into());
            }
            for control in receiver.try_iter().take(32) {
                match control {
                    Control::Paused(paused) => {
                        client.send(if paused { "pause" } else { "play" }, json!({}))?;
                    }
                    Control::Seek(position, sequence) => {
                        let target = seek_ms(position, client.state.duration);
                        client.send("seek", json!({"position_ms": target}))?;
                        pending_seek = Some((sequence, client.state.position_revision, target));
                    }
                    Control::Volume(volume) => {
                        client.send("set_volume", json!({"volume": volume}))?
                    }
                }
            }
        }
        Ok(())
    }

    fn matches(&self, state: &WireState) -> bool {
        state.uri == self.uri
            && state.duration > 0
            && self.expected_duration.is_none_or(|expected| {
                expected == 0 || expected.abs_diff(state.duration) <= DURATION_TOLERANCE_MS
            })
    }

    fn state(&self, state: &WireState) -> Result<SoloistState, String> {
        if !self.matches(state) {
            return Err(unavailable().into());
        }
        let duration = state.duration as f64 / 1_000.0;
        let position = if state.status == Status::Playing {
            state.position.seconds()
        } else {
            state.position.milliseconds as f64 / 1_000.0
        }
        .clamp(0.0, duration);
        Ok(SoloistState {
            position,
            duration,
            paused: state.status == Status::Paused,
            buffering: state.status == Status::Buffering,
            at_end: state.status == Status::Idle && duration - position < START_POSITION_TOLERANCE,
            seek_sequence: None,
            volume: state.volume.ok_or(wire_error())?,
        })
    }
}

struct Start {
    volume: u32,
    position: f64,
    paused: bool,
}

impl SoloistPlayback {
    pub(super) fn poll(&mut self) -> Result<Option<SoloistState>, Failure> {
        if self.stopped.load(Ordering::Acquire) {
            return Ok(None);
        }
        self.update
            .lock()
            .map_err(|_| wire_error().to_owned())?
            .take()
            .transpose()
    }

    pub(super) fn seek(&self, position: f64, sequence: u64) -> Result<(), String> {
        self.send(Control::Seek(position, sequence))
    }

    pub(super) fn set_paused(&self, paused: bool) -> Result<(), String> {
        self.send(Control::Paused(paused))
    }

    pub(super) fn set_volume(&self, volume: u32) -> Result<(), String> {
        #[cfg(all(test, windows, feature = "capture"))]
        if muted_live_test() && volume != 0 {
            return Err("The muted test keeps Soloist at zero volume.".into());
        }
        self.send(Control::Volume(volume.min(100)))
    }

    pub(super) fn stop(&self) -> Result<(), String> {
        self.stopped.store(true, Ordering::Release);
        Ok(())
    }

    pub(super) fn stop_and_wait(&mut self) -> Result<(), String> {
        self.stop()?;
        if let Some(worker) = self.worker.take() {
            let result = worker.join().map_err(|_| wire_error().to_owned());
            if self
                .release
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pending()
            {
                return result?
                    .map_err(Failure::into_message)
                    .and(Err(wire_error().into()));
            }
            return Ok(());
        }
        let _guard = lock_playing(&|| false)?;
        self.audio.release(None, &self.release)
    }

    fn send(&self, command: Control) -> Result<(), String> {
        self.commands
            .try_send(command)
            .map_err(|_| command_error().into())
    }
}

impl Drop for SoloistPlayback {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn publish(update: &Update, state: SoloistState) {
    if let Ok(mut slot) = update.lock() {
        *slot = Some(Ok(state));
    }
}

fn seek_ms(position: f64, duration_ms: u64) -> u64 {
    ((position * 1000.0).round() as u64).min(duration_ms.saturating_sub(1))
}

#[cfg(test)]
#[test]
fn failed_soloist_release_remains_pending_across_stop_retries() {
    let profile = tempfile::tempdir().unwrap();
    let mut playback = SoloistPlayback {
        audio: SoloistAudio {
            session: PlaybackSession::unowned(
                "127.0.0.1:0".parse().unwrap(),
                profile.path().to_owned(),
            ),
            account: "fixture".into(),
            uri: "spotify:track:0On1SxfkvTOfzvjVgFLK7V".into(),
            expected_duration: None,
        },
        commands: mpsc::sync_channel(1).0,
        stopped: Arc::default(),
        update: Arc::default(),
        release: Arc::new(Mutex::new(Release {
            requested: true,
            restore_volume: None,
        })),
        worker: Some(thread::spawn(|| Err("unconfirmed stop".into()))),
    };

    assert_eq!(playback.stop_and_wait().unwrap_err(), "unconfirmed stop");
    assert!(playback.worker.is_none());
    assert!(playback.stop_and_wait().is_err());
    assert!(playback.release.lock().unwrap().requested);
}

#[cfg(test)]
#[test]
fn soloist_signout_requires_a_stopped_snapshot_without_the_pending_track() {
    let uri = "spotify:track:0On1SxfkvTOfzvjVgFLK7V";
    let mut wire = WireState::default();
    wire.event(&json!({"type": "auth_state", "logged_in": false}))
        .unwrap();
    assert!(!wire.released_track(uri));
    wire.event(&json!({"type": "playback_state", "status": "idle", "item": {"uri": uri}}))
        .unwrap();
    assert!(!wire.released_track(uri));
    wire.event(&json!({"type": "playback_state", "status": "unknown"}))
        .unwrap();
    assert!(!wire.released_track(uri));
    wire.event(&json!({"type": "playback_state", "status": "idle"}))
        .unwrap();
    assert!(wire.released_track(uri));
}

#[cfg(test)]
#[test]
fn soloist_reports_exact_track_duration_and_volume() {
    let uri = "spotify:track:0On1SxfkvTOfzvjVgFLK7V";
    let mut wire = WireState::default();
    wire.event(&json!({"type": "auth_state", "logged_in": true}))
        .unwrap();
    wire.event(&json!({
        "type": "playback_state", "status": "paused", "volume": 0,
        "item": {"uri": uri, "decorations": {"playback": {"duration_ms": 263640}}},
        "position": {"position_ms": 230000, "timestamp_ms": 0, "speed": 0.0},
    }))
    .unwrap();
    let item = SoloistAudio {
        session: PlaybackSession::unowned("127.0.0.1:9999".parse().unwrap(), Default::default()),
        account: String::new(),
        uri: uri.into(),
        expected_duration: Some(263640),
    };
    let state = item.state(&wire).unwrap();
    assert_eq!(state.duration, 263.64);
    assert_eq!(state.position, 230.0);
    assert_eq!(state.volume, 0);
    assert!(state.paused);
    wire.duration = 30_000;
    assert!(item.state(&wire).is_err());
}
