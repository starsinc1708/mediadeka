use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local, NaiveDate, Utc};

use crate::playback::{ListeningCheckpoint, QueueEntry};
use crate::storage::Account;

use super::{Frame, Status};

const POSITION_JITTER: Duration = Duration::from_millis(280);
const SEEK_CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SAMPLE_GAP: Duration = Duration::from_secs(3);
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(5);
static NEXT_PLAY: AtomicU64 = AtomicU64::new(0);

pub(super) fn playback_id() -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let process = std::process::id();
    let occurrence = NEXT_PLAY.fetch_add(1, Ordering::Relaxed);
    format!("{time}-{process}-{occurrence}")
}

#[derive(Default)]
pub(super) struct ListeningClock {
    anchor: Option<(f64, Instant)>,
    seek: Option<Seek>,
    revision: u64,
}

enum Seek {
    Mpv,
    Soloist { sequence: u64, requested: Instant },
    Cast { requested: Instant },
}

impl ListeningClock {
    pub(super) fn mpv_seeking(&mut self) {
        self.anchor = None;
        self.seek = Some(Seek::Mpv);
    }

    pub(super) fn mpv_seek_pending(&self) -> bool {
        matches!(self.seek, Some(Seek::Mpv))
    }

    pub(super) fn soloist_seek(&mut self, sequence: u64, requested: Instant) {
        self.anchor = None;
        self.seek = Some(Seek::Soloist {
            sequence,
            requested,
        });
    }

    pub(super) fn soloist_position(&mut self, confirmed: Option<u64>, now: Instant) {
        if let Some(Seek::Soloist {
            sequence,
            requested,
        }) = self.seek
        {
            if confirmed == Some(sequence) {
                self.landed();
            } else if now.duration_since(requested) >= SEEK_CONFIRM_TIMEOUT {
                self.seek = None;
            }
        }
    }

    pub(super) fn cast_seek(&mut self, requested: Instant) {
        self.anchor = None;
        self.seek = Some(Seek::Cast { requested });
    }

    pub(super) fn cast_position(&mut self, confirmed: bool, now: Instant) {
        if confirmed {
            self.landed();
        } else if let Some(Seek::Cast { requested }) = self.seek
            && now.duration_since(requested) >= SEEK_CONFIRM_TIMEOUT
        {
            self.discontinuity();
        }
    }

    pub(super) fn discontinuity(&mut self) {
        self.clear_anchor();
        self.seek = None;
    }

    pub(super) fn clear_anchor(&mut self) {
        self.anchor = None;
    }

    pub(super) fn landed(&mut self) {
        self.discontinuity();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn sample(&mut self, frame: &mut Frame, now: Instant) -> Option<Progress> {
        frame.seek_revision = self.revision;
        if self.seek.is_some() || frame.source.is_none() {
            self.anchor = None;
            return None;
        }
        let playing = frame.status == Status::Playing;
        let position = frame.position;
        let mut measured = None;
        if let Some((previous, at)) = self.anchor {
            let delta = position - previous;
            let elapsed = now.duration_since(at);
            if let Ok(progress) = Duration::try_from_secs_f64(delta) {
                if progress <= elapsed + POSITION_JITTER {
                    if !progress.is_zero() && !elapsed.is_zero() && elapsed <= MAX_SAMPLE_GAP {
                        frame.listened += progress;
                        measured = Some(Progress { elapsed, progress });
                    }
                } else {
                    // An external seek can change Soloist's position without a local command.
                    self.revision = self.revision.wrapping_add(1);
                    frame.seek_revision = self.revision;
                }
            } else if position.is_finite() && previous - position > POSITION_JITTER.as_secs_f64() {
                self.revision = self.revision.wrapping_add(1);
                frame.seek_revision = self.revision;
            }
            if playing
                && (previous - position).abs() <= POSITION_JITTER.as_secs_f64()
                && position <= previous
            {
                return None;
            }
        }
        self.anchor = playing.then_some((position, now));
        measured
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::{SoundSource, tests::entry};

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn samples_confirmed_audio_but_excludes_pauses_buffering_and_seek_landings() {
        let start = Instant::now();
        let mut frame = Frame {
            status: Status::Playing,
            source: Some(SoundSource::LocalFile),
            ..Frame::default()
        };
        let mut clock = ListeningClock::default();
        assert!(clock.sample(&mut frame, start).is_none());

        frame.position = 2.;
        assert_eq!(
            clock
                .sample(&mut frame, start + seconds(2))
                .unwrap()
                .progress,
            seconds(2)
        );
        frame.status = Status::Paused;
        assert!(clock.sample(&mut frame, start + seconds(3)).is_none());
        clock.mpv_seeking();
        frame.position = 80.;
        assert!(clock.sample(&mut frame, start + seconds(4)).is_none());
        clock.landed();
        frame.status = Status::Playing;
        assert!(clock.sample(&mut frame, start + seconds(5)).is_none());

        frame.position = 81.;
        frame.status = Status::Loading;
        assert_eq!(
            clock
                .sample(&mut frame, start + seconds(6))
                .unwrap()
                .progress,
            seconds(1)
        );
        assert!(clock.sample(&mut frame, start + seconds(7)).is_none());
        frame.status = Status::Playing;
        assert!(clock.sample(&mut frame, start + seconds(8)).is_none());

        clock.cast_seek(start + seconds(8));
        frame.position = 82.;
        assert!(clock.sample(&mut frame, start + seconds(9)).is_none());
        clock.cast_position(true, start + seconds(9));
        assert!(clock.sample(&mut frame, start + seconds(9)).is_none());
        frame.position = 83.;
        assert_eq!(
            clock
                .sample(&mut frame, start + seconds(10))
                .unwrap()
                .progress,
            seconds(1)
        );
        assert_eq!(frame.listened, seconds(4));

        frame.position = 87.;
        assert!(clock.sample(&mut frame, start + seconds(14)).is_none());
        assert_eq!(frame.listened, seconds(4));
        frame.position = 88.;
        assert_eq!(
            clock
                .sample(&mut frame, start + seconds(15))
                .unwrap()
                .progress,
            seconds(1)
        );
        assert_eq!(frame.listened, seconds(5));
    }

    #[test]
    fn midnight_splits_a_play_across_weeks_and_flushes_only_changed_totals() {
        use chrono::{Datelike, FixedOffset, TimeZone, Weekday};

        let now = Instant::now();
        let offset = FixedOffset::east_opt(4 * 3600).unwrap();
        let local_day = |time: DateTime<Utc>| time.with_timezone(&offset).date_naive();
        let boundary = offset
            .with_ymd_and_hms(2026, 12, 7, 0, 0, 0)
            .unwrap()
            .to_utc();
        let mut play = MeasuredPlay::new(entry(0, None), None, None, now);
        play.record(
            Progress {
                elapsed: seconds(2),
                progress: seconds(2),
            },
            boundary + seconds(1),
            local_day,
        );
        assert!(play.checkpoint(now + seconds(2), false).is_empty());
        let first = play.checkpoint(now + seconds(2), true);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].day.weekday(), Weekday::Sun);
        assert_eq!(first[1].day.weekday(), Weekday::Mon);
        assert_eq!(first[0].listened_ms, 1_000);
        assert_eq!(first[1].listened_ms, 1_000);
        assert_eq!(first[0].play_id, first[1].play_id);
        assert!(play.checkpoint(now + seconds(2), true).is_empty());

        play.record(
            Progress {
                elapsed: seconds(1),
                progress: seconds(1),
            },
            boundary + seconds(2),
            local_day,
        );
        let second = play.checkpoint(now + seconds(7), false);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].day, first[1].day);
        assert_eq!(second[0].listened_ms, 2_000);
        assert_eq!(second[0].play_id, first[1].play_id);
    }
}

pub(super) struct Progress {
    elapsed: Duration,
    progress: Duration,
}

pub(super) struct MeasuredPlay {
    id: String,
    entry: QueueEntry,
    account: Option<Account>,
    metadata_account: Option<Account>,
    days: BTreeMap<NaiveDate, Day>,
    checkpoint_at: Instant,
}

#[derive(Default)]
struct Day {
    duration: Duration,
    checkpoint_ms: u64,
}

impl MeasuredPlay {
    pub(super) fn new(
        entry: QueueEntry,
        account: Option<Account>,
        metadata_account: Option<Account>,
        now: Instant,
    ) -> Self {
        Self {
            id: playback_id(),
            entry,
            account,
            metadata_account,
            days: BTreeMap::new(),
            checkpoint_at: now,
        }
    }

    pub(super) fn observe(&mut self, progress: Progress, wall_time: SystemTime) {
        self.record(progress, wall_time.into(), |time| {
            time.with_timezone(&Local).date_naive()
        });
    }

    fn record(
        &mut self,
        sample: Progress,
        end: DateTime<Utc>,
        day_at: impl Fn(DateTime<Utc>) -> NaiveDate,
    ) {
        let elapsed_ns = sample.elapsed.as_nanos() as u64;
        let start = end - sample.elapsed;
        let first = day_at(start);
        let last = day_at(end);
        if first == last {
            self.days.entry(first).or_default().duration += sample.progress;
            return;
        }

        let mut left = 0;
        let mut right = elapsed_ns;
        while right - left > 1 {
            let mid = left + (right - left) / 2;
            if day_at(start + Duration::from_nanos(mid)) == first {
                left = mid;
            } else {
                right = mid;
            }
        }
        let first_ns = sample.progress.as_nanos() * u128::from(right) / u128::from(elapsed_ns);
        let first_duration = Duration::from_nanos(first_ns as u64);
        self.days.entry(first).or_default().duration += first_duration;
        self.days.entry(last).or_default().duration += sample.progress - first_duration;
    }

    pub(super) fn checkpoint(&mut self, now: Instant, force: bool) -> Vec<ListeningCheckpoint> {
        if !force && now.duration_since(self.checkpoint_at) < CHECKPOINT_INTERVAL {
            return Vec::new();
        }
        self.checkpoint_at = now;
        self.days
            .iter_mut()
            .filter_map(|(&day, value)| {
                let listened_ms = u64::try_from(value.duration.as_millis()).unwrap_or(u64::MAX);
                if listened_ms == value.checkpoint_ms {
                    return None;
                }
                value.checkpoint_ms = listened_ms;
                Some(ListeningCheckpoint {
                    day,
                    listened_ms,
                    play_id: self.id.clone(),
                    playlist: self.entry.playlist.clone(),
                    track: self.entry.track.clone(),
                    account: self.account.clone(),
                    metadata_account: self.metadata_account.clone(),
                })
            })
            .collect()
    }
}
