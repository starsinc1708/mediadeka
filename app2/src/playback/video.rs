use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

use async_channel::{Receiver, Sender, TryRecvError};
use sha2::{Digest, Sha256};

use crate::storage::{Store, StoreError};

use super::{
    mpv::{Event, Mpv, SoftwareVideo},
    relay::Relay,
};

pub(crate) mod source;
#[cfg(test)]
pub(crate) mod tests;
use source::{TorrServerStream, VideoSource};

const OPEN_TIMEOUT: Duration = Duration::from_secs(8);
const VIDEO_TICK: Duration = Duration::from_millis(8);
const STREAM_OPEN_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_WIDTH: u32 = 960;
const MAX_HEIGHT: u32 = 540;

pub(crate) struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Loading,
    Ready,
    Error(PlaybackError),
    Stopped(Option<Checkpoint>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackError {
    Start(String),
    OpenFile(String),
    FileRequired,
    InvalidPath,
    OpenRelay,
    FrameTimeout,
    EngineStopped,
    Backend(String),
}

impl From<String> for PlaybackError {
    fn from(error: String) -> Self {
        Self::Backend(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Checkpoint {
    key: [u8; 32],
    position_ms: u64,
}

impl Checkpoint {
    pub(crate) fn save(self) -> Result<(), StoreError> {
        Store::open_default()?.save_video_position(&self.key, self.position_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub status: Status,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    pub seekable: bool,
    pub ended: bool,
    checkpoint: Option<Checkpoint>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            status: Status::Loading,
            position_ms: 0,
            duration_ms: 0,
            paused: true,
            seekable: false,
            ended: false,
            checkpoint: None,
        }
    }
}

pub(crate) enum Command {
    TogglePause,
    Seek(u64),
    Close,
}

pub(crate) struct Session {
    commands: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
    finished: Receiver<()>,
}

impl Session {
    pub(crate) fn open(
        path: PathBuf,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(VideoSource::File(path), Store::open_default, frame)
    }

    pub(crate) fn open_torrserver(
        stream: TorrServerStream,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(VideoSource::TorrServer(stream), Store::open_default, frame)
    }

    fn spawn(
        source: VideoSource,
        open_store: impl FnOnce() -> Result<Store, StoreError> + Send + 'static,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (commands, receiver) = async_channel::bounded(16);
        let (worker_finished, finished) = async_channel::bounded(1);
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let worker_snapshot = Arc::clone(&snapshot);
        thread::Builder::new()
            .name("mediadeka-local-video".into())
            .spawn(move || {
                let _finished = worker_finished;
                let mut playback = Playback::default();
                playback.snapshot.status = match playback.run(
                    source,
                    open_store,
                    &receiver,
                    |state| {
                        *worker_snapshot
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = state.clone();
                    },
                    frame,
                ) {
                    Ok(checkpoint) => Status::Stopped(checkpoint),
                    Err(error) => Status::Error(error),
                };
                receiver.close();
                *worker_snapshot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = playback.snapshot;
            })?;
        Ok(Self {
            commands,
            snapshot,
            finished,
        })
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn send(&self, command: Command) -> bool {
        self.commands.try_send(command).is_ok()
    }

    pub(crate) fn shutdown(self) -> Receiver<()> {
        self.commands.close();
        self.finished
    }

    pub(crate) fn checkpoint_on_quit(&self) -> Option<Checkpoint> {
        self.commands.close();
        let snapshot = self.snapshot();
        match snapshot.status {
            Status::Ready => snapshot.checkpoint,
            Status::Stopped(checkpoint) => checkpoint,
            _ => None,
        }
    }
}

#[derive(Default)]
struct Playback {
    snapshot: Snapshot,
    loaded: bool,
    aspect: Option<f64>,
    seek_phase: SeekPhase,
    queued_seek: Option<u64>,
}

#[derive(Default, PartialEq, Eq)]
enum SeekPhase {
    #[default]
    Idle,
    AwaitingSeek,
    AwaitingRestart,
    AwaitingPosition,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum SeekAction {
    Seek(u64),
    ReadPosition,
}

impl SeekAction {
    fn send(self, mpv: &Mpv) -> Result<(), String> {
        match self {
            Self::Seek(position) => mpv.video_command(&[
                "seek",
                &format!("{:.3}", seconds(position)),
                "absolute+exact",
            ]),
            Self::ReadPosition => mpv.request_video_position(),
        }
    }
}

impl Playback {
    fn run(
        &mut self,
        source: VideoSource,
        open_store: impl FnOnce() -> Result<Store, StoreError>,
        receiver: &Receiver<Command>,
        mut publish: impl FnMut(&Snapshot),
        mut frame: impl FnMut(Frame),
    ) -> Result<Option<Checkpoint>, PlaybackError> {
        let (input, key, network, _relay) = match source {
            VideoSource::File(path) => {
                let (path, key) = local_file(&path)?;
                (
                    path.to_str().ok_or(PlaybackError::InvalidPath)?.to_owned(),
                    key,
                    false,
                    None,
                )
            }
            VideoSource::TorrServer(stream) => {
                let relay = Relay::torrserver(&stream).map_err(|_| PlaybackError::OpenRelay)?;
                (
                    format!("ffmpeg://{}", relay.input()),
                    stream.key(),
                    true,
                    Some(relay),
                )
            }
        };
        let store = open_store().map_err(|error| error.to_string())?;
        self.snapshot.position_ms = store
            .video_position(&key)
            .map_err(|error| error.to_string())?;
        let mpv = if network {
            Mpv::open_torrserver_video()?
        } else {
            Mpv::open_video()?
        };
        let mut video = SoftwareVideo::new(&mpv)?;
        let options = format!("start={:.3}", seconds(self.snapshot.position_ms));
        mpv.video_command(&["loadfile", &input, "replace", "-1", &options])?;
        let deadline = Instant::now()
            + if network {
                STREAM_OPEN_TIMEOUT
            } else {
                OPEN_TIMEOUT
            };
        let mut previous = self.snapshot.clone();
        loop {
            let next_tick = Instant::now() + VIDEO_TICK;
            for event in std::iter::from_fn(|| mpv.next_event()).take(64) {
                if let Some(action) = self.event(event)? {
                    action.send(&mpv)?;
                }
            }
            self.update_checkpoint(key);
            if receiver.is_closed() {
                return Ok(self.snapshot.checkpoint);
            }
            match receiver.try_recv() {
                Ok(Command::Close) | Err(TryRecvError::Closed) => {
                    return Ok(self.snapshot.checkpoint);
                }
                Ok(command) if self.snapshot.status == Status::Ready => {
                    self.command(&mpv, command)?
                }
                _ => {}
            }
            let (width, height) = surface_size(self.aspect);
            if self.loaded
                && let Some(bgra) = video.frame(width, height)?
            {
                frame(Frame {
                    width,
                    height,
                    bgra,
                });
                self.snapshot.status = Status::Ready;
                self.update_checkpoint(key);
            }
            if self.snapshot.status == Status::Loading && Instant::now() >= deadline {
                return Err(PlaybackError::FrameTimeout);
            }
            if self.snapshot != previous {
                publish(&self.snapshot);
                previous = self.snapshot.clone();
            }
            thread::sleep(next_tick.saturating_duration_since(Instant::now()));
        }
    }

    fn update_checkpoint(&mut self, key: [u8; 32]) {
        if self.snapshot.status == Status::Ready && self.seek_phase == SeekPhase::Idle {
            self.snapshot.checkpoint = Some(Checkpoint {
                key,
                position_ms: if self.snapshot.ended {
                    0
                } else {
                    self.snapshot.position_ms
                },
            });
        }
    }

    fn command(&mut self, mpv: &Mpv, command: Command) -> Result<(), String> {
        match command {
            Command::TogglePause => {
                if self.snapshot.ended && self.seek_phase == SeekPhase::Idle {
                    self.start_seek(0).send(mpv)?;
                }
                mpv.video_command(&["cycle", "pause"])
            }
            Command::Seek(position) if self.snapshot.seekable => {
                if let Some(action) = self.seek(position) {
                    action.send(mpv)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn seek(&mut self, position: u64) -> Option<SeekAction> {
        let position = position.min(self.snapshot.duration_ms.saturating_sub(1));
        if self.seek_phase == SeekPhase::Idle {
            Some(self.start_seek(position))
        } else {
            self.queued_seek = Some(position);
            None
        }
    }

    fn start_seek(&mut self, position: u64) -> SeekAction {
        self.seek_phase = SeekPhase::AwaitingSeek;
        SeekAction::Seek(position)
    }

    fn event(&mut self, event: Event) -> Result<Option<SeekAction>, PlaybackError> {
        match event {
            Event::Loaded => self.loaded = true,
            Event::End {
                result: Err(error), ..
            }
            | Event::CommandError(error) => return Err(error.into()),
            Event::End { result: Ok(()), .. } => self.snapshot.ended = true,
            Event::UnexpectedStop | Event::Overflow => {
                return Err(PlaybackError::EngineStopped);
            }
            Event::Paused(paused) => self.snapshot.paused = paused,
            Event::Seek if self.seek_phase == SeekPhase::AwaitingSeek => {
                self.seek_phase = SeekPhase::AwaitingRestart;
            }
            Event::Restarted if self.seek_phase == SeekPhase::AwaitingRestart => {
                self.seek_phase = SeekPhase::AwaitingPosition;
                return Ok(Some(SeekAction::ReadPosition));
            }
            Event::VideoPosition(position) if self.seek_phase == SeekPhase::AwaitingPosition => {
                let position = position?;
                if let Some(queued) = self.queued_seek.take() {
                    return Ok(Some(self.start_seek(queued)));
                }
                self.seek_phase = SeekPhase::Idle;
                self.snapshot.position_ms = milliseconds(position);
            }
            Event::Position(position) if self.loaded && self.seek_phase == SeekPhase::Idle => {
                self.snapshot.position_ms = milliseconds(position);
            }
            Event::Duration(duration) => {
                self.snapshot.duration_ms = duration.map_or(0, milliseconds)
            }
            Event::Seekable(seekable) => self.snapshot.seekable = seekable,
            Event::Eof(ended) => self.snapshot.ended = ended,
            Event::VideoAspect(aspect) => self.aspect = aspect,
            _ => {}
        }
        Ok(None)
    }
}

fn local_file(path: &Path) -> Result<(PathBuf, [u8; 32]), PlaybackError> {
    let open_error = |error: std::io::Error| PlaybackError::OpenFile(error.to_string());
    let path = path.canonicalize().map_err(open_error)?;
    let metadata = path.metadata().map_err(open_error)?;
    if !metadata.is_file() {
        return Err(PlaybackError::FileRequired);
    }
    let mut digest = Sha256::new();
    digest.update(metadata.len().to_le_bytes());
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    digest.update(modified.as_nanos().to_le_bytes());
    digest.update(path.as_os_str().as_encoded_bytes());
    Ok((path, digest.finalize().into()))
}

fn surface_size(aspect: Option<f64>) -> (u32, u32) {
    let width = f64::from(MAX_WIDTH);
    let height = f64::from(MAX_HEIGHT);
    let aspect = aspect
        .filter(|aspect| aspect.is_finite() && *aspect > 0.)
        .unwrap_or(width / height);
    if aspect >= width / height {
        (MAX_WIDTH, (width / aspect).round().max(1.) as u32)
    } else {
        ((height * aspect).round().max(1.) as u32, MAX_HEIGHT)
    }
}

fn milliseconds(seconds: f64) -> u64 {
    (seconds * 1000.).round() as u64
}

fn seconds(milliseconds: u64) -> f64 {
    milliseconds as f64 / 1000.
}
