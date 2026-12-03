use std::time::{Duration, Instant};

use crate::storage::Account;

use super::{Command, Playback, QueueEntry, Status};

pub(super) struct SharedRoom {
    pub(super) entry: Option<QueueEntry>,
    pub(super) personal_position: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SharedRoomAudio {
    pub(crate) generation: u64,
    pub(crate) timeline: Option<u64>,
    pub(crate) ready: bool,
    pub(crate) paused: bool,
    pub(crate) seeking: bool,
    pub(crate) buffering: bool,
    pub(crate) position: Duration,
    pub(crate) duration: Option<Duration>,
    pub(crate) seekable: bool,
    pub(crate) ended: bool,
    pub(crate) error: bool,
}

impl Playback {
    fn set_shared_room_frame_idle(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.frame.generation = self.generation;
        self.frame.clear_track();
        self.frame.error = None;
        self.frame.sleep_timer = None;
        self.frame.sleep_halted = false;
        self.frame.sleep_blocked_load = false;
        self.sleep_update_sequence = None;
        self.automatic_start_from = None;
        self.prefetched_near_end = false;
    }

    pub(crate) fn begin_shared_room(&mut self) -> bool {
        if self.shared_room.is_some() || self.video_holds_audio {
            return false;
        }
        let personal_position = self.queue.current().map(|_| {
            if self.frame.completed {
                0.
            } else {
                self.position()
            }
        });
        self.shared_room = Some(SharedRoom {
            entry: None,
            personal_position,
        });
        self.queued_selection_revision = self.queued_selection_revision.wrapping_add(1);
        self.resume_position = None;
        self.stop_shared_room_input();
        true
    }

    pub(crate) fn end_shared_room(&mut self) {
        if let Some(room) = self.shared_room.take() {
            self.stop_shared_room_input();
            self.resume_position = room.personal_position;
        }
    }

    pub(crate) fn prepare_shared_room(
        &mut self,
        entry: QueueEntry,
        account: Account,
        position: Duration,
    ) -> Option<u64> {
        if !entry.is_playable() {
            return None;
        }
        self.shared_room.as_mut()?.entry = Some(entry.clone());
        self.set_shared_room_frame_idle();
        self.frame.status = Status::Loading;
        self.send(Command::PrepareRoom {
            entry: Box::new(entry),
            account: Box::new(account),
            position: position.as_secs_f64(),
        });
        Some(self.generation)
    }

    pub(crate) fn apply_shared_room(
        &mut self,
        generation: u64,
        timeline: u64,
        position: Option<Duration>,
        paused: bool,
        at: Option<Instant>,
    ) -> bool {
        if self.generation != generation
            || self
                .shared_room
                .as_ref()
                .is_none_or(|room| room.entry.is_none())
            || self.frame.completed
            || matches!(self.frame.status, Status::Failed(_))
        {
            return false;
        }
        self.send(Command::ApplyRoom {
            timeline,
            position: position.map(|position| position.as_secs_f64()),
            paused,
            at,
        });
        true
    }

    pub(crate) fn stop_shared_room(&mut self) -> bool {
        if self
            .shared_room
            .as_mut()
            .and_then(|room| room.entry.take())
            .is_none()
        {
            return false;
        }
        self.stop_shared_room_input();
        true
    }

    fn stop_shared_room_input(&mut self) {
        self.set_shared_room_frame_idle();
        if self.worker.is_some() {
            self.send(Command::StopRoom);
        }
    }

    pub(crate) fn shared_room_audio(&self) -> Option<SharedRoomAudio> {
        self.shared_room.as_ref()?.entry.as_ref()?;
        let frame = &self.frame;
        let to_duration = |value| Duration::try_from_secs_f64(value).ok();
        Some(SharedRoomAudio {
            generation: self.generation,
            timeline: frame.room_timeline,
            ready: frame.room_ready,
            paused: frame.room_paused,
            seeking: frame.room_seeking,
            buffering: frame.room_buffering,
            position: to_duration(frame.position).unwrap_or_default(),
            duration: frame.duration.and_then(to_duration),
            seekable: frame.seekable,
            ended: frame.completed,
            error: matches!(frame.status, Status::Failed(_)),
        })
    }
}
