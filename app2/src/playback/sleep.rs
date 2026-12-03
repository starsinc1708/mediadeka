use std::time::{Duration, Instant};

use super::{Command, Playback, Status};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SleepTimer {
    Deadline { at: Instant, minutes: u16 },
    TrackEnd { generation: u64 },
}

impl SleepTimer {
    pub(super) fn after(now: Instant, minutes: u16) -> Option<Self> {
        if minutes == 0 {
            return None;
        }
        now.checked_add(Duration::from_secs(u64::from(minutes) * 60))
            .map(|at| Self::Deadline { at, minutes })
    }

    pub(super) fn for_generation(self, generation: u64) -> bool {
        matches!(self, Self::Deadline { .. })
            || matches!(self, Self::TrackEnd { generation: armed } if armed == generation)
    }

    pub(super) fn stops_at_end(self, generation: u64) -> bool {
        matches!(self, Self::TrackEnd { generation: armed } if armed == generation)
    }

    pub(super) fn elapsed(self, now: Instant) -> bool {
        matches!(self, Self::Deadline { at, .. } if now >= at)
    }

    pub(super) fn wait(self, now: Instant) -> Option<Duration> {
        match self {
            Self::Deadline { at, .. } => Some(at.saturating_duration_since(now)),
            Self::TrackEnd { .. } => None,
        }
    }

    pub(crate) fn remaining_seconds(self, now: Instant) -> Option<u64> {
        self.wait(now)
            .map(|time| time.as_secs() + u64::from(time.subsec_nanos() != 0))
    }
}

impl Playback {
    pub(crate) fn sleep_timer(&self) -> Option<SleepTimer> {
        self.frame.sleep_timer
    }

    pub(crate) fn can_start_sleep_timer(&self) -> bool {
        !self.video_holds_audio
            && self.current().is_some()
            && matches!(
                self.frame.status,
                Status::Loading | Status::Playing | Status::Paused
            )
    }

    pub(crate) fn sleep_after(&mut self, minutes: u16) {
        if self.can_start_sleep_timer()
            && let Some(timer) = SleepTimer::after(Instant::now(), minutes)
        {
            self.request_sleep_timer(Some(timer));
        }
    }

    pub(crate) fn sleep_at_track_end(&mut self) {
        if self.can_start_sleep_timer() {
            self.arm_sleep_at_track_end();
        }
    }

    pub(super) fn arm_sleep_at_track_end(&mut self) {
        self.request_sleep_timer(Some(SleepTimer::TrackEnd {
            generation: self.generation,
        }));
    }

    pub(crate) fn cancel_sleep_timer(&mut self) {
        if self.frame.sleep_timer.is_some() {
            self.request_sleep_timer(None);
        }
    }

    fn request_sleep_timer(&mut self, timer: Option<SleepTimer>) {
        let before = self.sequence;
        self.send(Command::SetSleepTimer(timer));
        if self.sequence != before {
            self.sleep_update_sequence = Some(self.sequence);
            self.frame.sleep_timer = timer;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_expires_at_its_deadline_across_tracks() {
        let start = Instant::now();
        let timer = SleepTimer::after(start, 15).unwrap();
        let deadline = start + Duration::from_secs(900);
        assert!(timer.for_generation(1) && timer.for_generation(2));
        assert_eq!(
            timer.remaining_seconds(deadline - Duration::from_millis(1)),
            Some(1)
        );
        assert!(!timer.elapsed(deadline - Duration::from_millis(1)));
        assert!(timer.elapsed(deadline));
        assert_eq!(timer.remaining_seconds(deadline), Some(0));
    }

    #[test]
    fn end_of_track_timer_uses_the_armed_generation() {
        let timer = SleepTimer::TrackEnd { generation: 3 };
        assert!(timer.for_generation(3));
        assert!(timer.stops_at_end(3));
        assert!(!timer.for_generation(4));
        assert!(!timer.stops_at_end(4));
        assert!(!timer.elapsed(Instant::now()));
    }
}
