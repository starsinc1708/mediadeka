use super::{
    EpisodeId, TitleId, VideoId,
    model::{Episode, ProfileScope, Series, VideoModelError},
};

const DEFAULT_MINIMUM_RESUME_MS: u64 = 15_000;
const DEFAULT_FINISHED_TAIL_MS: u64 = 90_000;
const DEFAULT_FINISHED_RATIO: f64 = 0.95;
const MAX_HISTORY: usize = 10_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaybackState {
    pub profile: Option<ProfileScope>,
    pub video: VideoId,
    pub title: TitleId,
    pub episode: Option<EpisodeId>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
    pub audio_track: Option<String>,
    pub subtitle_track: Option<String>,
    pub updated_at_ms: u64,
}

impl PlaybackState {
    pub fn validate(&self) -> Result<(), VideoModelError> {
        if self.duration_ms > 0 && self.position_ms > self.duration_ms {
            return Err(VideoModelError::InvalidDuration);
        }
        if !valid_track(&self.audio_track) || !valid_track(&self.subtitle_track) {
            return Err(VideoModelError::InvalidId);
        }
        Ok(())
    }
}

fn valid_track(track: &Option<String>) -> bool {
    track.as_deref().is_none_or(|track| {
        !track.is_empty() && track.len() <= 64 && !track.chars().any(char::is_control)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressPolicy {
    pub minimum_resume_ms: u64,
    pub finished_tail_ms: u64,
    pub finished_ratio: f64,
}

impl ProgressPolicy {
    pub fn new(
        minimum_resume_ms: u64,
        finished_tail_ms: u64,
        finished_ratio: f64,
    ) -> Result<Self, VideoModelError> {
        if !finished_ratio.is_finite()
            || !(0.0..=1.0).contains(&finished_ratio)
            || finished_ratio == 0.0
        {
            return Err(VideoModelError::InvalidDuration);
        }
        Ok(Self {
            minimum_resume_ms,
            finished_tail_ms,
            finished_ratio,
        })
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        Self::new(
            self.minimum_resume_ms,
            self.finished_tail_ms,
            self.finished_ratio,
        )
        .map(|_| ())
    }
}

impl Default for ProgressPolicy {
    fn default() -> Self {
        Self {
            minimum_resume_ms: DEFAULT_MINIMUM_RESUME_MS,
            finished_tail_ms: DEFAULT_FINISHED_TAIL_MS,
            finished_ratio: DEFAULT_FINISHED_RATIO,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    NotStarted,
    InProgress,
    Finished,
}

impl ProgressPolicy {
    pub(crate) fn classify(&self, position_ms: u64, duration_ms: u64, completed: bool) -> Progress {
        if completed {
            return Progress::Finished;
        }
        if duration_ms == 0 {
            return if position_ms == 0 {
                Progress::NotStarted
            } else {
                Progress::InProgress
            };
        }
        let ratio = position_ms as f64 / duration_ms as f64;
        let by_tail =
            ratio >= 0.9 && position_ms.saturating_add(self.finished_tail_ms) >= duration_ms;
        if by_tail || ratio >= self.finished_ratio {
            return Progress::Finished;
        }
        let minimum = self.minimum_resume_ms.min(duration_ms / 2).max(1);
        if position_ms < minimum {
            Progress::NotStarted
        } else {
            Progress::InProgress
        }
    }
}

pub fn progress(state: &PlaybackState, policy: &ProgressPolicy) -> Progress {
    policy.classify(state.position_ms, state.duration_ms, state.completed)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContinueEntry {
    pub profile: Option<ProfileScope>,
    pub video: VideoId,
    pub title: TitleId,
    pub episode: Option<EpisodeId>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub audio_track: Option<String>,
    pub subtitle_track: Option<String>,
    pub updated_at_ms: u64,
}

impl ContinueEntry {
    pub fn remaining_ms(&self) -> Option<u64> {
        (self.duration_ms > self.position_ms).then(|| self.duration_ms - self.position_ms)
    }
}

fn newer(left: &PlaybackState, right: &PlaybackState) -> bool {
    left.updated_at_ms < right.updated_at_ms
        || (left.updated_at_ms == right.updated_at_ms && left.video.as_str() < right.video.as_str())
}

fn profile_key(profile: Option<&ProfileScope>) -> Option<(crate::model::ProviderId, &str)> {
    profile.map(|profile| (profile.provider, profile.profile_id.as_str()))
}

pub fn continue_watching(states: &[PlaybackState], policy: &ProgressPolicy) -> Vec<ContinueEntry> {
    let mut latest: Vec<PlaybackState> = Vec::new();
    for state in states {
        if state.validate().is_err() {
            continue;
        }
        let duplicate = latest.iter().position(|kept| {
            kept.profile == state.profile
                && kept.title == state.title
                && kept.episode == state.episode
        });
        match duplicate {
            Some(index) if newer(&latest[index], state) => latest[index] = state.clone(),
            Some(_) => {}
            None => latest.push(state.clone()),
        }
    }
    let mut entries = latest
        .into_iter()
        .filter(|state| progress(state, policy) == Progress::InProgress)
        .map(|state| ContinueEntry {
            profile: state.profile,
            video: state.video,
            title: state.title,
            episode: state.episode,
            position_ms: state.position_ms,
            duration_ms: state.duration_ms,
            audio_track: state.audio_track,
            subtitle_track: state.subtitle_track,
            updated_at_ms: state.updated_at_ms,
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        right
            .updated_at_ms
            .cmp(&left.updated_at_ms)
            .then_with(|| {
                profile_key(left.profile.as_ref()).cmp(&profile_key(right.profile.as_ref()))
            })
            .then_with(|| left.title.as_str().cmp(right.title.as_str()))
            .then_with(|| match (&left.episode, &right.episode) {
                (Some(left), Some(right)) => left.as_str().cmp(right.as_str()),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
    });
    entries
}

pub fn next_episode<'a>(series: &'a Series, current: &EpisodeId) -> Option<&'a Episode> {
    let episodes = series.ordered_episodes();
    let index = episodes.iter().position(|episode| &episode.id == current)?;
    let current = episodes[index];
    episodes[index + 1..].iter().copied().find(|episode| {
        episode.season_number == current.season_number
            || current.season_number == 0
            || episode.season_number > current.season_number
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchEvent {
    pub id: u64,
    pub profile: Option<ProfileScope>,
    pub video: VideoId,
    pub title: TitleId,
    pub episode: Option<EpisodeId>,
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
}

impl WatchEvent {
    pub fn validate(&self) -> Result<(), VideoModelError> {
        if self.ended_at_ms < self.started_at_ms {
            return Err(VideoModelError::InvalidDuration);
        }
        if self.duration_ms > 0 && self.position_ms > self.duration_ms {
            return Err(VideoModelError::InvalidDuration);
        }
        Ok(())
    }

    pub fn watched_ms(&self) -> u64 {
        if self.completed && self.duration_ms > 0 {
            return self.duration_ms;
        }
        let interval = self.ended_at_ms.saturating_sub(self.started_at_ms);
        if interval == 0 {
            0
        } else {
            self.position_ms.min(interval)
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchHistory {
    events: Vec<WatchEvent>,
    limit: usize,
}

impl WatchHistory {
    pub fn new(limit: usize) -> Result<Self, VideoModelError> {
        if limit == 0 || limit > MAX_HISTORY {
            return Err(VideoModelError::InvalidCollection);
        }
        Ok(Self {
            events: Vec::new(),
            limit,
        })
    }

    pub fn with_events(
        limit: usize,
        events: impl IntoIterator<Item = WatchEvent>,
    ) -> Result<Self, VideoModelError> {
        let mut history = Self::new(limit)?;
        for event in events {
            history.record(event)?;
        }
        Ok(history)
    }

    pub fn record(&mut self, event: WatchEvent) -> Result<(), VideoModelError> {
        event.validate()?;
        if let Some(index) = self
            .events
            .iter()
            .position(|existing| existing.id == event.id)
        {
            self.events.remove(index);
        }
        self.events.push(event);
        self.events.sort_by(|left, right| {
            right
                .started_at_ms
                .cmp(&left.started_at_ms)
                .then_with(|| right.id.cmp(&left.id))
        });
        let mut retained: std::collections::HashMap<_, usize> = std::collections::HashMap::new();
        self.events.retain(|event| {
            let key = event
                .profile
                .as_ref()
                .map(|profile| (profile.provider, profile.profile_id.clone()));
            let count = retained.entry(key).or_default();
            if *count < self.limit {
                *count += 1;
                true
            } else {
                false
            }
        });
        Ok(())
    }

    pub fn events(&self) -> &[WatchEvent] {
        &self.events
    }

    pub fn events_for<'a>(
        &'a self,
        profile: Option<&'a ProfileScope>,
    ) -> impl Iterator<Item = &'a WatchEvent> + 'a {
        self.events
            .iter()
            .filter(move |event| event.profile.as_ref() == profile)
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn last_completed(
        &self,
        profile: Option<&ProfileScope>,
        title: &TitleId,
    ) -> Option<&WatchEvent> {
        self.events.iter().find(|event| {
            event.completed && &event.title == title && event.profile.as_ref() == profile
        })
    }

    pub fn watched_ms(&self, profile: Option<&ProfileScope>, title: &TitleId) -> u64 {
        self.events_for(profile)
            .filter(|event| &event.title == title)
            .map(WatchEvent::watched_ms)
            .sum()
    }
}
