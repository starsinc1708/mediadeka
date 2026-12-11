//! The global catalog field in the workspace toolbar.

mod commands;

use commands::{Choice, Row, Run};

use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement, KeyDownEvent,
    Role, ScrollHandle, Subscription, Task, Window, deferred, div, prelude::*, px, relative,
};
use guise::{Icon, TextInput, TextInputEvent};

use crate::{
    music::{
        ObjectKind, SearchInput,
        library::{Entry, EntryAction, Scope, SearchSources, search_saved_in},
    },
    ui::{
        components::{
            Activate, button,
            glass_control::Material,
            overlay::{MenuLayout, TriggerBounds, active_descendant, menu_surface},
            search_input,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{radius, space, text},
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
    pub(super) editor_bounds: TriggerBounds,
    previous_focus: Option<FocusHandle>,
    pub(super) suggestions_focus: FocusHandle,
    history: Vec<HistoryItem>,
    pub(super) highlighted: Option<usize>,
    hide_suggestions: bool,
    torrserver_input: bool,
    palette: Palette,
    _submit_subscription: Subscription,
}

#[derive(Clone, Eq, PartialEq)]
struct HistoryScope {
    session: Option<(crate::providers::ProviderId, String)>,
    sources: SearchSources,
    independent: bool,
}

struct HistoryItem {
    scope: HistoryScope,
    query: String,
}

struct Palette {
    generation: u64,
    query: String,
    scope: Option<HistoryScope>,
    groups: [Vec<Arc<Entry>>; 4],
    rows: Vec<Arc<Entry>>,
    highlighted: Option<usize>,
    selected: Option<Choice>,
    revealed_child: Rc<Cell<Option<usize>>>,
    scroll: ScrollHandle,
    pending: bool,
    error: Option<String>,
    cancelled: Option<Arc<AtomicBool>>,
    _task: Option<Task<()>>,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            generation: 0,
            query: String::new(),
            scope: None,
            groups: std::array::from_fn(|_| Vec::new()),
            rows: Vec::new(),
            highlighted: None,
            selected: None,
            revealed_child: Rc::new(Cell::new(None)),
            scroll: ScrollHandle::new(),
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
        self.query.clear();
        self.scope = None;
        if let Some(cancelled) = self.cancelled.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.groups = std::array::from_fn(|_| Vec::new());
        self.rows.clear();
        self.highlighted = None;
        self.selected = None;
        self.revealed_child = Rc::new(Cell::new(None));
        self.scroll = ScrollHandle::new();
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
        self.highlighted = match &self.selected {
            Some(Choice::Entry(_, key)) => self.rows.iter().position(|entry| &entry.key == key),
            Some(_) => None,
            None => self
                .highlighted
                .and_then(|index| self.rows.len().checked_sub(1).map(|last| index.min(last))),
        };
    }
}

impl SearchBar {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        let field = cx.new(|cx| {
            let (placeholder, name, compact) = Self::field_labels(false);
            search_input::editor("home-search", placeholder, 10, cx)
                .accessible_name(name)
                .short_placeholder(compact)
        });
        let submit_subscription =
            cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
                TextInputEvent::Submit(_) => view.submit_toolbar_search(window, cx),
                TextInputEvent::Change(_) if view.workspace.search.torrserver_input => {}
                TextInputEvent::Change(_) => {
                    let search = &mut view.workspace.search;
                    search.highlighted = None;
                    search.hide_suggestions = false;
                    view.palette_input_changed(cx);
                }
            });
        Self {
            field,
            editor_bounds: TriggerBounds::default(),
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

    fn field_labels(torrserver: bool) -> (&'static str, &'static str, &'static str) {
        if torrserver {
            let address = crate::tr!("search.torrserver-stream");
            (address, address, "TorrServer")
        } else {
            (
                crate::tr!("search.all-music"),
                crate::tr!("search.music"),
                crate::tr!("navigation.search"),
            )
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        let (placeholder, name, compact) = Self::field_labels(self.torrserver_input);
        self.field.update(cx, |field, cx| {
            field.set_labels(placeholder, name, compact, cx)
        });
    }

    fn set_torrserver_input(&mut self, enabled: bool, cx: &mut Context<MainView>) {
        self.torrserver_input = enabled;
        self.refresh_language(cx);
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

    fn query_changed(&mut self, scope: HistoryScope, cx: &mut Context<MainView>) {
        let text = self.text(cx);
        let query = text.trim();
        if self.palette.query == query && self.palette.scope.as_ref() == Some(&scope) {
            return;
        }
        self.refresh_palette(scope, query.to_owned(), cx);
    }

    fn refresh_palette(&mut self, scope: HistoryScope, query: String, cx: &mut Context<MainView>) {
        self.reset_palette();
        let generation = self.palette.generation;
        self.palette.query.clone_from(&query);
        self.palette.scope = Some(scope.clone());
        if query.starts_with('>')
            || crate::model::musicbrainz_query(ObjectKind::Track, &query).is_some()
            || !matches!(
                SearchInput::new(ObjectKind::Track, &query),
                Some(SearchInput::Text { .. })
            )
            || (!scope.sources.includes_local() && !scope.sources.includes_remote())
        {
            cx.notify();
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
            let sources = scope.sources.clone();
            let worker = cx
                .background_executor()
                .spawn(crate::runtime::database().spawn(move || {
                    for (index, kind) in PALETTE_KINDS.into_iter().enumerate() {
                        if flag.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = search_saved_in(kind, &query, &sources, &flag, |entries| {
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
                        if view.history_scope(cx) != scope {
                            view.workspace.search.clear_stale_palette(generation, cx);
                            return;
                        }
                        let result = result.map(|entries: Vec<Arc<Entry>>| {
                            entries
                                .into_iter()
                                .filter(|entry| scope.sources.contains(&entry.key.0))
                                .filter(|entry| match &entry.action {
                                    EntryAction::Track(key, track) => {
                                        crate::ui::playlist::navigation::track_destination(
                                            key, track,
                                        )
                                        .is_some()
                                    }
                                    _ => true,
                                })
                                .collect()
                        });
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
                    if view.history_scope(cx) == scope {
                        view.workspace.search.finish_palette(generation, cx);
                    } else {
                        view.workspace.search.clear_stale_palette(generation, cx);
                    }
                });
            }
        }));
        cx.notify();
    }

    fn clear_stale_palette(&mut self, generation: u64, cx: &mut Context<MainView>) {
        if self.palette.is_current(generation) {
            self.reset_palette();
            cx.notify();
        }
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

    /// Show the query of the current `Search` route. Other routes keep the
    /// field empty, so typed text never changes the route by itself.
    pub(super) fn show_route(&mut self, route: &Route, cx: &mut Context<MainView>) {
        self.previous_focus = None;
        self.set_torrserver_input(false, cx);
        let query = match route {
            Route::Search { query, .. } => query.as_str(),
            _ => "",
        };
        self.highlighted = None;
        self.hide_suggestions = !query.is_empty();
        self.reset_palette();
        self.field.update(cx, |field, cx| {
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
        cx.notify();
    }

    pub(super) fn focus_global(&mut self, window: &mut Window, cx: &mut Context<MainView>) {
        if self.torrserver_input {
            self.set_torrserver_input(false, cx);
            self.field.update(cx, |field, cx| field.set_text("", cx));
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
        let previous = self.previous_focus.take();
        self.close(route_query, cx);
        window.focus(previous.as_ref().unwrap_or(root), cx);
    }

    fn close(&mut self, route_query: &str, cx: &mut Context<MainView>) {
        self.previous_focus = None;
        self.set_torrserver_input(false, cx);
        self.highlighted = None;
        self.hide_suggestions = true;
        self.reset_palette();
        self.field.update(cx, |field, cx| {
            if field.text() != route_query {
                field.set_text(route_query, cx);
            }
        });
        cx.notify();
    }

    fn palette_visible(&self, window: &Window, cx: &App) -> bool {
        !self.torrserver_input
            && !self.hide_suggestions
            && (self.is_focused(window, cx) || self.suggestions_focus.contains_focused(window, cx))
    }

    fn suggestions<'a>(&'a self, window: &Window, cx: &App) -> Vec<&'a HistoryItem> {
        if self.torrserver_input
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
                let query = query.query.to_lowercase();
                query != prefix && query.starts_with(&prefix)
            })
            .collect()
    }

    fn record_query(&mut self, scope: HistoryScope, cx: &App) {
        let text = self.text(cx);
        if let Some(SearchInput::Text { query, .. }) = SearchInput::new(ObjectKind::Track, &text) {
            let normalized = query.to_lowercase();
            self.history.retain(|previous| {
                previous.scope != scope || previous.query.to_lowercase() != normalized
            });
            self.history.insert(0, HistoryItem { scope, query });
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
        let search = &mut self.workspace.search;
        search.set_torrserver_input(true, cx);
        search.focus(window, cx);
        search.hide_suggestions = true;
        search.reset_palette();
        search.field.update(cx, |field, cx| {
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
            } else if let Some(server) = crate::providers::torrserver::Server::parse(&value) {
                self.dismiss_global_search(window, cx);
                self.browse_torrserver(server, window, cx);
            } else {
                crate::ui::video::open_error(
                    window,
                    cx,
                    crate::tr!("search.torrserver-instruction"),
                );
            }
            return;
        }
        if self.workspace.search.text(cx).trim_start().starts_with('>') {
            return;
        }
        self.record_palette_query(cx);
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

    fn history_scope(&self, cx: &App) -> HistoryScope {
        HistoryScope {
            session: self.catalog_search_session(),
            sources: self.catalog_search_origin(cx),
            independent: self.independent_search_scope(cx),
        }
    }

    pub(in crate::ui) fn palette_input_changed(&mut self, cx: &mut Context<Self>) {
        let scope = self.history_scope(cx);
        self.workspace.search.query_changed(scope, cx);
    }

    pub(in crate::ui) fn retarget_search_palette(&mut self, cx: &mut Context<Self>) {
        let search = &self.workspace.search;
        let text = search.text(cx);
        let query = text.trim();
        if !search.torrserver_input && !search.hide_suggestions && !query.is_empty() {
            let scope = self.history_scope(cx);
            self.workspace
                .search
                .refresh_palette(scope, query.to_owned(), cx);
        } else {
            self.workspace.search.reset_palette();
            cx.notify();
        }
    }

    fn record_palette_query(&mut self, cx: &mut Context<Self>) {
        let scope = self.history_scope(cx);
        self.workspace.search.record_query(scope, cx);
    }

    fn palette_rows(&self, window: &Window, cx: &Context<Self>) -> Vec<Row> {
        let search = &self.workspace.search;
        let input = search.text(cx);
        let input = input.trim();
        let scope = self.history_scope(cx);
        let mut rows = Vec::new();
        if !input.starts_with('>') {
            let scoped_results =
                search.palette.query == input && search.palette.scope.as_ref() == Some(&scope);
            for (group, kind) in PALETTE_KINDS
                .into_iter()
                .enumerate()
                .filter(|_| scoped_results)
            {
                for entry in search.palette.groups[group]
                    .iter()
                    .filter(|entry| scope.sources.contains(&entry.key.0))
                    .take(PALETTE_GROUP_LIMIT)
                {
                    rows.push(Row {
                        key: Choice::Entry(kind, entry.key.clone()),
                        group: group_label(kind),
                        title: entry.title.clone(),
                        detail: match &entry.key.0 {
                            Scope::Local => entry.subtitle.clone(),
                            Scope::Provider { provider, profile } => {
                                let account = self.state.home_view().and_then(|(home, _)| {
                                    home.accounts.iter().find(|account| {
                                        account.provider == *provider
                                            && account.profile.id == *profile
                                    })
                                });
                                format!(
                                    "{} · {} · {}",
                                    provider.display_name(),
                                    account.map_or(profile.as_str(), |a| a.profile.name.as_str()),
                                    entry.subtitle
                                )
                            }
                        },
                        run: Run::Entry(Arc::clone(entry)),
                    });
                }
            }
            rows.extend(
                search
                    .suggestions(window, cx)
                    .into_iter()
                    .filter(|item| item.scope == scope)
                    .take(SUGGESTION_LIMIT)
                    .map(|item| Row {
                        key: Choice::Recent(item.query.clone()),
                        group: crate::tr!("search.recent"),
                        title: item.query.clone(),
                        detail: String::new(),
                        run: Run::Recent(item.query.clone()),
                    }),
            );
        }
        rows.extend(self.palette_commands(
            input.strip_prefix('>').unwrap_or(input).trim(),
            &scope.sources,
            cx,
        ));
        let musicbrainz = crate::model::musicbrainz_query(ObjectKind::Track, input).is_some();
        if !input.starts_with('>')
            && (musicbrainz
                || ((scope.sources.includes_local() || scope.sources.includes_remote())
                    && matches!(
                        SearchInput::new(ObjectKind::Track, input),
                        Some(SearchInput::Text { .. })
                    )))
        {
            rows.push(Row {
                key: Choice::FullSearch(input.to_owned()),
                group: crate::tr!("navigation.search"),
                title: if musicbrainz {
                    crate::tr!("search.mbid-action").into()
                } else {
                    crate::trf!("search.palette-full-search", query = input)
                },
                detail: String::new(),
                run: Run::FullSearch(input.to_owned()),
            });
        }
        rows
    }

    fn activate_palette_choice(
        &mut self,
        key: &Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self
            .palette_rows(window, cx)
            .into_iter()
            .find(|row| row.key == *key)
        else {
            self.workspace.search.palette.selected = None;
            self.workspace.search.palette.highlighted = None;
            cx.notify();
            return;
        };
        if matches!(&row.run, Run::Entry(_)) {
            self.record_palette_query(cx);
        }
        self.dismiss_global_search(window, cx);
        self.run_palette_command(row.run, window, cx);
        cx.notify();
    }

    fn close_palette_without_focus(&mut self, cx: &mut Context<Self>) {
        let query = match self.workspace.routes.current() {
            Route::Search { query, .. } => query.clone(),
            _ => String::new(),
        };
        self.workspace.search.close(&query, cx);
    }

    pub(super) fn palette_results(
        &self,
        window: &Window,
        material: Material,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let search = &self.workspace.search;
        if !search.palette_visible(window, cx) {
            return None;
        }
        let rows = self.palette_rows(window, cx);
        let palette = &search.palette;
        let total = rows.len();
        let has_saved_results = rows.iter().any(|row| matches!(&row.key, Choice::Entry(..)));
        let viewport = window.viewport_size();
        let short = viewport.height < px(500.);
        let min_width = if viewport.width < px(900.) {
            280.
        } else {
            320.
        };
        let row_height = MenuLayout::new(window, min_width).item_height;
        let max_height = (viewport.height - px(if short { 156. } else { 120. }))
            .min(px(420.))
            .max(px(72.));
        let mut list = div().max_h(max_height).flex().flex_col().gap(px(1.));
        let mut group = None;
        let mut headings = 0;
        let mut selected_child = None;
        let mut live = None;
        for (index, item) in rows.into_iter().enumerate() {
            if group != Some(item.group) {
                group = Some(item.group);
                headings += 1;
                list = list.child(
                    div()
                        .id(("search-palette-group", headings))
                        .role(Role::Heading)
                        .aria_label(item.group)
                        .flex_none()
                        .px(px(space::SM))
                        .pt(px(space::XS))
                        .pb(px(2.))
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(item.group),
                );
            }
            let selected = palette.selected.as_ref() == Some(&item.key);
            let subtitle = item
                .key
                .shortcut()
                .map_or_else(|| item.detail.clone(), str::to_owned);
            let name = if subtitle.is_empty() {
                item.title.clone()
            } else {
                format!("{} · {subtitle}", item.title)
            };
            if selected {
                selected_child = Some(index + headings);
                let spoken = format!("{} · {name}", item.group);
                live = Some((
                    crate::trf!(
                        "search.palette-selected",
                        title = item.title.as_str(),
                        index = index + 1,
                        total
                    ),
                    crate::trf!(
                        "search.palette-selected",
                        title = spoken.as_str(),
                        index = index + 1,
                        total
                    ),
                ));
            }
            let row = button(
                ("workspace-search-palette-row", item.key.element_key()),
                name,
                800 + index as isize,
            )
            .role(Role::ListBoxOption)
            .aria_selected(selected)
            .tab_stop(false)
            .h(px(row_height))
            .gap(px(space::SM))
            .px(px(space::SM))
            .text_size(px(text::METADATA));
            let row = active_descendant(row, selected, &search.suggestions_focus, window);
            let key = item.key;
            let icon = key.icon();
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
                    .child(div().flex_none().child(Icon::new(icon).pixel_size(px(16.))))
                    .child(div().flex_1().min_w_0().truncate().child(item.title))
                    .when(!subtitle.is_empty(), |row| {
                        row.child(
                            div()
                                .max_w(px(if short { 124. } else { 160. }))
                                .min_w_0()
                                .truncate()
                                .text_size(px(text::CAPTION))
                                .text_color(secondary())
                                .child(subtitle),
                        )
                    })
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.activate_palette_choice(&key, window, cx)
                    })),
            );
        }
        let input = search.text(cx);
        let query = input.trim();
        let command_mode = query.starts_with('>');
        let notice = if crate::model::musicbrainz_query(ObjectKind::Track, query).is_some()
            || matches!(
                SearchInput::new(ObjectKind::Track, query),
                Some(SearchInput::Url(_))
            ) {
            None
        } else {
            palette.error.clone().or_else(|| {
                if palette.pending {
                    Some(crate::tr!("search.palette-searching").to_owned())
                } else if total == 0 || (!command_mode && !has_saved_results && !query.is_empty()) {
                    Some(
                        if command_mode {
                            crate::tr!("search.palette-empty-actions")
                        } else {
                            let sources = self.catalog_search_origin(cx);
                            if !sources.includes_local() && !sources.includes_remote() {
                                crate::tr!("search.scope-unavailable")
                            } else {
                                crate::tr!("search.palette-empty-catalog")
                            }
                        }
                        .to_owned(),
                    )
                } else {
                    None
                }
            })
        };
        if let Some(message) = notice {
            list = list.child(
                div()
                    .id("workspace-search-palette-notice")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .flex_none()
                    .px(px(space::SM))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(message),
            );
        }
        let revealed_child = Rc::clone(&palette.revealed_child);
        let scroll = palette.scroll.clone();
        let list = list
            .on_children_prepainted(move |_, window, _| {
                if revealed_child.replace(selected_child) != selected_child
                    && let Some(child) = selected_child
                {
                    scroll.scroll_to_item(child);
                    window.request_animation_frame();
                }
            })
            .id("workspace-search-palette")
            .accessibility_id("workspace-search-palette")
            .role(Role::ListBox)
            .aria_label(crate::tr!("search.categories"))
            .aria_size_of_set(total)
            .track_focus(&search.suggestions_focus)
            .tab_stop(false)
            .track_scroll(&palette.scroll)
            .overflow_y_scroll();
        let (status, accessible_status) = live.unwrap_or_else(|| {
            let hint = crate::tr!("search.palette-hint").to_owned();
            (hint.clone(), hint)
        });
        let panel = div()
            .id("workspace-search-palette-panel")
            .accessibility_id("workspace-search-palette-panel")
            .role(Role::Group)
            .absolute()
            .top(relative(1.))
            .left_0()
            .right_0()
            .mt(px(space::XS))
            .min_w(px(min_width))
            .p(px(space::XS))
            .occlude()
            .border_1()
            .rounded(px(radius::POPOVER))
            .on_mouse_down_out(cx.listener(|view, event: &gpui::MouseDownEvent, _, cx| {
                if !view
                    .workspace
                    .search
                    .editor_bounds
                    .get()
                    .contains(&event.position)
                {
                    view.close_palette_without_focus(cx);
                }
            }))
            .shadow_lg()
            .child(list)
            .child(
                div()
                    .id("workspace-search-palette-status")
                    .accessibility_id("workspace-search-palette-status")
                    .role(Role::Status)
                    .aria_label(accessible_status)
                    .px(px(space::SM))
                    .pt(px(space::XS))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(status),
            );
        Some(
            deferred(menu_surface(panel, material))
                .priority(1)
                .into_any_element(),
        )
    }

    pub(super) fn on_search_suggestion_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = &self.workspace.search;
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let group_key = key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform;
        let full_search = key == "enter"
            && modifiers.control
            && !modifiers.shift
            && !modifiers.alt
            && !modifiers.platform;
        if !search.palette_visible(window, cx)
            || (!group_key && !full_search && modifiers.modified())
        {
            return;
        }
        if !matches!(
            key,
            "up" | "down" | "enter" | "escape" | "tab" | "home" | "end"
        ) {
            return;
        }
        if key == "escape" {
            self.dismiss_global_search(window, cx);
        } else {
            let rows = self.palette_rows(window, cx);
            let current = search
                .palette
                .selected
                .as_ref()
                .and_then(|current| rows.iter().position(|row| &row.key == current));
            let group_target = group_key
                .then(|| match current {
                    Some(index) if modifiers.shift => (0..index).rev().find(|&previous| {
                        (previous == 0 || rows[previous - 1].group != rows[previous].group)
                            && rows[previous].group != rows[index].group
                    }),
                    Some(index) => {
                        (index + 1..rows.len()).find(|&next| rows[next].group != rows[index].group)
                    }
                    None if !modifiers.shift && !rows.is_empty() => Some(0),
                    None => None,
                })
                .flatten();

            match key {
                "tab" if group_target.is_none() => {
                    self.close_palette_without_focus(cx);
                    self.tab_focus(modifiers.shift, window, cx);
                }
                "enter" if full_search => {
                    if let Some(full) = rows
                        .iter()
                        .find(|row| matches!(&row.key, Choice::FullSearch(_)))
                    {
                        self.activate_palette_choice(&full.key, window, cx);
                    }
                }
                "up" | "down" | "tab" | "home" | "end"
                    if !rows.is_empty()
                        && (!matches!(key, "home" | "end") || current.is_some()) =>
                {
                    let count = rows.len();
                    let next = match (current, key) {
                        (_, "home") => 0,
                        (_, "end") => count - 1,
                        (_, "tab") => group_target.unwrap_or(0),
                        (Some(i), "down") => (i + 1) % count,
                        (Some(i), _) => (i + count - 1) % count,
                        (None, "down") => 0,
                        _ => count - 1,
                    };
                    let selected = rows[next].key.clone();
                    let palette = &mut self.workspace.search.palette;
                    palette.highlighted = match &selected {
                        Choice::Entry(_, key) => {
                            palette.rows.iter().position(|entry| &entry.key == key)
                        }
                        _ => None,
                    };
                    palette.selected = Some(selected);
                    let headings = 1 + rows[..=next]
                        .windows(2)
                        .filter(|pair| pair[0].group != pair[1].group)
                        .count();
                    let child = next + headings;
                    palette.revealed_child.set(Some(child));
                    palette.scroll.scroll_to_item(child);
                }
                "enter" if let Some(key) = search.palette.selected.clone() => {
                    self.activate_palette_choice(&key, window, cx);
                }
                "enter" if search.text(cx).trim_start().starts_with('>') => {}
                _ => return,
            }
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
        self.palette_input_changed(cx);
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
    fn guest_palette_recents_separate_all_music_and_local_with_equal_saved_sources() {
        use crate::ui::workspace::{PageState, SearchLocation};

        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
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
                view.workspace.routes.push(Route::Search {
                    kind: ObjectKind::Track,
                    query: "fixture".into(),
                });
                let saved = SearchSources::Only(vec![Scope::Local]);
                let set_space = |view: &mut MainView, independent_scope| {
                    view.workspace
                        .routes
                        .remember(PageState::Search(SearchLocation {
                            independent_scope,
                            sources: Some(saved.clone()),
                            ..Default::default()
                        }));
                };

                for (all_music, distinct) in [(false, "Локальный запрос"), (true, "Общий запрос")]
                {
                    set_space(view, all_music);
                    assert!(view.catalog_search_session().is_none());
                    assert!(view.catalog_search_origin(cx) == saved);
                    assert_eq!(view.independent_search_scope(cx), all_music);
                    for query in ["Одинаковый запрос", distinct] {
                        view.workspace
                            .search
                            .field
                            .update(cx, |field, cx| field.set_text(query, cx));
                        view.record_palette_query(cx);
                    }
                }
                view.workspace
                    .search
                    .field
                    .update(cx, |field, cx| field.set_text("", cx));
                view.workspace.search.focus(window, cx);

                for (all_music, distinct) in [(false, "Локальный запрос"), (true, "Общий запрос")]
                {
                    set_space(view, all_music);
                    let recent: Vec<_> = view
                        .palette_rows(window, cx)
                        .into_iter()
                        .filter_map(|row| match row.key {
                            Choice::Recent(query) => Some(query),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(recent, [distinct, "Одинаковый запрос"]);
                }
            })
            .unwrap();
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
                view.workspace.search.field.update(cx, |field, cx| {
                    field.set_text("settings", cx);
                });
                view.palette_input_changed(cx);
            })
            .unwrap();
        visual.simulate_keystrokes("down");
        window
            .update(&mut context, |view, _, _| {
                assert!(matches!(
                    view.workspace.search.palette.selected,
                    Some(Choice::Settings)
                ));
            })
            .unwrap();
        let submit = visual.debug_bounds("home-catalog-search").unwrap().center();
        visual.simulate_click(submit, gpui::Modifiers::default());
        window.update(&mut context, |view, _, _| {
            assert!(matches!(view.workspace.routes.current(), Route::Search { query, .. } if query == "settings"));
        }).unwrap();
        visual.simulate_keystrokes("ctrl-k");
        window
            .update(&mut context, |view, _, cx| {
                view.workspace.search.field.update(cx, |field, cx| {
                    field.set_text(">settings", cx);
                });
                view.palette_input_changed(cx);
            })
            .unwrap();
        visual.simulate_keystrokes("down enter");
        window
            .update(&mut context, |view, _, _| {
                assert!(view.workspace.on_settings())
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
