//! Native media-session bridge shared by platform integrations.
//!
//! The player publishes one snapshot of what it is playing. Platform
//! adapters translate it into their system panel and send commands back
//! through the same playback commands the on-screen transport uses.

use std::time::Duration;

use async_channel::Receiver;
use raw_window_handle::RawWindowHandle;

use crate::{playback::Status, providers::is_public_artwork_url};

#[cfg(all(test, feature = "capture", windows))]
mod acceptance;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MediaState {
    Playing,
    Paused,
    Loading,
    Stopped,
}

impl From<&Status> for MediaState {
    fn from(status: &Status) -> Self {
        match status {
            Status::Playing => Self::Playing,
            Status::Paused => Self::Paused,
            Status::Loading => Self::Loading,
            Status::Idle | Status::Failed(_) => Self::Stopped,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MediaSnapshot {
    pub generation: u64,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub artwork: Option<String>,
    pub state: MediaState,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub seekable: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

impl MediaSnapshot {
    /// Panels may show an image only from the same public hosts the
    /// in-app artwork loader accepts.
    pub(crate) fn artwork_url(value: Option<&str>) -> Option<String> {
        value
            .filter(|url| is_public_artwork_url(url))
            .map(str::to_owned)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MediaCommand {
    Play,
    Pause,
    Next,
    Previous,
    Seek { generation: u64, position: Duration },
}

impl MediaCommand {
    pub(crate) fn applies_to(self, current_generation: u64) -> bool {
        match self {
            Self::Seek { generation, .. } => generation == current_generation,
            _ => true,
        }
    }
}

pub(crate) struct MediaSession {
    #[cfg(windows)]
    inner: windows::Session,
    last: Option<MediaSnapshot>,
    commands: Receiver<MediaCommand>,
}

impl MediaSession {
    pub(crate) fn new(window: Option<RawWindowHandle>) -> Self {
        #[cfg(windows)]
        let (inner, commands) = windows::Session::new(window);
        #[cfg(not(windows))]
        let commands = {
            let _ = window;
            let (_commands, commands) = async_channel::unbounded();
            commands
        };
        Self {
            #[cfg(windows)]
            inner,
            last: None,
            commands,
        }
    }

    pub(crate) fn commands(&self) -> Receiver<MediaCommand> {
        self.commands.clone()
    }

    pub(crate) fn update(&mut self, snapshot: Option<MediaSnapshot>) {
        if self.last == snapshot {
            return;
        }
        #[cfg(windows)]
        self.inner.update(snapshot.clone());
        self.last = snapshot;
    }

    pub(crate) fn shutdown(&self) -> Option<Receiver<()>> {
        self.commands.close();
        #[cfg(windows)]
        let finished = Some(self.inner.shutdown());
        #[cfg(not(windows))]
        let finished = None;
        finished
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        self.commands.close();
    }
}

/// Converts seconds reported by the audio worker into a panel duration.
pub(crate) fn from_seconds(seconds: f64) -> Duration {
    if seconds.is_finite() && seconds > 0. {
        Duration::try_from_secs_f64(seconds).unwrap_or_default()
    } else {
        Duration::ZERO
    }
}
