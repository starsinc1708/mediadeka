//! Windows System Media Transport Controls adapter.

use std::{
    num::NonZeroIsize,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender, TryRecvError};
use raw_window_handle::RawWindowHandle;
use windows::{
    Foundation::{TimeSpan, TypedEventHandler, Uri},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    },
    Storage::Streams::RandomAccessStreamReference,
    Win32::{
        Foundation::HWND,
        System::WinRT::{
            ISystemMediaTransportControlsInterop, RO_INIT_MULTITHREADED, RoInitialize,
            RoUninitialize,
        },
    },
    core::{HSTRING, Result as WindowsResult},
};

use super::{MediaCommand, MediaSnapshot, MediaState};

const TIMELINE_INTERVAL: Duration = Duration::from_secs(1);
const TIMELINE_JUMP: Duration = Duration::from_secs(1);
const PUBLISH_RETRY_DELAY: Duration = Duration::from_millis(100);
const PUBLISH_RETRIES: u8 = 2;

pub(super) struct Session {
    snapshots: Sender<Option<MediaSnapshot>>,
    finished: Receiver<()>,
}

impl Session {
    pub(super) fn new(window: Option<RawWindowHandle>) -> (Self, Receiver<MediaCommand>) {
        let (commands, command_receiver) = async_channel::unbounded();
        let (snapshots, pending) = async_channel::bounded(1);
        let (worker_finished, finished) = async_channel::bounded(1);
        if let Some(hwnd) = window.and_then(window_handle) {
            let _ = thread::Builder::new()
                .name("mediadeka-smtc".into())
                .spawn(move || {
                    let _finished = worker_finished;
                    if let Err(error) = run(hwnd, pending, commands) {
                        eprintln!("Не удалось подключить системную медиапанель Windows: {error}");
                    }
                });
        }
        (
            Self {
                snapshots,
                finished,
            },
            command_receiver,
        )
    }

    pub(super) fn update(&self, snapshot: Option<MediaSnapshot>) {
        let _ = self.snapshots.force_send(snapshot);
    }

    pub(super) fn shutdown(&self) -> Receiver<()> {
        self.snapshots.close();
        self.finished.clone()
    }
}

fn run(
    hwnd: NonZeroIsize,
    pending: Receiver<Option<MediaSnapshot>>,
    commands: Sender<MediaCommand>,
) -> WindowsResult<()> {
    if pending.is_closed() {
        return Ok(());
    }
    let _apartment = Apartment::initialize()?;
    if pending.is_closed() {
        return Ok(());
    }
    let runtime = snapshot_runtime()?;
    let mut panel = Panel::new(HWND(hwnd.get() as *mut _), commands)?;
    runtime.block_on(apply_snapshots(pending, |snapshot| panel.apply(snapshot)));
    Ok(())
}

fn snapshot_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
}

async fn apply_snapshots(
    pending: Receiver<Option<MediaSnapshot>>,
    mut apply: impl FnMut(Option<&MediaSnapshot>) -> bool,
) {
    let mut retries = PUBLISH_RETRIES;
    let mut next = pending.recv().await;
    while let Ok(snapshot) = next {
        if pending.is_closed() {
            break;
        }
        if apply(snapshot.as_ref()) || snapshot.is_none() || retries == 0 {
            retries = PUBLISH_RETRIES;
            next = pending.recv().await;
            continue;
        }
        match tokio::time::timeout(PUBLISH_RETRY_DELAY, pending.recv()).await {
            Ok(incoming) => {
                retries = PUBLISH_RETRIES;
                next = incoming;
            }
            Err(_) => match pending.try_recv() {
                Ok(incoming) => {
                    retries = PUBLISH_RETRIES;
                    next = Ok(incoming);
                }
                Err(TryRecvError::Empty) => {
                    retries -= 1;
                    next = Ok(snapshot);
                }
                Err(TryRecvError::Closed) => break,
            },
        }
    }
}

struct Apartment;

impl Apartment {
    fn initialize() -> WindowsResult<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn window_handle(window: RawWindowHandle) -> Option<NonZeroIsize> {
    match window {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd),
        _ => None,
    }
}

struct Panel {
    controls: SystemMediaTransportControls,
    button_token: Option<i64>,
    position_token: Option<i64>,
    enabled: bool,
    status: Option<MediaState>,
    navigation: Option<(bool, bool)>,
    metadata: Option<MetadataKey>,
    artwork_url: Option<String>,
    timeline: Timeline,
    seek_target: SeekTarget,
}

#[derive(Clone, Default)]
struct SeekTarget(Arc<Mutex<Option<u64>>>);

impl SeekTarget {
    fn generation(&self) -> Option<u64> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, generation: Option<u64>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = generation;
    }
}

#[derive(PartialEq)]
struct MetadataKey {
    generation: u64,
    title: String,
    artist: String,
    album: Option<String>,
}

impl MetadataKey {
    fn new(snapshot: &MediaSnapshot) -> Self {
        Self {
            generation: snapshot.generation,
            title: snapshot.title.clone(),
            artist: snapshot.artist.clone(),
            album: snapshot.album.clone(),
        }
    }
}

impl Panel {
    fn new(hwnd: HWND, commands: Sender<MediaCommand>) -> WindowsResult<Self> {
        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };

        controls.SetIsEnabled(false)?;
        controls.SetIsPlayEnabled(false)?;
        controls.SetIsPauseEnabled(false)?;
        controls.SetIsNextEnabled(false)?;
        controls.SetIsPreviousEnabled(false)?;
        controls.SetIsStopEnabled(false)?;
        controls.SetIsFastForwardEnabled(false)?;
        controls.SetIsRewindEnabled(false)?;
        controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;

        let buttons = commands.clone();
        let button_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Ok(button) = args.Button()
                && let Some(command) = button_command(button)
            {
                let _ = buttons.try_send(command);
            }
            Ok(())
        });
        let button_token = controls.ButtonPressed(&button_handler)?;

        let positions = commands;
        let seek_target = SeekTarget::default();
        let requested_target = seek_target.clone();
        let position_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_, args| {
            if let Some(generation) = requested_target.generation()
                && let Some(args) = args.as_ref()
                && let Ok(position) = args.RequestedPlaybackPosition()
            {
                let _ = positions.try_send(MediaCommand::Seek {
                    generation,
                    position: ticks_to_duration(position.Duration),
                });
            }
            Ok(())
        });
        let position_token = controls
            .PlaybackPositionChangeRequested(&position_handler)
            .ok();

        Ok(Self {
            controls,
            button_token: Some(button_token),
            position_token,
            enabled: false,
            status: None,
            navigation: None,
            metadata: None,
            artwork_url: None,
            timeline: Timeline::default(),
            seek_target,
        })
    }

    fn apply(&mut self, snapshot: Option<&MediaSnapshot>) -> bool {
        let Some(snapshot) = snapshot else {
            self.clear();
            return true;
        };
        if self.metadata.as_ref().map(|key| key.generation) != Some(snapshot.generation) {
            self.seek_target.publish(None);
        }
        if !self.enabled {
            let _ = self.controls.SetIsEnabled(true);
            self.enabled = true;
            self.status = None;
            self.navigation = None;
            self.timeline = Timeline::default();
        }
        if self.status != Some(snapshot.state) {
            self.status = Some(snapshot.state);
            let _ = self
                .controls
                .SetPlaybackStatus(playback_status(snapshot.state));
            let _ = self.controls.SetIsPlayEnabled(matches!(
                snapshot.state,
                MediaState::Paused | MediaState::Stopped
            ));
            let _ = self
                .controls
                .SetIsPauseEnabled(matches!(snapshot.state, MediaState::Playing));
        }
        if self.navigation != Some((snapshot.can_next, snapshot.can_previous)) {
            self.navigation = Some((snapshot.can_next, snapshot.can_previous));
            let _ = self.controls.SetIsNextEnabled(snapshot.can_next);
            let _ = self.controls.SetIsPreviousEnabled(snapshot.can_previous);
        }
        let key = MetadataKey::new(snapshot);
        let metadata_changed = self.metadata.as_ref() != Some(&key);
        // The artwork is compared separately so a cover that arrives after
        // the track metadata still reaches the panel.
        let artwork_changed = self.artwork_url != snapshot.artwork;
        if metadata_changed || artwork_changed {
            if self.write_metadata(snapshot, artwork_changed).is_err() {
                return false;
            }
            self.metadata = Some(key);
            self.artwork_url = snapshot.artwork.clone();
            if metadata_changed {
                self.timeline = Timeline::default();
            }
        }
        let timeline_published = self.timeline.publish(Instant::now(), snapshot, || {
            Self::write_timeline(&self.controls, snapshot).is_ok()
        });
        if timeline_published {
            self.seek_target.publish(Some(snapshot.generation));
        }
        timeline_published
    }

    fn clear(&mut self) {
        self.seek_target.publish(None);
        if self.enabled {
            let _ = self.controls.SetIsEnabled(false);
            self.enabled = false;
        }
        self.clear_metadata();
        self.status = None;
        self.navigation = None;
        self.artwork_url = None;
        self.timeline = Timeline::default();
    }

    fn clear_metadata(&mut self) {
        if self.metadata.take().is_some()
            && let Ok(updater) = self.controls.DisplayUpdater()
        {
            let _ = updater.ClearAll();
            let _ = updater.Update();
        }
    }

    fn write_metadata(&self, snapshot: &MediaSnapshot, artwork_changed: bool) -> WindowsResult<()> {
        let updater = self.controls.DisplayUpdater()?;
        updater.SetType(MediaPlaybackType::Music)?;
        let properties = updater.MusicProperties()?;
        properties.SetTitle(&HSTRING::from(snapshot.title.as_str()))?;
        properties.SetArtist(&HSTRING::from(snapshot.artist.as_str()))?;
        properties.SetAlbumTitle(&HSTRING::from(
            snapshot.album.as_deref().unwrap_or_default(),
        ))?;
        if artwork_changed {
            // A reference lets Windows fetch the image when it can, so a slow
            // cover never blocks a track change.
            let reference = snapshot
                .artwork
                .as_deref()
                .and_then(|url| Uri::CreateUri(&HSTRING::from(url)).ok())
                .and_then(|uri| RandomAccessStreamReference::CreateFromUri(&uri).ok());
            match reference {
                Some(reference) => {
                    let _ = updater.SetThumbnail(&reference);
                }
                None => {
                    let _ = updater.SetThumbnail(None::<&RandomAccessStreamReference>);
                }
            }
        }
        updater.Update()
    }

    fn write_timeline(
        controls: &SystemMediaTransportControls,
        snapshot: &MediaSnapshot,
    ) -> WindowsResult<()> {
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        let end = snapshot.duration.unwrap_or(snapshot.position);
        let position = snapshot.position.min(end);
        timeline.SetStartTime(TimeSpan { Duration: 0 })?;
        timeline.SetEndTime(TimeSpan {
            Duration: ticks(end),
        })?;
        timeline.SetPosition(TimeSpan {
            Duration: ticks(position),
        })?;
        timeline.SetMinSeekTime(TimeSpan { Duration: 0 })?;
        timeline.SetMaxSeekTime(TimeSpan {
            Duration: if snapshot.seekable { ticks(end) } else { 0 },
        })?;
        controls.UpdateTimelineProperties(&timeline)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.seek_target.publish(None);
        if let Some(token) = self.position_token.take() {
            let _ = self.controls.RemovePlaybackPositionChangeRequested(token);
        }
        if let Some(token) = self.button_token.take() {
            let _ = self.controls.RemoveButtonPressed(token);
        }
        let _ = self.controls.SetIsEnabled(false);
        self.clear_metadata();
    }
}

#[derive(Default)]
struct Timeline {
    last: Option<(Duration, Option<Duration>, MediaState)>,
    updated: Option<Instant>,
}

impl Timeline {
    fn publish(
        &mut self,
        now: Instant,
        snapshot: &MediaSnapshot,
        write: impl FnOnce() -> bool,
    ) -> bool {
        let changed = self.last.is_none_or(|(position, duration, state)| {
            duration != snapshot.duration
                || state != snapshot.state
                || position.abs_diff(snapshot.position) > TIMELINE_JUMP
        });
        let elapsed = self
            .updated
            .is_none_or(|at| now.saturating_duration_since(at) >= TIMELINE_INTERVAL);
        if !changed && !elapsed {
            return true;
        }
        if !write() {
            return false;
        }
        self.last = Some((snapshot.position, snapshot.duration, snapshot.state));
        self.updated = Some(now);
        true
    }
}

fn playback_status(state: MediaState) -> MediaPlaybackStatus {
    match state {
        MediaState::Playing => MediaPlaybackStatus::Playing,
        MediaState::Paused => MediaPlaybackStatus::Paused,
        MediaState::Loading => MediaPlaybackStatus::Changing,
        MediaState::Stopped => MediaPlaybackStatus::Stopped,
    }
}

fn button_command(button: SystemMediaTransportControlsButton) -> Option<MediaCommand> {
    match button {
        SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
        SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
        // The player has no separate stop state; pausing is the closest
        // honest response if the shell sends Stop anyway.
        SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Pause),
        SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
        SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Previous),
        _ => None,
    }
}

fn ticks(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos() / 100).unwrap_or(i64::MAX)
}

fn ticks_to_duration(ticks: i64) -> Duration {
    Duration::from_nanos(u64::try_from(ticks).unwrap_or(0).saturating_mul(100))
}

#[cfg(test)]
mod tests;
