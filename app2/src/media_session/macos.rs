use std::cell::RefCell;

use async_channel::{Receiver, Sender};
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_media_player::{
    MPMediaItemPropertyAlbumTitle, MPMediaItemPropertyArtist, MPMediaItemPropertyPlaybackDuration,
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingInfoPropertyElapsedPlaybackTime,
    MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandHandlerStatus,
};

use super::{MediaCommand, MediaSnapshot, MediaState};

pub(super) struct Session {
    native: RefCell<Option<NativeSession>>,
}

impl Session {
    pub(super) fn new() -> (Self, Receiver<MediaCommand>) {
        let (sender, receiver) = async_channel::bounded(16);
        let native = MainThreadMarker::new().map(|thread| NativeSession::new(thread, &sender));
        (
            Self {
                native: RefCell::new(native),
            },
            receiver,
        )
    }

    pub(super) fn update(&mut self, snapshot: Option<MediaSnapshot>, seek_revision: Option<u64>) {
        if let Some(native) = self.native.get_mut() {
            native.update(snapshot, seek_revision);
        }
    }

    pub(super) fn shutdown(&self) {
        self.native.borrow_mut().take();
    }
}

struct NativeSession {
    info: Retained<MPNowPlayingInfoCenter>,
    commands: [CommandRegistration; 5],
    last: Option<MediaSnapshot>,
    seek_revision: Option<u64>,
    _thread: MainThreadMarker,
}

impl NativeSession {
    fn new(thread: MainThreadMarker, sender: &Sender<MediaCommand>) -> Self {
        let (info, commands) = unsafe {
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            center.changePlaybackPositionCommand().setEnabled(false);
            (
                MPNowPlayingInfoCenter::defaultCenter(),
                [
                    (center.playCommand(), MediaCommand::Play),
                    (center.pauseCommand(), MediaCommand::Pause),
                    (center.togglePlayPauseCommand(), MediaCommand::PlayPause),
                    (center.nextTrackCommand(), MediaCommand::Next),
                    (center.previousTrackCommand(), MediaCommand::Previous),
                ],
            )
        };
        Self {
            info,
            commands: commands
                .map(|(command, action)| CommandRegistration::new(command, action, sender.clone())),
            last: None,
            seek_revision: None,
            _thread: thread,
        }
    }

    fn update(&mut self, snapshot: Option<MediaSnapshot>, seek_revision: Option<u64>) {
        let snapshot = snapshot.filter(|snapshot| snapshot.state != MediaState::Stopped);
        let current = snapshot.as_ref();
        let previous = self.last.as_ref();
        for command in &mut self.commands {
            command.update(current);
        }
        let refresh_position = seek_revision.is_some() && self.seek_revision != seek_revision;
        if metadata_changed(previous, current) || (current.is_some() && refresh_position) {
            let metadata = current.map(now_playing_info);
            unsafe { self.info.setNowPlayingInfo(metadata.as_deref()) };
        }
        let state = playback_state(current);
        if state != playback_state(previous) {
            unsafe { self.info.setPlaybackState(state) };
        }
        self.last = snapshot;
        self.seek_revision = seek_revision;
    }
}

impl Drop for NativeSession {
    fn drop(&mut self) {
        unsafe {
            self.info.setNowPlayingInfo(None);
            self.info
                .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
        }
    }
}

struct CommandRegistration {
    command: Retained<MPRemoteCommand>,
    token: Retained<AnyObject>,
    action: MediaCommand,
    enabled: bool,
}

impl CommandRegistration {
    fn new(
        command: Retained<MPRemoteCommand>,
        action: MediaCommand,
        sender: Sender<MediaCommand>,
    ) -> Self {
        let handler = RcBlock::new(move |_| {
            if sender.try_send(action).is_ok() {
                MPRemoteCommandHandlerStatus::Success
            } else {
                MPRemoteCommandHandlerStatus::CommandFailed
            }
        });
        let token = unsafe {
            command.setEnabled(false);
            command.addTargetWithHandler(&handler)
        };
        Self {
            command,
            token,
            action,
            enabled: false,
        }
    }

    fn update(&mut self, snapshot: Option<&MediaSnapshot>) {
        let enabled = snapshot.is_some_and(|snapshot| {
            matches!(snapshot.state, MediaState::Playing | MediaState::Paused)
                && match self.action {
                    MediaCommand::Next => snapshot.can_next,
                    MediaCommand::Previous => snapshot.can_previous,
                    _ => snapshot.can_toggle,
                }
        });
        if self.enabled != enabled {
            unsafe { self.command.setEnabled(enabled) };
            self.enabled = enabled;
        }
    }
}

impl Drop for CommandRegistration {
    fn drop(&mut self) {
        unsafe {
            self.command.setEnabled(false);
            self.command.removeTarget(Some(&self.token));
        }
    }
}

fn playback_state(snapshot: Option<&MediaSnapshot>) -> MPNowPlayingPlaybackState {
    match snapshot.map(|snapshot| snapshot.state) {
        Some(MediaState::Playing) => MPNowPlayingPlaybackState::Playing,
        Some(MediaState::Paused | MediaState::Loading) => MPNowPlayingPlaybackState::Paused,
        Some(MediaState::Stopped) | None => MPNowPlayingPlaybackState::Stopped,
    }
}

fn metadata_changed(previous: Option<&MediaSnapshot>, current: Option<&MediaSnapshot>) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) => {
            previous.generation != current.generation
                || previous.title != current.title
                || previous.artist != current.artist
                || previous.album != current.album
                || previous.state != current.state
                || previous.duration != current.duration
        }
        (None, None) => false,
        _ => true,
    }
}

fn now_playing_info(snapshot: &MediaSnapshot) -> Retained<NSDictionary<NSString, AnyObject>> {
    let title = NSString::from_str(&snapshot.title);
    let artist = NSString::from_str(&snapshot.artist);
    let album = snapshot.album.as_deref().map(NSString::from_str);
    let rate = NSNumber::numberWithDouble(if snapshot.state == MediaState::Playing {
        1.0
    } else {
        0.0
    });
    let position = NSNumber::numberWithDouble(snapshot.position.as_secs_f64());
    let duration = snapshot
        .duration
        .map(|duration| NSNumber::numberWithDouble(duration.as_secs_f64()));
    let (mut keys, mut values): (Vec<&NSString>, Vec<&AnyObject>) = unsafe {
        (
            vec![
                MPMediaItemPropertyTitle,
                MPMediaItemPropertyArtist,
                MPNowPlayingInfoPropertyPlaybackRate,
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
            ],
            vec![&title, &artist, &rate, &position],
        )
    };
    if let Some(album) = &album {
        keys.push(unsafe { MPMediaItemPropertyAlbumTitle });
        values.push(album);
    }
    if let Some(duration) = &duration {
        keys.push(unsafe { MPMediaItemPropertyPlaybackDuration });
        values.push(duration);
    }
    NSDictionary::from_slices(&keys, &values)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn now_playing_metadata_tracks_media_changes_and_anchors_position() {
        let playing = MediaSnapshot {
            generation: 1,
            title: "Fixture".into(),
            artist: "Artist".into(),
            album: None,
            artwork: None,
            state: MediaState::Playing,
            position: Duration::from_millis(12_500),
            duration: Some(Duration::from_secs(120)),
            seekable: true,
            can_toggle: true,
            can_next: true,
            can_previous: false,
        };
        let tick = MediaSnapshot {
            position: Duration::from_secs(13),
            ..playing.clone()
        };
        let next = MediaSnapshot {
            generation: 2,
            ..tick.clone()
        };
        let paused = MediaSnapshot {
            state: MediaState::Paused,
            ..tick.clone()
        };
        assert!(!metadata_changed(Some(&playing), Some(&tick)));
        assert!(metadata_changed(Some(&tick), Some(&next)));
        assert!(metadata_changed(Some(&tick), Some(&paused)));

        let info = now_playing_info(&playing);
        let (title_key, rate_key, elapsed_key, duration_key) = unsafe {
            (
                MPMediaItemPropertyTitle,
                MPNowPlayingInfoPropertyPlaybackRate,
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
                MPMediaItemPropertyPlaybackDuration,
            )
        };
        let title = info
            .objectForKey(title_key)
            .unwrap()
            .downcast::<NSString>()
            .unwrap();
        let number = |key| {
            info.objectForKey(key)
                .unwrap()
                .downcast::<NSNumber>()
                .unwrap()
                .doubleValue()
        };
        assert_eq!(title.to_string(), "Fixture");
        assert_eq!(number(rate_key), 1.0);
        assert_eq!(number(elapsed_key), 12.5);
        assert_eq!(number(duration_key), 120.0);
    }
}
