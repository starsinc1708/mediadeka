use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{Context, Task};

use crate::{
    playback::{QueueEntry, SharedRoomAudio},
    runtime,
    shared_listening::{
        EntryId, MAX_QUEUE_ENTRIES, QueueEdit, QueueItem, Snapshot, SongId, Timeline,
    },
    storage::Store,
};

use super::{ActiveRoom, MainView};
use crate::ui::player::SharedRoomUserAction;

const START_LEAD_MS: u64 = 500;
const DRIFT_LIMIT: Duration = Duration::from_millis(250);
const DRIFT_INTERVAL: Duration = Duration::from_secs(1);

pub(in crate::ui) struct RoomQueue {
    pub(in crate::ui) owner: bool,
    pub(in crate::ui) rows: Vec<RoomQueueRow>,
}

pub(in crate::ui) struct RoomQueueRow {
    pub(in crate::ui) id: EntryId,
    pub(in crate::ui) title: Option<String>,
    pub(in crate::ui) current: bool,
    pub(in crate::ui) unavailable: bool,
    pub(in crate::ui) removable: bool,
    pub(in crate::ui) movable: bool,
}

#[derive(Default)]
pub(super) struct RoomPlayback {
    tracks: BTreeMap<String, QueueEntry>,
    unavailable: BTreeSet<EntryId>,
    lookup: Option<Lookup>,
    adding: Option<Task<()>>,
    current: Option<Track>,
    start_when_ready: Option<EntryId>,
}

struct Lookup {
    entry: EntryId,
    song: SongId,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Lookup {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Track {
    entry: EntryId,
    load: u64,
    dispatched_timeline: Option<u64>,
    drift_since: Option<Instant>,
    last_sync: Instant,
}

impl RoomPlayback {
    fn needs_metadata(&self, item: &QueueItem) -> bool {
        !self.tracks.contains_key(item.song.as_str()) && !self.unavailable.contains(&item.id)
    }
}

impl ActiveRoom {
    fn stage(&mut self, snapshot: &Snapshot, entry: EntryId, start: bool) {
        let Some(host) = self.connection.host() else {
            return;
        };
        let timeline = Timeline::Paused {
            entry,
            position_ms: 0,
        };
        if host.set_timeline(snapshot.revision, timeline).is_ok() {
            self.playback.unavailable.remove(&entry);
            self.playback.start_when_ready = start.then_some(entry);
        }
    }
}

impl MainView {
    pub(in crate::ui) fn shared_room_queue(&self) -> Option<RoomQueue> {
        let room = self.shared_room.active.as_ref()?;
        let snapshot = room.snapshot.as_deref();
        let owner = room.connection.host().is_some();
        let mut upcoming = snapshot
            .and_then(|snapshot| snapshot.timeline.entry())
            .is_none();
        let rows = snapshot.map_or_else(Vec::new, |snapshot| {
            snapshot
                .queue
                .iter()
                .map(|item| {
                    let current = snapshot.timeline.entry() == Some(item.id);
                    let removable = owner && upcoming && !current;
                    upcoming |= current;
                    let metadata = room.playback.tracks.get(item.song.as_str());
                    RoomQueueRow {
                        id: item.id,
                        title: metadata.map(|entry| entry.track.title.clone()),
                        current,
                        unavailable: room.playback.unavailable.contains(&item.id),
                        removable,
                        movable: removable && snapshot.next() != Some(item.id),
                    }
                })
                .collect()
        });
        Some(RoomQueue { owner, rows })
    }

    pub(in crate::ui) fn shared_room_queue_select(
        &mut self,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        let Some(snapshot) = room.connection.host().and_then(|host| host.snapshot()) else {
            return;
        };
        room.stage(&snapshot, entry, true);
        cx.notify();
    }

    pub(in crate::ui) fn shared_room_queue_remove(
        &mut self,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) {
        self.edit_shared_room_queue(cx, |_| Some(QueueEdit::Remove(entry)));
    }

    pub(in crate::ui) fn shared_room_queue_clear(&mut self, cx: &mut Context<Self>) {
        self.edit_shared_room_queue(cx, |_| Some(QueueEdit::ClearUpcoming));
    }

    pub(in crate::ui) fn shared_room_queue_move_next(
        &mut self,
        entry: EntryId,
        cx: &mut Context<Self>,
    ) {
        self.edit_shared_room_queue(cx, |snapshot| {
            let before = snapshot.next()?;
            Some(QueueEdit::MoveBefore {
                entry,
                before: Some(before),
            })
        });
    }

    fn edit_shared_room_queue(
        &self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&Snapshot) -> Option<QueueEdit>,
    ) {
        let Some(host) = self
            .shared_room
            .active
            .as_ref()
            .and_then(|room| room.connection.host())
        else {
            return;
        };
        if let Some(snapshot) = host.snapshot()
            && let Some(edit) = edit(&snapshot)
        {
            let _ = host.edit_queue(snapshot.revision, edit);
            cx.notify();
        }
    }

    pub(in crate::ui) fn shared_room_accept_entries(
        &mut self,
        entries: &[QueueEntry],
        start: Option<usize>,
        insert_next: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(room) = &mut self.shared_room.active else {
            return false;
        };
        let Some(host) = room.connection.host() else {
            return true;
        };
        let Some(snapshot) = host.snapshot() else {
            return true;
        };
        if entries.len() > MAX_QUEUE_ENTRIES - snapshot.queue.len() {
            self.shared_room.error =
                Some("В комнате помещается до 100 треков. Добавьте меньше записей.".into());
            cx.notify();
            return true;
        }
        if room.playback.adding.is_some() {
            self.shared_room.error = Some("Предыдущие треки ещё проверяются.".into());
            cx.notify();
            return true;
        }
        let entries = entries.to_vec();
        let catalog = room.catalog.clone();
        let generation = self.shared_room.generation;
        room.playback.adding = Some(cx.spawn(async move |view, cx| {
            let songs = runtime::database()
                .spawn(move || {
                    let store = Store::open_default().ok()?;
                    entries
                        .iter()
                        .map(|entry| catalog.song_id(&store, entry).ok())
                        .collect::<Option<Vec<_>>>()
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.shared_room.generation == generation {
                    view.finish_room_append(songs, start, insert_next, cx);
                }
            });
        }));
        true
    }

    fn finish_room_append(
        &mut self,
        songs: Option<Vec<SongId>>,
        start: Option<usize>,
        insert_next: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        room.playback.adding = None;
        let Some(host) = room.connection.host() else {
            return;
        };
        let Some(snapshot) = host.snapshot() else {
            return;
        };
        match songs {
            Some(songs) => {
                let previous_len = snapshot.queue.len();
                let edit = if insert_next {
                    QueueEdit::InsertNext(songs)
                } else {
                    QueueEdit::Append(songs)
                };
                match host.edit_queue(snapshot.revision, edit) {
                    Ok(true) => {
                        self.shared_room.error = None;
                        if let Some(start) = start
                            && let Some(updated) = host.snapshot()
                            && let Some(item) = updated.queue.get(previous_len + start)
                        {
                            room.stage(&updated, item.id, true);
                        }
                    }
                    Ok(false) => {}
                    Err(_) => {
                        self.shared_room.error =
                            Some("В комнате не удалось добавить эти треки.".into())
                    }
                }
            }
            None => {
                self.shared_room.error =
                    Some("Добавьте треки из выбранного профиля OpenSubsonic.".into())
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn shared_room_transport(
        &mut self,
        action: SharedRoomUserAction,
        cx: &mut Context<Self>,
    ) {
        let audio = self.player.read(cx).shared_room_audio();
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        let Some(host) = room.connection.host() else {
            return;
        };
        let Some(snapshot) = host.snapshot() else {
            return;
        };
        let now = host.now_ms();
        let playing = matches!(snapshot.timeline, Timeline::Playing { .. });
        let entry = snapshot.timeline.entry();
        let audio = audio.filter(|audio| {
            room.playback
                .current
                .as_ref()
                .is_some_and(|track| audio.generation == track.load && audio.ready)
        });
        match action {
            SharedRoomUserAction::Previous => {
                if let Some(previous) = entry
                    .and_then(|entry| snapshot.queue.iter().position(|item| item.id == entry))
                    .and_then(|index| index.checked_sub(1))
                    .and_then(|index| snapshot.queue.get(index))
                {
                    room.stage(&snapshot, previous.id, true);
                }
            }
            SharedRoomUserAction::Next => {
                if let Some(next) = snapshot.next() {
                    room.stage(&snapshot, next, true);
                }
            }
            SharedRoomUserAction::Seek(position) => {
                if let Some(entry) = entry
                    && let Some(audio) = audio.filter(|audio| audio.seekable)
                {
                    let position_ms = milliseconds(
                        audio
                            .duration
                            .map_or(position, |duration| position.min(duration)),
                    );
                    let timeline = if playing {
                        Timeline::Playing {
                            entry,
                            position_ms,
                            effective_at_ms: now + START_LEAD_MS,
                        }
                    } else {
                        Timeline::Paused { entry, position_ms }
                    };
                    let _ = host.set_timeline(snapshot.revision, timeline);
                }
            }
            SharedRoomUserAction::Toggle | SharedRoomUserAction::SetPaused(_) => {
                let pause = match action {
                    SharedRoomUserAction::SetPaused(pause) => pause,
                    _ => playing || room.playback.start_when_ready.is_some(),
                };
                if pause {
                    room.playback.start_when_ready = None;
                    if playing && let Some(entry) = entry {
                        let effective = matches!(
                            snapshot.timeline,
                            Timeline::Playing { effective_at_ms, .. } if effective_at_ms <= now
                        );
                        let confirmed = audio.filter(|audio| {
                            effective
                                && !audio.seeking
                                && audio.timeline == Some(snapshot.generation)
                        });
                        let position_ms = confirmed.map_or_else(
                            || snapshot.timeline.position_at(now).unwrap_or_default(),
                            |audio| milliseconds(audio.position),
                        );
                        let _ = host.set_timeline(
                            snapshot.revision,
                            Timeline::Paused { entry, position_ms },
                        );
                    }
                } else if !playing {
                    if let Some(entry) = entry {
                        room.playback.start_when_ready = Some(entry);
                    } else if let Some(next) = snapshot.next() {
                        room.stage(&snapshot, next, true);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn tick_room_playback(
        &mut self,
        snapshot: Arc<Snapshot>,
        host_tick: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.lookup_room_track(&snapshot, cx);
        let audio = self.player.read(cx).shared_room_audio();
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        let Some(entry) = snapshot.timeline.entry() else {
            room.playback.start_when_ready = None;
            if room.playback.current.take().is_some() {
                self.player
                    .update(cx, |player, cx| player.stop_shared_room(cx));
            }
            return;
        };
        if room
            .playback
            .current
            .as_ref()
            .is_some_and(|current| current.entry != entry)
        {
            room.playback.current = None;
            self.player
                .update(cx, |player, cx| player.stop_shared_room(cx));
        }
        let Some(item) = snapshot.queue.iter().find(|item| item.id == entry) else {
            return;
        };
        if room.playback.current.is_none() {
            if room.playback.unavailable.contains(&entry) {
                if room.connection.host().is_some() {
                    room.playback.start_when_ready = None;
                }
                return;
            }
            let Some(track) = room.playback.tracks.get(item.song.as_str()) else {
                return;
            };
            let position = room_position(snapshot.timeline, host_tick);
            let binding = room.catalog.binding().clone();
            if let Some(load) = self.player.update(cx, |player, cx| {
                player.prepare_shared_room(track.clone(), binding, position, cx)
            }) {
                room.playback.current = Some(Track {
                    entry,
                    load,
                    dispatched_timeline: None,
                    drift_since: None,
                    last_sync: Instant::now(),
                });
            }
            return;
        }
        let Some(current) = &mut room.playback.current else {
            return;
        };
        let Some(audio) = audio.filter(|audio| audio.generation == current.load) else {
            return;
        };
        if audio.error {
            room.playback.unavailable.insert(entry);
            room.playback.current = None;
            self.player
                .update(cx, |player, cx| player.stop_shared_room(cx));
            if let Some(host) = room.connection.host() {
                room.playback.start_when_ready = None;
                let position_ms = milliseconds(audio.position);
                let _ =
                    host.set_timeline(snapshot.revision, Timeline::Paused { entry, position_ms });
            }
            cx.notify();
            return;
        }
        if !audio.ready {
            return;
        }
        if let Some(host) = room.connection.host() {
            if audio.buffering
                && audio.timeline == Some(snapshot.generation)
                && matches!(
                    snapshot.timeline,
                    Timeline::Playing { effective_at_ms, .. } if effective_at_ms <= host.now_ms()
                )
            {
                let position_ms = milliseconds(audio.position);
                if host.set_timeline(snapshot.revision, Timeline::Paused { entry, position_ms })
                    == Ok(true)
                {
                    room.playback.start_when_ready = Some(entry);
                }
                return;
            }
            if audio.ended
                && audio.timeline == Some(snapshot.generation)
                && matches!(snapshot.timeline, Timeline::Playing { .. })
            {
                if host.finish(snapshot.generation) == Ok(true) {
                    room.playback.start_when_ready = snapshot.next();
                }
                return;
            }
            if room.playback.start_when_ready == Some(entry)
                && matches!(snapshot.timeline, Timeline::Paused { .. })
                && audio.timeline == Some(snapshot.generation)
                && !audio.seeking
                && !audio.buffering
            {
                room.playback.start_when_ready = None;
                let position_ms = milliseconds(room_position(snapshot.timeline, host_tick));
                let effective_at_ms = host.now_ms() + START_LEAD_MS;
                let _ = host.set_timeline(
                    snapshot.revision,
                    Timeline::Playing {
                        entry,
                        position_ms,
                        effective_at_ms,
                    },
                );
                return;
            }
        }
        if !audio.ended {
            let plan = synchronize(current, &audio, &snapshot, host_tick);
            if let Some((position, paused, at)) = plan {
                let accepted = self.player.update(cx, |player, cx| {
                    player.apply_shared_room(
                        current.load,
                        snapshot.generation,
                        position,
                        paused,
                        at,
                        cx,
                    )
                });
                if accepted {
                    current.dispatched_timeline = Some(snapshot.generation);
                    current.last_sync = Instant::now();
                    current.drift_since = None;
                }
            }
        } else if audio.timeline != Some(snapshot.generation) {
            room.playback.current = None;
            self.player
                .update(cx, |player, cx| player.stop_shared_room(cx));
        }
    }

    fn lookup_room_track(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) {
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        let current = snapshot
            .timeline
            .entry()
            .and_then(|id| snapshot.queue.iter().find(|item| item.id == id));
        let required = current.filter(|item| room.playback.needs_metadata(item));
        if let Some(lookup) = room.playback.lookup.as_ref() {
            let queued = snapshot.queue.iter().any(|item| item.id == lookup.entry);
            if queued && required.is_none_or(|item| item.id == lookup.entry) {
                return;
            }
            room.playback.lookup = None;
        }
        room.playback
            .tracks
            .retain(|song, _| snapshot.queue.iter().any(|item| item.song.as_str() == song));
        room.playback
            .unavailable
            .retain(|entry| snapshot.queue.iter().any(|item| item.id == *entry));
        let target = required.or_else(|| {
            snapshot
                .queue
                .iter()
                .find(|item| room.playback.needs_metadata(item))
        });
        let Some(target) = target else { return };
        let entry = target.id;
        let song = target.song.clone();
        let wanted = song.clone();
        let catalog = room.catalog.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let running = cancel.clone();
        let identity = cancel.clone();
        let generation = self.shared_room.generation;
        let task = cx.spawn(async move |view, cx| {
            let store = runtime::database().spawn(Store::open_default).await.ok();
            let result = if let Some(store) = store {
                runtime::network()
                    .spawn(move || catalog.queue_entry(&store, &wanted, &running).ok())
                    .await
            } else {
                None
            };
            let _ = view.update(cx, |view, cx| {
                if view.shared_room.generation == generation
                    && let Some(room) = &mut view.shared_room.active
                    && room
                        .playback
                        .lookup
                        .as_ref()
                        .is_some_and(|job| Arc::ptr_eq(&job.cancel, &identity))
                    && let Some(lookup) = room.playback.lookup.take()
                {
                    if let Some(track) = result {
                        room.playback
                            .tracks
                            .insert(lookup.song.as_str().into(), track);
                    } else {
                        room.playback.unavailable.insert(lookup.entry);
                    }
                    cx.notify();
                }
            });
        });
        room.playback.lookup = Some(Lookup {
            entry,
            song,
            cancel,
            _task: task,
        });
    }
}

fn synchronize(
    current: &mut Track,
    audio: &SharedRoomAudio,
    snapshot: &Snapshot,
    host_tick: Option<u64>,
) -> Option<(Option<Duration>, bool, Option<Instant>)> {
    let timeline = snapshot.timeline;
    let (paused, deadline) = match timeline {
        Timeline::Idle => return None,
        Timeline::Paused { .. } => (true, None),
        Timeline::Playing {
            effective_at_ms, ..
        } => {
            let now = host_tick?;
            let wait = effective_at_ms.saturating_sub(now);
            (
                false,
                (wait > 0).then(|| Instant::now() + Duration::from_millis(wait.min(START_LEAD_MS))),
            )
        }
    };
    let position = room_position(timeline, host_tick);
    let position = audio
        .duration
        .map_or(position, |duration| position.min(duration));
    let difference = position.abs_diff(audio.position);
    if current.dispatched_timeline != Some(snapshot.generation) {
        let position =
            (audio.seekable && difference > Duration::from_millis(40)).then_some(position);
        return Some((position, paused, deadline));
    }
    if audio.timeline != Some(snapshot.generation)
        || !audio.seekable
        || audio.seeking
        || audio.buffering
        || audio.paused
        || paused
        || deadline.is_some()
        || current.last_sync.elapsed() < DRIFT_INTERVAL
        || difference <= DRIFT_LIMIT
    {
        current.drift_since = None;
        return None;
    }
    let since = current.drift_since.get_or_insert_with(Instant::now);
    (since.elapsed() >= DRIFT_LIMIT).then_some((Some(position), false, None))
}

fn room_position(timeline: Timeline, tick: Option<u64>) -> Duration {
    Duration::from_millis(
        timeline
            .position_at(tick.unwrap_or_default())
            .unwrap_or_default(),
    )
}

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
