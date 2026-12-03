use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_channel::{Receiver, Sender, TrySendError};
use zbus::{
    Connection,
    connection::Builder,
    fdo,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, Value},
};

use super::{MediaCommand, MediaSnapshot, MediaState};

const SERVICE: &str = "org.mpris.MediaPlayer2.mediadeka";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const CALL_TIMEOUT: Duration = Duration::from_secs(2);

type Metadata = HashMap<&'static str, Value<'static>>;

#[derive(Clone, Default, PartialEq)]
struct Publication {
    snapshot: Option<MediaSnapshot>,
    queued_start: bool,
    seek_revision: Option<u64>,
}

impl Publication {
    fn can_play(&self) -> bool {
        self.snapshot
            .as_ref()
            .map_or(self.queued_start, |snapshot| {
                snapshot.can_toggle && snapshot.state != MediaState::Loading
            })
    }

    fn can_next(&self) -> bool {
        self.snapshot
            .as_ref()
            .map_or(self.queued_start, |snapshot| snapshot.can_next)
    }

    fn can_pause(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.can_toggle
                && matches!(snapshot.state, MediaState::Playing | MediaState::Paused)
        })
    }

    fn can_previous(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.can_previous)
    }

    fn can_seek(&self) -> bool {
        self.snapshot.as_ref().and_then(seek_end).is_some()
    }
}

pub(super) struct Session {
    updates: Sender<Publication>,
    last: Publication,
    finished: Receiver<()>,
}

impl Session {
    pub(super) fn new() -> (Self, Receiver<MediaCommand>) {
        let (updates, snapshots) = async_channel::bounded(1);
        let (commands, receiver) = async_channel::bounded(16);
        let (done, finished) = async_channel::bounded(1);
        let _ = std::thread::Builder::new()
            .name("mediadeka-mpris".into())
            .spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(run(snapshots, commands));
                }
                let _ = done.try_send(());
            });
        (
            Self {
                updates,
                last: Publication::default(),
                finished,
            },
            receiver,
        )
    }

    pub(super) fn update(
        &mut self,
        snapshot: Option<MediaSnapshot>,
        queued_start: bool,
        seek_revision: Option<u64>,
    ) {
        let next = Publication {
            snapshot,
            queued_start,
            seek_revision,
        };
        if self.last != next {
            let _ = self.updates.force_send(next.clone());
            self.last = next;
        }
    }

    pub(super) fn shutdown(&self) -> Receiver<()> {
        self.updates.close();
        self.finished.clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.updates.close();
    }
}

async fn run(snapshots: Receiver<Publication>, commands: Sender<MediaCommand>) {
    let current = Arc::new(Mutex::new(Publication::default()));
    let player = Player {
        snapshot: Arc::clone(&current),
        commands,
    };
    let connect = async {
        Builder::session()?
            .name(SERVICE)?
            .serve_at(PATH, Root)?
            .serve_at(PATH, player)?
            .build()
            .await
    };
    let Ok(Ok(connection)) = tokio::time::timeout(CALL_TIMEOUT, connect).await else {
        return;
    };
    publish(&connection, &current, snapshots).await;
    let _ = tokio::time::timeout(CALL_TIMEOUT, connection.close()).await;
}

async fn publish(
    connection: &Connection,
    current: &Mutex<Publication>,
    snapshots: Receiver<Publication>,
) {
    while let Ok(next) = snapshots.recv().await {
        if snapshots.is_closed() {
            break;
        }
        let (changed, seeked) = {
            let mut current = current.lock().unwrap();
            let changed = changed_properties(&current, &next);
            let seeked = confirmed_seek(&current, &next);
            *current = next;
            (changed, seeked)
        };

        if !changed.is_empty() {
            let value = (PLAYER, changed, Vec::<&str>::new());
            let signal = connection.emit_signal(
                None::<&str>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &value,
            );
            let _ = tokio::time::timeout(CALL_TIMEOUT, signal).await;
        }
        if let Some(position) = seeked
            && let Ok(emitter) = SignalEmitter::new(connection, PATH)
        {
            let signal = Player::seeked(&emitter, position);
            let _ = tokio::time::timeout(CALL_TIMEOUT, signal).await;
        }
    }
}

struct Root;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) -> fdo::Result<()> {
        Err(unsupported("Raise"))
    }

    fn quit(&self) -> fdo::Result<()> {
        Err(unsupported("Quit"))
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn identity(&self) -> &str {
        "Mediadeka"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn desktop_entry(&self) -> &str {
        "mediadeka"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Player {
    snapshot: Arc<Mutex<Publication>>,
    commands: Sender<MediaCommand>,
}

impl Player {
    fn published<T>(&self, inspect: impl FnOnce(&Publication) -> T) -> T {
        inspect(&self.snapshot.lock().unwrap())
    }

    fn read<T>(&self, inspect: impl FnOnce(Option<&MediaSnapshot>) -> T) -> T {
        self.published(|publication| inspect(publication.snapshot.as_ref()))
    }

    fn dispatch(&self, command: Option<MediaCommand>) -> fdo::Result<()> {
        let Some(command) = command else {
            return Ok(());
        };
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                TrySendError::Full(_) => {
                    fdo::Error::LimitsExceeded("Player command queue is full".into())
                }
                TrySendError::Closed(_) => {
                    fdo::Error::Disconnected("Player is shutting down".into())
                }
            })
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) -> fdo::Result<()> {
        self.dispatch(self.can_play().then_some(MediaCommand::Play))
    }

    fn pause(&self) -> fdo::Result<()> {
        self.dispatch(self.can_pause().then_some(MediaCommand::Pause))
    }

    fn play_pause(&self) -> fdo::Result<()> {
        self.dispatch(self.can_play().then_some(MediaCommand::PlayPause))
    }

    fn next(&self) -> fdo::Result<()> {
        self.dispatch(self.can_go_next().then_some(MediaCommand::Next))
    }

    fn previous(&self) -> fdo::Result<()> {
        self.dispatch(self.can_go_previous().then_some(MediaCommand::Previous))
    }

    fn stop(&self) -> fdo::Result<()> {
        Err(unsupported("Stop"))
    }

    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        Err(unsupported("OpenUri"))
    }

    fn seek(&self, offset: i64) -> fdo::Result<()> {
        self.dispatch(self.read(|snapshot| relative_seek(snapshot?, offset)))
    }

    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) -> fdo::Result<()> {
        self.dispatch(self.read(|snapshot| {
            let snapshot = snapshot?;
            if track_id.as_str() != track_path(snapshot.generation).as_str() {
                return None;
            }
            seek_position(snapshot, position)
        }))
    }

    #[zbus(signal)]
    async fn seeked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        position: i64,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        self.read(playback_status)
    }

    #[zbus(property)]
    fn metadata(&self) -> Metadata {
        self.read(metadata)
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.read(|snapshot| snapshot.map_or(0, |snapshot| micros(snapshot.position)))
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.
    }

    #[zbus(property)]
    fn set_rate(&self, rate: f64) -> fdo::Result<()> {
        if rate == 1. {
            Ok(())
        } else if rate == 0. {
            self.pause()
        } else {
            Err(unsupported("Rate"))
        }
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn minimum_rate(&self) -> f64 {
        1.
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn maximum_rate(&self) -> f64 {
        1.
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.published(Publication::can_play)
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.published(Publication::can_pause)
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.published(Publication::can_next)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.published(Publication::can_previous)
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.published(Publication::can_seek)
    }
}

fn unsupported(operation: &str) -> fdo::Error {
    fdo::Error::NotSupported(format!("Mediadeka does not support {operation} over MPRIS"))
}

fn micros(duration: Duration) -> i64 {
    i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
}

fn track_path(generation: u64) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("{PATH}/Track/{generation}")).expect("valid track object path")
}

fn playback_status(snapshot: Option<&MediaSnapshot>) -> &'static str {
    match snapshot.map(|snapshot| snapshot.state) {
        Some(MediaState::Playing) => "Playing",
        Some(MediaState::Paused) => "Paused",
        _ => "Stopped",
    }
}

fn metadata(snapshot: Option<&MediaSnapshot>) -> Metadata {
    let Some(snapshot) = snapshot else {
        return Metadata::new();
    };
    let mut values = Metadata::from([
        (
            "mpris:trackid",
            Value::from(track_path(snapshot.generation)),
        ),
        ("xesam:title", Value::from(snapshot.title.clone())),
    ]);
    if !snapshot.artist.is_empty() {
        values.insert("xesam:artist", Value::from(vec![snapshot.artist.clone()]));
    }
    if let Some(album) = &snapshot.album {
        values.insert("xesam:album", Value::from(album.clone()));
    }
    if let Some(artwork) = &snapshot.artwork {
        values.insert("mpris:artUrl", Value::from(artwork.clone()));
    }
    if let Some(duration) = snapshot.duration {
        values.insert("mpris:length", Value::from(micros(duration)));
    }
    values
}

#[derive(PartialEq)]
struct MetadataKey<'a> {
    generation: u64,
    title: &'a str,
    artist: &'a str,
    album: Option<&'a str>,
    artwork: Option<&'a str>,
    duration: Option<Duration>,
}

fn metadata_key(snapshot: Option<&MediaSnapshot>) -> Option<MetadataKey<'_>> {
    snapshot.map(|snapshot| MetadataKey {
        generation: snapshot.generation,
        title: &snapshot.title,
        artist: &snapshot.artist,
        album: snapshot.album.as_deref(),
        artwork: snapshot.artwork.as_deref(),
        duration: snapshot.duration,
    })
}

fn changed_properties(before: &Publication, after: &Publication) -> Metadata {
    let mut changed = Metadata::new();
    let previous_snapshot = before.snapshot.as_ref();
    let next_snapshot = after.snapshot.as_ref();
    if playback_status(previous_snapshot) != playback_status(next_snapshot) {
        changed.insert(
            "PlaybackStatus",
            Value::from(playback_status(next_snapshot)),
        );
    }
    if metadata_key(previous_snapshot) != metadata_key(next_snapshot) {
        changed.insert("Metadata", Value::from(metadata(next_snapshot)));
    }
    type Capability = fn(&Publication) -> bool;
    let capabilities: [(&str, Capability); 5] = [
        ("CanPlay", Publication::can_play),
        ("CanPause", Publication::can_pause),
        ("CanGoNext", Publication::can_next),
        ("CanGoPrevious", Publication::can_previous),
        ("CanSeek", Publication::can_seek),
    ];
    for (property, capability) in capabilities {
        let available = capability(after);
        if capability(before) != available {
            changed.insert(property, Value::from(available));
        }
    }
    changed
}

fn seek_end(snapshot: &MediaSnapshot) -> Option<i64> {
    let duration = micros(snapshot.duration?);
    (snapshot.seekable && duration > 0).then_some(duration)
}

fn seek_position(snapshot: &MediaSnapshot, position: i64) -> Option<MediaCommand> {
    if !(0..=seek_end(snapshot)?).contains(&position) {
        return None;
    }
    Some(MediaCommand::Seek {
        generation: snapshot.generation,
        position: Duration::from_micros(position as u64),
    })
}

fn relative_seek(snapshot: &MediaSnapshot, offset: i64) -> Option<MediaCommand> {
    let target = micros(snapshot.position).saturating_add(offset).max(0);
    if target > seek_end(snapshot)? {
        return snapshot.can_next.then_some(MediaCommand::SeekNext {
            generation: snapshot.generation,
        });
    }
    seek_position(snapshot, target)
}

fn confirmed_seek(before: &Publication, after: &Publication) -> Option<i64> {
    let previous = before.snapshot.as_ref()?;
    let current = after.snapshot.as_ref()?;
    (previous.generation == current.generation && before.seek_revision? != after.seek_revision?)
        .then_some(micros(current.position))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> MediaSnapshot {
        MediaSnapshot {
            generation: 7,
            title: "Local track".into(),
            artist: "Fixture artist".into(),
            album: None,
            artwork: None,
            state: MediaState::Playing,
            position: Duration::from_secs(8),
            duration: Some(Duration::from_secs(24)),
            seekable: true,
            can_toggle: true,
            can_next: true,
            can_previous: false,
        }
    }

    #[test]
    fn position_ticks_do_not_emit_but_small_confirmed_seeks_do() {
        let before = Publication {
            snapshot: Some(track()),
            seek_revision: Some(0),
            ..Publication::default()
        };
        let mut after = before.clone();
        after.snapshot.as_mut().unwrap().position += Duration::from_millis(150);
        assert!(changed_properties(&before, &after).is_empty());
        assert_eq!(confirmed_seek(&before, &after), None);

        let tick = after.clone();
        let snapshot = after.snapshot.as_mut().unwrap();
        snapshot.position += Duration::from_millis(10);
        snapshot.state = MediaState::Paused;
        snapshot.can_next = false;
        after.seek_revision = Some(1);
        assert_eq!(confirmed_seek(&tick, &after), Some(8_160_000));

        let changed = changed_properties(&before, &after);
        assert_eq!(changed.len(), 2);
        assert_eq!(changed["PlaybackStatus"], Value::from("Paused"));
        assert_eq!(changed["CanGoNext"], Value::from(false));

        after.snapshot.as_mut().unwrap().generation += 1;
        assert_eq!(confirmed_seek(&tick, &after), None);
    }

    #[test]
    fn queued_but_not_started_track_enables_transport_without_metadata() {
        let empty = Publication::default();
        let queued = Publication {
            queued_start: true,
            ..Publication::default()
        };
        let changed = changed_properties(&empty, &queued);
        assert_eq!(changed.len(), 2);
        assert_eq!(changed["CanPlay"], Value::from(true));
        assert_eq!(changed["CanGoNext"], Value::from(true));

        let (commands, received) = async_channel::bounded(3);
        let player = Player {
            snapshot: Arc::new(Mutex::new(queued)),
            commands,
        };
        assert_eq!(player.playback_status(), "Stopped");
        assert!(player.metadata().is_empty());
        player.play().unwrap();
        player.play_pause().unwrap();
        player.next().unwrap();
        assert_eq!(received.try_recv().unwrap(), MediaCommand::Play);
        assert_eq!(received.try_recv().unwrap(), MediaCommand::PlayPause);
        assert_eq!(received.try_recv().unwrap(), MediaCommand::Next);

        *player.snapshot.lock().unwrap() = empty;
        player.play().unwrap();
        player.next().unwrap();
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn mpris_seeks_are_signed_bounded_and_generation_bound() {
        let mut current = track();
        assert_eq!(
            relative_seek(&current, i64::MIN),
            Some(MediaCommand::Seek {
                generation: 7,
                position: Duration::ZERO,
            })
        );
        let next = relative_seek(&current, i64::MAX).unwrap();
        assert_eq!(next, MediaCommand::SeekNext { generation: 7 });
        assert!(next.applies_to(7));
        assert!(!next.applies_to(8));
        assert_eq!(seek_position(&current, -1), None);
        assert_eq!(seek_position(&current, 24_000_001), None);
        assert_eq!(
            metadata(Some(&current))["mpris:trackid"],
            Value::from(track_path(7))
        );
        current.can_next = false;
        assert_eq!(relative_seek(&current, i64::MAX), None);
        current.duration = None;
        assert_eq!(relative_seek(&current, 0), None);
    }
}
