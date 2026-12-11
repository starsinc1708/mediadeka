use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use crate::acquisition::{JobState, JobView};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum QueueStatus {
    Loading,
    Empty,
    Ready,
    Unavailable,
    Stale,
}

#[derive(Default)]
pub(super) struct QueueSnapshot {
    pub(super) jobs: Vec<JobView>,
    pub(super) error: Option<String>,
    observed: Option<Instant>,
    rates: BTreeMap<i64, u64>,
}

impl QueueSnapshot {
    pub(super) fn status(&self) -> QueueStatus {
        match (self.error.is_some(), self.jobs.is_empty(), self.observed) {
            (true, true, _) => QueueStatus::Unavailable,
            (true, false, _) => QueueStatus::Stale,
            (false, _, None) => QueueStatus::Loading,
            (false, true, Some(_)) => QueueStatus::Empty,
            (false, false, Some(_)) => QueueStatus::Ready,
        }
    }

    pub(super) fn allows_commands(&self) -> bool {
        self.status() == QueueStatus::Ready
    }

    pub(super) fn rate(&self, id: i64) -> Option<u64> {
        self.rates.get(&id).copied()
    }

    pub(super) fn apply(&mut self, result: Result<Vec<JobView>, String>, now: Instant) -> bool {
        self.rates.clear();
        let jobs = match result {
            Ok(jobs) => jobs,
            Err(error) => {
                self.error = Some(error);
                self.observed = None;
                return false;
            }
        };
        self.error = None;
        if let Some(elapsed) = self
            .observed
            .replace(now)
            .map(|previous| now.saturating_duration_since(previous))
            && (Duration::from_secs(1)..=Duration::from_secs(10)).contains(&elapsed)
        {
            let previous: BTreeMap<_, _> = self
                .jobs
                .iter()
                .filter(|job| job.state == JobState::Downloading)
                .map(|job| (job.id, job.received))
                .collect();
            for job in jobs.iter().filter(|job| job.state == JobState::Downloading) {
                if let Some(rate) = previous
                    .get(&job.id)
                    .and_then(|before| job.received.checked_sub(*before))
                    .map(|delta| (delta as f64 / elapsed.as_secs_f64()) as u64)
                    .filter(|rate| *rate != 0)
                {
                    self.rates.insert(job.id, rate);
                }
            }
        }
        let active = jobs.iter().any(|job| {
            matches!(
                job.state,
                JobState::Queued
                    | JobState::Downloading
                    | JobState::Verifying
                    | JobState::Published
            )
        });
        self.jobs = jobs;
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn downloading(received: u64) -> JobView {
        JobView {
            id: 17,
            state: JobState::Downloading,
            label: "Fixture recording".into(),
            received,
            bytes: 100,
            quality: None,
            failure: None,
        }
    }

    #[test]
    fn unavailable_queue_never_means_empty_and_recovery_replaces_the_snapshot() {
        let mut queue = QueueSnapshot::default();
        let start = Instant::now();
        let sample = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(queue.status(), QueueStatus::Loading);
        assert!(!queue.apply(Err("busy".into()), sample(0)));
        assert_eq!(queue.status(), QueueStatus::Unavailable);
        assert!(!queue.allows_commands());

        let page_of_jobs = |received| {
            (0..10)
                .map(|offset| {
                    let mut job = downloading(received);
                    job.id += offset;
                    job
                })
                .collect()
        };
        assert!(queue.apply(Ok(page_of_jobs(12)), sample(2)));
        assert!(queue.allows_commands());
        assert!(queue.apply(Ok(page_of_jobs(36)), sample(4)));
        assert_eq!(queue.rate(17), Some(12));

        for second in [6, 8] {
            assert!(!queue.apply(Err("busy".into()), sample(second)));
            assert_eq!(queue.status(), QueueStatus::Stale);
            assert!(!queue.allows_commands());
            assert_eq!((queue.jobs[0].id, queue.jobs[0].received), (17, 36));
            assert_eq!(
                queue.jobs.iter().map(|job| job.id).collect::<Vec<_>>(),
                (17..27).collect::<Vec<_>>()
            );
            assert_eq!(queue.rate(17), None);
        }

        assert!(queue.apply(Ok(vec![downloading(92)]), sample(10)));
        assert_eq!(queue.status(), QueueStatus::Ready);
        assert!(queue.error.is_none());
        assert!(queue.allows_commands());
        assert_eq!(queue.rate(17), None);
        assert!(!queue.apply(Ok(vec![]), sample(12)));
        assert_eq!(queue.status(), QueueStatus::Empty);
        assert!(!queue.allows_commands());
        assert!(!queue.apply(Err("busy".into()), sample(14)));
        assert_eq!(queue.status(), QueueStatus::Unavailable);
    }
}
