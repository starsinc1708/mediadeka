use crate::{tr, trf};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, PathPromptOptions, Window, px};

use crate::{
    playback::{CollectionPlan, Status},
    playlist::{
        Media, PlaylistKey,
        library::{ChangeError, LocalChange, LocalChanged, local_playlists},
    },
    storage::{ImportProgress, Store, is_m3u_path},
    ui::workspace::{LibraryTab, Page, PageState, PlaylistLocation, Route},
};

use super::{
    Content, MainView, Target,
    local::{Import, PendingEdit},
    snapshot::Snapshot,
};

#[cfg(all(test, feature = "capture"))]
mod tests;

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Create,
    Rename(i64),
    Delete(i64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ImportPaths {
    Files,
    Folder,
    ConnectedFolder,
    M3u,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum QueueAction {
    Play,
    Shuffle,
    Next,
    End,
}

impl MainView {
    pub(in crate::ui) fn open_playlist_route(&mut self, cx: &mut Context<Self>) {
        let place = match self.workspace.routes.state() {
            PageState::Playlist(place) => place.clone(),
            _ => PlaylistLocation::default(),
        };
        {
            let ui = &mut self.playlist;
            ui.menu = None;
            ui.edit = None;
            ui.edit_return_focus = None;
            ui.spotify.clear();
            ui.notice = None;
            ui.open = None;
            ui.pending_offset = None;
            ui.pending_selection = place.selection;
            ui.sort = place.sort;
            ui.query = place.query.trim().to_lowercase();
            ui.search.update(cx, |field, cx| {
                if field.text() != place.query {
                    field.set_text(&place.query, cx);
                }
            });
        }
        match self.workspace.routes.current().clone() {
            Route::Playlist(target) => {
                self.playlist.pending_offset = (place.offset.item_ix > 0
                    || place.offset.offset_in_item > px(0.))
                .then_some(place.offset);
                self.open_playlist(target, cx);
            }
            Route::Library(LibraryTab::Playlists) | Route::SmartPlaylist(_) => {
                self.refresh_local_playlists(cx);
            }
            _ => {}
        }
    }

    pub(super) fn choose_playlist_paths(&mut self, kind: ImportPaths, cx: &mut Context<Self>) {
        self.choose_local_import(kind, None, cx);
    }

    pub(super) fn add_files_to_playlist(&mut self, id: i64, cx: &mut Context<Self>) {
        self.choose_local_import(ImportPaths::Files, Some(id), cx);
    }

    pub(super) fn export_local_playlist(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.playlist.local_busy {
            return;
        }
        let Some(playlist) = self
            .playlist
            .open
            .as_ref()
            .filter(|open| open.target.key == PlaylistKey::Local(id))
            .and_then(|open| open.playlist())
        else {
            return;
        };
        let name: String = playlist
            .name
            .chars()
            .take(100)
            .map(|character| {
                if character.is_control() || "<>:\"/\\|?*".contains(character) {
                    '_'
                } else {
                    character
                }
            })
            .collect();
        let name = trf!(
            "playlist.export.filename",
            name = name.trim_end_matches([' ', '.'])
        );
        let directory = std::env::home_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        self.playlist.local_busy = true;
        self.playlist.notice = None;
        self.playlist.local_task = Some(cx.spawn(async move |view, cx| {
            let result = match path.await {
                Ok(Ok(Some(path))) => {
                    let playlist = crate::runtime::database()
                        .spawn(move || Store::open_default()?.local_playlist(id))
                        .await;
                    match playlist {
                        Ok(Some(playlist)) => crate::runtime::disk()
                            .spawn(move || Store::write_m3u8(&playlist, &path))
                            .await
                            .map(|()| Some(tr!("playlist.export.done").to_owned()))
                            .map_err(|error| error.to_string()),
                        Ok(None) => Err(tr!("playlist.export.no-playlist").to_owned()),
                        Err(error) => Err(error.to_string()),
                    }
                }
                Ok(Ok(None)) => Ok(None),
                Ok(Err(error)) => Err(trf!("playlist.export.dialog-error", error)),
                Err(_) => Err(tr!("playlist.export.no-response").to_owned()),
            };
            let _ = view.update(cx, |view, cx| {
                view.playlist.local_busy = false;
                if view.shows_import_destination(Some(id)) {
                    view.playlist.notice = match result {
                        Ok(notice) => notice,
                        Err(error) => Some(trf!("playlist.export.error", error)),
                    };
                }
                view.refresh_folder_playlist_list(cx);
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_local_import(
        &mut self,
        kind: ImportPaths,
        target: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.playlist.local_busy {
            return;
        }
        self.playlist.local_busy = true;
        if kind == ImportPaths::ConnectedFolder {
            self.playlist.folder_notice = None;
        }
        let folders = matches!(kind, ImportPaths::Folder | ImportPaths::ConnectedFolder);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: kind == ImportPaths::Files,
            prompt: Some(
                match kind {
                    ImportPaths::Files => tr!("playlist.import.choose-files"),
                    ImportPaths::Folder => tr!("playlist.import.choose-folder"),
                    ImportPaths::ConnectedFolder => tr!("playlist.import.choose-connected-folder"),
                    ImportPaths::M3u => tr!("playlist.import.choose-m3u"),
                }
                .into(),
            ),
        });
        let task = cx.spawn(async move |view, cx| {
            let paths = paths.await;
            let _ = view.update(cx, |view, cx| {
                view.playlist.local_busy = false;
                view.finish_shutdown(cx);
                match paths {
                    Ok(Ok(Some(files)))
                        if kind == ImportPaths::M3u
                            && files.iter().any(|file| !is_m3u_path(file)) =>
                    {
                        view.playlist.notice = Some(tr!("playlist.import.m3u-required").into());
                    }
                    Ok(Ok(Some(mut files))) if !files.is_empty() => {
                        let change = if kind == ImportPaths::ConnectedFolder {
                            LocalChange::ConnectFolder(files.swap_remove(0))
                        } else if let Some(id) = target {
                            LocalChange::Append { id, files }
                        } else {
                            let name = if files.len() == 1 {
                                (if folders {
                                    files[0].file_name()
                                } else {
                                    files[0].file_stem()
                                })
                                .and_then(|name| name.to_str())
                                .unwrap_or(tr!("playlist.new"))
                                .to_owned()
                            } else {
                                tr!("playlist.new").to_owned()
                            };
                            LocalChange::Create { name, files }
                        };
                        view.start_local_change(change, cx);
                    }
                    Ok(Err(error)) if kind == ImportPaths::ConnectedFolder => {
                        view.playlist.folder_notice =
                            Some(trf!("playlist.import.dialog-error", error));
                    }
                    Ok(Err(error)) if view.shows_import_destination(target) => {
                        view.playlist.notice = Some(trf!("playlist.import.dialog-error", error));
                    }
                    _ => {}
                }
                view.refresh_folder_playlist_list(cx);
                cx.notify();
            });
        });
        self.playlist.local_task = Some(task);
        cx.notify();
    }

    fn shows_import_destination(&self, target: Option<i64>) -> bool {
        target.map_or_else(
            || self.music_page() == Page::Playlists,
            |id| {
                self.playlist
                    .open
                    .as_ref()
                    .is_some_and(|open| open.target.key == PlaylistKey::Local(id))
            },
        )
    }

    pub(super) fn edit_local_playlist(
        &mut self,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_spotify_editor(window, cx);
        let ui = &mut self.playlist;
        if ui.local_busy {
            return;
        }
        ui.edit = Some(edit);
        ui.edit_return_focus = window.focused(cx);
        ui.notice = None;
        if matches!(edit, Edit::Delete(_)) {
            window.focus(&ui.edit_cancel_focus, cx);
        } else {
            let name = match edit {
                Edit::Create | Edit::Delete(_) => "",
                Edit::Rename(id) => ui.local_name(id).unwrap_or_default(),
            };
            ui.editor.update(cx, |field, cx| {
                field.set_text(name, cx);
                field.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn dismiss_local_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ui = &mut self.playlist;
        if ui.local_busy || ui.edit.take().is_none() {
            return false;
        }
        if let Some(restore) = ui.edit_return_focus.take() {
            window.focus(&restore, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn submit_local_change(&mut self, cx: &mut Context<Self>) {
        let ui = &self.playlist;
        let name = ui.editor.read(cx).text().trim().to_owned();
        let change = match ui.edit {
            Some(Edit::Create) => LocalChange::Create {
                name,
                files: Vec::new(),
            },
            Some(Edit::Rename(id)) => LocalChange::Rename { id, name },
            Some(Edit::Delete(id)) => LocalChange::Delete(id),
            None => return,
        };
        self.start_local_change(change, cx);
    }

    pub(in crate::ui) fn remove_local_playlist_track(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.playlist.open.as_ref() else {
            return;
        };
        let PlaylistKey::Local(id) = open.target.key else {
            return;
        };
        let Some(snapshot) = open.snapshot() else {
            return;
        };
        if snapshot.folder_online.is_some() {
            return;
        }
        let Some(track) = snapshot.playlist.tracks.get(index) else {
            return;
        };
        if !matches!(track.media, Some(Media::File(_))) {
            return;
        }
        self.start_local_change(
            LocalChange::RemoveTrack {
                id,
                index,
                path: track.id.clone(),
                revision: snapshot.revision,
            },
            cx,
        );
    }

    pub(super) fn start_local_change(&mut self, change: LocalChange, cx: &mut Context<Self>) {
        let ui = &mut self.playlist;
        if ui.local_busy {
            return;
        }
        ui.local_busy = true;
        ui.notice = None;
        let previewed = ui.preview_local_edit(&change);
        if matches!(ui.pending_local_edit, Some(PendingEdit::RemoveTrack { .. })) {
            ui.project(false, cx);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let connected_folder = matches!(&change, LocalChange::ConnectFolder(_));
        let import = match &change {
            LocalChange::ConnectFolder(_) => Some(None),
            LocalChange::Create { files, .. } if !files.is_empty() => Some(None),
            LocalChange::Append { id, .. } => Some(Some(*id)),
            _ => None,
        };
        if let Some(target) = import {
            ui.import = Some(Import {
                target,
                connected_folder,
                cancelled: cancelled.clone(),
                progress: ImportProgress::Discovering { found: 0 },
            });
        }
        let (sender, receiver) = async_channel::bounded(2);
        let task = cx.spawn(async move |view, cx| {
            let worker = cx
                .background_executor()
                .spawn(crate::runtime::disk().spawn(move || {
                    change
                        .run(&cancelled, |progress| {
                            if sender.send_blocking(progress).is_err() {
                                cancelled.store(true, Ordering::Relaxed);
                            }
                        })
                        .map(|change| {
                            change.map_playlist(|id, stored| {
                                Snapshot::prepare_local(*stored, &PlaylistKey::Local(id))
                            })
                        })
                }));
            while let Ok(progress) = receiver.recv().await {
                let _ = view.update(cx, |view, cx| {
                    if let Some(import) = &mut view.playlist.import {
                        import.progress = progress;
                        cx.notify();
                    }
                });
            }
            let result = worker.await;
            let _ = view.update(cx, |view, cx| {
                view.playlist.import = None;
                view.playlist.local_busy = false;
                let preview = view.playlist.pending_local_edit.take();
                if matches!(
                    &result,
                    Ok(LocalChanged::ConnectedFolder(..) | LocalChanged::Deleted(_))
                ) {
                    view.reload_local_folder_watch();
                }
                match result {
                    Ok(LocalChanged::Created(id, name)) if view.music_page() == Page::Playlists => {
                        let target = Target::local(id, name);
                        view.playlist.edit = None;
                        view.remember_page_state(cx);
                        view.workspace.routes.push(Route::Playlist(target));
                        view.show_current_route(cx);
                    }
                    Ok(LocalChanged::Renamed(id, name)) => {
                        view.workspace.routes.rename_local(id, &name);
                        let ui = &mut view.playlist;
                        ui.edit = None;
                        ui.edit_return_focus = None;
                        let interrupted = ui
                            .open
                            .as_mut()
                            .filter(|open| open.target.key == PlaylistKey::Local(id))
                            .and_then(|open| open.request.take())
                            .is_some();
                        if ui.set_local_name(id, &name) {
                            view.sync_library_local_playlists(cx);
                        } else if view.music_page() == Page::Playlists {
                            view.refresh_local_playlists(cx);
                        }
                        if interrupted {
                            view.refresh_playlist(cx);
                        }
                        view.refresh_pins(cx);
                    }
                    Ok(LocalChanged::Deleted(id)) => {
                        let playlists = view.workspace.routes.current().page() == Page::Playlists;
                        view.workspace.routes.remove_local(id);
                        view.playlist.edit = None;
                        view.playlist.local.retain(|entry| entry.id != id);
                        if playlists || view.music_page() == Page::Playlists {
                            view.show_current_route(cx);
                        }
                        view.refresh_local_folder_library(cx);
                        view.refresh_pins(cx);
                    }
                    Ok(LocalChanged::Appended(id, snapshot)) => {
                        view.finish_local_tracks_change(id, snapshot, preview, false, cx);
                    }
                    Ok(LocalChanged::TrackRemoved {
                        id,
                        playlist,
                        unlisted_file,
                    }) => {
                        if let Some(path) = unlisted_file {
                            view.player
                                .update(cx, |bar, cx| bar.remove_unlisted_local_file(&path, cx));
                            view.remove_unlisted_library_row(path, cx);
                        }
                        view.finish_local_tracks_change(id, playlist, preview, false, cx);
                    }
                    Ok(LocalChanged::ConnectedFolder(_, name)) => {
                        view.playlist.folder_notice = Some(trf!("playlist.folder.connected", name));
                        if view.workspace.on_settings() {
                            view.load_profile_settings(cx);
                        }
                        if view.music_page() == Page::Playlists {
                            view.refresh_local_playlists(cx);
                        } else {
                            view.refresh_library(cx);
                        }
                    }
                    Ok(LocalChanged::Created(..)) => {
                        view.refresh_library(cx);
                    }
                    Err(error) => {
                        let reload = matches!((&error, &preview),
                            (ChangeError::TrackChanged, Some(PendingEdit::RemoveTrack { id, .. }))
                            if view.shows_import_destination(Some(*id)));
                        if let Some(preview) = preview {
                            view.playlist.undo_local_edit_preview(preview, cx);
                            view.sync_library_local_playlists(cx);
                        }
                        if connected_folder {
                            view.playlist.folder_notice = Some(error.to_string());
                        } else if import.is_none_or(|target| view.shows_import_destination(target))
                        {
                            view.playlist.notice = Some(error.to_string());
                        }
                        if reload {
                            view.refresh_playlist(cx);
                        }
                    }
                }
                view.refresh_folder_playlist_list(cx);
                view.finish_shutdown(cx);
                cx.notify();
            });
        });
        self.playlist.local_task = Some(task);
        if previewed {
            self.sync_library_local_playlists(cx);
        }
        cx.notify();
    }

    pub(super) fn finish_manual_playlist_membership(
        &mut self,
        id: i64,
        snapshot: Arc<Snapshot>,
        cx: &mut Context<Self>,
    ) {
        self.finish_local_tracks_change(id, snapshot, None, true, cx);
    }

    fn finish_local_tracks_change(
        &mut self,
        id: i64,
        snapshot: Arc<Snapshot>,
        pending: Option<PendingEdit>,
        preserve_menu: bool,
        cx: &mut Context<Self>,
    ) {
        let ui = &mut self.playlist;
        let count = snapshot.playlist.tracks.len();
        if let Some(summary) = ui.local.iter_mut().find(|item| item.id == id) {
            summary.track_count = count;
            if count == 0 {
                summary.has_files = false;
            }
        }
        if let Some(open) = ui
            .open
            .as_mut()
            .filter(|open| open.target.key == PlaylistKey::Local(id))
        {
            let removed = match &pending {
                Some(PendingEdit::RemoveTrack { index, .. }) => Some(*index),
                _ => None,
            };
            open.request.take();
            open.selected = open.selected.and_then(|selected| {
                let track = open.snapshot()?.playlist.tracks.get(selected)?;
                let preferred =
                    selected - usize::from(removed.is_some_and(|index| index < selected));
                if snapshot
                    .playlist
                    .tracks
                    .get(preferred)
                    .is_some_and(|row| row.id == track.id)
                {
                    Some(preferred)
                } else {
                    snapshot
                        .playlist
                        .tracks
                        .iter()
                        .position(|row| row.id == track.id)
                }
            });
            open.content = Content::Loaded(snapshot);
            if let Some(removed) = removed
                && let Some((selected, _)) = &mut ui.pending_selection
            {
                if *selected == removed {
                    ui.pending_selection = None;
                } else if *selected > removed {
                    *selected -= 1;
                }
            }
            ui.restore_playlist_selection();
            ui.pending_selection = None;
            if !preserve_menu {
                ui.menu = None;
            }
            ui.project(false, cx);
        }
        self.sync_library_local_playlists(cx);
        self.refresh_local_playlists(cx);
        if preserve_menu {
            self.refresh_local_folder_library(cx);
        } else {
            self.refresh_library(cx);
        }
    }

    pub(in crate::ui) fn refresh_local_playlists(&mut self, cx: &mut Context<Self>) {
        if self.playlist.local_busy {
            return;
        }
        let task = cx.spawn(async move |view, cx| {
            let result = crate::runtime::database().spawn(local_playlists).await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(items) => {
                        view.playlist.local = items;
                        view.sync_library_local_playlists(cx);
                        view.sync_home_daily_mix(cx);
                    }
                    Err(error) => view.playlist.notice = Some(error.to_string()),
                }
                cx.notify();
            });
        });
        self.playlist.local_task = Some(task);
    }

    pub(super) fn select_track(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        self.playlist.selection.reset(index);
        self.select_inspector_track(index, window, cx);
        self.reveal_track_tab(window, cx);
        cx.notify();
    }

    /// The row menu command «Сведения» shows the row in the track tab.
    pub(in crate::ui) fn show_playlist_details(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_inspector_track(index, window, cx);
        self.open_panel(crate::storage::PanelTab::Track, true, window, cx);
    }

    fn select_inspector_track(&mut self, index: usize, window: &Window, cx: &Context<Self>) {
        let follows_playing = self.panel_follows_playing_track();
        let Some(open) = self.playlist.open.as_mut() else {
            return;
        };
        let changed = open.selected != Some(index) || !self.panel.open || follows_playing;
        open.selected = Some(index);
        if changed {
            let span = crate::ui::panel::playlist_track_artwork_span(&open.target.key, index);
            let has_image = open
                .playlist()
                .and_then(|playlist| playlist.tracks.get(index))
                .is_some_and(|track| track.artwork.is_some());
            self.point_inspector_at_playlist_track(span, has_image, window, cx);
        }
    }

    pub(super) fn activate_playlist(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.playlist.open.as_ref() else {
            return;
        };
        let current = self.player.read(cx).snapshot();
        if current.key.as_ref() == Some(&open.target.key)
            && matches!(current.status, Status::Playing | Status::Paused)
        {
            self.player.update(cx, |bar, cx| {
                bar.command(cx, |playback| playback.toggle_pause())
            });
        } else {
            self.playlist_queue(QueueAction::Play, None, cx);
        }
    }

    pub(in crate::ui) fn playlist_queue(
        &mut self,
        action: QueueAction,
        row: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.playlist.open else {
            return;
        };
        let Some(snapshot) = open.snapshot() else {
            return;
        };
        let playlist = &snapshot.playlist;
        let can_play = |track| open.can_play_track(track);
        let first = row.or_else(|| {
            open.visible
                .iter()
                .copied()
                .find(|&index| can_play(&playlist.tracks[index]))
        });
        let Some(first) = first else {
            return;
        };
        if !playlist.tracks.get(first).is_some_and(can_play) {
            return;
        }
        let play = matches!(action, QueueAction::Play | QueueAction::Shuffle);
        let indices = if !play && row.is_some() {
            std::slice::from_ref(&first)
        } else {
            &open.visible
        };
        let mut start = 0;
        let entries = indices
            .iter()
            .filter_map(|&index| open.queue_entry(index))
            .enumerate()
            .map(|(position, entry)| {
                if entry.index == first {
                    start = position;
                }
                entry
            })
            .collect::<Vec<_>>();
        if !play {
            self.enqueue_tracks(entries, matches!(action, QueueAction::Next), cx);
            return;
        }
        if self.player.read(cx).in_shared_room() {
            if !matches!(action, QueueAction::Shuffle) {
                self.shared_room_accept_entries(
                    &entries,
                    matches!(action, QueueAction::Play).then_some(start),
                    matches!(action, QueueAction::Next),
                    cx,
                );
            }
            return;
        }
        let plan = || {
            open.complete_snapshot().map(|_| {
                Arc::new(CollectionPlan::new(
                    open.target.key.clone(),
                    &playlist.name,
                    playlist
                        .artwork
                        .as_deref()
                        .or(open.target.artwork.as_deref()),
                    &playlist.tracks,
                ))
            })
        };
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| match action {
                QueueAction::Play => match plan() {
                    Some(plan) => playback.play_collection(entries, start, plan),
                    None => playback.play(entries, start),
                },
                QueueAction::Shuffle => match plan() {
                    Some(plan) => playback.shuffle_collection(entries, plan),
                    None => playback.play_shuffled(entries),
                },
                QueueAction::Next | QueueAction::End => {}
            })
        });
    }

    pub(in crate::ui) fn enqueue_tracks(
        &mut self,
        mut entries: Vec<crate::playback::QueueEntry>,
        next: bool,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        entries.retain(crate::playback::QueueEntry::is_playable);
        let count = entries.len();
        if count == 0 {
            return Some(0);
        }
        if self.shared_room_accept_entries(&entries, None, next, cx) {
            return None;
        }
        let playlist = entries[0].playlist.clone();
        let added = self.player.update(cx, |bar, cx| {
            let before = bar.queue_len();
            bar.command(cx, |playback| {
                if next {
                    playback.insert_next(entries);
                } else {
                    playback.append(entries);
                }
            });
            bar.queue_len().saturating_sub(before)
        });
        if added == 0 {
            return None;
        }
        self.ensure_playlist_favorites(&playlist, cx);
        Some(added)
    }
}
