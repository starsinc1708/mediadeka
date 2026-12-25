mod content_timing;
mod fluid;
mod navigation;
pub(super) mod pins;
mod routes;
mod scrolling;
mod search;
mod startup;
mod toolbar;

#[cfg(all(feature = "capture", windows))]
pub use search::seed_local_search_capture;

use std::cell::Cell;

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, IntoElement, Pixels, Role, ScrollHandle, SpanId,
    Window, div, point, prelude::*, px,
};

use crate::{
    music::ObjectKind,
    state::{HomeContent, HomeView, Intent, Screen},
};

use super::{
    MainView,
    components::scrollbar::scroll_offset,
    design_system::adaptive_layout::{AdaptiveContent, LayoutBand},
    fluid_glass::ShellGeometry,
    music::detail::hero_motion::{HERO_ARTWORK_SPAN, HeroMotion},
};
pub(super) use content_timing::ContentSample;
use routes::Routes;
pub(super) use routes::{
    CatalogPromotion, LibraryLocation, LibraryScroll, LibraryTab, LocalTrackTarget, MusicTarget,
    Page, PageState, PlaylistLocation, PublicRelation, Route, SearchLocation, SearchResultKey,
    SpaceKey, SpaceView, SpaceViewTicket, Target,
};

#[derive(Clone, Copy)]
pub(super) struct WorkspaceLayout {
    pub(super) compact: bool,
    sidebar_width: f32,
    margin: f32,
    pub(super) content_width: f32,
}

#[cfg(feature = "capture")]
const RAIL_EXPAND_START: f32 = 1040.;
#[cfg(feature = "capture")]
const RAIL_EXPAND_END: f32 = 1230.;
#[cfg(feature = "capture")]
const RAIL_LABEL_WIDTH: f32 = 164.;

#[cfg(feature = "capture")]
impl WorkspaceLayout {
    pub(super) fn new(width: f32) -> Self {
        let progress =
            ((width - RAIL_EXPAND_START) / (RAIL_EXPAND_END - RAIL_EXPAND_START)).clamp(0., 1.);
        let sidebar_width = navigation::sidebar_width(progress);
        let margin = 17. + 12. * progress;
        Self {
            compact: sidebar_width < RAIL_LABEL_WIDTH,
            sidebar_width,
            margin,
            content_width: width - sidebar_width - margin * 2.,
        }
    }
}

pub(super) struct Workspace {
    pub(super) routes: Routes,
    pub(in crate::ui) search: search::SearchBar,
    scrolling: scrolling::WorkspaceScrolling,
    nav_width: Option<f32>,
    nav_expanded: Option<f32>,
    nav_at: Page,
    nav_scroll: ScrollHandle,
    nav_motion: Option<navigation::SidebarMotion>,
    nav_layout: Cell<navigation::SidebarLayout>,
    nav_visible: Cell<Option<f32>>,
    transitions: fluid::page_motion::TransitionCoordinator,
    content_band: Cell<Option<LayoutBand>>,
    mounted: bool,
    page_focus: FocusHandle,
    history_back_focus: FocusHandle,
    pending_focus: Option<FocusHandle>,
    /// A restored scroll position waits here until its page has data.
    pending_scroll: Option<Pixels>,
    startup: startup::Startup,
    content_timing: content_timing::ContentTiming,
}

impl Workspace {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        Self {
            routes: Routes::starting_at(Route::Library(LibraryTab::Tracks)),
            search: search::SearchBar::new(window, cx),
            scrolling: scrolling::WorkspaceScrolling::default(),
            nav_width: None,
            nav_expanded: None,
            nav_at: Page::Home,
            nav_scroll: ScrollHandle::new(),
            nav_motion: None,
            nav_layout: Cell::new(navigation::SidebarLayout::Full),
            nav_visible: Cell::new(None),
            transitions: fluid::page_motion::TransitionCoordinator::new(),
            content_band: Cell::new(None),
            mounted: false,
            page_focus: cx.focus_handle(),
            history_back_focus: cx.focus_handle().tab_index(8).tab_stop(true),
            pending_focus: None,
            pending_scroll: None,
            startup: startup::Startup::default(),
            content_timing: content_timing::ContentTiming::default(),
        }
    }

    pub(super) fn on_settings(&self) -> bool {
        self.routes.current().page() == Page::Settings
    }

    pub(super) fn take_pending_scroll(&mut self) -> Option<Pixels> {
        self.pending_scroll.take()
    }
}

impl MainView {
    pub(super) fn restore_workspace_focus(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_visible = std::mem::replace(&mut self.workspace.mounted, visible);
        let pending = self.workspace.pending_focus.take();
        if !visible || self.is_settings_login() || self.soloist.is_open() {
            self.music.discard_alias_focus_restore(|| true);
            self.cancel_public_relation_focus();
            return;
        }
        let panel_replaces_page = self.panel_replaces_page(window);
        if panel_replaces_page {
            self.cancel_public_relation_focus();
        } else if let Some(guard) = self.public_relation_focus_guard() {
            let current = window.focused(cx);
            if current.as_ref() != guard.as_ref() {
                self.cancel_public_relation_focus();
            } else if let Some(focus) = self.take_public_relation_focus(cx) {
                window.focus(&focus, cx);
            } else if !self.workspace.page_focus.is_focused(window)
                && (!self.workspace.history_back_focus.is_focused(window)
                    || !self.workspace_history_enabled(false))
            {
                let page = self.workspace.page_focus.clone();
                window.focus(&page, cx);
                self.follow_public_relation_focus(page);
            }
            return;
        }
        let alias_focus_discarded = self.music.discard_alias_focus_restore(|| {
            panel_replaces_page
                || (window.focused(cx).is_some()
                    && !self.workspace.page_focus.contains_focused(window, cx))
        });
        if alias_focus_discarded && !panel_replaces_page {
            return;
        }
        if panel_replaces_page {
            if !was_visible || self.workspace.page_focus.contains_focused(window, cx) {
                self.focus_panel(window, cx);
            }
        } else if let Some(focus) = self
            .take_artist_release_focus(window)
            .or_else(|| self.take_release_link_focus())
            .or(pending)
            .or_else(|| {
                let allow =
                    window.focused(cx).is_none() || self.workspace.page_focus.is_focused(window);
                self.take_catalog_search_focus(allow)
            })
        {
            window.focus(&focus, cx);
        } else if !was_visible {
            window.focus(&self.workspace.page_focus, cx);
        }
    }

    #[cfg(feature = "capture")]
    pub fn workspace_layout_for_capture(&self, window: &Window) -> (f32, f32, f32) {
        let layout = self.workspace_layout(window);
        (
            layout.sidebar_width,
            layout.content_width,
            f32::from(self.scroll.bounds().size.width),
        )
    }

    #[cfg(feature = "capture")]
    pub fn sidebar_motion_for_capture(&self) -> (Option<f32>, Option<f32>) {
        (
            self.workspace.nav_visible.get(),
            self.workspace.nav_motion.as_ref().map(|motion| motion.from),
        )
    }

    #[cfg(feature = "capture")]
    pub fn show_settings_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Settings, window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn is_settings_for_capture(&self) -> bool {
        self.workspace.on_settings()
    }

    pub(super) fn focus_global_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.soloist.is_open() || self.is_settings_login() || self.state.home_view().is_none() {
            return;
        }
        self.workspace.search.focus_global(window, cx);
        self.palette_input_changed(cx);
        self.note_first_workspace_action();
    }

    pub(super) fn focus_page_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.soloist.is_open() || self.is_settings_login() {
            return;
        }
        if self.panel_replaces_page(window) {
            self.close_panel(window, cx);
        }
        match self.music_page() {
            Page::Playlist => self.focus_playlist_filter(window, cx),
            page if page.library_tab().is_some()
                && self.state.home_view().is_some()
                && self.reveal_library_filter() =>
            {
                self.music
                    .filter
                    .update(cx, |field, cx| field.focus(window, cx));
            }
            _ => {}
        }
    }

    pub(super) fn prepare_library_view(&mut self, window: &Window) {
        if self.music_page().library_tab().is_some() || self.music_page() == Page::SmartPlaylist {
            let width = self.adaptive_content(window).width;
            self.set_library_layout(width);
        }
    }

    fn workspace_layout(&self, window: &Window) -> WorkspaceLayout {
        WorkspaceLayout::fluid(window, self.workspace.nav_width)
    }

    pub(in crate::ui) fn adaptive_content(&self, window: &Window) -> AdaptiveContent {
        let layout = self.workspace_layout(window);
        let width = layout.content_width - self.docked_panel_width(window) - 2. * layout.margin;
        let content = AdaptiveContent::resolve(width, self.workspace.content_band.get());
        self.workspace.content_band.set(Some(content.band));
        content
    }

    #[cfg(feature = "capture")]
    pub fn adaptive_content_for_capture(&self, window: &Window) -> (f32, String) {
        let content = self.adaptive_content(window);
        (content.width, format!("{:?}", content.band))
    }

    pub(super) fn music_workspace(
        &self,
        home: Option<&HomeView>,
        refreshing: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = self.workspace_layout(window);
        self.fluid_workspace(home, refreshing, layout, window, cx)
            .into_any_element()
    }

    fn workspace_body(
        &self,
        home: Option<&HomeView>,
        refreshing: bool,
        layout: WorkspaceLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let body = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex();
        let panel = self.right_panel(window, cx);
        let page = self.music_page();
        let visibility = (matches!(
            page,
            Page::Home
                | Page::History
                | Page::Playlist
                | Page::SmartPlaylist
                | Page::Search
                | Page::Object
        ) || page.library_tab().is_some())
        .then(|| self.flush_prefetch_visibility(cx));
        if self.panel_replaces_page(window) {
            return body.children(panel).children(visibility);
        }
        let margin = layout.margin;
        let content_width = layout.content_width - self.docked_panel_width(window);
        let startup_loading = matches!(self.state.screen(), Screen::Pending(Intent::Startup))
            && home.is_some_and(|home| matches!(home.content, HomeContent::Loading));
        let content = match page {
            Page::Playlist => self
                .playlist_viewport(content_width, layout.content_width, margin, window, cx)
                .into_any_element(),
            page if page.library_tab().is_some() || page == Page::SmartPlaylist => self
                .library_view(
                    margin,
                    content_width,
                    !self.has_full_fluid_navigation(layout, window),
                    window,
                    cx,
                )
                .into_any_element(),
            Page::Transfer => self
                .transfer_workspace(margin, window, cx)
                .into_any_element(),
            Page::History => self.history_view(margin, window, cx).into_any_element(),
            Page::Video => self.video_library_view(margin, window, cx),
            _ => self
                .music_viewport(
                    home.filter(|_| page != Page::Home || !startup_loading),
                    layout,
                    refreshing,
                    window,
                    cx,
                )
                .into_any_element(),
        };
        let (page_offset, opacity) = self
            .workspace
            .transitions
            .presentation(window, self.reduced_motion || self.fluid_high_contrast(cx));
        body.child(
            div()
                .id("workspace-content")
                .accessibility_id("workspace-content")
                .role(Role::Group)
                .aria_label(crate::tr!("navigation.workspace"))
                .track_focus(&self.workspace.page_focus)
                .tab_stop(false)
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .when(page_offset > Pixels::ZERO, |page| {
                    page.top(page_offset).pixel_snap(false).opacity(opacity)
                })
                .child(content),
        )
        .children(panel)
        .children(visibility)
    }

    fn music_viewport(
        &self,
        home: Option<&HomeView>,
        layout: WorkspaceLayout,
        refreshing: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let page = self.music_page();
        let short = window.viewport_size().height < px(560.);
        let adaptive = self.adaptive_content(window);
        let width = adaptive.width;
        let compact = adaptive.compact();
        let shell = ShellGeometry::for_workspace(window, self.docked_panel_width(window));
        let bottom_padding = shell.scroll_content_padding();
        let hero = (page == Page::Object)
            .then(|| self.object_hero_scroll(width, compact || short, cx))
            .flatten();
        let header_height = hero.map_or(Pixels::ZERO, |hero| {
            hero.height() + self.object_hero_columns_height()
        });
        let content = match (page, home) {
            (Page::Object, _) => self
                .object_view(compact, width, short, hero, cx)
                .into_any_element(),
            (Page::Station, _) => self.station_view(cx),
            (Page::Search, _) => self.catalog_search_view(compact, cx).into_any_element(),
            (Page::Settings, Some(home)) => self
                .render_settings(home, refreshing, compact, window, cx)
                .into_any_element(),
            _ => self
                .home_feed(home, window, refreshing, cx)
                .into_any_element(),
        };
        let scroll_content = div()
            .flex()
            .flex_col()
            .px(px(layout.margin))
            .when(hero.is_none(), |body| {
                body.pt(px(if layout.compact { 8. } else { 18. }))
            })
            .pb(px(
                (if layout.compact { 24.0_f32 } else { 44.0 }).max(bottom_padding)
            ))
            .child(
                div()
                    .w_full()
                    .when(page == Page::Search, |body| {
                        body.max_w(px(adaptive.reading_width()))
                    })
                    .child(content),
            );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(self.workspace_scrolling(scroll_content, header_height, window, cx))
            .when_some(hero, |viewport, hero| {
                viewport
                    .children(self.object_collapsing_header(
                        hero,
                        width + 2. * layout.margin,
                        layout.margin,
                        cx,
                    ))
                    .children(self.object_hero_columns(width, cx).map(|columns| {
                        columns
                            .absolute()
                            .top(hero.height())
                            .left(px(layout.margin))
                            .right(px(layout.margin))
                            .max_w(px(AdaptiveContent::resolve(width, None).table_width()))
                    }))
            })
    }

    #[cfg(feature = "capture")]
    pub(super) fn soundcloud_active(&self) -> bool {
        self.state.home_view().is_some_and(|(view, _)| {
            matches!(
                view.session,
                crate::state::ActiveSession::Account {
                    provider: crate::providers::ProviderId::SoundCloud,
                    ..
                }
            )
        })
    }

    pub(super) fn music_page(&self) -> Page {
        self.workspace.routes.current().page()
    }

    fn remembered_scroll_offset(&self) -> Pixels {
        self.workspace
            .pending_scroll
            .unwrap_or_else(|| scroll_offset(&self.scroll))
    }

    /// Record the state of the page being left in its history entry.
    pub(in crate::ui) fn remember_page_state(&mut self, cx: &mut Context<Self>) {
        let state = match self.workspace.routes.current().page() {
            Page::SmartPlaylist if self.smart_playlist().is_none() => return,
            Page::Tracks | Page::Albums | Page::Artists | Page::Playlists | Page::SmartPlaylist => {
                PageState::Library(self.library_location(cx))
            }
            Page::History => PageState::History(self.history_position()),
            Page::Playlist => PageState::Playlist(self.playlist.location(cx)),
            Page::Object => {
                let offset = self.remembered_scroll_offset();
                self.artist_location(offset)
                    .map(PageState::Artist)
                    .or_else(|| self.release_location(offset).map(PageState::Release))
                    .unwrap_or(PageState::Scroll(offset))
            }
            Page::Search => {
                PageState::Search(self.catalog_search_location(self.remembered_scroll_offset()))
            }
            Page::Home => PageState::Scroll(self.remembered_scroll_offset()),
            Page::Station => PageState::Scroll(scroll_offset(&self.scroll)),
            Page::Transfer | Page::Video | Page::Settings => return,
        };
        use crate::music::library::Scope;
        let service = match (&state, self.workspace.routes.current()) {
            (PageState::Library(location), _) => match location.sources.as_slice() {
                [Scope::Provider { provider, .. }] => Some(*provider),
                _ => None,
            },
            (_, Route::Home) => self.home.space_provider(),
            (_, Route::History) => match self.history.space() {
                Some(Scope::Provider { provider, .. }) => Some(*provider),
                _ => None,
            },
            _ => self.workspace.routes.service_space(),
        };
        self.workspace.routes.remember_service_space(service);
        self.workspace.routes.remember(state);
        self.capture_space_view(cx);
    }

    pub(super) fn show_music_page(&mut self, page: Page, window: &Window, cx: &mut Context<Self>) {
        if self.is_settings_login() || self.disconnecting() {
            return;
        }
        let route = match page {
            Page::Home => Route::Home,
            Page::Search => {
                let kind = match self.workspace.routes.current() {
                    Route::Search { kind, .. } => *kind,
                    _ => crate::music::ObjectKind::Track,
                };
                self.show_catalog_query(kind, String::new(), window, cx);
                return;
            }
            Page::History => Route::History,
            Page::Tracks => Route::Library(LibraryTab::Tracks),
            Page::Albums => Route::Library(LibraryTab::Albums),
            Page::Artists => Route::Library(LibraryTab::Artists),
            Page::Playlists => Route::Library(LibraryTab::Playlists),
            Page::Transfer => Route::Transfer,
            Page::Settings => Route::Settings,
            Page::Video => return,
            Page::Playlist | Page::SmartPlaylist | Page::Object | Page::Station => return,
        };
        let source = (self.music_page() != page).then(|| self.sidebar_navigation_source(cx));
        self.navigate(route, window, cx);
        if let Some(source) = source
            && self.music_page() == page
        {
            if page.library_tab().is_some() {
                self.set_sidebar_library_source(source.as_ref(), cx);
            } else if page == Page::History {
                self.change_history_space(source, cx);
            }
        }
    }

    pub(super) fn show_connections_settings(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.open_settings_section(super::settings::Section::Connections, window, cx);
    }

    pub(super) fn navigate(&mut self, route: Route, window: &Window, cx: &mut Context<Self>) {
        self.navigate_with_public_relation(route, None, window, cx);
    }

    pub(in crate::ui) fn navigate_with_public_relation(
        &mut self,
        route: Route,
        origin: Option<PublicRelation>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.startup.loading {
            return;
        }
        let current = self.workspace.routes.current();
        if current.same_destination(&route)
            || matches!(&route, Route::Object(target)
                if matches!(target.object.kind, ObjectKind::Album | ObjectKind::Artist)
                    && current.music_target().is_some_and(|here| here.object.kind == target.object.kind)
                    && self.current_object_matches(target))
        {
            return;
        }
        self.note_first_workspace_action();
        self.remember_page_state(cx);
        self.workspace
            .routes
            .push_with_public_relation(route, origin);
        self.show_route(window, cx);
    }

    pub(in crate::ui) fn navigate_from_artwork(
        &mut self,
        source: SpanId,
        window: &Window,
        cx: &mut Context<Self>,
        navigate: impl FnOnce(&mut Self, &Window, &mut Context<Self>),
    ) {
        let previous = self.workspace.routes.current().clone();
        navigate(self, window, cx);
        if self
            .workspace
            .routes
            .record_artwork_arrival(&previous, source)
        {
            self.begin_artwork_transition(source, HERO_ARTWORK_SPAN, window, cx);
        }
    }

    pub(super) fn step_workspace_route(
        &mut self,
        forward: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !forward
            && !self.is_settings_login()
            && !self.soloist.is_open()
            && (!self.settings_direct_entry || self.settings_advanced)
            && self.return_to_settings(cx)
        {
            return;
        }
        if !self.workspace.routes.can_step(forward) {
            return;
        }
        let source = self.workspace.routes.artwork_origin_for_step(forward);
        let relation_back = if forward {
            None
        } else {
            self.workspace
                .routes
                .public_relation_for_back()
                .map(|origin| {
                    let guard = window.focused(cx);
                    let restore = !self.panel_replaces_page(window)
                        && !self.is_settings_login()
                        && !self.soloist.is_open()
                        && (guard.is_none()
                            || self.workspace.page_focus.contains_focused(window, cx)
                            || self.workspace.history_back_focus.is_focused(window));
                    (origin, restore.then_some(guard))
                })
        };
        self.note_first_workspace_action();
        self.remember_page_state(cx);
        self.workspace.routes.step(forward);
        self.show_route_with_focus(window, cx, relation_back.is_none());
        if let Some((origin, guard)) = relation_back {
            self.workspace.pending_focus = None;
            if let Some(guard) = guard {
                self.restore_public_relation_focus(origin, guard);
            }
        } else if window.last_input_was_keyboard() && !self.workspace.routes.can_step(forward) {
            self.focus_workspace_page();
        }
        if let Some(source) = source {
            let (from, to) = if forward {
                (source, HERO_ARTWORK_SPAN)
            } else {
                (HERO_ARTWORK_SPAN, source)
            };
            self.begin_artwork_transition(from, to, window, cx);
        }
    }

    fn begin_artwork_transition(
        &mut self,
        from: SpanId,
        to: SpanId,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reduced_motion
            && !self.fluid_high_contrast(cx)
            && self.workspace.transitions.permits_artwork(window, cx)
            && let Some(origin) = window.rendered_span(from)
        {
            self.workspace.transitions.artwork = Some(HeroMotion::start(origin, to));
            cx.notify();
        }
    }

    pub(in crate::ui) fn music_hero_motion(&self) -> Option<HeroMotion> {
        self.workspace.transitions.artwork
    }

    #[cfg(feature = "capture")]
    pub fn sample_hero_motion_for_capture(
        &mut self,
        elapsed: std::time::Duration,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let origin = self.workspace.transitions.artwork.as_mut()?.sample(elapsed);
        cx.notify();
        Some(origin)
    }

    #[cfg(feature = "capture")]
    pub fn rendered_hero_artwork_for_capture(
        &self,
        window: &Window,
    ) -> Option<gpui::Bounds<Pixels>> {
        window.rendered_span(HERO_ARTWORK_SPAN)
    }

    pub(super) fn show_route(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_route_with_focus(window, cx, true);
    }

    fn show_route_with_focus(&mut self, window: &Window, cx: &mut Context<Self>, focus_page: bool) {
        self.remember_inspector_subject();
        self.panel
            .discard_return_focus(&self.music.track_lyrics_focus);
        let leaving_panel = self.panel_replaces_page(window);
        if focus_page
            && (leaving_panel
                || self.workspace.page_focus.contains_focused(window, cx)
                || window.focused(cx).is_none())
        {
            self.focus_workspace_page();
        }
        if leaving_panel {
            self.leave_panel_page(cx);
        }
        self.show_route_with(self.reduced_motion, cx);
    }

    /// Route changes that happen after a background operation reopen the
    /// current route without keyboard-driven navigation motion.
    pub(in crate::ui) fn show_current_route(&mut self, cx: &mut Context<Self>) {
        self.focus_workspace_page();
        self.show_route_with(self.reduced_motion, cx);
    }

    pub(super) fn request_workspace_focus(&mut self, focus: FocusHandle) {
        self.workspace.pending_focus = Some(focus);
    }

    pub(in crate::ui) fn library_row_fallback_focus(&self) -> &FocusHandle {
        if self.music_page() == Page::SmartPlaylist {
            &self.workspace.page_focus
        } else {
            self.library_tab_focus(LibraryTab::Tracks)
        }
    }

    pub(super) fn focus_workspace_page(&mut self) {
        self.request_workspace_focus(self.workspace.page_focus.clone());
    }

    pub(in crate::ui) fn show_library_tab(
        &mut self,
        tab: LibraryTab,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_music_page(tab.page(), window, cx);
        if self.music_page() == tab.page() {
            self.request_workspace_focus(self.library_tab_focus(tab).clone());
            cx.notify();
        }
    }

    fn show_route_with(&mut self, immediate: bool, cx: &mut Context<Self>) {
        self.close_playlist_visibility();
        self.music.reset_selects();
        self.appearance_quality_select.reset();
        self.cancel_fluid_row_launch(cx);
        self.persist_workspace_route(cx);
        let page = self.music_page();
        self.player.update(cx, |player, cx| {
            player.set_playlist_presentation(page == Page::Playlist, cx)
        });
        let high_contrast = self.fluid_high_contrast(cx);
        self.workspace.select_page(page, immediate, high_contrast);
        self.stop_workspace_scrolling();
        self.home.prepare_page(page);
        if page == Page::Home {
            self.load_history(cx);
            self.sync_home_sources(cx);
        }
        self.transfer_route(page == Page::Transfer, cx);
        self.acquisition_route(page == Page::Settings, cx);
        if page == Page::Settings {
            self.load_profile_settings(cx);
            self.load_sound_download_settings(cx);
            super::settings::refresh_offline_storage(cx);
            self.load_genius_settings(cx);
            self.load_lidarr_settings(cx);
            self.load_public_catalog_settings(cx);
            self.load_antislop_settings(cx);
        } else {
            self.settings_section = None;
            self.settings_direct_entry = false;
            self.settings_advanced = false;
            self.close_suppression_settings();
            self.close_antislop_settings();
            self.clear_public_catalog_input(cx);
            self.clear_lidarr_key(cx);
            self.clear_integration_secrets(cx);
        }
        if page == Page::Video {
            self.load_video_library(cx);
        }
        let route = self.workspace.routes.current().clone();
        self.station_route_changed(&route);
        self.workspace.search.show_route(&route, cx);
        self.restore_scroll_state();
        self.open_playlist_route(cx);
        self.open_music_route(cx);
        self.open_smart_playlist_route(cx);
        if self.music_page() == Page::History {
            self.open_history_route(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn restore_scroll_state(&mut self) {
        let offset = match self.workspace.routes.state() {
            PageState::Scroll(offset) => *offset,
            PageState::Search(location) => location.scroll,
            PageState::Artist(location) => location.scroll,
            PageState::Release(location) => location.scroll,
            _ => Pixels::ZERO,
        };
        // The new page starts at the top until its own position can be applied.
        self.workspace.pending_scroll = (offset > Pixels::ZERO).then_some(offset);
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(in crate::ui) fn cancel_workspace_scroll_restore(&mut self) {
        self.workspace.take_pending_scroll();
    }

    pub(in crate::ui) fn workspace_scroll_input(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&mut App) + use<> {
        let view = cx.weak_entity();
        let selection = self.workspace.routes.selection().0;
        move |cx| {
            let _ = view.update(cx, |view, _| {
                if view.workspace.routes.selection().0 == selection {
                    view.cancel_workspace_scroll_restore();
                }
            });
        }
    }

    pub(super) fn settle_home_source_updates(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.music_page() == Page::Home
            && self.workspace.pending_scroll.is_none()
            && self.scroll.offset().y >= Pixels::ZERO
            && !self.panel_replaces_page(window)
        {
            self.publish_deferred_home_sources();
            self.publish_deferred_home_daily_mix(cx);
        }
    }

    /// Apply a restored scroll position once the page that owns it has data.
    pub(super) fn settle_pending_scroll(&mut self, window: &Window, cx: &Context<Self>) {
        let Some(offset) = self.workspace.pending_scroll else {
            return;
        };
        if self.panel_replaces_page(window) || !self.route_content_ready(window) {
            return;
        }
        self.scroll
            .set_offset(point(self.scroll.offset().x, -offset));
        if self.music_page() != Page::Object || !self.music_request_pending() {
            self.workspace.take_pending_scroll();
            return;
        }
        let selection = self.workspace.routes.selection().0;
        let view = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = view.update(cx, |view, _| {
                if view.workspace.routes.selection().0 == selection
                    && view.workspace.pending_scroll == Some(offset)
                    && scroll_offset(&view.scroll) == offset
                {
                    view.workspace.take_pending_scroll();
                }
            });
        });
    }

    fn route_content_ready(&self, window: &Window) -> bool {
        match self.music_page() {
            Page::Home => self
                .state
                .home_view()
                .is_some_and(|(view, _)| !matches!(view.content, HomeContent::Loading)),
            Page::History => !self.history_loading(),
            Page::Search => !self.music_request_pending(),
            Page::Object => {
                self.music_object_ready()
                    && self.artist_releases_restorable(window)
                    && self.release_location_ready()
            }
            _ => true,
        }
    }

    pub(super) fn show_playlist(
        &mut self,
        target: Target,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(Route::Playlist(target), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{appearance::Appearance, music::library::Scope};

    #[test]
    fn revisiting_home_keeps_its_pending_position_until_the_space_changes() {
        let mut cx = gpui::TestAppContext::single();
        let window = cx.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                let position = px(72.);
                view.workspace.routes.restore(Route::Home);
                view.workspace.routes.remember(PageState::Scroll(position));
                view.workspace.routes.push(Route::Settings);
                view.workspace.routes.step(false);
                view.restore_scroll_state();
                assert_eq!(scroll_offset(&view.scroll), Pixels::ZERO);
                view.remember_page_state(cx);
                view.workspace.routes.step(true);
                view.workspace.routes.step(false);
                view.restore_scroll_state();
                assert_eq!(view.workspace.pending_scroll, Some(position));

                view.set_sidebar_home_source(Some(&Scope::Local), None, cx);
                view.remember_page_state(cx);
                assert_eq!(view.sidebar_home_source(), (Some(Scope::Local), None));
                assert_eq!(view.workspace.pending_scroll, None);
                assert!(matches!(
                    view.workspace.routes.state(),
                    PageState::Scroll(offset) if *offset == Pixels::ZERO
                ));
            })
            .unwrap();
    }
}
