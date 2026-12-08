//! The global catalog field in the workspace toolbar.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    Role, Subscription, Task, Window, div, prelude::*, px, relative,
};
use guise::{TextInput, TextInputEvent};

use crate::{
    music::{
        ObjectKind, SearchInput,
        library::{Entry, Scope, search_saved},
    },
    ui::{
        components::{
            Activate, button,
            glass_control::Material,
            overlay::{active_descendant, menu_surface},
            search_input,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{space, text},
        theme::secondary,
    },
};

use super::MainView;
use super::routes::Route;

const HISTORY_LIMIT: usize = 12;
const SUGGESTION_LIMIT: usize = 4;
const PALETTE_DEBOUNCE: Duration = Duration::from_millis(180);
const PALETTE_GROUP_LIMIT: usize = 5;
const PALETTE_KINDS: [ObjectKind; 4] = [
    ObjectKind::Track,
    ObjectKind::Album,
    ObjectKind::Artist,
    ObjectKind::Playlist,
];

pub(in crate::ui) struct SearchBar {
    field: Entity<TextInput>,
    previous_focus: Option<FocusHandle>,
    pub(super) suggestions_focus: FocusHandle,
    history: Vec<String>,
    pub(super) highlighted: Option<usize>,
    hide_suggestions: bool,
    torrserver_input: bool,
    palette: Palette,
    _submit_subscription: Subscription,
}

struct Palette {
    generation: u64,
    groups: [Vec<Arc<Entry>>; 4],
    rows: Vec<Arc<Entry>>,
    highlighted: Option<usize>,
    pending: bool,
    error: Option<String>,
    cancelled: Option<Arc<AtomicBool>>,
    _task: Option<Task<()>>,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            generation: 0,
            groups: std::array::from_fn(|_| Vec::new()),
            rows: Vec::new(),
            highlighted: None,
            pending: false,
            error: None,
            cancelled: None,
            _task: None,
        }
    }
}

impl Palette {
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancelled) = self.cancelled.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.groups = std::array::from_fn(|_| Vec::new());
        self.rows.clear();
        self.highlighted = None;
        self.pending = false;
        self.error = None;
        self._task = None;
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }

    fn rebuild(&mut self) {
        self.rows = self
            .groups
            .iter()
            .flat_map(|entries| entries.iter().take(PALETTE_GROUP_LIMIT).cloned())
            .collect();
        self.highlighted = match self.highlighted {
            Some(index) if index < self.rows.len() => Some(index),
            Some(_) => self.rows.len().checked_sub(1),
            None => None,
        };
    }
}

impl SearchBar {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        let field = cx.new(|cx| {
            search_input::editor("home-search", crate::tr!("search.all-music"), 10, cx)
                .accessible_name(crate::tr!("search.music"))
                .short_placeholder(crate::tr!("navigation.search"))
        });
        let submit_subscription =
            cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
                TextInputEvent::Submit(_) => view.submit_toolbar_search(window, cx),
                TextInputEvent::Change(_) if view.workspace.search.torrserver_input => {}
                TextInputEvent::Change(_) => {
                    let search = &mut view.workspace.search;
                    if !search.history.is_empty() {
                        search.highlighted = None;
                        search.hide_suggestions = false;
                    }
                    search.query_changed(cx);
                    cx.notify();
                }
            });
        Self {
            field,
            previous_focus: None,
            suggestions_focus: cx.focus_handle(),
            history: Vec::new(),
            highlighted: None,
            hide_suggestions: false,
            torrserver_input: false,
            palette: Palette::default(),
            _submit_subscription: submit_subscription,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.field.update(cx, |field, cx| {
            let placeholder = if self.torrserver_input {
                crate::tr!("search.torrserver-stream")
            } else {
                crate::tr!("search.all-music")
            };
            field.set_labels(
                placeholder,
                crate::tr!("search.music"),
                crate::tr!("navigation.search"),
                cx,
            );
        });
    }

    pub(super) fn field(&self) -> Entity<TextInput> {
        self.field.clone()
    }

    pub(in crate::ui) fn text(&self, cx: &App) -> String {
        self.field.read(cx).text()
    }

    fn reset_palette(&mut self) {
        self.palette.reset();
    }

    fn query_changed(&mut self, cx: &mut Context<MainView>) {
        if self.text(cx).trim().is_empty() {
            self.reset_palette();
            cx.notify();
        } else {
            self.refresh_palette(cx);
        }
    }

    fn refresh_palette(&mut self, cx: &mut Context<MainView>) {
        self.reset_palette();
        let generation = self.palette.generation;
        let query = self.text(cx).trim().to_owned();
        if query.is_empty() {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.palette.cancelled = Some(Arc::clone(&cancelled));
        self.palette.pending = true;
        self.palette._task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(PALETTE_DEBOUNCE).await;
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let (tx, rx) = async_channel::unbounded();
            let flag = Arc::clone(&cancelled);
            let worker = cx
                .background_executor()
                .spawn(crate::runtime::network().spawn(move || {
                    for (index, kind) in PALETTE_KINDS.into_iter().enumerate() {
                        if flag.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = search_saved(kind, &query, &flag, |entries| {
                            let entries: Vec<_> = entries
                                .into_iter()
                                .filter(|entry| matches!(&entry.key.0, Scope::Local))
                                .collect();
                            if !entries.is_empty() {
                                let _ = tx.try_send((index, Ok(entries)));
                            }
                        });
                        if let Err(error) = result {
                            let _ = tx.try_send((index, Err(error.to_string())));
                        }
                    }
                }));
            while let Ok((index, result)) = rx.recv().await {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                if view
                    .update(cx, |view, cx| {
                        view.workspace
                            .search
                            .accept_palette(generation, index, result, cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = worker.await;
            if !cancelled.load(Ordering::Relaxed) {
                let _ = view.update(cx, |view, cx| {
                    view.workspace.search.finish_palette(generation, cx)
                });
            }
        }));
        cx.notify();
    }

    fn accept_palette(
        &mut self,
        generation: u64,
        index: usize,
        result: Result<Vec<Arc<Entry>>, String>,
        cx: &mut Context<MainView>,
    ) {
        if !self.palette.is_current(generation) {
            return;
        }
        match result {
            Ok(entries) => {
                for entry in entries {
                    if !self.palette.groups[index]
                        .iter()
                        .any(|current| current.key == entry.key)
                    {
                        self.palette.groups[index].push(entry);
                    }
                }
                self.palette.rebuild();
            }
            Err(error) => self.palette.error = Some(error),
        }
        cx.notify();
    }

    fn finish_palette(&mut self, generation: u64, cx: &mut Context<MainView>) {
        if !self.palette.is_current(generation) {
            return;
        }
        self.palette.pending = false;
        cx.notify();
    }

    fn move_palette_selection(&mut self, forward: bool, cx: &mut Context<MainView>) {
        let count = self.palette.rows.len();
        if count == 0 {
            return;
        }
        self.palette.highlighted = Some(match self.palette.highlighted {
            Some(index) if forward => (index + 1) % count,
            Some(index) => (index + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        });
        cx.notify();
    }

    /// Show the query of the current `Search` route. Other routes keep the
    /// field empty, so typed text never changes the route by itself.
    pub(super) fn show_route(&mut self, route: &Route, cx: &mut Context<MainView>) {
        self.torrserver_input = false;
        let query = match route {
            Route::Search { query, .. } => query.as_str(),
            _ => "",
        };
        self.highlighted = None;
        self.hide_suggestions = !query.is_empty();
        self.reset_palette();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(crate::tr!("search.all-music"), cx);
            if field.text() != query {
                field.set_text(query, cx);
            }
        });
    }

    pub(in crate::ui) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.read(cx).is_focused(window)
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<MainView>) {
        // A repeated Ctrl+K keeps the focus that the first one interrupted.
        if !self.is_focused(window, cx) {
            self.previous_focus = window.focused(cx);
        }
        self.hide_suggestions = false;
        self.field.update(cx, |field, cx| field.focus(window, cx));
        self.query_changed(cx);
        cx.notify();
    }

    pub(super) fn focus_global(&mut self, window: &mut Window, cx: &mut Context<MainView>) {
        if self.torrserver_input {
            self.torrserver_input = false;
            self.field.update(cx, |field, cx| {
                field.set_text("", cx);
                field.set_placeholder(crate::tr!("search.all-music"), cx);
            });
        }
        self.focus(window, cx);
    }

    /// Esc in the field returns the route query and the focus that Ctrl+K
    /// interrupted, or the window root when there was no previous focus.
    pub(in crate::ui) fn dismiss(
        &mut self,
        route_query: &str,
        root: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) {
        self.torrserver_input = false;
        self.highlighted = None;
        self.hide_suggestions = true;
        self.reset_palette();
        self.field.update(cx, |field, cx| {
            field.set_text(route_query, cx);
            field.set_placeholder(crate::tr!("search.all-music"), cx);
        });
        match self.previous_focus.take() {
            Some(previous) => window.focus(&previous, cx),
            None => window.focus(root, cx),
        }
        cx.notify();
    }

    pub(super) fn suggestions<'a>(&'a self, window: &Window, cx: &App) -> Vec<&'a str> {
        if self.torrserver_input
            || self.palette.pending
            || self.palette.error.is_some()
            || !self.palette.rows.is_empty()
            || !(self.is_focused(window, cx) || self.suggestions_focus.contains_focused(window, cx))
        {
            return Vec::new();
        }
        let text = self.text(cx);
        if self.hide_suggestions && !text.trim().is_empty() {
            return Vec::new();
        }
        let prefix = text.trim().to_lowercase();
        self.history
            .iter()
            .filter(|query| {
                let query = query.to_lowercase();
                query != prefix && query.starts_with(&prefix)
            })
            .take(SUGGESTION_LIMIT)
            .map(String::as_str)
            .collect()
    }

    fn record_query(&mut self, cx: &App) {
        let text = self.text(cx);
        if let Some(SearchInput::Text { query, .. }) = SearchInput::new(ObjectKind::Track, &text) {
            let normalized = query.to_lowercase();
            self.history
                .retain(|previous| previous.to_lowercase() != normalized);
            self.history.insert(0, query);
            self.history.truncate(HISTORY_LIMIT);
        }
        self.highlighted = None;
        self.hide_suggestions = true;
        self.reset_palette();
    }
}

impl MainView {
    pub(super) fn begin_torrserver_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.soloist.is_open() || self.is_settings_login() || self.state.home_view().is_none() {
            return;
        }
        self.workspace.search.focus(window, cx);
        self.workspace.search.torrserver_input = true;
        self.workspace.search.hide_suggestions = true;
        self.workspace.search.reset_palette();
        self.workspace.search.field.update(cx, |field, cx| {
            field.set_placeholder(crate::tr!("search.torrserver-stream"), cx);
            field.set_text("http://127.0.0.1:8090/stream?link=&index=1&play", cx);
        });
        cx.notify();
    }

    pub(super) fn submit_toolbar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.search.torrserver_input {
            let value = self.workspace.search.text(cx);
            if let Some(stream) = crate::playback::video::source::TorrServerStream::parse(&value) {
                self.dismiss_global_search(window, cx);
                self.open_torrserver_video(stream, window, cx);
            } else {
                crate::ui::video::open_error(
                    window,
                    cx,
                    crate::tr!("search.torrserver-instruction"),
                );
            }
            return;
        }
        self.workspace.search.record_query(cx);
        self.submit_global_search(window, cx);
        cx.notify();
    }

    pub(super) fn choose_search_suggestion(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.search.field.update(cx, |field, cx| {
            field.set_text(query, cx);
            field.focus(window, cx);
        });
        self.submit_toolbar_search(window, cx);
    }

    fn activate_palette(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.workspace.search.palette.rows.get(index).cloned() else {
            return;
        };
        self.workspace.search.reset_palette();
        self.workspace.search.hide_suggestions = true;
        self.workspace.search.record_query(cx);
        self.activate_library_entry(
            &entry.action,
            &entry.title,
            entry.artwork.as_deref(),
            window,
            cx,
        );
        cx.notify();
    }

    pub(super) fn palette_results(
        &self,
        window: &Window,
        material: Material,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let search = &self.workspace.search;
        let palette = &search.palette;
        if search.torrserver_input
            || (palette.rows.is_empty() && !palette.pending && palette.error.is_none())
        {
            return None;
        }
        let max_height = (window.viewport_size().height - px(120.)).min(px(420.));
        let mut index = 0;
        let mut list = div()
            .id("workspace-search-palette")
            .accessibility_id("workspace-search-palette")
            .role(Role::ListBox)
            .aria_label(crate::tr!("search.categories"))
            .absolute()
            .top(relative(1.))
            .left_0()
            .right_0()
            .mt(px(space::XS))
            .p(px(space::XS))
            .min_w(px(300.))
            .max_h(max_height)
            .overflow_y_scroll()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(1.));
        for (group, kind) in PALETTE_KINDS.into_iter().enumerate() {
            let entries = &palette.groups[group];
            if entries.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .flex_none()
                    .px(px(space::SM))
                    .pt(px(space::XS))
                    .pb(px(2.))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(group_label(kind)),
            );
            for entry in entries.iter().take(PALETTE_GROUP_LIMIT) {
                let current = index;
                index += 1;
                let selected = palette.highlighted == Some(current);
                let entry = Arc::clone(entry);
                let row = button(
                    ("workspace-search-palette-row", current),
                    entry.title.clone(),
                    800 + current as isize,
                )
                .role(Role::ListBoxOption)
                .aria_selected(selected)
                .h(px(36.))
                .gap(px(space::SM))
                .px(px(space::SM))
                .text_size(px(text::METADATA));
                let row = active_descendant(row, selected, &search.suggestions_focus, window);
                list = list.child(
                    ControlVariant::MenuItem
                        .paint(
                            row,
                            material,
                            ControlState {
                                active: selected,
                                ..Default::default()
                            },
                        )
                        .flex_none()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(entry.title.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(220.))
                                .flex_none()
                                .truncate()
                                .text_size(px(text::CAPTION))
                                .text_color(secondary())
                                .child(entry.subtitle.clone()),
                        )
                        .on_activate(cx.listener(move |view, _, window, cx| {
                            if view
                                .workspace
                                .search
                                .palette
                                .rows
                                .get(current)
                                .is_some_and(|row| Arc::ptr_eq(row, &entry))
                            {
                                view.activate_palette(current, window, cx);
                            }
                        })),
                );
            }
        }
        if palette.rows.is_empty() {
            let message = palette
                .error
                .clone()
                .unwrap_or_else(|| crate::tr!("search.palette-searching").to_owned());
            list = list.child(
                div()
                    .flex_none()
                    .px(px(space::SM))
                    .py(px(space::XS))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(message),
            );
        }
        if !palette.rows.is_empty() {
            list = list.child(
                div()
                    .flex_none()
                    .px(px(space::SM))
                    .pt(px(space::XS))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(crate::tr!("search.palette-hint")),
            );
        }
        if let Some(index) = palette.highlighted
            && let Some(row) = palette.rows.get(index)
        {
            let label = crate::trf!(
                "search.palette-selected",
                title = row.title.as_str(),
                index = index + 1,
                total = palette.rows.len()
            );
            list = list.child(
                div()
                    .id("workspace-search-palette-status")
                    .accessibility_id("workspace-search-palette-status")
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .flex_none()
                    .px(px(space::SM))
                    .pt(px(space::XS))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(label),
            );
        }
        let panel = div()
            .id("workspace-search-palette-panel")
            .accessibility_id("workspace-search-palette-panel")
            .role(Role::Group)
            .p(px(space::XS))
            .border_1()
            .rounded(px(12.));
        Some(
            menu_surface(panel, material)
                .shadow_lg()
                .child(list)
                .into_any_element(),
        )
    }

    pub(super) fn on_search_suggestion_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if !self.workspace.search.palette.rows.is_empty() {
            match key {
                "down" => self.workspace.search.move_palette_selection(true, cx),
                "up" => self.workspace.search.move_palette_selection(false, cx),
                "enter" => {
                    let Some(index) = self.workspace.search.palette.highlighted else {
                        return;
                    };
                    self.activate_palette(index, window, cx);
                }
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let search = &mut self.workspace.search;
        let suggestions = search.suggestions(window, cx);
        let count = suggestions.len();
        if count == 0 {
            return;
        }
        let current = search.highlighted.filter(|index| *index < count);
        match key {
            "down" => search.highlighted = Some(current.map_or(0, |index| (index + 1) % count)),
            "up" => {
                search.highlighted =
                    Some(current.map_or(count - 1, |index| (index + count - 1) % count))
            }
            "enter" => {
                let Some(index) = current else {
                    return;
                };
                let query = suggestions[index].to_owned();
                self.choose_search_suggestion(&query, window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

fn group_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Track => crate::tr!("library.tracks"),
        ObjectKind::Album => crate::tr!("search.albums-and-singles"),
        ObjectKind::Artist => crate::tr!("search.artists"),
        ObjectKind::Playlist => crate::tr!("library.playlists"),
        ObjectKind::Station | ObjectKind::Collection => "",
    }
}

#[cfg(all(feature = "capture", windows))]
pub fn seed_local_search_capture(
    profile: &std::path::Path,
    playlist: &str,
    tracks: &[(&str, &str, &str)],
) -> gpui::Result<()> {
    let store = crate::storage::Store::open(profile)?;
    store.use_guest(|| Some(()))?;
    let mut connection = rusqlite::Connection::open(profile.join("mediadeka.sqlite3"))?;
    crate::storage::register_functions(&connection)?;
    let transaction = connection.transaction()?;
    transaction.execute("INSERT INTO local_playlist (name) VALUES (?1)", [playlist])?;
    let id = transaction.last_insert_rowid();
    for (ordinal, (title, artist, album)) in tracks.iter().enumerate() {
        let path = profile
            .join("library")
            .join(format!("{ordinal}.flac"))
            .to_string_lossy()
            .into_owned();
        transaction.execute(
            "INSERT INTO local_playlist_track
                (playlist_id, ordinal, path, title, artist, album, duration, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id,
                ordinal as i64,
                path,
                title,
                artist,
                album,
                214i64,
                "2026-12-07"
            ],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

#[cfg(all(feature = "capture", windows))]
impl MainView {
    pub fn type_search_query_for_capture(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.search.field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.set_text(text, cx);
        });
        self.workspace.search.query_changed(cx);
        cx.notify();
    }

    pub fn search_palette_for_capture(&self, cx: &App) -> serde_json::Value {
        let search = &self.workspace.search;
        let palette = &search.palette;
        serde_json::json!({
            "text": search.text(cx),
            "pending": palette.pending,
            "error": palette.error,
            "highlighted": palette.highlighted,
            "rows": palette
                .rows
                .iter()
                .map(|entry| serde_json::json!({
                    "title": entry.title,
                    "subtitle": entry.subtitle,
                }))
                .collect::<Vec<_>>(),
            "groups": PALETTE_KINDS
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !palette.groups[*index].is_empty())
                .map(|(index, kind)| {
                    serde_json::json!({
                        "label": group_label(kind),
                        "rows": palette.groups[index]
                            .iter()
                            .take(PALETTE_GROUP_LIMIT)
                            .map(|entry| entry.title.clone())
                            .collect::<Vec<_>>(),
                    })
                })
                .collect::<Vec<_>>(),
        })
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::{
        appearance::Appearance,
        state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
        ui::FocusGlobalSearch,
    };
    use gpui::TestAppContext;

    #[cfg(feature = "capture")]
    #[test]
    fn palette_caps_groups_keeps_selection_and_rejects_stale_generations() {
        fn entries(prefix: &str) -> Vec<Arc<Entry>> {
            (0..7)
                .map(|index| {
                    Arc::new(Entry::sample_file_for_capture(
                        crate::playlist::PlaylistTrack {
                            id: format!("{prefix}-{index}"),
                            title: format!("{prefix} {index}"),
                            artist: "Artist".into(),
                            artists: Vec::new(),
                            artist_credits: Vec::new(),
                            album_ref: None,
                            album: None,
                            artwork: None,
                            added: None,
                            duration: None,
                            media: None,
                        },
                    ))
                })
                .collect()
        }

        let mut palette = Palette::default();
        palette.groups[0] = entries("track");
        palette.rebuild();
        assert_eq!(palette.rows.len(), PALETTE_GROUP_LIMIT);
        palette.highlighted = Some(PALETTE_GROUP_LIMIT - 1);
        palette.groups[1] = entries("album");
        palette.rebuild();
        assert_eq!(palette.highlighted, Some(PALETTE_GROUP_LIMIT - 1));
        assert!(palette.is_current(palette.generation));

        let current = palette.generation;
        palette.reset();
        assert!(!palette.is_current(current));
        assert!(palette.rows.is_empty() && palette.highlighted.is_none());
    }

    #[test]
    fn toolbar_enter_and_global_search_shortcut_use_the_correct_mode() {
        const CHILD: &str = "MEDIADEKA_TORRSERVER_TOOLBAR_TEST";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["ui::workspace::search::tests::toolbar_enter_and_global_search_shortcut_use_the_correct_mode", "--exact", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output().unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            cx.bind_keys([gpui::KeyBinding::new("ctrl-k", FocusGlobalSearch, None)]);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut context, |view, window, cx| {
                let startup = view.state.begin(Intent::Startup);
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        content: HomeContent::Loading,
                        accounts: Vec::new(),
                        switch_issue: None,
                    })
                ));
                view.show_video_page(window, cx);
                cx.notify();
            })
            .unwrap();
        context.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &context);
        let button = visual
            .debug_bounds("open-torrserver-video")
            .unwrap()
            .center();
        visual.simulate_click(button, gpui::Modifiers::default());
        window
            .update(&mut context, |view, window, cx| {
                assert!(view.workspace.search.torrserver_input);
                assert!(view.workspace.search.suggestions(window, cx).is_empty());
            })
            .unwrap();
        visual.simulate_keystrokes("ctrl-k");
        window
            .update(&mut context, |view, _, cx| {
                assert!(!view.workspace.search.torrserver_input);
                assert_eq!(view.workspace.search.text(cx), "");
                view.workspace
                    .search
                    .field
                    .update(cx, |field, cx| field.set_text("ordinary search", cx));
            })
            .unwrap();
        visual.simulate_keystrokes("enter");
        window.update(&mut context, |view, _, _| {
            assert!(matches!(view.workspace.routes.current(), Route::Search { query, .. } if query == "ordinary search"));
            assert!(!view.local_video.opening_or_open());
        }).unwrap();
        window
            .update(&mut context, |view, window, cx| {
                view.show_video_page(window, cx);
            })
            .unwrap();
        context.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &context);
        let button = visual
            .debug_bounds("open-torrserver-video")
            .unwrap()
            .center();
        visual.simulate_click(button, gpui::Modifiers::default());
        window.update(&mut context, |view, _, cx| {
            assert!(view.workspace.search.torrserver_input);
            view.workspace.search.field.update(cx, |field, cx| field.set_text("http://127.0.0.1:1/stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play", cx));
        }).unwrap();
        visual.simulate_keystrokes("enter");
        window
            .update(&mut context, |view, _, _| {
                assert!(view.local_video.opening_or_open());
            })
            .unwrap();
    }
}
