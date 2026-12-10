use std::{
    ffi::CStr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

use async_channel::{Receiver, Sender, TryRecvError};

use crate::{
    storage::{
        NextEpisode, PlaybackItem, PlaybackProgress, PlaybackResume, PlaybackTracks, Store,
        StoreError,
    },
    video::{PlaybackState, Progress, ProgressPolicy, now_ms, progress},
};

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
    Stopped(Option<Box<Checkpoint>>),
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

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaybackScope {
    pub provider: String,
    pub profile_id: String,
}

impl PlaybackScope {
    pub(crate) fn new(provider: impl Into<String>, profile_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            profile_id: profile_id.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PlaybackSettings {
    pub scope: PlaybackScope,
    pub audio_device: Option<String>,
    pub volume: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackKind {
    Audio,
    Subtitle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrackInfo {
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
    pub external: bool,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChapterInfo {
    pub index: usize,
    pub title: Option<String>,
    pub position_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum HardwareDecode {
    #[default]
    Pending,
    Unavailable,
    Active {
        decoder: String,
        interop: Option<String>,
    },
}

impl HardwareDecode {
    pub(crate) fn report(current: Option<&str>, interop: Option<&str>) -> Self {
        let decoder = current.unwrap_or_default().trim();
        let requested = decoder == "no"
            || decoder.is_empty()
            || matches!(decoder, "auto" | "auto-safe" | "auto-copy" | "yes" | "copy");
        if requested {
            return Self::Unavailable;
        }
        Self::Active {
            decoder: decoder.to_owned(),
            interop: interop
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Audio,
    Subtitle,
    UnsupportedSubtitle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub kind: NoticeKind,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NextEpisodeInfo {
    pub season: u16,
    pub number: u16,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Checkpoint {
    key: [u8; 32],
    position_ms: u64,
    watched_ms: u64,
    duration_ms: u64,
    ended: bool,
    audio_track: Option<String>,
    subtitle_track: Option<String>,
    item: Option<PlaybackItem>,
    scope: PlaybackScope,
    started_at_ms: u64,
}

impl Checkpoint {
    pub(crate) fn save(self) -> Result<(), StoreError> {
        self.save_to(&Store::open_default()?)
    }

    pub(crate) fn save_to(&self, store: &Store) -> Result<(), StoreError> {
        let guest = self.scope.provider.is_empty() && self.scope.profile_id.is_empty();
        if guest {
            store.save_video_position(&self.key, self.position_ms)?;
        }
        let Some(item) = &self.item else {
            return Ok(());
        };
        let progress = PlaybackProgress {
            position_ms: self.watched_ms,
            duration_ms: self.duration_ms,
            completed: self.ended || self.finished(item),
            tracks: PlaybackTracks {
                audio: self.audio_track.clone(),
                subtitle: self.subtitle_track.clone(),
            },
        };
        store.save_video_playback(
            item,
            &self.scope.provider,
            &self.scope.profile_id,
            &progress,
        )?;
        if self.duration_ms > 0 {
            store.record_video_watch(
                item,
                &self.scope.provider,
                &self.scope.profile_id,
                &crate::storage::WatchProgress {
                    started_at_ms: self.started_at_ms,
                    position_ms: self.watched_ms,
                    duration_ms: self.duration_ms,
                    completed: progress.completed,
                },
            )?;
        }
        Ok(())
    }

    fn finished(&self, item: &PlaybackItem) -> bool {
        let state = PlaybackState {
            profile: None,
            video: item.video.clone(),
            title: item.title.clone(),
            episode: item.episode.clone(),
            position_ms: self.watched_ms,
            duration_ms: self.duration_ms,
            completed: false,
            audio_track: None,
            subtitle_track: None,
            updated_at_ms: 0,
        };
        progress(&state, &ProgressPolicy::default()) == Progress::Finished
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
    pub tracks: Vec<TrackInfo>,
    pub chapters: Vec<ChapterInfo>,
    pub audio: Option<i64>,
    pub subtitle: Option<i64>,
    pub hardware: HardwareDecode,
    pub next: Option<NextEpisodeInfo>,
    pub notice: Option<Notice>,
    pub title: Option<String>,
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
            tracks: Vec::new(),
            chapters: Vec::new(),
            audio: None,
            subtitle: None,
            hardware: HardwareDecode::Pending,
            next: None,
            notice: None,
            title: None,
            checkpoint: None,
        }
    }
}

pub(crate) enum Command {
    TogglePause,
    Seek(u64),
    SelectAudio(Option<i64>),
    SelectSubtitle(Option<i64>),
    AddSubtitle(PathBuf),
    SeekChapter(usize),
    Close,
}

pub(crate) struct Session {
    commands: Sender<Command>,
    cancelled: Arc<AtomicBool>,
    snapshot: Arc<Mutex<Snapshot>>,
    finished: Receiver<()>,
}

struct WorkerControl {
    commands: Receiver<Command>,
    cancelled: Arc<AtomicBool>,
}

impl WorkerControl {
    fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || self.commands.is_closed()
    }
}

impl Session {
    pub(crate) fn open(
        path: PathBuf,
        settings: PlaybackSettings,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(
            VideoSource::File(path),
            settings,
            Store::open_default,
            frame,
        )
    }

    pub(crate) fn open_torrserver(
        stream: TorrServerStream,
        settings: PlaybackSettings,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(
            VideoSource::TorrServer(stream),
            settings,
            Store::open_default,
            frame,
        )
    }

    pub(crate) fn open_source(
        source: VideoSource,
        settings: PlaybackSettings,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(source, settings, Store::open_default, frame)
    }

    fn spawn(
        source: VideoSource,
        settings: PlaybackSettings,
        open_store: impl FnOnce() -> Result<Store, StoreError> + Send + 'static,
        frame: impl FnMut(Frame) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (commands, receiver) = async_channel::bounded(16);
        let cancelled = Arc::new(AtomicBool::new(false));
        let control = WorkerControl {
            commands: receiver,
            cancelled: Arc::clone(&cancelled),
        };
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
                    settings,
                    open_store,
                    &control,
                    |state| {
                        *worker_snapshot
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = state.clone();
                    },
                    frame,
                ) {
                    Ok(checkpoint) => Status::Stopped(checkpoint.map(Box::new)),
                    Err(_) if control.stopped() && playback.snapshot.status == Status::Loading => {
                        Status::Stopped(None)
                    }
                    Err(error) => Status::Error(error),
                };
                control.commands.close();
                *worker_snapshot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = playback.snapshot;
            })?;
        Ok(Self {
            commands,
            cancelled,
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
        match command {
            Command::Close => self.stop(),
            command => self.commands.try_send(command).is_ok(),
        }
    }

    fn stop(&self) -> bool {
        self.cancelled.store(true, Ordering::Release);
        self.commands.close()
    }

    pub(crate) fn shutdown(self) -> Receiver<()> {
        self.stop();
        self.finished
    }

    pub(crate) fn checkpoint_on_quit(&self) -> Option<Checkpoint> {
        self.stop();
        let snapshot = self.snapshot();
        match snapshot.status {
            Status::Ready => snapshot.checkpoint,
            Status::Stopped(checkpoint) => checkpoint.map(|checkpoint| *checkpoint),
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
    key: [u8; 32],
    item: Option<PlaybackItem>,
    next: Option<NextEpisode>,
    pending_tracks: PlaybackTracks,
    settings: PlaybackSettings,
    network: bool,
    started_at_ms: u64,
    entry_id: Option<i64>,
    needs_refresh: bool,
    restore_tracks: bool,
    advance_pending: bool,
    first_frame: bool,
    hardware_sampled: bool,
    hardware_dirty: bool,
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
        settings: PlaybackSettings,
        open_store: impl FnOnce() -> Result<Store, StoreError>,
        control: &WorkerControl,
        mut publish: impl FnMut(&Snapshot),
        mut frame: impl FnMut(Frame),
    ) -> Result<Option<Checkpoint>, PlaybackError> {
        let store = open_store().map_err(|error| error.to_string())?;
        if control.stopped() {
            return Ok(None);
        }
        let mut server_resume = None;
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
            VideoSource::Jellyfin {
                account,
                item,
                resume_ms,
            } => {
                if settings.scope.provider != account.provider.as_str()
                    || settings.scope.profile_id != account.profile.id
                    || !store
                        .account_binding_is_current(&account)
                        .map_err(|e| e.to_string())?
                {
                    return Err(PlaybackError::OpenRelay);
                }
                let credentials = store
                    .credentials(&account)
                    .map_err(|e| e.to_string())?
                    .ok_or(PlaybackError::OpenRelay)?;
                let mut stream = crate::providers::jellyfin_video::direct_stream(
                    &credentials,
                    &account.profile.id,
                    &item,
                    &control.cancelled,
                )
                .map_err(|e| e.message)?;
                if control.stopped() {
                    return Ok(None);
                }
                if !store
                    .account_binding_is_current(&account)
                    .map_err(|e| e.to_string())?
                {
                    return Err(PlaybackError::OpenRelay);
                }
                if control.stopped() {
                    return Ok(None);
                }
                let key = stream.key;
                let title =
                    if let crate::providers::Credentials::Jellyfin { server, .. } = &credentials {
                        store
                            .remember_jellyfin_video(&account, server, &stream.info, &key)
                            .map_err(|e| e.to_string())?
                    } else {
                        None
                    };
                if control.stopped() {
                    return Ok(None);
                }
                if let Some((title, request)) = title.zip(stream.poster.take()) {
                    let profile_store = store.clone();
                    let binding = account.clone();
                    crate::runtime::network().try_spawn_with(
                        crate::runtime::Priority::Background,
                        move || {
                            let _ = profile_store.load_jellyfin_poster(&binding, &title, request);
                        },
                    );
                }
                if control.stopped() {
                    return Ok(None);
                }
                let relay = Relay::jellyfin(stream, account, store.clone())
                    .map_err(|_| PlaybackError::OpenRelay)?;
                server_resume = Some(resume_ms);
                (
                    format!("ffmpeg://{}", relay.input()),
                    key,
                    true,
                    Some(relay),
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
        self.settings = settings;
        self.network = network;
        self.started_at_ms = now_ms();
        self.key = key;
        self.item = store
            .video_playback_item(&key)
            .map_err(|error| error.to_string())?;
        self.prepare_resume(&store)?;
        if let Some(position) = server_resume
            && self.stored_resume(&store)?.is_none()
        {
            self.snapshot.position_ms = position;
        }
        self.next = match &self.item {
            Some(item) if !network => store
                .next_video_episode(&item.video)
                .map_err(|error| error.to_string())?,
            _ => None,
        };
        self.snapshot.next = self.next.as_ref().map(next_info);
        if control.stopped() {
            return Ok(None);
        }
        let mpv = if network {
            Mpv::open_torrserver_video()?
        } else {
            Mpv::open_video()?
        };
        let mut video = SoftwareVideo::new(&mpv)?;
        apply_audio(&mpv, &self.settings);
        if control.stopped() {
            return Ok(None);
        }
        load(&mpv, &input, self.snapshot.position_ms)?;
        let open_timeout = if network {
            STREAM_OPEN_TIMEOUT
        } else {
            OPEN_TIMEOUT
        };
        let mut open_deadline = Instant::now() + open_timeout;
        let mut previous = self.snapshot.clone();
        loop {
            let next_tick = Instant::now() + VIDEO_TICK;
            for event in std::iter::from_fn(|| mpv.next_event()).take(64) {
                if let Some(action) = self.event(event)? {
                    action.send(&mpv)?;
                }
            }
            self.refresh(&mpv);
            if self.advance_pending {
                self.advance_pending = false;
                if self.next.is_some() {
                    self.advance(&mpv, &store)?;
                    open_deadline = Instant::now() + open_timeout;
                }
            }
            self.update_checkpoint();
            if control.stopped() {
                return Ok(self.snapshot.checkpoint.clone());
            }
            match control.commands.try_recv() {
                Err(TryRecvError::Closed) => {
                    return Ok(self.snapshot.checkpoint.clone());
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
                self.first_frame = true;
                self.snapshot.status = Status::Ready;
                self.update_checkpoint();
            }
            if self.first_frame && (!self.hardware_sampled || self.hardware_dirty) {
                self.snapshot.hardware = mpv.hardware_decode();
                self.hardware_sampled = true;
                self.hardware_dirty = false;
            }
            if self.snapshot.status == Status::Loading && Instant::now() >= open_deadline {
                return Err(PlaybackError::FrameTimeout);
            }
            if self.snapshot != previous {
                publish(&self.snapshot);
                previous = self.snapshot.clone();
            }
            thread::sleep(next_tick.saturating_duration_since(Instant::now()));
        }
    }

    fn stored_resume(&self, store: &Store) -> Result<Option<PlaybackResume>, String> {
        match &self.item {
            Some(item) => store
                .video_playback_resume(
                    item,
                    &self.settings.scope.provider,
                    &self.settings.scope.profile_id,
                )
                .map_err(|error| error.to_string()),
            None => Ok(None),
        }
    }

    fn legacy_position(&self, store: &Store) -> Result<u64, String> {
        if self.settings.scope.provider.is_empty() && self.settings.scope.profile_id.is_empty() {
            store
                .video_position(&self.key)
                .map_err(|error| error.to_string())
        } else {
            Ok(0)
        }
    }

    fn prepare_resume(&mut self, store: &Store) -> Result<(), String> {
        let resume = self.stored_resume(store)?;
        self.pending_tracks = resume
            .as_ref()
            .map(|resume| resume.tracks.clone())
            .unwrap_or_default();
        self.snapshot.position_ms = resume_position(resume.as_ref(), self.legacy_position(store)?);
        Ok(())
    }

    fn refresh(&mut self, mpv: &Mpv) {
        if !self.needs_refresh || !self.loaded {
            return;
        }
        self.needs_refresh = false;
        if self.restore_tracks {
            self.restore_tracks = false;
            self.restore(mpv);
        }
        self.snapshot.tracks = mpv.video_tracks();
        self.snapshot.chapters = mpv.video_chapters();
        self.snapshot.audio = selected(&self.snapshot.tracks, TrackKind::Audio);
        self.snapshot.subtitle = selected(&self.snapshot.tracks, TrackKind::Subtitle);
    }

    fn restore(&mut self, mpv: &Mpv) {
        let tracks = mpv.video_tracks();
        let audio = self
            .pending_tracks
            .audio
            .as_deref()
            .and_then(track_id)
            .filter(|id| {
                tracks
                    .iter()
                    .any(|track| track.id == *id && track.kind == TrackKind::Audio)
            });
        if let Some(id) = audio {
            let _ = mpv.select_track(c"aid", Some(id));
        }
        let subtitle = self
            .pending_tracks
            .subtitle
            .as_deref()
            .and_then(track_id)
            .filter(|id| {
                tracks
                    .iter()
                    .any(|track| track.id == *id && track.kind == TrackKind::Subtitle)
            });
        if let Some(id) = subtitle {
            let _ = mpv.select_track(c"sid", Some(id));
        }
        self.pending_tracks = PlaybackTracks::default();
    }

    fn update_checkpoint(&mut self) {
        if self.snapshot.status == Status::Ready && self.seek_phase == SeekPhase::Idle {
            self.snapshot.checkpoint = Some(self.checkpoint(false));
        }
    }

    fn checkpoint(&self, ended: bool) -> Checkpoint {
        let ended = ended || self.snapshot.ended;
        let external = self
            .snapshot
            .tracks
            .iter()
            .any(|track| track.kind == TrackKind::Subtitle && track.selected && track.external);
        Checkpoint {
            key: self.key,
            position_ms: if ended { 0 } else { self.snapshot.position_ms },
            watched_ms: if ended {
                self.snapshot.duration_ms.max(self.snapshot.position_ms)
            } else {
                self.snapshot.position_ms
            },
            duration_ms: self.snapshot.duration_ms,
            ended,
            audio_track: self.snapshot.audio.map(|id| id.to_string()),
            subtitle_track: if external {
                None
            } else {
                self.snapshot.subtitle.map(|id| id.to_string())
            },
            item: self.item.clone(),
            scope: self.settings.scope.clone(),
            started_at_ms: self.started_at_ms,
        }
    }

    fn advance(&mut self, mpv: &Mpv, store: &Store) -> Result<(), PlaybackError> {
        let Some(next) = self.next.clone() else {
            return Ok(());
        };
        self.checkpoint(true)
            .save_to(store)
            .map_err(|error| error.to_string())?;
        self.next = store
            .next_video_episode(&next.item.video)
            .map_err(|error| error.to_string())?;
        self.snapshot.next = self.next.as_ref().map(next_info);
        self.snapshot.title = Some(next.name.clone());
        self.item = Some(next.item.clone());
        self.key = next.resume_key;
        self.started_at_ms = now_ms();
        self.loaded = false;
        self.entry_id = None;
        self.seek_phase = SeekPhase::Idle;
        self.queued_seek = None;
        self.needs_refresh = false;
        self.restore_tracks = false;
        self.advance_pending = false;
        self.first_frame = false;
        self.hardware_sampled = false;
        self.hardware_dirty = false;
        self.snapshot.status = Status::Loading;
        self.snapshot.duration_ms = 0;
        self.snapshot.paused = true;
        self.snapshot.seekable = false;
        self.snapshot.ended = false;
        self.snapshot.tracks.clear();
        self.snapshot.chapters.clear();
        self.snapshot.audio = None;
        self.snapshot.subtitle = None;
        self.snapshot.hardware = HardwareDecode::Pending;
        self.snapshot.notice = None;
        self.snapshot.checkpoint = None;
        self.prepare_resume(store)?;
        load(mpv, &next.locator, self.snapshot.position_ms)?;
        mpv.set_option(c"pause", c"no")?;
        Ok(())
    }

    fn command(&mut self, mpv: &Mpv, command: Command) -> Result<(), String> {
        match command {
            Command::TogglePause if self.snapshot.ended => {
                if self.seek_phase == SeekPhase::Idle {
                    self.start_seek(0).send(mpv)?;
                }
                mpv.video_command(&["set", "pause", "no"])
            }
            Command::TogglePause => mpv.video_command(&["cycle", "pause"]),
            Command::Seek(position) if self.snapshot.seekable => {
                if let Some(action) = self.seek(position) {
                    action.send(mpv)?;
                }
                Ok(())
            }
            Command::SelectAudio(id) => {
                self.apply_track(mpv, c"aid", id, TrackKind::Audio);
                Ok(())
            }
            Command::SelectSubtitle(id) => {
                self.apply_track(mpv, c"sid", id, TrackKind::Subtitle);
                Ok(())
            }
            Command::AddSubtitle(path) => {
                self.add_subtitle(mpv, path);
                Ok(())
            }
            Command::SeekChapter(index) => {
                if self.snapshot.seekable
                    && let Some(chapter) = self.snapshot.chapters.get(index).cloned()
                    && let Some(action) = self.seek(chapter.position_ms)
                {
                    action.send(mpv)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn apply_track(&mut self, mpv: &Mpv, property: &CStr, id: Option<i64>, kind: TrackKind) {
        self.snapshot.notice = mpv.select_track(property, id).err().map(|error| Notice {
            kind: match kind {
                TrackKind::Audio => NoticeKind::Audio,
                TrackKind::Subtitle => NoticeKind::Subtitle,
            },
            message: Some(error),
        });
        self.snapshot.tracks = mpv.video_tracks();
        match kind {
            TrackKind::Audio => self.snapshot.audio = selected(&self.snapshot.tracks, kind),
            TrackKind::Subtitle => self.snapshot.subtitle = selected(&self.snapshot.tracks, kind),
        }
    }

    fn add_subtitle(&mut self, mpv: &Mpv, path: PathBuf) {
        if self.network {
            self.snapshot.notice = Some(Notice {
                kind: NoticeKind::UnsupportedSubtitle,
                message: None,
            });
            return;
        }
        let Some(path) = path.to_str() else {
            self.snapshot.notice = Some(Notice {
                kind: NoticeKind::Subtitle,
                message: Some(crate::tr!("video.invalid-path").to_owned()),
            });
            return;
        };
        match mpv.add_subtitle(path) {
            Ok(()) => {
                self.snapshot.notice = None;
                self.snapshot.tracks = mpv.video_tracks();
                self.snapshot.subtitle = selected(&self.snapshot.tracks, TrackKind::Subtitle);
            }
            Err(error) => {
                self.snapshot.notice = Some(Notice {
                    kind: NoticeKind::Subtitle,
                    message: Some(error),
                });
            }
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
            Event::Start(id) => self.entry_id = Some(id),
            Event::Loaded => {
                self.loaded = true;
                self.needs_refresh = true;
                self.restore_tracks = true;
            }
            Event::End {
                result: Err(error), ..
            }
            | Event::CommandError(error) => return Err(error.into()),
            Event::End { id, result: Ok(()) } if self.loaded && self.entry_id == Some(id) => {
                self.snapshot.ended = true;
                self.advance_pending = true;
            }
            Event::End { result: Ok(()), .. } => {}
            Event::UnexpectedStop | Event::Overflow => {
                return Err(PlaybackError::EngineStopped);
            }
            Event::Paused(paused) => self.snapshot.paused = paused,
            Event::AudioChanged => self.needs_refresh = true,
            Event::HardwareChanged => self.hardware_dirty = true,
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
            Event::Eof(ended) => {
                self.snapshot.ended = ended;
                if ended && self.loaded {
                    self.advance_pending = true;
                }
            }
            Event::VideoAspect(aspect) => self.aspect = aspect,
            _ => {}
        }
        Ok(None)
    }
}

fn apply_audio(mpv: &Mpv, settings: &PlaybackSettings) {
    if let Some(device) = settings.audio_device.as_deref().filter(|d| !d.is_empty()) {
        let _ = mpv.set(c"audio-device", device);
    }
    if let Some(volume) = settings.volume.filter(|volume| volume.is_finite()) {
        let _ = mpv.set(c"volume", &format!("{:.0}", volume.clamp(0., 1.) * 100.));
    }
}

fn resume_position(resume: Option<&PlaybackResume>, legacy: u64) -> u64 {
    match resume {
        Some(resume) if resume.completed => 0,
        Some(resume) if resume.duration_ms > 0 && resume.position_ms >= resume.duration_ms => 0,
        Some(resume) if resume.position_ms > 0 => resume.position_ms,
        _ => legacy,
    }
}

fn next_info(next: &NextEpisode) -> NextEpisodeInfo {
    NextEpisodeInfo {
        season: next.season,
        number: next.number,
        name: next.name.clone(),
    }
}

fn selected(tracks: &[TrackInfo], kind: TrackKind) -> Option<i64> {
    tracks
        .iter()
        .find(|track| track.kind == kind && track.selected)
        .map(|track| track.id)
}

fn track_id(value: &str) -> Option<i64> {
    value.parse().ok().filter(|id| *id >= 0)
}

fn load(mpv: &Mpv, input: &str, position_ms: u64) -> Result<(), String> {
    let options = format!("start={:.3}", seconds(position_ms));
    mpv.video_command(&["loadfile", input, "replace", "-1", &options])
}

fn local_file(path: &Path) -> Result<(PathBuf, [u8; 32]), PlaybackError> {
    let open_error = |error: std::io::Error| PlaybackError::OpenFile(error.to_string());
    let path = path.canonicalize().map_err(open_error)?;
    let metadata = path.metadata().map_err(open_error)?;
    if !metadata.is_file() {
        return Err(PlaybackError::FileRequired);
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    let key = crate::video::file_resume_key(&path, metadata.len(), modified.as_nanos());
    Ok((path, *key.as_bytes()))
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
