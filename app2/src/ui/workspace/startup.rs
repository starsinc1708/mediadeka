//! Restore the workspace from SQLite before starting account and feed work.

use std::time::{Duration, Instant};

use gpui::{Context, Task, Window};

use crate::{
    music::library::Scope,
    state::Intent,
    storage::{LocalChange, Store},
};

use super::super::connections::ConnectionWorker;
use super::{LibraryTab, MainView, Route, SpaceKey, SpaceView};

#[cfg(all(feature = "capture", windows))]
mod profile_resilience;

#[derive(Clone)]
struct PendingSpaceView {
    key: SpaceKey,
    tab: LibraryTab,
    payload: String,
}

enum WorkspaceWrite {
    Route(String),
    Selection(SpaceKey),
    SpaceView(PendingSpaceView),
}

#[derive(Default)]
pub(super) struct Startup {
    began: Option<Instant>,
    pub(super) loading: bool,
    waiting_for_frame: bool,
    last_route: Option<Route>,
    pending_route: Option<String>,
    restored_space_selection: Option<SpaceKey>,
    last_space_selection: Option<SpaceKey>,
    pending_space_selection: Option<SpaceKey>,
    pending_space_views: Vec<PendingSpaceView>,
    writing_space_view: Option<PendingSpaceView>,
    writer: Option<Task<()>>,
    first_action: Option<Duration>,
    #[cfg(feature = "capture")]
    local_ready_at: Option<Instant>,
    #[cfg(feature = "capture")]
    first_screen_draw_at: Option<Instant>,
    network_grace_elapsed: bool,
}

const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
const SHUTDOWN_LOCAL_GRACE: Duration = Duration::from_secs(7);

impl Startup {
    #[cfg(test)]
    pub(in crate::ui) fn pending_space_view_count(&self) -> usize {
        self.pending_space_views.len()
    }

    fn pending_write(&mut self) -> Option<WorkspaceWrite> {
        self.writing_space_view = None;
        self.pending_route
            .take()
            .map(WorkspaceWrite::Route)
            .or_else(|| {
                self.pending_space_selection
                    .take()
                    .map(WorkspaceWrite::Selection)
            })
            .or_else(|| {
                (!self.pending_space_views.is_empty()).then(|| {
                    let view = self.pending_space_views.remove(0);
                    self.writing_space_view = Some(view.clone());
                    WorkspaceWrite::SpaceView(view)
                })
            })
    }

    fn pending_space_view(&self, key: &SpaceKey, tab: LibraryTab) -> Option<SpaceView> {
        self.pending_space_views
            .iter()
            .chain(self.writing_space_view.as_ref())
            .find(|pending| &pending.key == key && pending.tab == tab)
            .and_then(|pending| serde_json::from_str(&pending.payload).ok())
    }

    fn discard_space(&mut self, key: &SpaceKey) {
        self.pending_space_views
            .retain(|pending| &pending.key != key);
        if self
            .writing_space_view
            .as_ref()
            .is_some_and(|writing| &writing.key == key)
        {
            self.writing_space_view = None;
        }
        for selection in [
            &mut self.pending_space_selection,
            &mut self.restored_space_selection,
            &mut self.last_space_selection,
        ] {
            if selection.as_ref() == Some(key) {
                *selection = None;
            }
        }
    }

    pub(in crate::ui) fn restore_space_selection(
        &mut self,
        selection: Option<(crate::storage::SpaceKind, String, String)>,
    ) {
        let key = selection
            .map(|(kind, provider, profile_id)| SpaceKey {
                kind,
                provider,
                profile_id,
            })
            .filter(|key| {
                key.kind != crate::storage::SpaceKind::Profile || !key.to_sources().is_empty()
            });
        if key.is_some() {
            self.last_space_selection = key.clone();
        }
        self.restored_space_selection = key;
    }
}

impl MainView {
    pub(in crate::ui) fn start_desktop(
        &mut self,
        began: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.startup.began = Some(began);
        self.workspace.startup.loading = true;
        self.workspace.startup.waiting_for_frame = true;
        self.player.update(cx, |bar, _| bar.begin_queue_restore());
        let request = self.state.begin(Intent::Startup);
        cx.spawn_in(window, async move |view, cx| {
            let work = request.clone();
            let local = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    let preview = work.home_preview(&store);
                    let route = store
                        .workspace_route()
                        .ok()
                        .flatten()
                        .and_then(|payload| serde_json::from_str::<Route>(&payload).ok())
                        .filter(|route| match route {
                            Route::Playlist(target)
                                if let crate::playlist::PlaylistKey::Local(id) = target.key =>
                            {
                                store.local_playlist_exists(id).unwrap_or(false)
                            }
                            _ => true,
                        })
                        .map(|route| match route {
                            Route::PublicMusic { link, .. } => Route::Search {
                                kind: link.kind,
                                query: String::new(),
                            },
                            Route::SmartPlaylist(id)
                                if matches!(store.smart_playlist(id), Ok(None)) =>
                            {
                                Route::Library(LibraryTab::Playlists)
                            }
                            _ => route,
                        });
                    let queue = store.queue_resume().unwrap_or_else(|error| {
                        eprintln!("Не удалось восстановить очередь Mediadeka: {error}");
                        None
                    });
                    let mini_player_geometry =
                        store.mini_player_geometry().unwrap_or_else(|error| {
                            eprintln!("Не удалось восстановить геометрию мини-плеера: {error}");
                            None
                        });
                    let space_selection = store.space_selection().unwrap_or_else(|error| {
                        eprintln!("Не удалось восстановить источник медиатеки: {error}");
                        None
                    });
                    Ok::<_, crate::storage::StoreError>((
                        store,
                        preview,
                        route,
                        queue,
                        mini_player_geometry,
                        space_selection,
                    ))
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.workspace.startup.loading = false;
                let (store, preview, route, queue, mini_player_geometry, space_selection) =
                    match local {
                        Ok(value) => value,
                        Err(error) => {
                            view.workspace.startup.waiting_for_frame = false;
                            view.player
                                .update(cx, |bar, cx| bar.finish_queue_restore(None, cx));
                            view.finish(&request, request.store_failure(error), cx);
                            return;
                        }
                    };
                view.mini_player.restore(mini_player_geometry);
                view.workspace
                    .startup
                    .restore_space_selection(space_selection);
                view.player
                    .update(cx, |bar, cx| bar.finish_queue_restore(queue, cx));
                if let Some(preview) = preview
                    && view.state.set_home_preview(&request, preview)
                {
                    if let Some(route) = route {
                        view.workspace.startup.last_route = Some(route.clone());
                        view.workspace.routes.restore(route);
                    }
                    if let Some(key) = view.workspace.startup.restored_space_selection.as_ref()
                        && view.space_key_connected(key)
                    {
                        let restored = key.to_sources().into_iter().next();
                        view.set_sidebar_home_source(restored.as_ref(), None, cx);
                    }
                    view.show_route_with(true, cx);
                }
                #[cfg(feature = "capture")]
                {
                    view.workspace.startup.local_ready_at = Some(Instant::now());
                }
                cx.notify();
                // GPUI runs a next-frame callback before drawing that frame.
                // The second callback runs after the local workspace was drawn.
                cx.on_next_frame(window, |_, window, cx| {
                    cx.on_next_frame(window, move |view, _, cx| {
                        view.workspace.startup.waiting_for_frame = false;
                        view.start_local_folder_watch(store.clone(), cx);
                        view.start_native_library(store.clone(), cx);
                        view.start_video_folder_watch(Some(store.clone()), cx);
                        view.connection_worker = Some(ConnectionWorker::start(cx));
                        view.start_soloist_on_startup(cx);
                        view.sync_home_sources(cx);
                        if view.state.accepts(&request) {
                            cx.spawn(async move |view, cx| {
                                let screen = request.run_async(&store).await;
                                let _ =
                                    view.update(cx, |view, cx| view.finish(&request, screen, cx));
                            })
                            .detach();
                        }
                    });
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ui) fn waiting_for_workspace_frame(&self) -> bool {
        self.workspace.startup.waiting_for_frame
    }

    pub(super) fn note_first_workspace_action(&mut self) {
        let startup = &mut self.workspace.startup;
        if self.state.home_view().is_some()
            && let Some(began) = startup.began.take()
        {
            startup.first_action = Some(began.elapsed());
        }
    }

    pub(in crate::ui) fn startup_first_action(&self) -> Option<Duration> {
        self.workspace.startup.first_action
    }

    #[cfg(feature = "capture")]
    pub fn startup_screen_timing_for_capture(&self) -> Option<(Instant, Instant)> {
        let startup = &self.workspace.startup;
        Some((startup.local_ready_at?, startup.first_screen_draw_at?))
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn mark_startup_screen_draw(&mut self) {
        let startup = &self.workspace.startup;
        if startup.local_ready_at.is_some()
            && startup.first_screen_draw_at.is_none()
            && (self.state.home_view().is_some() || self.is_welcome())
        {
            self.workspace.startup.first_screen_draw_at = Some(Instant::now());
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn pending_space_view_count(&self) -> usize {
        self.workspace.startup.pending_space_view_count()
    }

    pub(in crate::ui) fn persist_space_view(
        &mut self,
        key: SpaceKey,
        tab: LibraryTab,
        view: SpaceView,
    ) {
        if !self.space_key_connected(&key) {
            return;
        }
        let Ok(payload) = serde_json::to_string(&view) else {
            return;
        };
        self.workspace
            .startup
            .pending_space_views
            .retain(|pending| pending.key != key || pending.tab != tab);
        self.workspace
            .startup
            .pending_space_views
            .push(PendingSpaceView { key, tab, payload });
    }

    pub(in crate::ui) fn pending_space_view(
        &self,
        key: &SpaceKey,
        tab: LibraryTab,
    ) -> Option<SpaceView> {
        self.space_key_connected(key)
            .then(|| self.workspace.startup.pending_space_view(key, tab))
            .flatten()
    }

    pub(in crate::ui) fn discard_disconnected_space(
        &mut self,
        provider: crate::providers::ProviderId,
        profile: &str,
        cx: &mut Context<Self>,
    ) {
        let scope = Scope::Provider {
            provider,
            profile: profile.to_owned(),
        };
        let key = SpaceKey::from_sources(std::slice::from_ref(&scope));
        self.workspace.startup.discard_space(&key);
        self.workspace.routes.discard_library_scope(&scope);
        self.discard_disconnected_library_view(&key, cx);
    }

    #[cfg(test)]
    pub(in crate::ui) fn restore_space_selection(
        &mut self,
        selection: Option<(crate::storage::SpaceKind, String, String)>,
    ) {
        self.workspace.startup.restore_space_selection(selection);
    }

    pub(in crate::ui) fn take_restored_space_selection(&mut self) -> Option<SpaceKey> {
        self.workspace.startup.restored_space_selection.take()
    }

    pub(in crate::ui) fn space_key_connected(&self, key: &SpaceKey) -> bool {
        key.kind != crate::storage::SpaceKind::Profile
            || self.state.home_view().is_some_and(|(home, _)| {
                home.accounts.iter().any(|account| {
                    account.provider.as_str() == key.provider
                        && account.profile.id == key.profile_id
                })
            })
    }

    pub(in crate::ui) fn persist_space_selection(&mut self, key: SpaceKey) {
        if !self.space_key_connected(&key) {
            return;
        }
        if self.workspace.startup.last_space_selection.as_ref() == Some(&key) {
            return;
        }
        self.workspace.startup.last_space_selection = Some(key.clone());
        self.workspace.startup.pending_space_selection = Some(key);
    }

    pub(in crate::ui) fn capture_space_view(&mut self, cx: &Context<Self>) {
        if !self.space_view_ready() {
            return;
        }
        let Some(tab) = self.music_page().library_tab() else {
            return;
        };
        let location = self.library_location(cx);
        let key = SpaceKey::from_sources(&location.sources);
        self.persist_space_selection(key.clone());
        self.persist_space_view(key, tab, SpaceView::from_location(&location));
    }

    pub(in crate::ui) fn persist_workspace_route(&mut self, cx: &mut Context<Self>) {
        let startup = &mut self.workspace.startup;
        if (startup.began.is_none() && startup.first_action.is_none())
            || self.state.home_view().is_none()
        {
            return;
        }
        let safe;
        let route = match self.workspace.routes.current() {
            Route::PublicMusic { link } => {
                safe = Route::Search {
                    kind: link.kind,
                    query: String::new(),
                };
                &safe
            }
            route => route,
        };
        let route_changed = startup.last_route.as_ref() != Some(route);
        if route_changed {
            let Ok(payload) = serde_json::to_string(route) else {
                return;
            };
            startup.last_route = Some(route.clone());
            startup.pending_route = Some(payload);
        }
        if !route_changed
            && startup.pending_space_selection.is_none()
            && startup.pending_space_views.is_empty()
        {
            return;
        }
        if startup.writer.is_some() {
            return;
        }
        startup.writer = Some(cx.spawn(async move |view, cx| {
            while let Ok(Some(work)) =
                view.update(cx, |view, _| view.workspace.startup.pending_write())
            {
                let route_write = matches!(work, WorkspaceWrite::Route(_));
                let result = crate::runtime::database()
                    .spawn(move || {
                        let store = Store::open_default()?;
                        match work {
                            WorkspaceWrite::Route(payload) => store
                                .write_local_change(LocalChange::WorkspaceRoute(payload))
                                .map(|_| ()),
                            WorkspaceWrite::Selection(key) => {
                                store.save_space_selection(key.kind, &key.provider, &key.profile_id)
                            }
                            WorkspaceWrite::SpaceView(view) => store
                                .write_local_change(LocalChange::SpaceView {
                                    kind: view.key.kind,
                                    provider: view.key.provider,
                                    profile_id: view.key.profile_id,
                                    tab: view.tab.id().to_owned(),
                                    payload: view.payload,
                                })
                                .map(|_| ()),
                        }
                    })
                    .await;
                if let Err(error) = result {
                    eprintln!("Не удалось сохранить состояние Mediadeka: {error}");
                    if route_write {
                        let _ = view.update(cx, |view, _| {
                            if view.workspace.startup.pending_route.is_none() {
                                view.workspace.startup.last_route = None;
                            }
                        });
                    }
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.workspace.startup.writer = None;
                view.finish_shutdown(cx);
            });
        }));
    }

    pub(in crate::ui) fn close_after_saved_route(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.shutdown_window.is_some() {
            return false;
        }
        self.native_library.shutdown();
        self.pause_transfer_for_shutdown();
        self.lidarr_settings.cancel_import();
        self.leave_shared_room(None, cx);
        self.checkpoint_listening_on_close(cx);
        self.checkpoint_mini_player(cx);
        if let Some(update) = self.player.update(cx, |bar, _| bar.collection_checkpoint()) {
            self.record_collection_listening(update, cx);
        }
        if let Some(update) = self.player.update(cx, |bar, _| bar.queue_resume_on_close()) {
            self.record_queue_resume(update, cx);
        }
        self.finish_panel_drag(cx);
        self.start_pin_writer(cx);
        self.capture_space_view(cx);
        self.persist_workspace_route(cx);
        let saving = self.shutdown_pending(cx);
        if !saving && self.media_session_stopped(cx) {
            self.close_mini_player(cx);
            return true;
        }
        self.shutdown_window = Some(window.window_handle());
        if saving {
            self.start_shutdown_timer(cx);
        }
        false
    }

    pub(in crate::ui) fn finish_shutdown(&mut self, cx: &mut Context<Self>) {
        if self.shutdown_window.is_none() {
            return;
        }
        if self.workspace.startup.network_grace_elapsed {
            self.cancel_remote_login_for_shutdown(cx);
        }
        if self.shutdown_pending(cx) {
            self.start_shutdown_timer(cx);
            return;
        }
        self.shutdown_timer = None;
        if !self.media_session_stopped(cx) {
            return;
        }
        let Some(window) = self.shutdown_window.take() else {
            return;
        };
        self.close_mini_player(cx);
        if std::mem::take(&mut self.tray_quit_pending) {
            cx.defer(|cx| cx.quit());
        } else {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    fn finish_shutdown_grace(&mut self, cx: &mut Context<Self>) {
        self.shutdown_timer = None;
        self.workspace.startup.network_grace_elapsed = true;
        self.finish_shutdown(cx);
        if self.shutdown_window.is_some() && self.shutdown_pending(cx) {
            self.shutdown_timer = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(SHUTDOWN_LOCAL_GRACE).await;
                let _ = view.update(cx, |view, cx| view.finish_shutdown_wait(cx));
            }));
        }
    }

    fn finish_shutdown_wait(&mut self, cx: &mut Context<Self>) {
        self.shutdown_timer = None;
        self.finish_shutdown(cx);
        if !self.shutdown_pending(cx) || self.shutdown_window.take().is_none() {
            return;
        }
        self.workspace.startup.network_grace_elapsed = false;
        self.tray_quit_pending = false;
        self.release_listening_checkpoint(cx);
        let notice = crate::tr!("app.close-delayed");
        eprintln!("{notice}");
        self.player
            .update(cx, |bar, cx| bar.show_notice(notice.to_owned(), cx));
    }

    fn media_session_stopped(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self.player.update(cx, |bar, _| bar.stop_media_session());
        let Some(stopped) = stopped.filter(|finished| !finished.is_closed()) else {
            return true;
        };
        if self.media_shutdown.is_none() {
            self.media_shutdown = Some(cx.spawn(async move |view, cx| {
                let _ = stopped.recv().await;
                let _ = view.update(cx, |view, cx| {
                    view.media_shutdown = None;
                    view.finish_shutdown(cx);
                });
            }));
        }
        false
    }

    fn shutdown_pending(&self, cx: &Context<Self>) -> bool {
        self.workspace.startup.writer.is_some()
            || self.mini_player.is_saving()
            || self.state.has_pending_account_change()
            || self.history.is_writing()
            || self.pins.is_writing()
            || self.panel.is_saving()
            || self.appearance_writes.is_saving()
            || self.language_settings.is_saving()
            || self.native_library.writing()
            || self.profile_controls.is_saving()
            || self.likes.is_writing_local()
            || self.sound_download_settings.saving
            || self.sound_settings.is_saving()
            || self.integrations.read(cx).is_saving()
            || self.genius_settings.is_saving()
            || self.lidarr_settings.is_saving()
            || self.pub_catalog_settings.is_saving()
            || self.suppression.writing()
            || self.antislop.writing()
            || self.playlist_visibility.writing()
            || self.lyrics.read(cx).is_writing()
            || self.playlist.is_saving()
            || self.smart_playlist_saving()
            || self
                .transfer
                .shutdown_pending(self.workspace.startup.network_grace_elapsed)
            || self.home.is_saving()
            || (!self.workspace.startup.network_grace_elapsed && self.likes.is_writing_remote())
            || self.music.is_saving_collection_display()
    }

    fn start_shutdown_timer(&mut self, cx: &mut Context<Self>) {
        if self.shutdown_timer.is_some() || self.workspace.startup.network_grace_elapsed {
            return;
        }
        self.shutdown_timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(SHUTDOWN_GRACE).await;
            let _ = view.update(cx, |view, cx| view.finish_shutdown_grace(cx));
        }));
    }
}

#[cfg(all(test, windows, feature = "capture"))]
mod tests;

#[cfg(test)]
mod space_view_tests {
    use super::*;

    #[test]
    fn the_latest_queued_or_in_flight_view_is_visible_by_key_and_tab() {
        let mut startup = Startup::default();
        let key = SpaceKey::all();
        let tab = LibraryTab::Tracks;
        let pending = |query| PendingSpaceView {
            key: key.clone(),
            tab,
            payload: format!(r#"{{"query":"{query}"}}"#),
        };
        startup.pending_space_views.push(pending("writing"));
        assert!(matches!(
            startup.pending_write(),
            Some(WorkspaceWrite::SpaceView(_))
        ));
        assert_eq!(
            startup.pending_space_view(&key, tab).unwrap().query,
            "writing"
        );

        startup.pending_space_views.push(pending("queued"));
        assert_eq!(
            startup.pending_space_view(&key, tab).unwrap().query,
            "queued"
        );
        assert!(
            startup
                .pending_space_view(&key, LibraryTab::Albums)
                .is_none()
        );
        let local = SpaceKey::from_sources(&[Scope::Local]);
        assert!(startup.pending_space_view(&local, tab).is_none());
        assert!(matches!(
            startup.pending_write(),
            Some(WorkspaceWrite::SpaceView(_))
        ));
        assert_eq!(
            startup.pending_space_view(&key, tab).unwrap().query,
            "queued"
        );
        assert!(startup.pending_write().is_none());
        assert!(startup.pending_space_view(&key, tab).is_none());
    }
}
