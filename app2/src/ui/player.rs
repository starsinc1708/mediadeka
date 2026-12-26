#[cfg(feature = "capture")]
mod acceptance;
mod controls;
mod fluid_cover;
mod layout;
pub(super) mod mini;
mod panels;
mod progress;
mod queue_resume;
mod shared_room;
pub(in crate::ui) use shared_room::SharedRoomUserAction;
mod sleep;
mod sound_details;
mod spotify_connect;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, KeyDownEvent,
    Role, Stateful, Task, Window, div, prelude::*, px, rgb,
};
use guise::{ActionIcon, IconName};
#[cfg(windows)]
use raw_window_handle::HasWindowHandle;

use super::components::slider::{Slider, SliderDrag, slider_with_live_drag};
use super::listening::reveal;
use super::music::detail::hero_motion::paint_offset;
use super::{
    components::{
        entity_link,
        music::{compact_control, control},
        overlay::TriggerBounds,
    },
    design_system::icons::{self, Glyph},
    fluid_glass::{Geometry, artwork::Seed, tokens as fluid},
    likes::{Gesture, LikeAction, like_button},
    playlist::navigation::{self, Destination},
    theme::{SECONDARY, playlist, playlist::metrics},
};
pub(super) use controls::ControlKind;
use controls::{Controls, LISTENING_COVER_ORDER};
use fluid_cover::FluidCover;
use layout::Layout;
use progress::Progress;
use sound_details::SoundPopover;

use crate::{
    media_session::{self, MediaCommand, MediaSession, MediaSnapshot, MediaState},
    music::{ObjectRef, likes::Subject, recording::Recording},
    playback::{
        AudioDevice, AudioQuality, CollectionProgressUpdate, ContinuationPoint,
        ListeningCheckpoint, ListeningEvent, ListeningSample, ListeningStop, PlayIntent, Playback,
        PollChange, QueueEntry, Repeat, SoundCacheChanged, SoundPreferences, SoundSource,
        SoundStarted, StationTrackEnded, Status, VideoAudioStop,
    },
    playlist::{PlaylistKey, PlaylistTrack},
};

pub(super) const PLAYBACK_POLL_INTERVAL: Duration = Duration::from_millis(150);
const AMBILIGHT_TRANSITION: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    pub key: Option<PlaylistKey>,
    pub index: Option<usize>,
    pub playlist_revision: Option<u64>,
    pub status: Status,
    pub soloist_setup_required: bool,
    pub queue_len: usize,
    pub queue_revision: u64,
    pub queue_position: Option<usize>,
    pub shuffle: bool,
    pub continuation: Option<ContinuationPoint>,
    pub(super) sound_source: Option<SoundSource>,
    pub(super) audio_quality: Option<AudioQuality>,
    pub(super) equalizer_output: Option<AudioDevice>,
}

impl Snapshot {
    #[cfg(test)]
    pub(super) fn highlights(
        &self,
        key: &PlaylistKey,
        revision: Option<u64>,
        index: usize,
    ) -> bool {
        self.identifies(key, revision, index)
            && matches!(self.status, Status::Playing | Status::Paused)
    }

    pub(super) fn identifies(
        &self,
        key: &PlaylistKey,
        revision: Option<u64>,
        index: usize,
    ) -> bool {
        self.key.as_ref() == Some(key)
            && self.playlist_revision == revision
            && self.index == Some(index)
    }
}

pub(super) struct FavoriteRequested {
    pub subject: Subject,
    pub gesture: Gesture,
}

/// The playback queue lives in the right panel, so the player only asks for it.
pub(super) struct QueueRequested;
pub(super) struct LyricsRequested;
pub(super) struct ListeningRequested;
pub(super) struct EntityRequested(pub Destination);
pub(super) struct TrackMenuRequested(pub gpui::Bounds<gpui::Pixels>);
pub(super) struct SeekRequested(pub f64);
pub(super) struct PositionChanged(pub f64);
pub(super) struct ListeningChanged(pub Option<ListeningSample>);
pub(super) struct ListeningJournalChanged {
    pub events: Arc<[ListeningEvent]>,
    pub checkpoints: Arc<[ListeningCheckpoint]>,
}

struct CoverTransition {
    started: Option<Instant>,
}

pub(super) struct PlayerBar {
    playback: Playback,
    video_handoff: u64,
    media: Option<MediaSession>,
    queue_resume: Option<queue_resume::Tracking>,
    shared_room_host: Option<bool>,
    listening: Option<ListeningSample>,
    progress: Entity<Progress>,
    controls: Entity<Controls>,
    liked: Option<LikeAction>,
    notice: Option<String>,
    polling: Option<Task<()>>,
    listening_focus: FocusHandle,
    devices_open: bool,
    devices_focus: FocusHandle,
    devices_anchor: TriggerBounds,
    devices_return: Option<FocusHandle>,
    spotify_connect: spotify_connect::Panel,
    sound_popover: SoundPopover,
    queue_focus: FocusHandle,
    lyrics_focus: FocusHandle,
    skip_focus: [FocusHandle; 2],
    rail_width: Option<f32>,
    queue_active: bool,
    compact_suspended: bool,
    lyrics_active: bool,
    current_cover: Option<String>,
    cover_transition: Option<CoverTransition>,
    cover_revision: usize,
    fluid_cover: FluidCover,
    reduced_motion: bool,
    audible_volume: f64,
    volume_drag: SliderDrag,
    playlist_presentation: bool,
    listening_presentation: bool,
    listening_artwork_motion: Option<super::music::detail::hero_motion::HeroMotion>,
    listening_reveal: Option<super::music::detail::hero_motion::HeroMotion>,
    listening_reveal_frames: Option<Task<()>>,
    fluid_motion: bool,
    #[cfg(feature = "capture")]
    layout_probe: acceptance::LayoutProbe,
    #[cfg(feature = "capture")]
    capture_command_count: u64,
}

impl EventEmitter<FavoriteRequested> for PlayerBar {}
impl EventEmitter<QueueRequested> for PlayerBar {}
impl EventEmitter<LyricsRequested> for PlayerBar {}
impl EventEmitter<ListeningRequested> for PlayerBar {}
impl EventEmitter<EntityRequested> for PlayerBar {}
impl EventEmitter<TrackMenuRequested> for PlayerBar {}
impl EventEmitter<SeekRequested> for PlayerBar {}
impl EventEmitter<PositionChanged> for PlayerBar {}
impl EventEmitter<ListeningChanged> for PlayerBar {}
impl EventEmitter<ListeningJournalChanged> for PlayerBar {}
impl EventEmitter<SoundCacheChanged> for PlayerBar {}
impl EventEmitter<SoundStarted> for PlayerBar {}
impl EventEmitter<StationTrackEnded> for PlayerBar {}
impl EventEmitter<CollectionProgressUpdate> for PlayerBar {}

impl PlayerBar {
    pub(super) fn navigation_handler(
        cx: &Context<Self>,
    ) -> impl Fn(Destination, &mut Window, &mut App) + Clone + 'static {
        let player = cx.entity().downgrade();
        move |destination, _, cx| {
            player
                .update(cx, |_, cx| cx.emit(EntityRequested(destination)))
                .ok();
        }
    }

    pub(super) fn new(reduced_motion: bool, cx: &mut App) -> Entity<Self> {
        let fluid_motion = super::fluid_glass::transition_motion_configured();
        let player = cx.new(|cx| Self {
            playback: Playback::new(),
            video_handoff: 0,
            media: None,
            queue_resume: None,
            shared_room_host: None,
            listening: None,
            progress: {
                let player = cx.weak_entity();
                cx.new(|_| Progress::new(player))
            },
            controls: {
                let player = cx.entity();
                cx.new(|cx| Controls::new(&player, cx))
            },
            liked: None,
            notice: None,
            polling: None,
            listening_focus: cx
                .focus_handle()
                .tab_index(LISTENING_COVER_ORDER)
                .tab_stop(true),
            devices_open: false,
            devices_focus: cx.focus_handle(),
            devices_anchor: TriggerBounds::default(),
            devices_return: None,
            spotify_connect: spotify_connect::Panel::default(),
            sound_popover: SoundPopover::new(cx),
            queue_focus: cx.focus_handle().tab_index(610).tab_stop(true),
            lyrics_focus: cx.focus_handle().tab_index(612).tab_stop(true),
            skip_focus: [602, 604].map(|order| cx.focus_handle().tab_index(order).tab_stop(true)),
            rail_width: None,
            queue_active: false,
            compact_suspended: false,
            lyrics_active: false,
            current_cover: None,
            cover_transition: None,
            cover_revision: 0,
            fluid_cover: FluidCover::new(fluid_motion),
            reduced_motion,
            audible_volume: 0.75,
            volume_drag: SliderDrag::default(),
            playlist_presentation: false,
            listening_presentation: false,
            listening_artwork_motion: None,
            listening_reveal: None,
            listening_reveal_frames: None,
            fluid_motion,
            #[cfg(feature = "capture")]
            layout_probe: acceptance::LayoutProbe::default(),
            #[cfg(feature = "capture")]
            capture_command_count: 0,
        });
        cx.observe_release(&player, |bar, cx| bar.fluid_cover.release(cx))
            .detach();
        player
    }

    pub(super) fn current(&self) -> Option<&QueueEntry> {
        self.playback.current()
    }

    pub(in crate::ui) fn recording_status(
        &self,
        key: &PlaylistKey,
        track: &PlaylistTrack,
    ) -> Option<&Status> {
        let entry = self.current()?;
        let status = self.playback.status();
        if *status == Status::Idle {
            return None;
        }
        let same_row_id = &entry.playlist == key
            && entry.track.id == track.id
            && !track.id.is_empty()
            && !track.id.starts_with("missing:")
            && entry.track.media == track.media;
        (same_row_id
            || Recording::from_track(&entry.playlist, &entry.track)
                .zip(Recording::from_track(key, track))
                .is_some_and(|(active, row)| active.matches(&row)))
        .then_some(status)
    }

    pub(in crate::ui) fn catalogue_track_status(
        &self,
        reference: &ObjectRef,
        profile: Option<&str>,
    ) -> Option<&Status> {
        let entry = self.current()?;
        let status = self.playback.status();
        if *status == Status::Idle {
            return None;
        }
        Recording::from_track(&entry.playlist, &entry.track)?
            .matches(&Recording::from_reference(reference, profile)?)
            .then_some(status)
    }

    pub(super) fn upcoming(&self) -> impl Iterator<Item = &QueueEntry> {
        self.playback.upcoming()
    }

    pub(super) fn prefetch_count(&self) -> usize {
        self.playback.prefetch_count()
    }

    pub(super) fn preparation_entries(&self) -> impl Iterator<Item = &QueueEntry> {
        self.upcoming().take(self.prefetch_count())
    }

    pub(super) fn repeat_mode(&self) -> Repeat {
        self.playback.repeat()
    }

    pub(super) fn queue_focus(&self) -> &FocusHandle {
        &self.queue_focus
    }

    pub(super) fn current_artwork(&self) -> Option<&str> {
        self.current_cover.as_deref()
    }

    pub(super) fn fluid_track_position(&self) -> Option<(u64, usize)> {
        self.playback
            .current_index()
            .map(|index| (self.playback.queue_replacement_revision(), index))
    }

    #[cfg(feature = "capture")]
    pub(super) fn set_artwork_for_capture(&mut self, url: &str, cx: &mut Context<Self>) {
        if self.current_cover.as_deref() != Some(url) {
            self.current_cover = Some(url.to_owned());
            self.cover_revision = self.cover_revision.wrapping_add(1);
        }
        self.cover_transition = None;
        cx.notify();
    }

    pub(super) fn current_entry(&self) -> Option<&QueueEntry> {
        self.playback.current()
    }

    pub(super) fn current_index(&self) -> Option<usize> {
        self.playback.current_index()
    }

    pub(super) fn queue_len(&self) -> usize {
        self.playback.entries().len()
    }

    pub(super) fn queued(&self, index: usize) -> Option<(usize, &QueueEntry)> {
        self.playback.queued(index)
    }

    pub(super) fn next_queue_entry_id(&self) -> usize {
        self.playback.next_queue_entry_id()
    }

    pub(super) fn queue_revision(&self) -> u64 {
        self.playback.queue_revision()
    }

    pub(super) fn playback_generation(&self) -> u64 {
        self.playback.generation()
    }

    pub(super) fn move_upcoming(
        &mut self,
        revision: u64,
        id: usize,
        source: usize,
        target: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.in_shared_room() || !self.playback.move_upcoming(revision, id, source, target) {
            return false;
        }
        self.publish_queue_resume(true, cx);
        self.publish_media_snapshot();
        cx.notify();
        true
    }

    pub(super) fn remove_upcoming(
        &mut self,
        revision: u64,
        id: usize,
        index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.in_shared_room() || !self.playback.remove_upcoming(revision, id, index) {
            return false;
        }
        self.publish_queue_resume(true, cx);
        self.publish_media_snapshot();
        cx.notify();
        true
    }

    pub(super) fn clear_upcoming(&mut self, revision: u64, cx: &mut Context<Self>) -> bool {
        if self.in_shared_room() || !self.playback.clear_upcoming(revision) {
            return false;
        }
        self.publish_queue_resume(true, cx);
        self.publish_media_snapshot();
        cx.notify();
        true
    }

    pub(in crate::ui) fn remove_unlisted_local_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.playback.remove_unlisted_local_file(path) {
            self.publish_queue_resume(true, cx);
            self.publish_media_snapshot();
            cx.notify();
        }
    }

    pub(super) fn queue_replacement_revision(&self) -> u64 {
        self.playback.queue_replacement_revision()
    }

    pub(super) fn queue_playback_revision(&self) -> crate::playback::QueuePlaybackRevision {
        self.playback.queue_playback_revision()
    }

    pub(super) fn entries(&self) -> impl ExactSizeIterator<Item = &QueueEntry> {
        self.playback.entries()
    }

    pub(super) fn has_queued_next(&self) -> bool {
        self.playback.has_queued_next()
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            key: self.current().map(|entry| entry.playlist.clone()),
            index: self.current().map(|entry| entry.index),
            playlist_revision: self.current().and_then(|entry| entry.playlist_revision),
            status: self.playback.status().clone(),
            soloist_setup_required: self.playback.soloist_setup_required(),
            queue_len: self.playback.entries().len(),
            queue_revision: self.playback.queue_revision(),
            queue_position: self.playback.current_index(),
            shuffle: self.playback.shuffle(),
            continuation: self.playback.continuation_point(),
            sound_source: self.playback.sound_source().copied(),
            audio_quality: self.playback.audio_quality().cloned(),
            equalizer_output: self.playback.equalizer_output(),
        }
    }

    pub(super) fn position(&self) -> f64 {
        self.playback.position()
    }

    pub(super) fn video_audio_settings(&self) -> (String, f64) {
        (
            self.playback.internal_audio_device().to_owned(),
            self.playback.volume(),
        )
    }

    pub(super) fn video_holds_audio(&self) -> bool {
        self.playback.video_holds_audio()
    }

    pub(super) fn current_sound_source(&self) -> Option<SoundSource> {
        self.playback.sound_source().copied()
    }

    pub(super) fn playback_capabilities(&self) -> crate::playback::PlaybackCapabilities {
        self.playback.playback_capabilities()
    }

    #[cfg(all(test, feature = "capture", windows))]
    pub(super) fn video_test_audio_outputs(&self) -> (&str, &[crate::playback::AudioDevice]) {
        (self.playback.audio_device(), self.playback.devices())
    }

    pub(super) fn playback_status(&self) -> &Status {
        self.playback.status()
    }

    pub(super) fn is_playing(&self) -> bool {
        matches!(self.playback.status(), Status::Playing)
    }

    pub(super) fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    pub(super) fn lyrics_seekable(&self) -> bool {
        self.shared_room_host != Some(false) && self.playback.seekable()
    }

    pub(super) fn seek(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if let Ok(position) = Duration::try_from_secs_f64(seconds.max(0.))
            && seconds.is_finite()
        {
            self.transport(SharedRoomUserAction::Seek(position), cx);
        }
    }

    fn set_volume(&mut self, volume: f64, cx: &mut Context<Self>) {
        if !self.playback.can_set_volume() {
            return;
        }
        self.cancel_queue_restore();
        self.playback.set_volume(volume);
        self.start_polling(cx);
        self.notice = None;
        self.sync_progress(cx);
        cx.notify();
    }

    pub(super) fn apply_sound_preferences(
        &mut self,
        preferences: &SoundPreferences,
        cx: &mut Context<Self>,
    ) {
        self.playback.apply_output_mode(preferences.output_mode);
        self.playback
            .apply_equalizer_settings(preferences.equalizer.clone());
        self.playback.apply_normalization(preferences.normalization);
        self.playback
            .apply_transition_preferences(preferences.transitions);
        self.playback
            .set_prefer_uncensored(preferences.prefer_uncensored);
        self.playback.set_source_priority(
            preferences.source_priority,
            preferences.source_profile.as_deref(),
        );
        let previous_count = self.prefetch_count();
        self.playback
            .set_playback_preferences(preferences.playback.clone());
        self.start_polling(cx);
        if self.prefetch_count() != previous_count {
            cx.notify();
        }
    }

    pub(super) fn collection_checkpoint(&mut self) -> Option<CollectionProgressUpdate> {
        self.playback.collection_checkpoint()
    }

    pub(super) fn checkpoint_listening(&self) -> Option<ListeningStop> {
        self.playback.checkpoint_listening()
    }

    pub(super) fn release_listening_checkpoint(&self) {
        self.playback.release_listening_checkpoint();
    }

    pub(super) fn settle_listening_checkpoint(&mut self, cx: &mut Context<Self>) {
        if self.playback.poll() != PollChange::None {
            self.sync_progress(cx);
            self.refresh_cover();
            self.publish_media_snapshot();
            cx.notify();
        }
    }

    pub(super) fn take_listening_events(&mut self) -> Vec<ListeningEvent> {
        self.playback.take_listening_events()
    }

    pub(super) fn take_listening_checkpoints(&mut self) -> Vec<ListeningCheckpoint> {
        self.playback.take_listening_checkpoints()
    }

    pub(super) fn begin_play_intent(&mut self) -> PlayIntent {
        self.playback.begin_play_intent()
    }

    pub(super) fn accepts_play_intent(&self, intent: &PlayIntent) -> bool {
        !self.in_shared_room() && self.playback.accepts_play_intent(intent)
    }

    pub(super) fn sound_confirmed(&self, generation: u64) -> bool {
        self.playback.sound_confirmed(generation)
    }

    pub(super) fn command(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Playback)) {
        #[cfg(feature = "capture")]
        {
            self.capture_command_count = self.capture_command_count.wrapping_add(1);
        }
        if self.in_shared_room() {
            return;
        }
        if self.playback.video_holds_audio() {
            self.show_notice(crate::tr!("player.close-video-first").into(), cx);
            return;
        }
        self.cancel_queue_restore();
        action(&mut self.playback);
        self.refresh_original_availability(cx);
        self.publish_queue_resume(true, cx);
        self.publish_listening(cx);
        if let Some(ended) = self.playback.take_station_ended() {
            cx.emit(ended);
        }
        if let Some(progress) = self.playback.take_collection_progress() {
            cx.emit(progress);
        }
        self.notice = None;
        self.refresh_cover();
        self.sync_progress(cx);
        self.start_polling(cx);
        self.publish_media_snapshot();
        cx.notify();
    }

    pub(super) fn suspend_for_video(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (u64, Option<VideoAudioStop>) {
        self.video_handoff = self.video_handoff.wrapping_add(1);
        let stopped = self.playback.suspend_for_video();
        self.start_polling(cx);
        cx.notify();
        (self.video_handoff, stopped)
    }

    pub(super) fn finish_video_suspend(&mut self, position: Option<f64>, cx: &mut Context<Self>) {
        self.playback.finish_video_suspend(position);
        self.publish_queue_resume(true, cx);
        self.publish_listening(cx);
        self.sync_progress(cx);
        self.publish_media_snapshot();
        cx.notify();
    }

    pub(super) fn release_video(&mut self, handoff: u64, cx: &mut Context<Self>) {
        if self.video_handoff == handoff {
            self.playback.release_video();
            self.notice = None;
            cx.notify();
        }
    }

    /// Connects the system media panel to this player. Commands from the
    /// panel travel through the same `command` path as the transport buttons.
    pub(super) fn attach_media_session(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.media.is_some() {
            return;
        }
        #[cfg(windows)]
        let handle = HasWindowHandle::window_handle(window)
            .ok()
            .map(|handle| handle.as_raw());
        #[cfg(not(windows))]
        let handle = None;
        let media = MediaSession::new(handle);
        let commands = media.commands();
        self.media = Some(media);
        self.publish_media_snapshot();
        cx.spawn(async move |bar, cx| {
            while let Ok(command) = commands.recv().await {
                if commands.is_closed()
                    || bar
                        .update(cx, |bar, cx| bar.media_command(command, cx))
                        .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn stop_media_session(&self) -> Option<async_channel::Receiver<()>> {
        self.media.as_ref()?.shutdown()
    }

    fn media_command(&mut self, command: MediaCommand, cx: &mut Context<Self>) {
        if !command.applies_to(self.playback.generation()) {
            return;
        }
        let action = match command {
            MediaCommand::Play => SharedRoomUserAction::SetPaused(false),
            MediaCommand::Pause => SharedRoomUserAction::SetPaused(true),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            MediaCommand::PlayPause => {
                let has_current = self.playback.current().is_some() || self.in_shared_room();
                #[cfg(target_os = "linux")]
                let has_current = has_current || self.media_queue_can_start();
                if !has_current {
                    return;
                }
                SharedRoomUserAction::Toggle
            }
            MediaCommand::Next => SharedRoomUserAction::Next,
            #[cfg(target_os = "linux")]
            MediaCommand::SeekNext { .. } => SharedRoomUserAction::Next,
            MediaCommand::Previous => SharedRoomUserAction::Previous,
            MediaCommand::Seek { position, .. } => SharedRoomUserAction::Seek(position),
        };
        self.transport(action, cx);
    }

    #[cfg(target_os = "linux")]
    fn media_queue_can_start(&self) -> bool {
        !self.in_shared_room()
            && self.playback.current().is_none()
            && matches!(self.playback.status(), Status::Idle)
            && !self.playback.video_holds_audio()
            && self.playback.can_next()
    }

    pub(super) fn media_snapshot(&self) -> Option<MediaSnapshot> {
        #[cfg(windows)]
        if self.shared_room_host == Some(false) {
            return None;
        }
        let entry = self.playback.current()?;
        let track = &entry.track;
        Some(MediaSnapshot {
            generation: self.playback.generation(),
            title: track.title.clone(),
            artist: if track.artist.trim().is_empty() {
                track.artists.join(", ")
            } else {
                track.artist.clone()
            },
            album: track.album.clone(),
            artwork: MediaSnapshot::artwork_url(track.artwork.as_deref()),
            state: MediaState::from(self.playback.status()),
            position: media_session::from_seconds(self.playback.position()),
            duration: self.playback.duration().map(media_session::from_seconds),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            can_toggle: self.shared_room_host != Some(false),
            seekable: self.transport_available(SharedRoomUserAction::Seek(Duration::ZERO)),
            can_next: self.transport_available(SharedRoomUserAction::Next),
            can_previous: self.transport_available(SharedRoomUserAction::Previous),
        })
    }

    fn publish_media_snapshot(&mut self) {
        let snapshot = self.media_snapshot();
        #[cfg(target_os = "linux")]
        let queued_start = self.media_queue_can_start();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let seek_revision = self
            .playback
            .listening_sample()
            .map(|sample| sample.seek_revision);
        if let Some(media) = &mut self.media {
            #[cfg(target_os = "linux")]
            media.update(snapshot, queued_start, seek_revision);
            #[cfg(target_os = "macos")]
            media.update(snapshot, seek_revision);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            media.update(snapshot);
        }
    }

    pub(super) fn set_liked(&mut self, liked: Option<LikeAction>, cx: &mut Context<Self>) {
        if self.liked != liked {
            self.liked = liked;
            cx.notify();
        }
    }

    pub(super) fn set_rail_width(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        self.rail_width = width;
        cx.notify();
    }

    pub(super) fn set_panel_activity(
        &mut self,
        queue: bool,
        suspended: bool,
        lyrics: bool,
        cx: &mut Context<Self>,
    ) {
        if (
            self.queue_active,
            self.compact_suspended,
            self.lyrics_active,
        ) != (queue, suspended, lyrics)
        {
            self.compact_suspended = suspended;
            self.queue_active = queue;
            self.lyrics_active = lyrics;
            cx.notify();
        }
    }

    pub(super) fn set_playlist_presentation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.playlist_presentation != active {
            self.playlist_presentation = active;
            cx.notify();
        }
    }

    pub(super) fn set_listening_presentation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.listening_presentation != active {
            self.listening_presentation = active;
            cx.notify();
        }
    }

    pub(super) fn set_listening_artwork_motion(
        &mut self,
        motion: Option<super::music::detail::hero_motion::HeroMotion>,
        cx: &mut Context<Self>,
    ) {
        if motion.is_some() || self.listening_artwork_motion.is_some() {
            self.listening_artwork_motion = motion;
            cx.notify();
        }
    }

    /// Drives the staged reveal of the immersive player. The cover keeps its
    /// own shared-artwork motion; this only phases the progress and transport.
    pub(super) fn set_listening_reveal(
        &mut self,
        reveal: Option<super::music::detail::hero_motion::HeroMotion>,
        cx: &mut Context<Self>,
    ) {
        self.listening_reveal = reveal;
        self.listening_reveal_frames.take();
        if reveal.is_some_and(|motion| motion.active() && !motion.sampled()) {
            self.listening_reveal_frames = Some(cx.spawn(async move |bar, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let active = bar.update(cx, |bar, cx| {
                        let active = bar
                            .listening_reveal
                            .is_some_and(|motion| motion.active() && !motion.sampled());
                        if active {
                            cx.notify();
                        }
                        active
                    });
                    if !active.unwrap_or(false) {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    pub(super) fn displayed_cover_image(&self) -> Option<std::sync::Arc<gpui::RenderImage>> {
        self.fluid_cover.image_for_revision(self.cover_revision)
    }

    fn compact_chrome(&self) -> bool {
        self.playlist_presentation || self.listening_presentation
    }

    fn skip_button(&self, forward: bool, compact: bool, cx: &Context<Self>) -> ActionIcon {
        let (id, label, icon, order) = if forward {
            (
                "player-next",
                crate::tr!("player.label-next"),
                IconName::SkipForward,
                604,
            )
        } else {
            (
                "player-prev",
                crate::tr!("player.label-previous"),
                IconName::SkipBack,
                602,
            )
        };
        let action = if forward {
            SharedRoomUserAction::Next
        } else {
            SharedRoomUserAction::Previous
        };
        let enabled = self.transport_available(action);
        let button = compact_control(id, label, icon, order, enabled, false);
        let button = self.control_glyph(
            button,
            id,
            if forward {
                Glyph::Next
            } else {
                Glyph::Previous
            },
            false,
            ControlKind::Transport.dimensions(compact).1,
            cx,
        );
        if !enabled {
            return button;
        }
        let index = usize::from(forward);
        let button = button.track_focus(&self.skip_focus[index]);
        button.on_click(cx.listener(move |bar, _, window, cx| {
            let focused = bar.skip_focus[index].is_focused(window);
            icons::pulse(window, cx, id);
            bar.transport(action, cx);
            if focused && !bar.transport_available(action) {
                window.focus(&bar.queue_focus, cx);
            }
        }))
    }

    pub(super) fn set_reduced_motion(&mut self, reduced: bool, cx: &mut Context<Self>) {
        if self.reduced_motion != reduced {
            self.reduced_motion = reduced;
            if reduced {
                self.cover_transition = None;
            }
            cx.notify();
        }
    }

    pub(super) fn show_notice(&mut self, notice: String, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        cx.notify();
    }

    pub(super) fn clear_localized_notice(&mut self, key: &'static str, cx: &mut Context<Self>) {
        for locale in crate::localization::Locale::ALL {
            self.clear_notice(crate::localization::text_for(locale, key), cx);
        }
    }

    pub(super) fn clear_notice(&mut self, expected: &str, cx: &mut Context<Self>) {
        if self.notice.as_deref() == Some(expected) {
            self.notice = None;
            cx.notify();
        }
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        if self.polling.is_some() || !self.playback.needs_poll() {
            return;
        }
        self.polling = Some(cx.spawn(async move |bar, cx| {
            loop {
                cx.background_executor().timer(PLAYBACK_POLL_INTERVAL).await;
                let needs_poll = bar
                    .update(cx, |bar, cx| {
                        let cache_revision = bar.playback.cache_revision();
                        let could_go_back = bar.playback.can_previous();
                        let change = bar.playback.poll();
                        if change != PollChange::None {
                            bar.sync_progress(cx);
                        }
                        if change == PollChange::Transport {
                            bar.refresh_original_availability(cx);
                        }
                        if change == PollChange::Transport
                            || could_go_back != bar.playback.can_previous()
                            || bar
                                .sound_popover
                                .sleep_countdown_changed(bar.playback.sleep_timer())
                        {
                            bar.refresh_cover();
                            cx.notify();
                        } else if change == PollChange::Position {
                            cx.emit(PositionChanged(bar.playback.position()));
                            if bar.in_shared_room() {
                                cx.notify();
                            }
                        }
                        if bar.playback.cache_revision() != cache_revision {
                            cx.emit(SoundCacheChanged);
                        }
                        bar.publish_listening(cx);
                        if let Some(ended) = bar.playback.take_station_ended() {
                            cx.emit(ended);
                        }
                        if let Some(progress) = bar.playback.take_collection_progress() {
                            cx.emit(progress);
                        }
                        bar.publish_media_snapshot();
                        let needs_poll = bar.playback.needs_poll();
                        if change != PollChange::None || !needs_poll {
                            let flush =
                                !needs_poll || matches!(bar.playback.status(), Status::Paused);
                            bar.publish_queue_resume(flush, cx);
                        }
                        if !needs_poll {
                            bar.polling.take();
                        }
                        needs_poll
                    })
                    .unwrap_or(false);
                if !needs_poll {
                    break;
                }
            }
        }));
    }

    fn sync_progress(&self, cx: &mut Context<Self>) {
        let can_seek = self.transport_available(SharedRoomUserAction::Seek(Duration::ZERO));
        self.progress.update(cx, |progress, cx| {
            progress.sync(&self.playback, can_seek, cx)
        });
    }

    fn publish_listening(&mut self, cx: &mut Context<Self>) {
        let events = self.take_listening_events();
        let checkpoints = self.take_listening_checkpoints();
        if !events.is_empty() || !checkpoints.is_empty() {
            cx.emit(ListeningJournalChanged {
                events: events.into(),
                checkpoints: checkpoints.into(),
            });
        }
        if let Some(completed) = self.playback.take_completed_listening() {
            cx.emit(ListeningChanged(Some(completed)));
        }
        if let Some(started) = self.playback.take_sound_started() {
            cx.emit(started);
            cx.notify();
        }
        let sample = self.playback.listening_sample();
        if self.listening != sample {
            self.listening = sample;
            cx.emit(ListeningChanged(sample));
        }
    }

    fn refresh_cover(&mut self) {
        let next = self
            .current()
            .and_then(|entry| entry.track.artwork.as_ref());
        if next != self.current_cover.as_ref() {
            let next = next.cloned();
            self.current_cover = next;
            self.cover_revision = self.cover_revision.wrapping_add(1);
            self.cover_transition =
                (!self.reduced_motion).then_some(CoverTransition { started: None });
        }
    }

    fn track_details(
        &mut self,
        compact: bool,
        geometry: Geometry,
        layout: Layout,
        listening_tool: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let edge = geometry.player_cover();
        let current = self.playback.current();
        let idle_label = crate::tr!("player.nothing-playing");
        let title = current.map_or(crate::tr!("player.no-track"), |entry| {
            entry.track.title.as_str()
        });
        let title_label = current.map_or(idle_label, |_| title);
        let detail = current.map_or("", |entry| entry.track.artist.as_str());
        let frame = self.fluid_cover.render(
            fluid_cover::Source {
                revision: self.cover_revision,
                track: self
                    .playback
                    .current_index()
                    .and_then(|index| self.playback.queued(index).map(|(id, _)| id)),
                url: self.current_cover.as_deref(),
                fallback: current.and_then(|entry| Seed::track(&entry.track)),
                title,
                artist: detail,
            },
            edge,
            self.reduced_motion,
            window,
            cx,
        );
        let image = frame.cover;
        let labels = frame.labels;
        let image = if !self.listening_presentation {
            use super::music::detail::hero_motion::{PLAYER_ARTWORK_SPAN, shared_artwork};
            div().size(px(edge)).child(shared_artwork(
                image,
                PLAYER_ARTWORK_SPAN,
                self.listening_artwork_motion,
            ))
        } else {
            let replacement = div().size(px(edge)).flex().items_center().justify_center();
            replacement.when(!listening_tool, |replacement| {
                replacement.child(
                    guise::Icon::new(IconName::Minimize2)
                        .pixel_size(px(18.))
                        .color(gpui::Hsla::from(rgb(fluid::PRIMARY))),
                )
            })
        };
        let artwork = self.listening_cover(image, edge, listening_tool, cx);
        let favorite = self.current().map(|_| {
            like_button(
                "player-favorite",
                600,
                crate::tr!("player.current-prefix"),
                self.liked,
                false,
                self.compact_chrome(),
                cx as &App,
                cx.listener(|bar, gesture, _, cx| {
                    if let Some(entry) = bar.current()
                        && let Some(subject) = Subject::new(&entry.playlist, &entry.track)
                    {
                        cx.emit(FavoriteRequested {
                            subject,
                            gesture: *gesture,
                        });
                    }
                }),
            )
        });
        let title_size = if compact {
            fluid::text::BODY
        } else {
            fluid::text::TRACK_TITLE
        };
        let mut headline = div()
            .id("player-track")
            .accessibility_id("player-track")
            .role(Role::Label)
            .aria_label(title_label.to_owned())
            .when(current.is_none(), |label| {
                label
                    .aria_value(idle_label)
                    .aria_description(crate::tr!("player.pick-track"))
            })
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(title_size));
        let settled = matches!(labels.as_slice(), [(visible_title, visible_artist, opacity)]
                if visible_title == title && visible_artist == detail && *opacity >= 0.999);
        let current_link = settled.then_some(current).flatten();
        let title_height = if compact { 18. } else { 20. };
        let detail_height = 15.;
        headline = headline
            .relative()
            .h(px(title_height))
            .overflow_hidden()
            .line_height(px(title_height))
            // Keep the link and the like control adjacent while the visible
            // title crossfades in the same box.
            .child(div().truncate().opacity(0.).child(title.to_owned()))
            .children(labels.iter().map(|(title, _, opacity)| {
                div()
                    .absolute()
                    .inset_0()
                    .truncate()
                    .opacity(*opacity)
                    .child(title.clone())
            }));
        let mut subtitle =
            (!labels.iter().all(|(_, artist, _)| artist.trim().is_empty())).then(|| {
                div()
                    .relative()
                    .h(px(detail_height))
                    .overflow_hidden()
                    .text_size(px(fluid::text::CAPTION))
                    .line_height(px(detail_height))
                    .text_color(rgb(SECONDARY))
                    .children(labels.into_iter().filter_map(|(_, artist, opacity)| {
                        (!artist.trim().is_empty()).then(|| {
                            div()
                                .absolute()
                                .inset_0()
                                .truncate()
                                .opacity(opacity)
                                .child(artist)
                        })
                    }))
            });
        if let Some(entry) = current_link {
            let open = Self::navigation_handler(cx);
            if let Some(target) = navigation::track_destination(&entry.playlist, &entry.track) {
                let dispatch = open.clone();
                headline =
                    entity_link::activate(headline, title.to_owned(), 599, move |window, cx| {
                        dispatch(target.clone(), window, cx);
                    });
            }
            if !detail.trim().is_empty() {
                subtitle = Some(entity_link::artist_list(
                    div()
                        .text_size(px(fluid::text::CAPTION))
                        .line_height(px(15.))
                        .h(px(15.))
                        .text_color(rgb(SECONDARY)),
                    "player-artist",
                    599,
                    navigation::artists(&entry.playlist, &entry.track),
                    |node, id, name, destination, order| {
                        entity_link::text_with(
                            node,
                            id,
                            name,
                            Some(destination),
                            order,
                            open.clone(),
                        )
                    },
                ));
            }
        }
        let subtitle = if self.playback.is_uncensored() {
            Some(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(fluid::space::XS))
                    .children(subtitle.map(|artist| artist.flex_1().min_w_0()))
                    .child(sound_details::uncensored_badge("player-uncensored", cx)),
            )
        } else {
            subtitle
        };
        let headline = div()
            .flex()
            .items_center()
            .h(px(if compact { 22. } else { fluid::size::SM }))
            .gap(px(metrics::GAP_SMALL))
            .child(headline.tooltip(guise::tooltip(title_label.to_owned())))
            .children(favorite)
            .into_any_element();
        let album = current_link
            .and_then(|entry| navigation::album(&entry.playlist, &entry.track))
            .map(|(name, destination)| {
                entity_link::text_with(
                    div().min_w_0().flex_1().truncate(),
                    "player-album",
                    name,
                    Some(destination),
                    599,
                    Self::navigation_handler(cx),
                )
            });
        let status = if layout.compact {
            self.transport_status(compact, cx)
        } else {
            None
        };
        let sound = self.sound_control(
            layout.labeled_metadata || (!layout.tight && album.is_none() && status.is_none()),
            cx,
        );
        let metadata = (album.is_some() || status.is_some() || sound.is_some()).then(|| {
            div()
                .flex()
                .min_w_0()
                .h(px(fluid::space::XL))
                .items_center()
                .gap(px(fluid::space::SM))
                .text_size(px(fluid::text::CAPTION))
                .text_color(super::theme::secondary())
                .children(sound)
                .children(
                    status
                        .map(|status| status.flex_1().into_any_element())
                        .or(album),
                )
        });
        div()
            .min_w_0()
            .flex_1()
            .flex()
            .gap(px(layout.metadata_gap()))
            .items_center()
            .child(artwork)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .max_w(px(layout.metadata_width()))
                    .child(headline)
                    .children(subtitle)
                    .children(metadata),
            )
    }

    fn can_toggle_playback(&self) -> bool {
        !matches!(self.playback.status(), Status::Loading)
            && !self.playback.video_holds_audio()
            && (self.current().is_some() || self.playback.can_next())
    }

    fn transport_controls(&self, compact: bool, cx: &Context<Self>) -> Div {
        let status = self.playback.status();
        let playing = matches!(status, Status::Playing);
        let loading = matches!(status, Status::Loading);
        let enabled = self.transport_available(SharedRoomUserAction::Toggle);
        let shuffle = !self.in_shared_room() && self.playback.shuffle();
        let repeat = !self.in_shared_room() && self.playback.repeat() != Repeat::Off;
        let (repeat_label, repeat_icon) = match self.playback.repeat() {
            Repeat::Off => (crate::tr!("player.repeat-off"), IconName::Repeat),
            Repeat::All => (crate::tr!("player.repeat-queue"), IconName::Repeat),
            Repeat::One => (crate::tr!("player.repeat-track"), IconName::Repeat1),
        };
        let play_label = if playing {
            crate::tr!("action.pause")
        } else if loading {
            crate::tr!("player.loading-audio")
        } else {
            crate::tr!("action.play")
        };
        let play_icon = if playing {
            IconName::Pause
        } else if loading {
            IconName::LoaderCircle
        } else {
            IconName::Play
        };
        let play = control(
            "player-play",
            play_label,
            play_icon,
            603,
            enabled,
            true,
            false,
        );
        let play = if loading {
            play
        } else {
            self.control_glyph(
                play,
                "player-play",
                Glyph::PlayPause,
                playing,
                ControlKind::Primary.dimensions(compact).1,
                cx,
            )
        };
        let play = if enabled {
            play.on_click(
                cx.listener(|bar, _, _, cx| bar.transport(SharedRoomUserAction::Toggle, cx)),
            )
        } else {
            play
        };
        let tool_glyph_size = ControlKind::Tool.dimensions(compact).1;
        let shuffle_button = player_button(
            "player-shuffle",
            crate::tr!("player.shuffle-queue"),
            IconName::Shuffle,
            601,
            (
                !self.in_shared_room() && self.playback.entries().len() > 1,
                shuffle,
            ),
            Playback::toggle_shuffle,
            cx,
        )
        .toggled(shuffle);
        let repeat_button = player_button(
            "player-repeat",
            repeat_label,
            repeat_icon,
            605,
            (
                !self.in_shared_room() && self.playback.entries().len() > 0,
                repeat,
            ),
            Playback::cycle_repeat,
            cx,
        )
        .toggled(repeat);
        let repeat_one = self.playback.repeat() == Repeat::One;
        let repeat_button = repeat_button.glyph_content(icons::repeat_glyph(
            "player-repeat",
            repeat,
            repeat_one,
            tool_glyph_size,
            cx,
        ));
        let buttons = [
            (
                self.control_glyph(
                    shuffle_button,
                    "player-shuffle",
                    Glyph::Shuffle,
                    shuffle,
                    tool_glyph_size,
                    cx,
                ),
                !shuffle,
                ControlKind::toggle(shuffle),
            ),
            (
                self.skip_button(false, compact, cx),
                false,
                ControlKind::Transport,
            ),
            (play, false, ControlKind::Primary),
            (
                self.skip_button(true, compact, cx),
                false,
                ControlKind::Transport,
            ),
            (repeat_button, !repeat, ControlKind::toggle(repeat)),
        ];
        let row = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(if compact {
                fluid::space::XS
            } else {
                fluid::space::SM
            }))
            .children(buttons.map(|(button, muted, kind)| {
                let button = button.when(self.compact_chrome(), |button| {
                    playlist_player_icon(button, metrics::CONTROL_SMALL, muted)
                });
                self.control_feedback(button, kind, compact, cx).when(
                    matches!(kind, ControlKind::Tool | ControlKind::Selected),
                    |button| button.pixel_size(px(ControlKind::Transport.dimensions(compact).0)),
                )
            }));
        #[cfg(feature = "capture")]
        let row = self.layout_probe.record_transport(row);
        row
    }

    fn transport_status(&self, compact: bool, cx: &Context<Self>) -> Option<Stateful<Div>> {
        use std::borrow::Cow;

        let message = match self.playback.status() {
            Status::Failed(error) => Some(Cow::Owned(crate::trf!("playback.failed", error))),
            Status::Loading => Some(Cow::Borrowed(crate::tr!("player.audio-loading"))),
            _ => self
                .playback
                .sound_source()
                .and(self.playback.sound_details().source_fallback)
                .and_then(|fallback| fallback.version_label())
                .or(self.notice.as_deref())
                .or_else(|| self.playback.error())
                .map(Cow::Borrowed),
        }?
        .into_owned();
        Some(
            div()
                .id("player-message")
                .accessibility_id("player-message")
                .role(Role::Status)
                .aria_label(message.clone())
                .tooltip(guise::tooltip(message.clone()))
                .min_w_0()
                .truncate()
                .text_size(px(fluid::text::CAPTION))
                .when(compact, |status| status.line_height(px(15.)))
                .text_color(
                    if matches!(self.playback.status(), Status::Failed(_))
                        && !super::theme::fluid_high_contrast(cx)
                    {
                        rgb(fluid::ERROR).into()
                    } else {
                        super::theme::secondary()
                    },
                )
                .child(message),
        )
    }

    fn transport_section(&self, compact: bool, layout: Layout, cx: &Context<Self>) -> Div {
        let reveal = self
            .listening_reveal
            .filter(|motion| !self.reduced_motion && !cx.reduce_motion() && motion.active());
        let controls = self.controls.clone().cached(Controls::style(compact));
        let controls = if let Some(motion) = reveal {
            let (opacity, _) = reveal::transport(Some(motion));
            // Opacity only: the transport keeps its working coordinates while
            // it appears.
            div().opacity(opacity).child(controls).into_any_element()
        } else {
            controls.into_any_element()
        };
        let progress = self.progress.clone();
        let progress = if let Some(motion) = reveal {
            let (opacity, offset) = reveal::progress(Some(motion));
            paint_offset(div().opacity(opacity).child(progress), px(offset))
        } else {
            progress.into_any_element()
        };
        let stack = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if compact { 0. } else { fluid::space::XS }))
            .child(controls)
            .child(progress);
        div()
            .relative()
            .w(px(layout.transport_width))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .child(stack)
            .when(!compact, |transport| {
                transport.children(self.transport_status(compact, cx).map(|status| {
                    status
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .text_center()
                }))
            })
    }

    fn tools(
        &self,
        compact: bool,
        layout: Layout,
        listening_tool: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active_panel =
            self.queue_active && (!self.compact_suspended || super::panel::inline(window));
        let active_lyrics = self.lyrics_active
            && (self.listening_presentation
                || !self.compact_suspended
                || super::panel::inline(window));
        let volume = self.playback.volume();
        let audio_available = self.playback.can_set_volume();
        let icon_size = if compact {
            metrics::CONTROL_SMALL
        } else {
            metrics::CONTROL
        };
        let (tool_size, glyph_size) = layout.tool_dimensions(ControlKind::Tool.dimensions(compact));
        let style = |button: ActionIcon, muted, selected| {
            let button = button.when(self.compact_chrome(), |button| {
                playlist_player_icon(button, icon_size, muted)
            });
            self.control_feedback(button, ControlKind::toggle(selected), compact, cx)
                .pixel_size(px(tool_size))
                .glyph_size(px(glyph_size))
        };
        let glyph = |button: ActionIcon, id, glyph, target| {
            self.control_glyph(button, id, glyph, target, glyph_size, cx)
        };
        let mute = compact_control(
            "player-mute",
            if volume > 0. {
                crate::tr!("player.mute")
            } else {
                crate::tr!("player.unmute")
            },
            if volume > 0. {
                IconName::Volume2
            } else {
                IconName::VolumeX
            },
            607,
            audio_available,
            volume == 0.,
        )
        .when(audio_available, |control| {
            control.on_click(cx.listener(|bar, _, _, cx| {
                let volume = bar.playback.volume();
                let target = if volume > 0. {
                    bar.audible_volume = volume;
                    0.
                } else {
                    bar.audible_volume
                };
                bar.set_volume(target, cx);
            }))
        });
        let queue = compact_control(
            "player-queue",
            crate::tr!("player.playback-panel"),
            IconName::ListMusic,
            610,
            true,
            active_panel,
        )
        .toggled(active_panel)
        .track_focus(&self.queue_focus)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(QueueRequested)));
        let lyrics = compact_control(
            "player-lyrics",
            crate::tr!("player.lyrics"),
            IconName::Captions,
            612,
            true,
            active_lyrics,
        )
        .toggled(active_lyrics)
        .track_focus(&self.lyrics_focus)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(LyricsRequested)));
        let volume_width = layout.volume_width();
        div()
            .id("player-tool-dock")
            .role(Role::Group)
            .aria_label(crate::tr!("player.tool-dock"))
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(layout.tool_gap()))
            .child(style(
                glyph(mute, "player-mute", Glyph::Volume, volume == 0.),
                false,
                volume == 0.,
            ))
            .child(
                div()
                    .min_w(px(volume_width))
                    .flex_none()
                    .w(px(volume_width))
                    .child(slider_with_live_drag(
                        "player-volume",
                        crate::tr!("player.volume"),
                        608,
                        Slider {
                            value: volume,
                            min: 0.,
                            max: 1.,
                            step: 0.05,
                            enabled: audio_available,
                        },
                        Self::set_volume,
                        self.volume_drag.clone(),
                        cx,
                    )),
            )
            .child(
                self.devices_anchor
                    .capture(
                        style(
                            compact_control(
                                "player-devices",
                                crate::tr!("player.output-device"),
                                IconName::MonitorSpeaker,
                                609,
                                !self.in_shared_room(),
                                self.devices_open,
                            ),
                            !self.devices_open,
                            self.devices_open,
                        )
                        .tooltip_enabled(!self.devices_open)
                        .on_click(cx.listener(|bar, _, window, cx| bar.show_devices(window, cx))),
                    )
                    .mr(px(if layout.tight { 0. } else { fluid::space::XS })),
            )
            .child(style(
                glyph(queue, "player-queue", Glyph::Queue, active_panel),
                !active_panel,
                active_panel,
            ))
            .when(self.current().is_some(), |dock| {
                dock.child(style(
                    glyph(lyrics, "player-lyrics", Glyph::Lyrics, active_lyrics),
                    !active_lyrics,
                    active_lyrics,
                ))
            })
            .when(listening_tool, |tools| {
                tools.child(style(
                    glyph(
                        self.listening_tool(cx),
                        "player-listening",
                        Glyph::Fullscreen,
                        self.listening_presentation,
                    ),
                    false,
                    false,
                ))
            })
    }
}

impl Render for PlayerBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(transition) = &mut self.cover_transition {
            let now = Instant::now();
            // The animation schedules its own frames. Discard the old artwork as soon as the
            // longer crossfade ends, including after restoring a minimized window.
            if super::native::minimized(window)
                || now.duration_since(*transition.started.get_or_insert(now))
                    >= AMBILIGHT_TRANSITION
            {
                self.cover_transition = None;
            }
        }
        let geometry = Geometry::for_window(window)
            .with_rail(window.viewport_size().width.into(), self.rail_width);
        let layout = Layout::for_window(window, self.rail_width);
        let (layout, tool_basis) = if !self.listening_presentation && !layout.tight {
            layout.fit_workspace(window.viewport_size().width.into(), geometry)
        } else {
            (layout, 0.)
        };
        let compact = layout.compact;
        let listening_tool = self.place_listening_control(window);
        let row = div()
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h_full()
            .gap(px(layout.gap()))
            .child(self.track_details(compact, geometry, layout, listening_tool, window, cx))
            .child(self.transport_section(compact, layout, cx))
            .child(
                self.tools(compact, layout, listening_tool, window, cx)
                    .when(!self.listening_presentation && !layout.tight, |tools| {
                        tools.flex_basis(px(tool_basis))
                    })
                    .when(layout.tight, |tools| tools.flex_none()),
            );
        #[cfg(feature = "capture")]
        let row = self.layout_probe.record(row);
        let height = px(geometry.player());
        div()
            .id("home-transport")
            .accessibility_id("home-transport")
            .role(Role::Group)
            .aria_label(crate::tr!("player.playback-status"))
            .when(
                !self.listening_presentation && self.current().is_some(),
                |bar| {
                    bar.on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "f10" && event.keystroke.modifiers.shift {
                            let bounds = window
                                .rendered_span(
                                    super::music::detail::hero_motion::PLAYER_ARTWORK_SPAN,
                                )
                                .unwrap_or_else(|| {
                                    gpui::Bounds::new(
                                        window.mouse_position(),
                                        gpui::size(px(1.), px(1.)),
                                    )
                                });
                            cx.stop_propagation();
                            cx.emit(TrackMenuRequested(bounds));
                        }
                    }))
                },
            )
            .relative()
            .flex_none()
            .h(height)
            .min_h(height)
            .px(px(layout.inset()))
            .py_0()
            .gap(px(3.))
            .flex()
            .flex_col()
            .justify_center()
            .border_t_0()
            .text_color(rgb(fluid::PRIMARY))
            .bg(gpui::transparent_black())
            .child(row)
            .children(self.sound_popover_panel(window, cx))
            .children(self.devices_panel(window, cx))
    }
}

fn playlist_player_icon(button: ActionIcon, size: f32, muted: bool) -> ActionIcon {
    button
        .pixel_size(px(size))
        .variant(guise::Variant::Subtle)
        .color(gpui::Hsla::from(rgb(if muted {
            playlist::INK_SECONDARY
        } else {
            playlist::SIGNAL
        })))
}

fn player_button(
    id: &'static str,
    label: &'static str,
    glyph: IconName,
    order: isize,
    (enabled, active): (bool, bool),
    action: impl Fn(&mut Playback) + 'static,
    cx: &Context<PlayerBar>,
) -> ActionIcon {
    let button = compact_control(id, label, glyph, order, enabled, active);
    if enabled {
        button.on_click(cx.listener(move |bar, _, _, cx| bar.command(cx, &action)))
    } else {
        button
    }
}
