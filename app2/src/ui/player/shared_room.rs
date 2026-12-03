use std::time::{Duration, Instant};

use gpui::{Context, EventEmitter};

use crate::{
    playback::{Playback, QueueEntry, SharedRoomAudio, Status},
    storage::Account,
};

use super::{PlayerBar, SeekRequested};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum SharedRoomUserAction {
    Toggle,
    SetPaused(bool),
    Previous,
    Next,
    Seek(Duration),
}

impl EventEmitter<SharedRoomUserAction> for PlayerBar {}

impl PlayerBar {
    pub(in crate::ui) fn in_shared_room(&self) -> bool {
        self.shared_room_host.is_some()
    }

    #[cfg(all(test, feature = "capture", windows))]
    pub(in crate::ui) fn shared_room_parked_position(&self) -> Option<f64> {
        if !self.in_shared_room() {
            return None;
        }
        let update = self.playback.queue_resume_update(None)?;
        Some(update.progress.position_ms as f64 / 1000.)
    }

    pub(in crate::ui) fn can_start_shared_room(&self) -> bool {
        !self.in_shared_room()
            && !self.playback.video_holds_audio()
            && !self.queue_restore_pending()
    }

    pub(in crate::ui) fn begin_shared_room(&mut self, host: bool, cx: &mut Context<Self>) -> bool {
        if !self.can_start_shared_room() {
            return false;
        }
        if let Some(progress) = self.playback.collection_checkpoint() {
            cx.emit(progress);
        }
        if !self.playback.begin_shared_room() {
            return false;
        }
        self.devices_open = false;
        self.devices_return = None;
        self.spotify_connect.dismiss();
        self.shared_room_host = Some(host);
        self.publish_queue_resume(true, cx);
        self.refresh_shared_room(cx);
        true
    }

    pub(in crate::ui) fn end_shared_room(&mut self, cx: &mut Context<Self>) {
        if self.shared_room_host.take().is_some() {
            self.playback.end_shared_room();
            self.refresh_shared_room(cx);
        }
    }

    pub(in crate::ui) fn stop_shared_room(&mut self, cx: &mut Context<Self>) {
        if self.playback.stop_shared_room() {
            self.refresh_shared_room(cx);
        }
    }

    pub(in crate::ui) fn prepare_shared_room(
        &mut self,
        entry: QueueEntry,
        account: Account,
        position: Duration,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let generation = self
            .playback
            .prepare_shared_room(entry, account, position)?;
        self.refresh_shared_room(cx);
        Some(generation)
    }

    pub(in crate::ui) fn apply_shared_room(
        &mut self,
        generation: u64,
        timeline: u64,
        position: Option<Duration>,
        paused: bool,
        at: Option<Instant>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .playback
            .apply_shared_room(generation, timeline, position, paused, at)
        {
            self.start_polling(cx);
            true
        } else {
            false
        }
    }

    pub(in crate::ui) fn shared_room_audio(&self) -> Option<SharedRoomAudio> {
        self.playback.shared_room_audio()
    }

    pub(in crate::ui) fn transport_available(&self, action: SharedRoomUserAction) -> bool {
        match self.shared_room_host {
            Some(host) => {
                return host
                    && (!matches!(action, SharedRoomUserAction::Seek(_))
                        || self.playback.seekable());
            }
            None if self.playback.video_holds_audio() => return false,
            None => {}
        }
        match action {
            SharedRoomUserAction::Toggle => self.can_toggle_playback(),
            SharedRoomUserAction::SetPaused(true) => {
                matches!(self.playback.status(), Status::Playing)
            }
            SharedRoomUserAction::SetPaused(false) => {
                let available = self.playback.current().is_some()
                    && matches!(
                        self.playback.status(),
                        Status::Paused | Status::Idle | Status::Failed(_)
                    );
                #[cfg(target_os = "linux")]
                let available = available || self.media_queue_can_start();
                available
            }
            SharedRoomUserAction::Previous => self.playback.can_previous(),
            SharedRoomUserAction::Next => self.playback.can_next(),
            SharedRoomUserAction::Seek(_) => self.playback.seekable(),
        }
    }

    pub(in crate::ui) fn transport(
        &mut self,
        action: SharedRoomUserAction,
        cx: &mut Context<Self>,
    ) {
        if !self.transport_available(action) {
            return;
        }
        if self.in_shared_room() {
            cx.emit(action);
            return;
        }
        match action {
            SharedRoomUserAction::Toggle | SharedRoomUserAction::SetPaused(_) => {
                self.command(cx, Playback::toggle_pause);
            }
            SharedRoomUserAction::Previous => self.command(cx, Playback::previous),
            SharedRoomUserAction::Next => self.command(cx, Playback::next),
            SharedRoomUserAction::Seek(position) => {
                let seconds = position
                    .as_secs_f64()
                    .min(self.playback.duration().unwrap_or(f64::MAX));
                self.command(cx, |playback| playback.seek(seconds));
                cx.emit(SeekRequested(seconds));
            }
        }
    }

    fn refresh_shared_room(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.refresh_cover();
        self.sync_progress(cx);
        self.start_polling(cx);
        self.publish_media_snapshot();
        cx.notify();
    }
}
