#[cfg(all(feature = "capture", windows))]
mod capture;

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Weak, atomic::AtomicBool},
};

use gpui::{
    AccessibleAction, Context, Div, Entity, FocusHandle, PathPromptOptions, Role, Subscription,
    Task, Window, accesskit, div, prelude::*, px,
};
use guise::{Button, Size, TextArea, TextInput};

use crate::{
    model::reference::valid_playlist_id,
    music::spotify_playlists::{self, Change, Changed, Preview, Written},
    playlist::PlaylistKey,
    providers::ProviderId,
    tr, trf,
    ui::{
        design_system::controls::ControlVariant,
        workspace::{Page, Route},
    },
};

use super::{
    MainView, OpenPlaylist, Request, Sort, Target, labels::status_label, snapshot::Snapshot,
};

const PROVIDER: ProviderId = ProviderId::Spotify;
const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_COVER_BYTES: u64 = 20 * 1024 * 1024;

pub(super) struct Edits {
    title: Entity<TextInput>,
    description: Entity<TextArea>,
    _description_observer: Subscription,
    cancel_focus: FocusHandle,
    connection: Arc<()>,
    draft: Option<Draft>,
    write: Option<Task<()>>,
}

struct Draft {
    generation: Arc<()>,
    route: u64,
    profile: String,
    key: Option<PlaylistKey>,
    order: Option<Weak<Snapshot>>,
    action: Action,
    return_focus: Option<FocusHandle>,
    preview: Option<Preview>,
    cover: Option<PathBuf>,
    request: Option<Request>,
    picker: Option<Task<()>>,
    problem: Option<String>,
}

struct WriteContext {
    generation: Arc<()>,
    connection: Arc<()>,
    profile: String,
    key: Option<PlaylistKey>,
}

enum Submission {
    Change(Change),
    Cover(PathBuf),
}

#[derive(Clone)]
pub(super) enum Action {
    Create,
    Metadata,
    Visibility,
    Delete,
    Remove(Vec<usize>),
    Move { from: usize, to: usize },
    Cover,
}

#[derive(Clone)]
pub(super) struct EditCommand {
    key: PlaylistKey,
    snapshot: Weak<Snapshot>,
    action: Action,
}

impl Action {
    fn edits_order(&self) -> bool {
        matches!(self, Self::Remove(_) | Self::Move { .. })
    }

    pub(super) fn destructive(&self) -> bool {
        matches!(self, Self::Delete | Self::Remove(_))
    }
}

impl EditCommand {
    pub(super) fn destructive(&self) -> bool {
        self.action.destructive()
    }

    pub(super) fn id(&self) -> &'static str {
        match self.action {
            Action::Create => "spotify-playlist-create",
            Action::Metadata => "spotify-playlist-edit-details",
            Action::Visibility => "spotify-playlist-visibility",
            Action::Delete => "spotify-playlist-delete",
            Action::Remove(_) => "spotify-playlist-remove-track",
            Action::Move { from, to } if to < from => "spotify-playlist-move-up",
            Action::Move { .. } => "spotify-playlist-move-down",
            Action::Cover => "spotify-playlist-cover",
        }
    }
}

fn playlist_id(key: &PlaylistKey) -> Option<&str> {
    match key {
        PlaylistKey::Source {
            provider: PROVIDER,
            id,
            ..
        } if valid_playlist_id(PROVIDER, id) => Some(id),
        _ => None,
    }
}

impl Edits {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        let description = cx.new(|cx| {
            TextArea::new(cx)
                .rows(2)
                .max_rows(2)
                .placeholder(tr!("playlist.spotify.description"))
        });
        let description_observer = cx.observe(&description, |_, _, cx| cx.notify());
        Self {
            title: cx.new(|cx| {
                TextInput::new(cx)
                    .id("spotify-playlist-name")
                    .placeholder(tr!("playlist.name"))
                    .label(tr!("playlist.name"))
                    .accessible_name(tr!("playlist.name"))
                    .tab_order(26)
            }),
            description,
            _description_observer: description_observer,
            cancel_focus: cx.focus_handle().tab_index(29).tab_stop(true),
            connection: Arc::new(()),
            draft: None,
            write: None,
        }
    }

    pub(super) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.title.update(cx, |field, cx| {
            let title = tr!("playlist.name");
            field.set_labels(title, title, title, cx);
            field.set_label(title, cx);
        });
        self.description.update(cx, |field, cx| {
            field.set_placeholder(tr!("playlist.spotify.description"), cx);
        });
    }

    pub(super) fn writing(&self) -> bool {
        self.write.is_some()
    }

    pub(super) fn clear(&mut self) {
        self.draft = None;
    }

    pub(super) fn forget_account(&mut self) {
        self.clear();
        self.connection = Arc::new(());
    }
}

impl MainView {
    pub(in crate::ui) fn spotify_playlist_create_button(
        &self,
        cx: &Context<Self>,
    ) -> Option<Button> {
        self.connected_provider_profile(PROVIDER)?;
        Some(
            ControlVariant::DialogAction
                .dialog_button(
                    Button::new("spotify-playlist-create", tr!("playlist.spotify.create")),
                    self.glass_controls(cx),
                )
                .size(Size::Xs)
                .tab_order(26)
                .disabled(!self.spotify_editor_available())
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.music_page() == Page::Playlists {
                        view.begin_spotify_editor(None, None, Action::Create, window, cx);
                    }
                })),
        )
    }

    fn spotify_editor_available(&self) -> bool {
        !self.playlist.spotify.writing()
            && !self.playlist.local_busy
            && !self.is_settings_login()
            && !self.disconnecting()
            && self.shutdown_window.is_none()
    }

    pub(super) fn spotify_owned_playlist(&self) -> Option<&OpenPlaylist> {
        if !self.spotify_editor_available() || self.music_page() != Page::Playlist {
            return None;
        }
        let open = self.playlist.open.as_ref()?;
        playlist_id(&open.target.key)?;
        let (_, profile) = open.target.key.connected_source()?;
        let active = self.connected_provider_profile(PROVIDER)?;
        (profile == Some(active) && open.playlist()?.owner.as_ref()?.name() == active)
            .then_some(open)
    }

    pub(super) fn spotify_edit_command(&self, action: Action) -> Option<EditCommand> {
        let open = self.spotify_owned_playlist()?;
        let snapshot = if action.edits_order() {
            open.complete_snapshot()?
        } else {
            open.snapshot()?
        };
        let total = snapshot.playlist.tracks.len();
        match &action {
            Action::Create => return None,
            Action::Remove(rows) if rows.is_empty() || rows.iter().any(|row| *row >= total) => {
                return None;
            }
            Action::Move { from, to }
                if self.playlist.sort != Sort::Playlist
                    || self.playlist.is_filtered()
                    || from == to
                    || *from >= total
                    || *to >= total =>
            {
                return None;
            }
            _ => {}
        }
        Some(EditCommand {
            key: open.target.key.clone(),
            snapshot: Arc::downgrade(snapshot),
            action,
        })
    }

    pub(super) fn open_spotify_editor(
        &mut self,
        command: EditCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.spotify_edit_command(command.action.clone()) else {
            return;
        };
        if current.key != command.key || !current.snapshot.ptr_eq(&command.snapshot) {
            return;
        }
        let order = command.action.edits_order().then_some(command.snapshot);
        self.begin_spotify_editor(Some(command.key), order, command.action, window, cx);
    }

    fn begin_spotify_editor(
        &mut self,
        key: Option<PlaylistKey>,
        order: Option<Weak<Snapshot>>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.spotify_editor_available() {
            return;
        }
        let Some(profile) = self.connected_provider_profile(PROVIDER).map(str::to_owned) else {
            return;
        };
        let id = key.as_ref().and_then(playlist_id).map(str::to_owned);
        let displayed = order.as_ref().and_then(Weak::upgrade);
        self.dismiss_local_editor(window, cx);
        self.dismiss_spotify_editor(window, cx);
        self.playlist.notice = None;
        let generation = Arc::new(());
        let work_generation = generation.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let work_cancelled = cancelled.clone();
        let expected = profile.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    spotify_playlists::preview(
                        &expected,
                        id.as_deref(),
                        displayed.as_ref().map(|snapshot| &snapshot.playlist),
                        &work_cancelled,
                    )
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.finish_spotify_preview(&work_generation, result, window, cx);
            });
        });
        self.playlist.spotify.draft = Some(Draft {
            generation,
            route: self.workspace.routes.selection().0,
            profile,
            key,
            order,
            action,
            return_focus: window.focused(cx),
            preview: None,
            cover: None,
            request: Some(Request {
                cancelled,
                _task: task,
            }),
            picker: None,
            problem: None,
        });
        window.focus(&self.playlist.spotify.cancel_focus, cx);
        cx.notify();
    }

    fn current_spotify_draft(&self, generation: &Arc<()>) -> bool {
        self.playlist.spotify.draft.as_ref().is_some_and(|draft| {
            Arc::ptr_eq(generation, &draft.generation)
                && draft.route == self.workspace.routes.selection().0
                && self.connected_provider_profile(PROVIDER) == Some(draft.profile.as_str())
        })
    }

    fn finish_spotify_preview(
        &mut self,
        generation: &Arc<()>,
        result: Result<Preview, spotify_playlists::Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_spotify_draft(generation) {
            return;
        }
        let ui = &mut self.playlist.spotify;
        let Some(draft) = ui.draft.as_mut() else {
            return;
        };
        draft.request = None;
        match result {
            Ok(preview) => {
                if matches!(draft.action, Action::Create | Action::Metadata) {
                    let playlist = preview.playlist.as_ref();
                    ui.title.update(cx, |field, cx| {
                        field.set_text(playlist.map_or("", |playlist| playlist.title.as_str()), cx);
                        if window.focused(cx) == Some(ui.cancel_focus.clone()) {
                            field.focus(window, cx);
                        }
                    });
                    ui.description.update(cx, |field, cx| {
                        field.set_text(
                            playlist
                                .and_then(|playlist| playlist.description.as_deref())
                                .unwrap_or_default(),
                            cx,
                        );
                    });
                }
                draft.preview = Some(preview);
            }
            Err(error) => {
                let changed = matches!(error, spotify_playlists::Error::ChangedOrder);
                draft.problem = Some(error.to_string());
                if changed {
                    self.refresh_playlist(cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn dismiss_spotify_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ui = &mut self.playlist.spotify;
        if ui.writing() {
            return false;
        }
        let Some(draft) = ui.draft.take() else {
            return false;
        };
        if let Some(focus) = &draft.return_focus {
            window.focus(focus, cx);
        }
        cx.notify();
        true
    }

    fn choose_spotify_cover(
        &mut self,
        generation: Arc<()>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_spotify_draft(&generation) || !self.spotify_editor_available() {
            return;
        }
        let Some(draft) = self
            .playlist
            .spotify
            .draft
            .as_mut()
            .filter(|draft| draft.picker.is_none())
        else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("playlist.spotify.choose-cover").into()),
        });
        draft.picker = Some(cx.spawn_in(window, async move |view, cx| {
            let result = paths.await;
            let _ = view.update_in(cx, |view, _, cx| {
                if !view.current_spotify_draft(&generation) {
                    return;
                }
                if let Some(draft) = &mut view.playlist.spotify.draft {
                    draft.picker = None;
                    match result {
                        Ok(Ok(Some(files))) => {
                            draft.cover = files.into_iter().next();
                            draft.problem = None;
                        }
                        Ok(Err(error)) => {
                            draft.problem = Some(trf!("playlist.import.dialog-error", error))
                        }
                        _ => {}
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn submit_spotify_change(
        &mut self,
        generation: Arc<()>,
        publish: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current_spotify_draft(&generation) || !self.spotify_editor_available() {
            return;
        }
        let ui = &mut self.playlist.spotify;
        let Some(draft) = ui.draft.as_mut() else {
            return;
        };
        let Some(preview) = &draft.preview else {
            return;
        };
        if let Some(order) = &draft.order
            && !self
                .playlist
                .open
                .as_ref()
                .and_then(OpenPlaylist::complete_snapshot)
                .is_some_and(|current| order.ptr_eq(&Arc::downgrade(current)))
        {
            draft.preview = None;
            draft.problem = Some(tr!("playlist.spotify.changed-order").into());
            cx.notify();
            return;
        }
        let submission = match &draft.action {
            Action::Create | Action::Metadata => {
                let title = ui.title.read(cx).text().trim().to_owned();
                let description = ui.description.read(cx).text();
                if title.is_empty() || description.chars().count() > MAX_DESCRIPTION_CHARS {
                    draft.problem = Some(if title.is_empty() {
                        tr!("playlist.spotify.name-required").into()
                    } else {
                        trf!(
                            "playlist.spotify.description-limit",
                            limit = MAX_DESCRIPTION_CHARS
                        )
                    });
                    cx.notify();
                    return;
                }
                if let Some(playlist) = &preview.playlist {
                    let title = (playlist.title != title).then_some(title);
                    let description = (playlist.description.as_deref().unwrap_or_default()
                        != description)
                        .then_some(description);
                    if title.is_none() && description.is_none() {
                        draft.problem = None;
                        cx.notify();
                        return;
                    }
                    Submission::Change(Change::Update { title, description })
                } else {
                    Submission::Change(Change::Create { title, description })
                }
            }
            Action::Visibility => {
                if preview
                    .playlist
                    .as_ref()
                    .and_then(|list| list.private)
                    .is_none()
                {
                    return;
                }
                Submission::Change(Change::Visibility(publish))
            }
            Action::Delete => Submission::Change(Change::Delete),
            Action::Remove(positions) => {
                let Some(revision) = preview.revision.clone() else {
                    return;
                };
                Submission::Change(Change::Remove {
                    revision,
                    positions: positions.clone(),
                })
            }
            Action::Move { from, to } => {
                let Some(revision) = preview.revision.clone() else {
                    return;
                };
                Submission::Change(Change::Move {
                    revision,
                    from: *from,
                    to: *to,
                })
            }
            Action::Cover => {
                let Some(path) = draft.cover.clone().filter(|_| draft.picker.is_none()) else {
                    return;
                };
                Submission::Cover(path)
            }
        };
        let id = draft.key.as_ref().and_then(playlist_id).map(str::to_owned);
        let account = preview.account.clone();
        let context = WriteContext {
            generation,
            connection: ui.connection.clone(),
            profile: draft.profile.clone(),
            key: draft.key.clone(),
        };
        draft.problem = None;
        ui.write = Some(cx.spawn_in(window, async move |view, cx| {
            let change = match submission {
                Submission::Change(change) => Ok(change),
                Submission::Cover(path) => crate::runtime::disk()
                    .spawn(move || read_cover(&path))
                    .await
                    .map(Change::Cover),
            };
            let result = match change {
                Ok(change) => {
                    crate::runtime::network()
                        .spawn(move || {
                            spotify_playlists::write(&account, id.as_deref(), change)
                                .map_err(|error| error.to_string())
                        })
                        .await
                }
                Err(error) => Err(error),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.finish_spotify_write(context, result, window, cx);
            });
        }));
        cx.notify();
    }

    fn finish_spotify_write(
        &mut self,
        context: WriteContext,
        result: Result<Written, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playlist.spotify.write = None;
        let WriteContext {
            generation,
            connection,
            profile,
            key,
        } = context;
        let key = key.as_ref();
        let still_here = self.current_spotify_draft(&generation);
        if still_here {
            self.dismiss_spotify_editor(window, cx);
        }
        if Arc::ptr_eq(&connection, &self.playlist.spotify.connection)
            && self.connected_provider_profile(PROVIDER) == Some(profile.as_str())
        {
            let (result, cache_warning) = match result {
                Ok(Written {
                    changed,
                    cache_warning,
                }) => (Ok(changed), cache_warning),
                Err(error) => (Err(error), None),
            };
            match result {
                Ok(Changed::Created { id, title }) if still_here => {
                    let target = Target {
                        link: Some(format!("https://open.spotify.com/playlist/{id}")),
                        key: PlaylistKey::Source {
                            provider: PROVIDER,
                            profile: Some(profile),
                            id,
                        },
                        name: title,
                        artwork: None,
                    };
                    self.navigate(Route::Playlist(target), window, cx);
                }
                Ok(Changed::Deleted) => {
                    if let Some(key) = key {
                        let viewing_deleted = self
                            .playlist
                            .open
                            .as_ref()
                            .is_some_and(|open| &open.target.key == key);
                        self.playlist.snapshots.forget(key);
                        self.workspace.routes.remove_playlist(key);
                        if viewing_deleted {
                            self.show_current_route(cx);
                        }
                    }
                    if self.music_page() == Page::Playlists {
                        self.refresh_library(cx);
                        self.playlist.notice = Some(tr!("playlist.spotify.deleted").into());
                    }
                }
                Ok(Changed::Updated { title }) => {
                    if let Some(key) = key {
                        if let Some(title) = title {
                            self.workspace.routes.rename_playlist(key, &title);
                            if let Some(open) = self
                                .playlist
                                .open
                                .as_mut()
                                .filter(|open| &open.target.key == key)
                            {
                                open.target.name = title;
                            }
                        }
                        self.reload_spotify_playlist(key, cx);
                    }
                    if still_here {
                        self.playlist.notice = Some(tr!("playlist.spotify.saved").into());
                    }
                }
                Ok(Changed::Created { .. }) => {
                    if self.music_page() == Page::Playlists {
                        self.refresh_library(cx);
                    }
                }
                Err(error) => {
                    if let Some(key) = key {
                        self.reload_spotify_playlist(key, cx);
                    } else if self.music_page() == Page::Playlists {
                        self.refresh_library(cx);
                    }
                    if still_here {
                        self.playlist.notice = Some(trf!("playlist.spotify.write-failed", error));
                    }
                }
            }
            if let Some(warning) = cache_warning
                && (still_here || self.music_page() == Page::Playlists)
            {
                self.playlist.notice = Some(warning);
            }
        }
        self.finish_shutdown(cx);
        cx.notify();
    }

    fn reload_spotify_playlist(&mut self, key: &PlaylistKey, cx: &mut Context<Self>) {
        self.playlist.snapshots.forget(key);
        if let Some(open) = &mut self.playlist.open
            && &open.target.key == key
        {
            open.request = None;
            self.playlist.selection.clear();
            self.refresh_playlist(cx);
        }
        if self.music_page() == Page::Playlists {
            self.refresh_library(cx);
        }
    }

    pub(in crate::ui) fn spotify_playlist_editor(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let ui = &self.playlist.spotify;
        let draft = ui.draft.as_ref()?;
        if !self.current_spotify_draft(&draft.generation) {
            return None;
        }
        if ui.writing() {
            return Some(div().child(status_label(
                "spotify-playlist-saving",
                tr!("playlist.saving-short"),
            )));
        }
        let short = window.viewport_size().height < px(560.);
        let button_size = if short { Size::Xs } else { Size::Sm };
        let mut panel = div()
            .w_full()
            .max_w(px(720.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(6.));
        let mut controls = div().flex().flex_wrap().items_center().gap(px(8.));
        let mut footer = None;
        if let Some(preview) = &draft.preview {
            let playlist = preview.playlist.as_ref();
            let name = playlist.map_or("", |playlist| playlist.title.as_str());
            let (prompt, confirm) = match &draft.action {
                Action::Create => (
                    Some(tr!("playlist.spotify.private-by-default").into()),
                    Some(tr!("playlist.create-button")),
                ),
                Action::Metadata => (None, Some(tr!("playlist.spotify.save"))),
                Action::Visibility => match playlist.and_then(|playlist| playlist.private) {
                    Some(true) => (
                        Some(trf!("playlist.spotify.hidden", name)),
                        Some(tr!("playlist.spotify.hide")),
                    ),
                    Some(false) => (
                        Some(trf!("playlist.spotify.shown", name)),
                        Some(tr!("playlist.spotify.hide")),
                    ),
                    None => (
                        Some(tr!("playlist.spotify.visibility-unavailable").into()),
                        None,
                    ),
                },
                Action::Delete => (
                    Some(trf!("playlist.spotify.delete-question", name)),
                    Some(tr!("playlist.spotify.delete")),
                ),
                Action::Remove(rows) => (
                    Some(trf!(
                        "playlist.spotify.remove-question",
                        count = rows.len(),
                        name
                    )),
                    Some(tr!("playlist.remove-track")),
                ),
                Action::Move { from, to } => (
                    Some(trf!(
                        "playlist.spotify.move-question",
                        from = from + 1,
                        to = to + 1,
                        name
                    )),
                    Some(tr!("playlist.spotify.move")),
                ),
                Action::Cover => {
                    let cover = draft
                        .cover
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .map(|file| file.to_string_lossy());
                    let generation = draft.generation.clone();
                    controls = controls.child(
                        Button::new(
                            "spotify-playlist-pick-cover",
                            tr!("playlist.spotify.choose-cover"),
                        )
                        .disabled(draft.picker.is_some())
                        .tab_order(27)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.choose_spotify_cover(generation.clone(), window, cx);
                            },
                        )),
                    );
                    (
                        cover.map(|name| name.into_owned()),
                        draft
                            .cover
                            .as_ref()
                            .filter(|_| draft.picker.is_none())
                            .map(|_| tr!("playlist.spotify.save")),
                    )
                }
            };
            if short && matches!(draft.action, Action::Create) {
                footer = prompt;
            } else {
                panel = panel
                    .children(prompt.map(|text| status_label("spotify-playlist-prompt", text)));
            }
            if matches!(draft.action, Action::Create | Action::Metadata) {
                let title = div().min_w_0().flex_1().child(ui.title.clone());
                let area = ui.description.read(cx);
                let focus = area.focus_handle();
                let text = ui.description.clone();
                let description = div()
                    .id("spotify-playlist-description")
                    .accessibility_id("spotify-playlist-description")
                    .role(Role::MultilineTextInput)
                    .tab_index(27)
                    .tab_group()
                    .tab_stop(false)
                    .aria_label(tr!("playlist.spotify.description"))
                    .aria_value(area.text())
                    .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
                        window.focus(&focus, cx);
                    })
                    .on_a11y_action(AccessibleAction::SetValue, move |data, _, cx| {
                        if let Some(accesskit::ActionData::Value(value)) = data {
                            text.update(cx, |field, cx| field.set_text(value, cx));
                        }
                    })
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .child(tr!("playlist.spotify.description")),
                    )
                    .child(ui.description.clone());
                panel = panel.child(
                    div()
                        .w_full()
                        .flex()
                        .gap(px(8.))
                        .when(!short, |fields| fields.flex_col())
                        .child(title)
                        .child(description),
                );
            }
            if confirm.is_some() && matches!(draft.action, Action::Visibility) {
                let generation = draft.generation.clone();
                controls = controls.child(
                    Button::new("spotify-playlist-publish", tr!("playlist.spotify.show"))
                        .size(button_size)
                        .tab_order(27)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.submit_spotify_change(generation.clone(), true, window, cx);
                        })),
                );
            }
            if let Some(confirm) = confirm {
                let glass = self.glass_controls(cx);
                let confirm = Button::new("spotify-playlist-confirm", confirm).size(button_size);
                let confirm = if draft.action.destructive() {
                    ControlVariant::DestructiveButton.text_button(confirm, glass)
                } else {
                    ControlVariant::DialogAction.dialog_button(confirm, glass)
                };
                let generation = draft.generation.clone();
                controls = controls.child(confirm.tab_order(28).on_click(cx.listener(
                    move |view, _, window, cx| {
                        view.submit_spotify_change(generation.clone(), false, window, cx);
                    },
                )));
            }
        } else if draft.request.is_some() {
            panel = panel.child(status_label(
                "spotify-playlist-loading",
                tr!("playlist.loading"),
            ));
        }
        #[cfg(all(feature = "capture", windows))]
        let panel = capture::measure(panel, capture::EDITOR_SPAN);
        #[cfg(all(feature = "capture", windows))]
        let controls = capture::measure(controls, capture::CONTROLS_SPAN);
        Some(
            panel
                .children(
                    draft
                        .problem
                        .as_ref()
                        .map(|error| status_label("spotify-playlist-problem", error.clone())),
                )
                .child(
                    controls
                        .child(
                            Button::new("spotify-playlist-cancel", tr!("playlist.cancel"))
                                .size(button_size)
                                .track_focus(&ui.cancel_focus)
                                .tab_order(29)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.dismiss_spotify_editor(window, cx);
                                })),
                        )
                        .children(
                            footer.map(|text| status_label("spotify-playlist-prompt", text).py_0()),
                        ),
                ),
        )
    }
}

fn read_cover(path: &Path) -> Result<Vec<u8>, String> {
    if !path
        .metadata()
        .map_err(|error| trf!("playlist.spotify.cover-read-failed", error))?
        .is_file()
    {
        return Err(tr!("playlist.spotify.cover-invalid").into());
    }
    let file =
        File::open(path).map_err(|error| trf!("playlist.spotify.cover-read-failed", error))?;
    let mut bytes = Vec::new();
    file.take(MAX_COVER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| trf!("playlist.spotify.cover-read-failed", error))?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_COVER_BYTES {
        return Err(tr!("playlist.spotify.cover-invalid").into());
    }
    Ok(bytes)
}
