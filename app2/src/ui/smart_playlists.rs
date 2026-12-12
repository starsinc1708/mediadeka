mod editor;

use crate::tr;

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::{Context, Div, Task, Window, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::storage::{
    PlaylistOriginal, SmartHistory, SmartPlaylist, SmartPlaylistRules, Store, StoreError,
};

use super::{
    MainView,
    design_system::controls::ControlVariant,
    fluid_glass::tokens::size,
    music::{heading, status},
    workspace::{LibraryTab, Route, Target},
};

use editor::{Edit, Editor};

pub(super) struct SmartPlaylistsUi {
    definitions: Vec<Definition>,
    matches: RefCell<Option<(String, Rc<[usize]>)>>,
    current: Option<SmartPlaylist>,
    editor: Editor,
    issue: Option<String>,
    read: Option<Task<()>>,
    write: Option<Task<()>>,
    expiry: Option<(i64, Task<()>)>,
    freeze_read: Option<FreezeRead>,
    freeze_draft: Option<FreezeDraft>,
}

struct FreezeRead {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for FreezeRead {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct FreezeDraft {
    files: Arc<[PlaylistOriginal]>,
    omitted: usize,
    actions: Arc<()>,
}

struct Definition {
    id: i64,
    name: String,
    search_name: String,
}

impl From<SmartPlaylist> for Definition {
    fn from(playlist: SmartPlaylist) -> Self {
        Self {
            id: playlist.id,
            search_name: crate::model::normalized(&playlist.name),
            name: playlist.name,
        }
    }
}

impl SmartPlaylistsUi {
    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.editor.refresh_language(cx);
    }

    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            definitions: Vec::new(),
            matches: RefCell::default(),
            current: None,
            editor: Editor::new(cx),
            issue: None,
            read: None,
            write: None,
            expiry: None,
            freeze_read: None,
            freeze_draft: None,
        }
    }

    fn matching(&self, query: &str) -> Rc<[usize]> {
        if let Some((previous, indices)) = self.matches.borrow().as_ref()
            && previous == query
        {
            return indices.clone();
        }
        let needle = crate::model::normalized(query);
        let indices: Rc<[usize]> = self
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, row)| row.search_name.contains(&needle))
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
            .into();
        self.matches
            .replace(Some((query.to_owned(), indices.clone())));
        indices
    }
}

enum Read {
    Definitions(Vec<Definition>),
    Current(i64, Option<SmartPlaylist>),
}

enum Mutation {
    Saved(SmartPlaylist),
    Deleted(i64),
}

impl MainView {
    pub(in crate::ui) fn smart_playlist(&self) -> Option<&SmartPlaylist> {
        let Route::SmartPlaylist(id) = self.workspace.routes.current() else {
            return None;
        };
        self.smart_playlists
            .current
            .as_ref()
            .filter(|playlist| playlist.id == *id)
    }

    pub(in crate::ui) fn open_smart_playlist_route(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.smart_playlists;
        ui.read = None;
        ui.expiry = None;
        ui.current = None;
        ui.issue = None;
        ui.editor.reset();
        ui.freeze_read = None;
        ui.freeze_draft = None;
        let id = match self.workspace.routes.current() {
            Route::SmartPlaylist(id) => Some(*id),
            Route::Library(LibraryTab::Playlists) => None,
            _ => return,
        };
        let selection = self.workspace.routes.selection().0;
        self.smart_playlists.read = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    match id {
                        Some(id) => Ok(Read::Current(id, store.smart_playlist(id)?)),
                        None => store.smart_playlists().map(|rows| {
                            Read::Definitions(rows.into_iter().map(Definition::from).collect())
                        }),
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if selection != view.workspace.routes.selection().0 {
                    return;
                }
                view.smart_playlists.read = None;
                match result {
                    Ok(Read::Definitions(definitions)) => {
                        view.smart_playlists.definitions = definitions;
                        view.smart_playlists.matches.get_mut().take();
                    }
                    Ok(Read::Current(_, Some(playlist))) => {
                        view.smart_playlists.current = Some(playlist);
                        view.open_smart_collection(cx);
                    }
                    Ok(Read::Current(id, None)) => {
                        view.workspace.routes.remove_smart(id);
                        view.show_current_route(cx);
                    }
                    Err(error) => view.smart_playlists.issue = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn smart_playlist_saving(&self) -> bool {
        self.smart_playlists.write.is_some()
    }

    pub(in crate::ui) fn smart_history_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .smart_playlist()
            .is_some_and(|playlist| playlist.rules.history != SmartHistory::Any)
        {
            self.rebuild_smart_collection(cx);
        }
    }

    pub(in crate::ui) fn schedule_smart_expiry(
        &mut self,
        expiry: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.smart_playlists.expiry.as_ref().map(|(time, _)| *time) == expiry {
            return;
        }
        let selection = self.workspace.routes.selection().0;
        self.smart_playlists.expiry = expiry.and_then(|time| {
            let deadline = UNIX_EPOCH.checked_add(Duration::from_secs(time.max(0) as u64))?;
            let delay = deadline
                .duration_since(SystemTime::now())
                .unwrap_or_default();
            Some((
                time,
                cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = view.update(cx, |view, cx| {
                        if selection == view.workspace.routes.selection().0 {
                            view.smart_playlists.expiry = None;
                            view.rebuild_smart_collection(cx);
                        }
                    });
                }),
            ))
        });
    }

    fn prepare_smart_freeze(&mut self, cx: &mut Context<Self>) {
        let Some(generation) = self.smart_freeze_snapshot().cloned() else {
            self.smart_playlists.issue = Some(tr!("smart-playlist.freeze-view-changed").into());
            return;
        };
        let Some(actions) = self.library_action_token() else {
            return;
        };
        let selection = self.workspace.routes.selection().0;
        let total = generation.total;
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            let result = crate::runtime::disk()
                .spawn(move || generation.freezable_smart_files(&Store::open_default()?, &check))
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.workspace.routes.selection().0 != selection
                    || !view
                        .smart_playlists
                        .freeze_read
                        .as_ref()
                        .is_some_and(|job| Arc::ptr_eq(&job.cancelled, &token))
                {
                    return;
                }
                view.smart_playlists.freeze_read = None;
                if view.smart_freeze_snapshot().is_none()
                    || !view.accepts_library_action(Some(&actions))
                {
                    view.smart_playlists.issue =
                        Some(tr!("smart-playlist.freeze-view-changed").into());
                } else {
                    match result {
                        Ok(files) => {
                            view.smart_playlists.freeze_draft = Some(FreezeDraft {
                                omitted: total.saturating_sub(files.len()),
                                files: files.into(),
                                actions,
                            })
                        }
                        Err(error) => view.smart_playlists.issue = Some(error.to_string()),
                    }
                }
                cx.notify();
            });
        });
        self.smart_playlists.freeze_read = Some(FreezeRead {
            cancelled,
            _task: task,
        });
    }

    fn write_smart_freeze(&mut self, name: String, window: &Window, cx: &mut Context<Self>) {
        let Some(draft) = self.smart_playlists.freeze_draft.as_ref() else {
            return;
        };
        if self.smart_freeze_snapshot().is_none()
            || !self.accepts_library_action(Some(&draft.actions))
        {
            self.smart_playlists.freeze_draft = None;
            self.smart_playlists.issue = Some(tr!("smart-playlist.freeze-view-changed").into());
            cx.notify();
            return;
        }
        if draft.files.is_empty() || self.playlist.is_saving() {
            return;
        }
        let files = draft.files.clone();
        let selection = self.workspace.routes.selection().0;
        self.smart_playlists.issue = None;
        self.smart_playlists.write = Some(cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::disk()
                .spawn(move || {
                    let name = crate::storage::playlist_name(&name)?.to_owned();
                    let id = Store::open_default()?.freeze_local_playlist(
                        &name,
                        &files,
                        &AtomicBool::new(false),
                    )?;
                    Ok::<_, StoreError>((id, name))
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.smart_playlists.write = None;
                if view.workspace.routes.selection().0 == selection {
                    match result {
                        Ok((id, name)) => {
                            view.close_smart_editor(window, cx);
                            view.navigate(Route::Playlist(Target::local(id, name)), window, cx);
                        }
                        Err(error) => view.smart_playlists.issue = Some(error.to_string()),
                    }
                } else if result.is_ok()
                    && view.workspace.routes.current().page() == LibraryTab::Playlists.page()
                {
                    view.refresh_local_playlists(cx);
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn mutate_smart_playlist(
        &mut self,
        edit: Edit,
        name: String,
        rules: SmartPlaylistRules,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.workspace.routes.selection().0;
        let original = self.smart_playlists.editor.original.clone();
        self.smart_playlists.issue = None;
        self.smart_playlists.write = Some(cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    match edit {
                        Edit::Create => store
                            .create_smart_playlist(&name, &rules)
                            .map(Mutation::Saved),
                        Edit::Update(id) => store
                            .update_smart_playlist(
                                original.as_ref().ok_or(StoreError::InvalidData)?,
                                &name,
                                &rules,
                            )
                            .map(|value| value.map_or(Mutation::Deleted(id), Mutation::Saved)),
                        Edit::Delete(id) => store
                            .delete_smart_playlist(
                                original.as_ref().ok_or(StoreError::InvalidData)?,
                            )
                            .map(|_| Mutation::Deleted(id)),
                        Edit::Freeze => Err(StoreError::InvalidData),
                    }
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.smart_playlists.write = None;
                view.finish_smart_mutation(edit, selection, result, window, cx);
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn finish_smart_mutation(
        &mut self,
        edit: Edit,
        selection: u64,
        result: Result<Mutation, StoreError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still_here = selection == self.workspace.routes.selection().0;
        match result {
            Ok(Mutation::Saved(playlist)) => {
                let id = playlist.id;
                self.smart_playlists
                    .definitions
                    .retain(|entry| entry.id != id);
                self.smart_playlists.definitions.push(Definition {
                    id,
                    search_name: crate::model::normalized(&playlist.name),
                    name: playlist.name.clone(),
                });
                self.smart_playlists.matches.get_mut().take();
                self.smart_playlists
                    .definitions
                    .sort_by_key(|entry| std::cmp::Reverse(entry.id));
                if still_here {
                    self.close_smart_editor(window, cx);
                }
                if still_here && edit == Edit::Create {
                    self.navigate(Route::SmartPlaylist(id), window, cx);
                } else if self.workspace.routes.current() == &Route::SmartPlaylist(id) {
                    if self.smart_playlists.read.is_some() {
                        self.open_smart_playlist_route(cx);
                    } else {
                        let rules_changed = self
                            .smart_playlist()
                            .is_none_or(|current| current.rules != playlist.rules);
                        self.smart_playlists.current = Some(playlist);
                        if rules_changed {
                            self.reset_smart_collection(cx);
                        }
                    }
                } else if self.workspace.routes.current() == &Route::Library(LibraryTab::Playlists)
                    && self.smart_playlists.read.is_some()
                {
                    self.open_smart_playlist_route(cx);
                }
            }
            Ok(Mutation::Deleted(id)) => {
                self.smart_playlists
                    .definitions
                    .retain(|entry| entry.id != id);
                self.smart_playlists.matches.get_mut().take();
                let current_deleted = self.workspace.routes.current() == &Route::SmartPlaylist(id);
                self.workspace.routes.remove_smart(id);
                if current_deleted {
                    self.show_current_route(cx);
                } else if self.workspace.routes.current() == &Route::Library(LibraryTab::Playlists)
                    && self.smart_playlists.read.is_some()
                {
                    self.open_smart_playlist_route(cx);
                }
            }
            Err(error) if still_here => self.smart_playlists.issue = Some(error.to_string()),
            Err(_) => {}
        }
    }

    pub(in crate::ui) fn smart_playlist_commands(&self, cx: &Context<Self>) -> Div {
        div().child(
            ControlVariant::TextAction
                .text_button(
                    Button::new("smart-playlist-create", tr!("smart-playlist.title"))
                        .accessible_name(tr!("smart-playlist.create"))
                        .variant(Variant::Subtle)
                        .size(Size::Xs)
                        .tab_order(27)
                        .track_focus(&self.smart_playlists.editor.create_focus)
                        .disabled(self.smart_playlist_saving()),
                    self.glass_controls(cx),
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.start_smart_editor(Edit::Create, window, cx);
                })),
        )
    }

    pub(in crate::ui) fn smart_playlist_count(&self, query: &str) -> usize {
        self.smart_playlists.matching(query).len()
    }

    pub(in crate::ui) fn smart_playlist_definitions(
        &self,
        query: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let visible = self.smart_playlists.matching(query);
        let entries = visible
            .iter()
            .map(|&index| &self.smart_playlists.definitions[index]);
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .children(self.smart_editor(window, cx))
            .children(self.smart_definition_issue(cx))
            .when(!visible.is_empty(), |section| {
                section
                    .child(
                        heading("smart-playlists-heading", tr!("smart-playlist.heading"))
                            .text_size(px(16.)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(entries.map(|playlist| {
                                let id = playlist.id;
                                ControlVariant::SecondaryButton
                                    .dialog_button(
                                        Button::new(
                                            format!("smart-playlist-open-{id}"),
                                            playlist.name.clone(),
                                        )
                                        .size(Size::Xs)
                                        .tab_order(29),
                                        self.glass_controls(cx),
                                    )
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.navigate(Route::SmartPlaylist(id), window, cx);
                                    }))
                            })),
                    )
            })
    }

    pub(in crate::ui) fn smart_playlist_detail(
        &self,
        count_label: String,
        selection: Option<Div>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let playlist = self.smart_playlist();
        let name = playlist.map_or(tr!("smart-playlist.title"), |playlist| {
            playlist.name.as_str()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(heading("smart-playlist-title", name.to_owned()).text_size(px(24.)))
                    .when(playlist.is_some(), |title| {
                        title.child(status("smart-playlist-count", count_label))
                    }),
            )
            .when_some(playlist, |header, playlist| {
                header.child(
                    div()
                        .h(px(size::SM))
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(
                            selection.unwrap_or_else(|| self.smart_detail_actions(playlist, cx)),
                        ),
                )
            })
            .when(self.smart_playlists.read.is_some(), |header| {
                header.child(status("smart-playlist-loading", tr!("playlist.loading")))
            })
            .children(self.smart_editor(window, cx))
            .children(self.smart_definition_issue(cx))
    }

    fn smart_definition_issue(&self, cx: &Context<Self>) -> Option<Div> {
        let error = self.smart_playlists.issue.as_ref()?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(status("smart-playlist-error", error.clone()))
                .when(self.smart_playlists.editor.edit.is_none(), |row| {
                    row.child(
                        ControlVariant::TextAction
                            .text_button(
                                Button::new("smart-playlist-retry", tr!("action.retry"))
                                    .size(Size::Xs)
                                    .tab_order(28),
                                self.glass_controls(cx),
                            )
                            .on_click(
                                cx.listener(|view, _, _, cx| view.open_smart_playlist_route(cx)),
                            ),
                    )
                }),
        )
    }
}
