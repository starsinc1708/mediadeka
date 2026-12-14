use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use async_channel::Receiver;

use super::{
    AudioDevice, AudioSupport, DEFAULT_AUDIO_DEVICE, ListeningCheckpoint, ListeningEvent,
    ListeningLaunch, Normalization, OutputMode, PlaybackMode, PollChange, PreparationRevision,
    QueueEntry, SleepTimer, SoundDetails, SoundSource, SourcePreference, SourceStart, Status,
    UpcomingPreparation,
};

use super::transitions::{TransitionHandoff, TransitionPlan, TransitionPreferences};

mod driver;
pub(crate) use driver::available_sources;
#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq)]
pub(super) struct Frame {
    pub generation: u64,
    pub sequence: u64,
    pub status: Status,
    pub position: f64,
    pub listened: Duration,
    pub seek_revision: u64,
    pub duration: Option<f64>,
    pub volume: f64,
    pub seekable: bool,
    pub completed: bool,
    pub room_ready: bool,
    pub room_timeline: Option<u64>,
    pub room_paused: bool,
    pub room_seeking: bool,
    pub room_buffering: bool,
    pub checkpoint_stopped: bool,
    pub handoff: Option<TransitionHandoff>,
    pub sleep_timer: Option<SleepTimer>,
    pub sleep_halted: bool,
    pub sleep_blocked_load: bool,
    pub soloist_setup_required: bool,
    pub error: Option<String>,
    pub device: String,
    pub renderer: Option<String>,
    pub devices: Vec<AudioDevice>,
    pub discovering_renderers: bool,
    pub output: Option<String>,
    pub mode: Option<PlaybackMode>,
    pub output_mode: OutputMode,
    pub exclusive: AudioSupport,
    pub bit_perfect: AudioSupport,
    pub source: Option<SoundSource>,
    pub sound_started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub paused_source: Option<SoundSource>,
    pub uncensored: bool,
    pub sound: SoundDetails,
    pub preparation: Arc<[UpcomingPreparation]>,
    pub preparation_revision: PreparationRevision,
    pub cache_revision: u64,
    #[cfg(test)]
    pub test_audio_format: Option<(String, f64, f64)>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            generation: 0,
            sequence: 0,
            status: Status::Idle,
            position: 0.,
            listened: Duration::ZERO,
            seek_revision: 0,
            duration: None,
            volume: 1.,
            seekable: false,
            completed: false,
            room_ready: false,
            room_timeline: None,
            room_paused: true,
            room_seeking: false,
            room_buffering: false,
            checkpoint_stopped: false,
            handoff: None,
            sleep_timer: None,
            sleep_halted: false,
            sleep_blocked_load: false,
            soloist_setup_required: false,
            error: None,
            device: DEFAULT_AUDIO_DEVICE.into(),
            renderer: None,
            devices: Vec::new(),
            discovering_renderers: false,
            output: None,
            mode: None,
            output_mode: OutputMode::Shared,
            exclusive: AudioSupport::Unknown,
            bit_perfect: AudioSupport::Unknown,
            source: None,
            sound_started_at: None,
            paused_source: None,
            uncensored: false,
            sound: SoundDetails::default(),
            preparation: Arc::default(),
            preparation_revision: PreparationRevision::default(),
            cache_revision: 0,
            #[cfg(test)]
            test_audio_format: None,
        }
    }
}

impl Frame {
    pub(super) fn clear_track(&mut self) {
        self.status = Status::Idle;
        self.position = 0.;
        self.listened = Duration::ZERO;
        self.seek_revision = 0;
        self.duration = None;
        self.seekable = false;
        self.completed = false;
        self.room_ready = false;
        self.room_timeline = None;
        self.room_paused = true;
        self.room_seeking = false;
        self.room_buffering = false;
        self.checkpoint_stopped = false;
        self.handoff = None;
        self.soloist_setup_required = false;
        self.output = None;
        self.mode = None;
        self.exclusive = AudioSupport::Unknown;
        self.bit_perfect = AudioSupport::Unknown;
        self.source = None;
        self.sound_started_at = None;
        self.paused_source = None;
        self.uncensored = false;
        self.sound = SoundDetails::default();
        self.preparation = Arc::default();
        #[cfg(test)]
        {
            self.test_audio_format = None;
        }
    }

    pub(super) fn change(&self, next: &Self) -> PollChange {
        if self.generation != next.generation
            || self.status != next.status
            || self.room_ready != next.room_ready
            || self.room_timeline != next.room_timeline
            || self.room_paused != next.room_paused
            || self.room_seeking != next.room_seeking
            || self.room_buffering != next.room_buffering
            || self.duration != next.duration
            || self.volume != next.volume
            || self.seekable != next.seekable
            || self.sleep_timer != next.sleep_timer
            || self.sleep_halted != next.sleep_halted
            || self.soloist_setup_required != next.soloist_setup_required
            || self.error != next.error
            || self.device != next.device
            || self.renderer != next.renderer
            || self.devices != next.devices
            || self.discovering_renderers != next.discovering_renderers
            || self.output != next.output
            || self.mode != next.mode
            || self.output_mode != next.output_mode
            || self.exclusive != next.exclusive
            || self.bit_perfect != next.bit_perfect
            || self.source != next.source
            || self.paused_source != next.paused_source
            || self.uncensored != next.uncensored
            || self.sound != next.sound
            || self.preparation_revision != next.preparation_revision
            || self.preparation != next.preparation
        {
            PollChange::Transport
        } else if self.position != next.position {
            PollChange::Position
        } else {
            PollChange::None
        }
    }
}

pub(super) enum Command {
    Load {
        entry: Box<QueueEntry>,
        position: f64,
        requested_at: Instant,
        transition_preferences: TransitionPreferences,
        prefer_uncensored: bool,
        output_mode: OutputMode,
        automatic: bool,
        launch: ListeningLaunch,
        source_start: SourceStart,
        preparation_revision: PreparationRevision,
    },
    PrepareRoom {
        entry: Box<QueueEntry>,
        account: Box<crate::storage::Account>,
        position: f64,
    },
    ApplyRoom {
        timeline: u64,
        position: Option<f64>,
        paused: bool,
        at: Option<Instant>,
    },
    StopRoom,
    TransitionPreferences(TransitionPreferences),
    TransitionPlan(Option<Box<TransitionPlan>>),
    AdoptTransition,
    RejectTransition,
    Prefetch {
        entries: Vec<QueueEntry>,
        near_end: bool,
        preference: SourcePreference,
        revision: PreparationRevision,
    },
    Pause(bool),
    SetSleepTimer(Option<SleepTimer>),
    StopForVideo(async_channel::Sender<Result<Option<f64>, String>>),
    Seek(f64),
    Volume(f64),
    Devices,
    Device(String),
    OutputMode(OutputMode),
    Normalization(Normalization),
    Equalizer(Box<super::EqualizerSettings>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Track(String),
    SoloistSetup(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Track(message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::Track(message.into())
    }
}

impl Failure {
    pub(super) fn into_message(self) -> String {
        match self {
            Self::Track(message) | Self::SoloistSetup(message) => message,
        }
    }
}

impl Command {
    fn updates_transition(&self) -> bool {
        matches!(
            self,
            Self::TransitionPlan(_)
                | Self::TransitionPreferences(_)
                | Self::SetSleepTimer(_)
                | Self::Seek(_)
                | Self::Device(_)
                | Self::OutputMode(_)
                | Self::Normalization(_)
                | Self::Equalizer(_)
        )
    }
}

enum Message {
    Request {
        sequence: u64,
        generation: u64,
        command: Command,
    },
    Resolved {
        generation: u64,
        input: Result<Box<driver::Resolved>, Failure>,
    },
    Downloading {
        generation: u64,
    },
    CacheChanged,
    Renderers(Result<Vec<super::dlna::Renderer>, String>),
    Cast {
        epoch: u64,
        event: driver::CastEvent,
    },
    CheckpointListening(async_channel::Sender<Result<(), String>>),
    ReleaseListeningCheckpoint,
    Shutdown,
}

#[derive(Default)]
struct Signals {
    requested: AtomicU64,
    transition_requested: AtomicU64,
    closing: AtomicBool,
    soloist: AtomicBool,
    history: Mutex<Vec<ListeningEvent>>,
    listening: Mutex<BTreeMap<(String, chrono::NaiveDate), ListeningCheckpoint>>,
}

impl Signals {
    fn publish_history(&self, event: ListeningEvent) {
        self.history
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(event);
    }

    fn publish_listening(&self, checkpoints: Vec<ListeningCheckpoint>) {
        if checkpoints.is_empty() {
            return;
        }
        let mut pending = self
            .listening
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for checkpoint in checkpoints {
            pending.insert((checkpoint.play_id.clone(), checkpoint.day), checkpoint);
        }
    }
}

pub(super) struct Worker {
    commands: mpsc::Sender<Message>,
    pub frames: Receiver<Frame>,
    signals: Arc<Signals>,
    stopped: mpsc::Receiver<()>,
}

impl Worker {
    pub(super) fn take_listening_events(&self) -> Vec<ListeningEvent> {
        let mut pending = self
            .signals
            .history
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *pending)
    }

    pub(super) fn take_listening_checkpoints(&self) -> Vec<ListeningCheckpoint> {
        let mut pending = self
            .signals
            .listening
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *pending).into_values().collect()
    }

    pub(super) fn checkpoint_listening(&self) -> Option<super::ListeningStop> {
        let (reply, result) = async_channel::bounded(1);
        self.commands
            .send(Message::CheckpointListening(reply))
            .ok()?;
        Some(result)
    }

    pub(super) fn release_listening_checkpoint(&self) {
        let _ = self.commands.send(Message::ReleaseListeningCheckpoint);
    }

    pub(super) fn spawn(volume: f64) -> Result<Self, &'static str> {
        Self::spawn_with_driver(volume, driver::run)
    }

    fn spawn_with_driver(
        volume: f64,
        run: impl FnOnce(
            mpsc::Sender<Message>,
            mpsc::Receiver<Message>,
            async_channel::Sender<Frame>,
            Arc<Signals>,
            f64,
        ) + Send
        + 'static,
    ) -> Result<Self, &'static str> {
        let (commands, receiver) = mpsc::channel();
        let (output, frames) = async_channel::bounded(1);
        let sender = commands.clone();
        let signals = Arc::new(Signals::default());
        let worker_signals = Arc::clone(&signals);
        let (done, stopped) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mediadeka-audio".into())
            .spawn(move || {
                run(sender, receiver, output, worker_signals, volume);
                let _ = done.send(());
            })
            .map_err(|_| crate::tr!("playback.worker-start-failed"))?;
        Ok(Self {
            commands,
            frames,
            signals,
            stopped,
        })
    }

    pub(super) fn send(
        &self,
        sequence: u64,
        generation: u64,
        command: Command,
    ) -> Result<(), &'static str> {
        self.signals.requested.store(generation, Ordering::Release);
        if command.updates_transition() {
            self.signals
                .transition_requested
                .store(sequence, Ordering::Release);
        }
        self.commands
            .send(Message::Request {
                sequence,
                generation,
                command,
            })
            .map_err(|_| crate::tr!("playback.worker-stopped"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.signals.closing.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Message::Shutdown);
        if self.signals.soloist.load(Ordering::SeqCst) {
            match self.stopped.try_recv() {
                Ok(()) | Err(mpsc::TryRecvError::Disconnected) => {}
                Err(mpsc::TryRecvError::Empty) => {
                    let _ = self.stopped.recv_timeout(Duration::from_secs(4));
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn idle_device_discovery_keeps_player_polling_after_local_ack() {
    let (commands, requests) = mpsc::channel();
    let (output, frames) = async_channel::bounded(1);
    let mut playback = super::Playback {
        worker: Some(Worker {
            commands,
            frames,
            signals: Arc::default(),
            stopped: mpsc::channel().1,
        }),
        ..super::Playback::default()
    };
    playback.request_devices();
    let Message::Request {
        sequence,
        generation,
        command: Command::Devices,
    } = requests.try_recv().unwrap()
    else {
        panic!("expected a device request");
    };
    let mut frame = Frame {
        sequence,
        generation,
        discovering_renderers: true,
        ..Frame::default()
    };
    assert!(output.try_send(frame.clone()).is_ok());
    assert_eq!(playback.poll(), PollChange::Transport);
    assert!(playback.needs_poll());

    frame.discovering_renderers = false;
    frame.devices.push(AudioDevice {
        id: "dlna:fixture".into(),
        label: "Гостиная".into(),
    });
    assert!(output.try_send(frame).is_ok());
    assert_eq!(playback.poll(), PollChange::Transport);
    assert_eq!(playback.devices()[0].label, "Гостиная");
    assert!(!playback.needs_poll());
}
