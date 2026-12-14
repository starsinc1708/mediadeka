use crate::tr;

use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{AppContext, Context, Entity, EntityId, Subscription, Window};
use guise::{TextInput, TextInputEvent};

use crate::{
    music::{library::playlist_destinations, likes::LikeIdentity},
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    storage::{ManualPlaylistMembership, Store},
};

use super::{MainView, Request, snapshot::Snapshot};

pub(super) struct PlaylistMembershipMenu {
    pub search: Entity<TextInput>,
    _observe: Subscription,
    pub local: Option<LocalMembership>,
    pub remote: Option<Result<RemoteMembership, String>>,
    pub query: String,
    identities: HashSet<LikeIdentity>,
    remote_request: Option<Request>,
}

pub(super) struct LocalMembership {
    track: PlaylistTrack,
    current_playlist: Option<i64>,
    pub rows: Option<Result<VisibleRows<ManualPlaylistMembership>, String>>,
    query: Option<Request>,
    pub pending: Option<i64>,
    pub error: Option<String>,
}

pub(super) struct RemoteMembership {
    pub targets: VisibleRows<playlist_destinations::Target>,
    pub unavailable: Vec<&'static str>,
    writes: Vec<(playlist_destinations::Target, RemoteWrite)>,
}

pub(super) enum RemoteWrite {
    Pending,
    Added,
    Failed {
        target: Box<playlist_destinations::Target>,
        failure: playlist_destinations::AppendFailure,
    },
}

pub(super) struct VisibleRows<T> {
    rows: Vec<T>,
    tokens: Vec<String>,
    visible: Vec<usize>,
}

impl<T> VisibleRows<T> {
    fn new(rows: Vec<T>, tokens_for: impl Fn(&T) -> String) -> Self {
        let tokens = rows.iter().map(tokens_for).collect();
        Self {
            rows,
            tokens,
            visible: Vec::new(),
        }
    }

    fn filter(&mut self, query: &str) {
        self.visible.clear();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.visible.extend(
            self.tokens
                .iter()
                .enumerate()
                .filter(|(_, key)| terms.iter().all(|&word| key.contains(word)))
                .map(|(index, _)| index),
        );
    }

    pub(super) fn visible(&self) -> impl Iterator<Item = &T> {
        self.visible
            .iter()
            .filter_map(|&index| self.rows.get(index))
    }
}

fn local_tokens(row: &ManualPlaylistMembership) -> String {
    crate::music::normalized(&format!("{} Mediadeka", row.title))
}

impl RemoteMembership {
    fn new(choices: playlist_destinations::Choices) -> Self {
        Self {
            targets: VisibleRows::new(choices.targets, |target| {
                crate::music::normalized(&format!("{} {}", target.title, target.destination()))
            }),
            unavailable: choices.unavailable,
            writes: Vec::new(),
        }
    }

    pub(super) fn write(&self, original: &playlist_destinations::Target) -> Option<&RemoteWrite> {
        self.writes
            .iter()
            .find(|(target, _)| target.same_target(original))
            .map(|(_, write)| write)
    }

    pub(super) fn set_write(
        &mut self,
        original: playlist_destinations::Target,
        write: RemoteWrite,
    ) {
        if let Some((_, current)) = self
            .writes
            .iter_mut()
            .find(|(target, _)| target.same_target(&original))
        {
            *current = write;
        } else {
            self.writes.push((original, write));
        }
    }
}

pub(super) fn local_recording(
    recording: &QueueEntry,
    recordings: &[QueueEntry],
) -> Option<PlaylistTrack> {
    if local_path(&recording.track).is_some() {
        return Some(recording.track.clone());
    }
    let mut files = recordings
        .iter()
        .map(|entry| &entry.track)
        .filter_map(|track| Some((local_path(track)?, track)));
    let (path, track) = files.next()?;
    files.all(|(other, _)| other == path).then(|| track.clone())
}

pub(super) fn local_path(track: &PlaylistTrack) -> Option<&str> {
    match &track.media {
        Some(Media::File(file)) => file.to_str().filter(|path| !path.is_empty()),
        _ => None,
    }
}

impl PlaylistMembershipMenu {
    pub(super) fn local_path(&self) -> Option<&str> {
        local_path(&self.local.as_ref()?.track)
    }

    pub(super) fn matches_recordings(&self, recordings: &[QueueEntry]) -> bool {
        self.identities == recording_identities(recordings)
    }

    pub(super) fn new(
        local: Option<PlaylistTrack>,
        recordings: Vec<QueueEntry>,
        current_playlist: Option<PlaylistKey>,
        cx: &mut Context<MainView>,
    ) -> Self {
        let search = cx.new(|cx| {
            crate::ui::components::search_input::editor(
                "track-playlist-query",
                tr!("playlist.find-playlist"),
                0,
                cx,
            )
        });
        let observe = cx.subscribe(&search, |view, editor, event, cx| {
            let TextInputEvent::Change(value) = event else {
                return;
            };
            let Some(menu) = view
                .track_playlist_menu_mut()
                .filter(|menu| menu.search.entity_id() == editor.entity_id())
            else {
                return;
            };
            let query = crate::music::normalized(value);
            if menu.query != query {
                menu.query = query;
                if let Some(Ok(local)) = menu.local.as_mut().and_then(|local| local.rows.as_mut()) {
                    local.filter(&menu.query);
                }
                if let Some(Ok(remote)) = &mut menu.remote {
                    remote.targets.filter(&menu.query);
                }
                view.reset_track_playlist_selection(cx);
            }
        });
        let current_local = match &current_playlist {
            Some(PlaylistKey::Local(id)) => Some(*id),
            _ => None,
        };
        let local = local.map(|track| LocalMembership {
            query: Some(read_local(&track, current_local, cx)),
            track,
            current_playlist: current_local,
            rows: None,
            pending: None,
            error: None,
        });
        let identities = recording_identities(&recordings);
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = work.clone();
            let result = crate::runtime::network()
                .spawn(move || {
                    playlist_destinations::choices(&recordings, &check).map(|mut choices| {
                        if let Some(key) = &current_playlist {
                            choices.targets.retain(|target| !target.is_playlist(key));
                        }
                        RemoteMembership::new(choices)
                    })
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(menu) = view.track_playlist_menu_mut() else {
                    return;
                };
                if !is_request(&menu.remote_request, &work) {
                    return;
                }
                menu.remote_request = None;
                menu.remote = Some(result.map(|mut choices| {
                    choices.targets.filter(&menu.query);
                    choices
                }));
                view.reset_track_playlist_selection(cx);
            });
        });
        Self {
            search,
            _observe: observe,
            local,
            remote: None,
            query: String::new(),
            identities,
            remote_request: Some(Request {
                cancelled,
                _task: task,
            }),
        }
    }
}

fn recording_identities(recordings: &[QueueEntry]) -> HashSet<LikeIdentity> {
    recordings
        .iter()
        .filter_map(|item| LikeIdentity::from_track(&item.playlist, &item.track))
        .collect()
}

fn is_request(request: &Option<Request>, token: &Arc<AtomicBool>) -> bool {
    request
        .as_ref()
        .is_some_and(|request| Arc::ptr_eq(&request.cancelled, token))
}

fn read_local(track: &PlaylistTrack, current: Option<i64>, cx: &mut Context<MainView>) -> Request {
    let path = local_path(track).unwrap_or_default().to_owned();
    let cancelled = Arc::new(AtomicBool::new(false));
    let work = cancelled.clone();
    let task = cx.spawn(async move |view, cx| {
        let check = work.clone();
        let result = crate::runtime::database()
            .spawn(move || {
                if check.load(Ordering::Relaxed) {
                    return Ok(VisibleRows::new(Vec::new(), local_tokens));
                }
                Store::open_default()
                    .and_then(|store| store.manual_playlist_memberships(&path))
                    .map(|mut rows| {
                        rows.retain(|row| Some(row.id) != current);
                        VisibleRows::new(rows, local_tokens)
                    })
                    .map_err(|error| error.to_string())
            })
            .await;
        let _ = view.update(cx, |view, cx| {
            let Some(menu) = view.track_playlist_menu_mut() else {
                return;
            };
            let Some(local) = menu.local.as_mut() else {
                return;
            };
            if !is_request(&local.query, &work) {
                return;
            }
            local.query = None;
            local.rows = Some(result.map(|mut rows| {
                rows.filter(&menu.query);
                rows
            }));
            view.reset_track_playlist_selection(cx);
        });
    });
    Request {
        cancelled,
        _task: task,
    }
}

impl MainView {
    pub(super) fn write_remote_playlist_membership(
        &mut self,
        menu_id: EntityId,
        original: playlist_destinations::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist.track_playlist_writing || self.disconnecting() || self.is_settings_login()
        {
            return;
        }
        let (provider, profile) = original.provider_profile();
        if self.connected_provider_profile(provider) != Some(profile) {
            return;
        }
        let Some(remote) = self
            .track_playlist_menu_mut()
            .filter(|menu| menu.search.entity_id() == menu_id)
            .and_then(|menu| menu.remote.as_mut()?.as_mut().ok())
            .filter(|remote| {
                remote
                    .targets
                    .visible()
                    .any(|target| target.same_target(&original))
            })
        else {
            return;
        };
        let target = match remote.write(&original) {
            Some(RemoteWrite::Failed { target, failure }) if failure.retry => {
                target.as_ref().clone()
            }
            None => original.clone(),
            _ => return,
        };
        remote.set_write(original.clone(), RemoteWrite::Pending);
        self.playlist.track_playlist_writing = true;
        window.focus(&self.playlist.menu_focus, cx);
        cx.spawn(async move |view, cx| {
            let written = target.clone();
            let result = crate::runtime::network()
                .spawn(move || playlist_destinations::append(&written))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.playlist.track_playlist_writing = false;
                let (state, notice) = match result {
                    Ok(outcome) => {
                        view.playlist.snapshots.forget(&outcome.key);
                        if let Some(open) = &mut view.playlist.open
                            && open.target.key == outcome.key
                        {
                            open.request.take();
                            view.refresh_playlist(cx);
                        }
                        let destination = target.destination();
                        let title = &target.title;
                        let notice = if outcome.already_present {
                            crate::trf!(
                                "playlist.membership.already-added-to",
                                title = title,
                                provider = destination
                            )
                        } else {
                            crate::trf!(
                                "playlist.membership.added-to",
                                title = title,
                                provider = destination
                            )
                        };
                        (RemoteWrite::Added, notice)
                    }
                    Err(failure) => {
                        let notice = crate::trf!(
                            "playlist.membership.add-failed-to",
                            title = target.title,
                            provider = target.destination(),
                            error = failure.message
                        );
                        let target = failure.retry_target(target);
                        (
                            RemoteWrite::Failed {
                                target: Box::new(target),
                                failure,
                            },
                            notice,
                        )
                    }
                };
                if let Some(remote) = view
                    .track_playlist_menu_mut()
                    .filter(|menu| menu.search.entity_id() == menu_id)
                    .and_then(|menu| menu.remote.as_mut()?.as_mut().ok())
                {
                    remote.set_write(original, state);
                }
                view.player
                    .update(cx, |bar, cx| bar.show_notice(notice, cx));
                view.finish_shutdown(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn write_manual_playlist_membership(
        &mut self,
        menu_id: EntityId,
        id: i64,
        present: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist.local_busy {
            return;
        }
        let Some(recording) = self.track_playlist_local_recording() else {
            return;
        };
        let Some(local) = self
            .track_playlist_menu_mut()
            .filter(|menu| menu.search.entity_id() == menu_id)
            .and_then(|menu| menu.local.as_mut())
            .filter(|local| local_path(&local.track) == local_path(&recording))
        else {
            return;
        };
        if !matches!(&local.rows, Some(Ok(rows)) if rows.rows.iter().any(|row| row.id == id && row.present != present))
        {
            return;
        }
        let track = local.track.clone();
        local.pending = Some(id);
        local.error = None;
        self.playlist.local_busy = true;
        window.focus(&self.playlist.menu_focus, cx);
        cx.spawn(async move |view, cx| {
            let path = local_path(&track).unwrap_or_default().to_owned();
            let key = PlaylistKey::Local(id);
            let worker_key = key.clone();
            let result = crate::runtime::disk()
                .spawn(move || {
                    Store::open_default()
                        .and_then(|store| store.set_manual_playlist_membership(id, &track, present))
                        .map(|change| {
                            (
                                Snapshot::prepare_local(change.snapshot, &worker_key),
                                change.unlisted_file,
                            )
                        })
                        .map_err(|error| error.to_string())
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.playlist.local_busy = false;
                if let Some(menu) = view.track_playlist_menu_mut()
                    && let Some(local) = menu
                        .local
                        .as_mut()
                        .filter(|local| local_path(&local.track) == Some(path.as_str()))
                {
                    local.pending = None;
                    match (&result, &mut local.rows) {
                        (Ok((snapshot, _)), Some(Ok(rows))) => {
                            if let Some((index, row)) = rows
                                .rows
                                .iter_mut()
                                .enumerate()
                                .find(|(_, row)| row.id == id)
                            {
                                row.present = present;
                                if row.title != snapshot.playlist.name {
                                    row.title = snapshot.playlist.name.clone();
                                    rows.tokens[index] = local_tokens(row);
                                    rows.filter(&menu.query);
                                }
                            }
                        }
                        (Ok(_), _) => {
                            local.query =
                                Some(read_local(&local.track, local.current_playlist, cx));
                        }
                        (Err(error), _) => {
                            local.error = Some(error.clone());
                            local.query =
                                Some(read_local(&local.track, local.current_playlist, cx));
                            local.rows = None;
                        }
                    }
                }
                match result {
                    Ok((snapshot, unlisted_file)) => {
                        view.playlist.snapshots.forget(&key);
                        if let Some(path) = unlisted_file {
                            view.player
                                .update(cx, |bar, cx| bar.remove_unlisted_local_file(&path, cx));
                            view.remove_unlisted_library_row(path, cx);
                        }
                        view.finish_manual_playlist_membership(id, snapshot, cx);
                    }
                    Err(error) => {
                        view.player.update(cx, |bar, cx| bar.show_notice(error, cx));
                    }
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
