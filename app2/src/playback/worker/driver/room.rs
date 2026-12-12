use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use crate::{playback::QueueEntry, storage::Account};

use super::{Driver, Message};

const SEEK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct RoomPlayback {
    pub(super) active: bool,
    action: Option<Action>,
    seeking_since: Option<Instant>,
}

struct Action {
    timeline: u64,
    position: Option<f64>,
    paused: bool,
    at: Option<Instant>,
}

impl Driver {
    pub(super) fn prepare_room(
        &mut self,
        entry: QueueEntry,
        account: Account,
        position: f64,
        sender: &mpsc::Sender<Message>,
    ) -> Result<(), String> {
        self.stop_room()?;
        self.room.active = true;
        self.open_room(entry, account, position, sender)
    }

    pub(super) fn stop_room(&mut self) -> Result<(), String> {
        self.room = RoomPlayback::default();
        self.frame.sleep_timer = None;
        self.frame.sleep_halted = false;
        self.frame.sleep_blocked_load = false;
        self.reset_transition();
        self.clear_preparation();
        let receipt = self.stop_cast_for_shutdown();
        let result = self.stop();
        if result.is_err() {
            self.mpv = None;
        }
        let remote = self.wait_for_cast_shutdown(receipt);
        self.dlna.restore_paused = false;
        self.dlna.local_entry = None;
        self.frame.renderer = None;
        self.frame.clear_track();
        self.measured_play = None;
        self.listening = Default::default();
        result.and(remote)
    }

    pub(super) fn clear_room_action(&mut self) {
        self.room.action = None;
        self.room.seeking_since = None;
    }

    pub(super) fn set_room_action(
        &mut self,
        timeline: u64,
        position: Option<f64>,
        paused: bool,
        at: Option<Instant>,
    ) {
        if self.room.active && !self.frame.completed {
            self.room.action = Some(Action {
                timeline,
                position,
                paused,
                at,
            });
        }
    }

    pub(super) fn room_wait(&self, now: Instant) -> Option<Duration> {
        if self.frame.room_ready && !self.frame.room_seeking {
            let at = self.room.action.as_ref()?.at?;
            at.checked_duration_since(now)
                .filter(|wait| !wait.is_zero())
        } else {
            None
        }
    }

    pub(super) fn poll_room(&mut self, now: Instant) {
        if !self.room.active || !self.refresh_room_clock() {
            return;
        }
        if self.frame.room_seeking {
            if self
                .room
                .seeking_since
                .is_some_and(|start| now.saturating_duration_since(start) >= SEEK_TIMEOUT)
            {
                self.fail(crate::tr!("shared-room.seek-source-timeout").into());
            }
            return;
        }
        self.room.seeking_since = None;
        if let Err(error) = self.run_room_action(now) {
            self.fail(error.into());
        }
    }

    fn run_room_action(&mut self, now: Instant) -> Result<(), String> {
        let Some(mut action) = self.room.action.take() else {
            return Ok(());
        };
        let early = action.at.is_some_and(|at| at > now);
        if early && !self.frame.room_paused {
            self.room.action = Some(action);
            return Ok(());
        }
        if let Some(position) = action.position.take() {
            let position = position.min(self.frame.duration.unwrap_or(f64::MAX));
            if (self.frame.position - position).abs() >= 0.001 {
                if !self.frame.seekable {
                    return Err(crate::tr!("shared-room.seek-source-unsupported").into());
                }
                self.pause(true)?;
                self.seek(position)?;
                self.frame.room_seeking = true;
                self.room.seeking_since = Some(now);
                self.room.action = Some(action);
                self.refresh_room_clock();
                return Ok(());
            }
        }
        if early {
            self.room.action = Some(action);
            return Ok(());
        }
        if self.frame.room_paused != action.paused {
            self.pause(action.paused)?;
            self.refresh_room_clock();
        }
        if self.frame.room_paused == action.paused {
            self.frame.room_timeline = Some(action.timeline);
        } else {
            self.room.action = Some(action);
        }
        Ok(())
    }

    fn refresh_room_clock(&mut self) -> bool {
        let (Some(file), Some(mpv)) = (&self.file, &self.mpv) else {
            return false;
        };
        if !self.frame.room_ready || !file.loaded || mpv.current_playlist_id() != Some(file.id) {
            return false;
        }
        if !self.frame.room_seeking
            && let Some(position) = mpv
                .double(c"time-pos")
                .filter(|position| position.is_finite())
        {
            self.frame.position = position.max(0.);
        }
        self.frame.room_paused = mpv.flag(c"pause").unwrap_or(file.paused);
        self.frame.room_buffering = mpv.flag(c"paused-for-cache").unwrap_or(file.buffering);
        true
    }
}
