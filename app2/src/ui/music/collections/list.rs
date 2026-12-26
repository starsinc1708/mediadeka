use gpui::{
    AccessibleAction, Animation, AnimationExt, AnyElement, App, ClickEvent, Context, Div,
    FocusHandle, FontWeight, IntoElement, KeyDownEvent, KeyboardButton, ListAlignment, ListOffset,
    ListState, Pixels, Point, Role, SharedString, Stateful, Window, accesskit::ActionData, div,
    list, prelude::*, px, rgb,
};
use guise::{Icon, IconName};
use std::{collections::HashMap, ops::Range, rc::Rc};

use crate::{
    appearance::TrackColumn,
    music::library::{
        EntryAction, EntryId, EntryKey, LibraryGroup, LibraryResults, LibraryRow, Scope,
    },
    playback::{QueueEntry, Status, can_resolve},
    playlist::PlaylistKey,
    storage::{CollectionView, cache::TrackAvailability},
    ui::{
        MainView,
        assets::{mark, provider_mark},
        components::{
            activation_position, button,
            music::{TRACK_ROW_HEIGHT, time_label},
            scroll_viewport::{Density, FluidScrollViewport, ReadAhead},
            scrollbar::{ScrollChrome, ScrollSurface, scrollbar_element, with_list_height_hints},
            track_row,
        },
        design_system::{
            adaptive_layout::{AdaptiveContent, TrackColumns},
            motion::MOTION,
        },
        fluid_glass::{ShellGeometry, tokens as fluid},
        music::{PlaybackAction, QUEUE_CONTROL, detail::sticky_hero::scroll_to_hero_top},
        playlist::popup::MenuKind,
        theme::{secondary, surface_border},
        workspace::{LibraryLocation, LibraryScroll, LibraryTab, MusicTarget, Page, Target},
    },
};

use super::super::prefetch::entry_target;
use super::{
    Library,
    cards::{COLLECTION_PIN_TARGET, Grid, PIN_GROUP, collection_subtitle},
    motion::{Reflow, Surface},
};
use crate::ui::music::detail::hero_motion::{HeroMotion, cover_span, painted_fragment};

const HEADER_ITEMS: usize = 1;
pub(super) const COLUMN_HEADER_HEIGHT: f32 = 24.;
const WIDE_TABLE: f32 = 990.;
pub(super) const LIKE_WIDTH: f32 = 74.;
const DURATION_WIDTH: f32 = 40.;
pub(super) const ROW_INSET: f32 = 7.;
pub(super) const BUTTON_BORDER: f32 = 1.;
const COLLECTION_LIST_HEIGHT: u16 = 52;
const COLLECTION_COMPACT_HEIGHT: u16 = 36;
const COLLECTION_LIST_COVER: f32 = 40.;
const COLLECTION_COMPACT_COVER: f32 = 28.;
const COLLECTION_LIST_WIDTH: f32 = 940.;
const COLLECTION_COMPACT_WIDTH: f32 = 850.;
const COVER_RADIUS: f32 = 5.;
const COLLECTION_TAIL: f32 = COLLECTION_PIN_TARGET + ROW_INSET;

pub(super) struct LibraryList {
    state: ListState,
    pending: Option<LibraryScroll>,
    applied_anchor: Option<(usize, EntryKey)>,
    last_scroll: ListOffset,
    read_ahead: ReadAhead,
    layout: Layout,
    restoring_layout: bool,
    filter_exits: Option<HashMap<EntryKey, gpui::SpanId>>,
    jump: Option<EntryKey>,
    jump_flash: Option<(EntryKey, u64)>,
    jump_serial: u64,
    jump_focus: Option<FocusHandle>,
    pub(super) reflow: Reflow,
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Rows(u16),
    Grid(Grid),
}

impl Layout {
    fn columns(self) -> usize {
        match self {
            Self::Rows(_) => 1,
            Self::Grid(grid) => grid.columns,
        }
    }

    fn height(self) -> Pixels {
        px(match self {
            Self::Rows(height) => f32::from(height),
            Self::Grid(grid) => grid.row_height(),
        })
    }
}

impl Default for LibraryList {
    fn default() -> Self {
        Self {
            state: ListState::new(HEADER_ITEMS, ListAlignment::Top, px(180.)),
            pending: None,
            applied_anchor: None,
            last_scroll: ListOffset::default(),
            read_ahead: ReadAhead::default(),
            layout: Layout::Rows(TRACK_ROW_HEIGHT as u16),
            restoring_layout: false,
            filter_exits: None,
            jump: None,
            jump_flash: None,
            jump_serial: 0,
            jump_focus: None,
            reflow: Reflow::default(),
        }
    }
}

impl LibraryList {
    fn remember_scroll(&mut self, entries: usize) {
        self.last_scroll = self.state.logical_scroll_top();
        let top = self.last_scroll.item_ix.saturating_sub(HEADER_ITEMS) * self.layout.columns();
        // Seed direction from restored positions before classifying the next user move.
        self.read_ahead.seed(top.min(entries));
    }

    fn visible_rows(&self) -> Range<usize> {
        let viewport = self.state.viewport_bounds();
        let offset = self.state.logical_scroll_top();
        let items = self.state.item_count().max(HEADER_ITEMS);
        let first = offset.item_ix.clamp(HEADER_ITEMS, items);
        let row_height = self.layout.height();
        let count = ((viewport.size.height + offset.offset_in_item) / row_height).ceil() as usize;
        let end = first.saturating_add(count).min(items);
        let end = (first..end)
            .find(|&index| {
                self.state
                    .bounds_for_item(index)
                    .is_some_and(|bounds| bounds.top() >= viewport.bottom())
            })
            .unwrap_or(end);
        let columns = self.layout.columns();
        (first - HEADER_ITEMS) * columns..end.saturating_sub(HEADER_ITEMS) * columns
    }
}

impl Library {
    pub(super) fn change_filters(&mut self, change: impl FnOnce(&mut LibraryLocation)) {
        self.list.filter_exits = Some(self.visible_row_spans());
        change(&mut self.location);
        self.selection.clear();
        self.selection_playlists_open = false;
        self.selection_remote.cancel();
        self.reveal();
    }

    fn visible_row_spans(&self) -> HashMap<EntryKey, gpui::SpanId> {
        if !matches!(self.list.layout, Layout::Rows(_)) {
            return Default::default();
        }
        self.visible_window()
            .filter_map(|index| self.row_at(index))
            .map(|row| {
                let key = &row.entry(self.row_sources()).key;
                (key.clone(), cover_span(("library-row", key)))
            })
            .collect()
    }

    pub(super) fn clear_projection_motion(&mut self) {
        self.list.filter_exits = None;
        self.list.reflow = Reflow::default();
    }

    pub(super) fn group_scroll_offset(&self, expanded_height: Pixels) -> Pixels {
        let offset = self.list.state.logical_scroll_top();
        if offset.item_ix < HEADER_ITEMS {
            offset.offset_in_item
        } else {
            expanded_height
        }
    }

    pub(super) fn init(&mut self, location: LibraryLocation, cx: &Context<MainView>) {
        self.selection_clear();
        self.clear_projection_motion();
        self.list.jump = None;
        self.list.jump_flash = None;
        if self.list.jump_focus.is_none() {
            self.list.jump_focus = Some(cx.focus_handle());
        }
        self.list.restoring_layout = true;
        self.list.pending = Some(location.scroll.clone());
        self.list.applied_anchor = None;
        self.list.remember_scroll(self.row_len());
        self.location = location;
        let view = cx.weak_entity();
        self.list.state.set_scroll_handler(move |_, window, cx| {
            let view = view.clone();
            // The list callback runs while GPUI holds its scroll state.
            // Read the updated anchor after that event has completed.
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.library_scrolled(window, cx);
                });
            });
        });
    }

    pub(super) fn scroll(&self) -> LibraryScroll {
        if let Some(pending) = &self.list.pending {
            return pending.clone();
        }
        let offset = self.list.state.logical_scroll_top();
        let row = self
            .list
            .applied_anchor
            .as_ref()
            .filter(|(item, _)| *item == offset.item_ix)
            .map(|(_, key)| key.clone())
            .or_else(|| {
                offset
                    .item_ix
                    .checked_sub(HEADER_ITEMS)
                    .and_then(|row| self.row_at(row * self.list.layout.columns()))
                    .map(|row| row.entry(self.row_sources()).key.clone())
            });
        LibraryScroll { offset, row }
    }

    pub(super) fn set_pending_scroll(&mut self, scroll: LibraryScroll) {
        self.list.pending = Some(scroll);
    }

    pub(super) fn install_projected_results(
        &mut self,
        results: LibraryResults,
        position: LibraryScroll,
        loading: bool,
    ) {
        self.results = results;
        self.list.jump = None;
        self.list.jump_flash = None;
        self.selection.clear();
        self.selection_playlists_open = false;
        self.selection_remote.cancel();
        self.apply_results_position(position, loading);
        if let Some(exits) = self.list.filter_exits.take() {
            self.list.reflow.begin(match self.list.layout {
                Layout::Rows(_) => Surface::Row,
                Layout::Grid(_) => Surface::Cover,
            });
            let started = std::time::Instant::now();
            for (key, span) in exits {
                if self.row_rank(&key).is_none() {
                    self.list.reflow.exits.start(span, started);
                }
            }
        }
    }

    fn apply_results_position(&mut self, position: LibraryScroll, loading: bool) {
        let previous = self.list.state.item_count();
        let rows = self.row_count();
        if previous != rows + HEADER_ITEMS {
            self.list.state.splice(HEADER_ITEMS..previous, rows);
            self.list
                .state
                .clone()
                .with_uniform_item_height(self.list.layout.height());
        }
        self.list.pending = None;
        self.apply_position(position, loading);
    }

    fn apply_position(&mut self, mut position: LibraryScroll, loading: bool) {
        if self.list.restoring_layout {
            self.list.pending = Some(position);
            return;
        }
        let mut anchor = None;
        if let Some(key) = &position.row {
            if let Some(index) = self.row_rank(key) {
                position.offset.item_ix = index / self.list.layout.columns() + HEADER_ITEMS;
                anchor = position.row;
            } else if loading {
                self.list.pending = Some(position);
                return;
            }
        } else if loading && position.offset.item_ix > self.row_count() {
            self.list.pending = Some(position);
            return;
        }
        position.offset.item_ix = position.offset.item_ix.min(self.row_count());
        self.list.applied_anchor = anchor.map(|key| (position.offset.item_ix, key));
        self.list.state.scroll_to(position.offset);
        self.list.remember_scroll(self.row_len());
    }

    fn row_count(&self) -> usize {
        self.row_len().div_ceil(self.list.layout.columns())
    }

    pub(super) fn visible_window(&self) -> Range<usize> {
        self.list.visible_rows()
    }

    pub(super) fn painted_track_ranks<'a>(
        &'a self,
        window: &'a Window,
    ) -> impl Iterator<Item = usize> + 'a {
        let viewport = self.list.state.viewport_bounds();
        self.visible_window().filter(move |&rank| {
            self.row_at(rank).is_some_and(|row| {
                let entry = row.entry(self.row_sources());
                window
                    .rendered_span(cover_span(("library", &entry.key)))
                    .is_some_and(|painted| painted.intersects(&viewport))
            })
        })
    }

    pub(super) fn absolute_index(&self, offset: ListOffset) -> usize {
        offset
            .item_ix
            .saturating_sub(HEADER_ITEMS)
            .saturating_mul(self.list.layout.columns())
    }

    pub(super) fn layout_ready(&self) -> bool {
        !self.list.restoring_layout
    }

    fn set_layout(&mut self, layout: Layout, display_ready: bool, loading: bool) {
        let restoring = self.list.restoring_layout;
        self.list.restoring_layout &= !display_ready;
        if layout == self.list.layout {
            if restoring
                && display_ready
                && let Some(position) = self.list.pending.take()
            {
                self.apply_position(position, loading);
            }
            return;
        }
        let mut position = self.scroll();
        self.list.reflow.begin(Surface::Cover);
        if !restoring && layout.height() != self.list.layout.height() {
            position.offset.offset_in_item = Pixels::ZERO;
        }
        self.list.layout = layout;
        self.list.state.reset(self.row_count() + HEADER_ITEMS);
        self.list
            .state
            .clone()
            .with_uniform_item_height(layout.height());
        self.list.pending = None;
        self.apply_position(position, loading);
    }

    pub(super) fn finish_position(&mut self) {
        if self.projection_position_waiting() {
            return;
        }
        if let Some(position) = self.list.pending.take() {
            self.apply_position(position, false);
        }
    }

    pub(super) fn reveal(&mut self) {
        self.list.pending = None;
        self.list.applied_anchor = None;
        self.list.restoring_layout = false;
        self.list.state.scroll_to(ListOffset::default());
        self.list.remember_scroll(self.row_len());
    }

    pub(super) fn jump_to(&mut self, rank: usize, key: EntryKey) {
        let item_ix = rank / self.list.layout.columns() + HEADER_ITEMS;
        self.list.pending = None;
        self.list.restoring_layout = false;
        self.list.jump_serial = self.list.jump_serial.wrapping_add(1);
        self.list.jump_flash = Some((key.clone(), self.list.jump_serial));
        self.list.jump = Some(key.clone());
        self.list.applied_anchor = Some((item_ix, key));
        self.list.state.scroll_to(ListOffset {
            item_ix,
            offset_in_item: Pixels::ZERO,
        });
        self.list.remember_scroll(self.row_len());
    }

    pub(super) fn reset_pending_row_offset(&mut self) {
        if let Some(position) = self.list.pending.as_mut() {
            position.offset.offset_in_item = Pixels::ZERO;
        }
    }
}

impl MainView {
    #[cfg(windows)]
    pub(in crate::ui) fn restore_library_scroll_on_layout(&mut self, position: LibraryScroll) {
        let library = &mut self.music.collections;
        library.list.restoring_layout = true;
        library.set_pending_scroll(position);
    }

    fn library_scrolled(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.active_collection_tab().is_none() {
            return;
        }
        let library = &mut self.music.collections;
        let offset = library.list.state.logical_scroll_top();
        let previous = std::mem::replace(&mut library.list.last_scroll, offset);
        if previous.item_ix == offset.item_ix && previous.offset_in_item == offset.offset_in_item {
            return;
        }
        library.list.pending = None;
        library.list.applied_anchor = None;
        library.list.restoring_layout = false;
        if library.location.group.is_some() {
            cx.notify();
        }
        let visible = library.list.visible_rows();
        let start = visible.start;
        let entry_count = library.row_len();
        let next = library.list.read_ahead.range(visible, entry_count);
        let backwards = next.end <= start;
        let mut entries: Vec<_> = next
            .filter_map(|index| library.row_at(index))
            .map(|row| row.entry(library.row_sources()))
            .collect();
        if backwards {
            entries.reverse();
        }
        let covers = entries
            .iter()
            .filter_map(|entry| entry.artwork.clone())
            .collect();
        let targets: Vec<_> = entries.into_iter().filter_map(entry_target).collect();
        self.prefetch_list_window(
            covers,
            targets,
            window.scale_factor(),
            crate::ui::components::artwork::ArtworkPrefetch::Row,
            cx,
        );
        self.request_library_window(cx);
    }

    pub(in crate::ui) fn local_album_hero_light(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let content = self.adaptive_content(window);
        let width = content.width;
        let compact = content.compact() || window.viewport_size().height < px(560.);
        self.local_group_hero(width, compact, cx)
            .map_or(1., |hero| hero.hero_light())
    }

    #[cfg(feature = "capture")]
    pub fn expanded_local_cover_edge_for_capture(
        &self,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> Option<gpui::Pixels> {
        let content = self.adaptive_content(window);
        let width = content.width;
        let compact = content.compact() || window.viewport_size().height < px(560.);
        let hero = self.local_group_hero(width, compact, cx)?;
        (hero.progress() == 0.).then(|| px(hero.artwork_size()))
    }

    pub(super) fn collection_motion(
        &self,
        span: gpui::SpanId,
        surface: Surface,
        window: &Window,
        cx: &Context<Self>,
    ) -> (Option<HeroMotion>, f32) {
        if self.reduced_motion || cx.reduce_motion() {
            return (None, 1.);
        }
        self.music.collections.list.reflow.at(span, surface, window)
    }

    #[cfg(feature = "capture")]
    pub fn sample_collection_motion_for_capture(
        &mut self,
        elapsed_ms: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.music.collections.list.reflow.sample =
            elapsed_ms.map(std::time::Duration::from_millis);
        cx.notify();
    }

    #[cfg(feature = "capture")]
    pub fn collection_reflow_settled_for_capture(&self) -> bool {
        self.music.collections.list.reflow.settled()
    }

    #[cfg(feature = "capture")]
    pub fn library_departure_alpha_for_capture(&self) -> f32 {
        self.music.collections.list.reflow.exits.strongest_alpha()
    }

    pub(super) fn shows_library_rows(&self) -> bool {
        matches!(self.music.collections.list.layout, Layout::Rows(_))
    }

    pub(super) fn library_current_key(&self, cx: &App) -> Option<EntryKey> {
        if matches!(self.player_snapshot.status, Status::Idle) {
            return None;
        }
        let entry = self.player.read(cx).current()?;
        let scope = match &entry.playlist {
            PlaylistKey::Local(_) => Scope::Local,
            PlaylistKey::Source {
                provider,
                profile: Some(profile),
                ..
            }
            | PlaylistKey::Station {
                provider,
                profile: Some(profile),
                ..
            } => Scope::Provider {
                provider: *provider,
                profile: profile.clone(),
            },
            _ => return None,
        };
        Some(EntryKey(scope, EntryId::Source(entry.track.id.clone())))
    }

    pub(super) fn library_jump_to_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.library_current_key(cx) else {
            return;
        };
        let Some(rank) = self.music.collections.current_rank(&key) else {
            return;
        };
        self.music.collections.jump_to(rank, key);
        if let Some(focus) = self.music.collections.list.jump_focus.clone() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(super) fn library_table(&self, width: f32, tracks: bool) -> Table {
        if tracks && self.is_tracks_table() {
            return self.tracks_table_geometry(width);
        }
        let display = self
            .music_page()
            .library_tab()
            .and_then(|tab| tab.collection_kind())
            .map(|kind| self.music.collection_views.get(kind).view);
        let (max, cover) = match display {
            Some(CollectionView::Compact) => (COLLECTION_COMPACT_WIDTH, COLLECTION_COMPACT_COVER),
            Some(_) => (COLLECTION_LIST_WIDTH, COLLECTION_LIST_COVER),
            None => (width, self.track_density.cover()),
        };
        let width = AdaptiveContent::resolve(width.min(max), None).table_width();
        let columns = if tracks {
            TrackColumns::library(width, self.track_column_visibility)
        } else {
            TrackColumns {
                artist: None,
                album: None,
                source: (width >= 420.).then_some(72.),
                date: (width >= 720.).then_some(110.),
                duration: DURATION_WIDTH,
            }
        };
        Table {
            width,
            cover,
            columns,
        }
    }

    pub(in crate::ui) fn set_library_layout(&mut self, width: f32) {
        let tab = self.music_page().library_tab();
        let kind = tab.and_then(|tab| tab.collection_kind());
        let views = &self.music.collection_views;
        let display = kind.map(|kind| views.get(kind));
        let display_ready = kind.is_none_or(|kind| views.layout_ready(kind));
        let layout = if let Some(display) = display {
            match display.view {
                CollectionView::Grid if tab == Some(LibraryTab::Artists) => {
                    Layout::Grid(Grid::portraits(width))
                }
                CollectionView::Grid if tab == Some(LibraryTab::Playlists) => {
                    Layout::Grid(Grid::playlists(width))
                }
                CollectionView::Grid => Layout::Grid(Grid::new(width)),
                CollectionView::List => Layout::Rows(COLLECTION_LIST_HEIGHT),
                CollectionView::Compact => Layout::Rows(COLLECTION_COMPACT_HEIGHT),
            }
        } else {
            Layout::Rows(if self.is_tracks_table() {
                self.tracks_table_height(width)
            } else {
                self.track_density.row_height() as u16
            })
        };
        let loading =
            self.music.request.is_some() || self.music.collections.projection_position_waiting();
        self.music
            .collections
            .set_layout(layout, display_ready, loading);
    }

    fn pinned_library_header(&self) -> bool {
        self.is_tracks_table() && self.music.collections.row_len() > 0
    }

    pub(in crate::ui) fn library_view(
        &self,
        margin: f32,
        _width: f32,
        show_tabs: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let page = self.music_page();
        let layout = self.music.collections.list.layout;
        let content = self.adaptive_content(window);
        let width = content.width;
        let state = &self.music.collections.list.state;
        let view = cx.weak_entity();
        let surface = ScrollSurface::VirtualList(state.clone());
        let chrome = ScrollChrome::new(window);
        let (id, title) = match page {
            Page::Tracks => ("music-liked-page", crate::tr!("library.tracks")),
            Page::SmartPlaylist => ("smart-playlist-page", crate::tr!("library.smart-playlist")),
            _ => (
                "music-library-page",
                page.library_tab()
                    .map_or(crate::tr!("navigation.library"), |tab| tab.label()),
            ),
        };
        let short = window.viewport_size().height < px(560.);
        let group_hero = self.local_group_hero(width, content.compact() || short, cx);
        let group_hero_height = group_hero.as_ref().map(|hero| hero.expanded_height());
        let has_group_columns = group_hero.is_some()
            && matches!(layout, Layout::Rows(_))
            && self.music.collections.row_len() != 0;
        let natural_column_top = has_group_columns.then(|| group_column_top(state)).flatten();
        let visible_hero_height = group_hero
            .as_ref()
            .map_or(Pixels::ZERO, |hero| hero.height());
        let columns_top = natural_column_top.unwrap_or(visible_hero_height);
        let stuck_columns = has_group_columns && columns_top <= visible_hero_height;
        let header_cutoff = visible_hero_height
            + px(if stuck_columns {
                COLUMN_HEADER_HEIGHT
            } else {
                0.
            });
        let shell = ShellGeometry::for_workspace(window, self.docked_panel_width(window));
        let bottom_padding = shell.scroll_content_padding();
        let scrolling = FluidScrollViewport::new(
            div()
                .relative()
                .size_full()
                .when(
                    !self.music.collections.list.reflow.exits.is_empty(),
                    |body| {
                        body.child(
                            self.music
                                .collections
                                .list
                                .reflow
                                .paint_exits(!self.reduced_motion),
                        )
                    },
                )
                .child(
                    list(state.clone(), move |index, window, cx| {
                        view.update(cx, |view, cx| {
                            view.library_item(
                                index,
                                (margin, width),
                                show_tabs,
                                group_hero_height,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full()
                    .pb(px(bottom_padding)),
                ),
            surface.clone(),
            true,
            Density::Rows(layout.height()),
        )
        .when(self.is_tracks_table(), |viewport| {
            let view = cx.weak_entity();
            viewport.handle_wheel(move |window, cx| {
                let _ = view.update(cx, |view, cx| view.library_scrolled(window, cx));
            })
        });
        let scrolling = if group_hero.is_some() {
            scrolling.under_header(header_cutoff)
        } else {
            scrolling
        };
        let scrolling = div()
            .size_full()
            .child(scrolling)
            .when(has_group_columns, |body| {
                let state = state.clone();
                body.on_children_prepainted(move |_, window, _| {
                    // Filters can resize the virtual prefix. Re-align the column
                    // overlay after the list measures that real item again.
                    if group_column_top(&state) != natural_column_top {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                })
            });
        let viewport = with_list_height_hints(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(scrolling)
                .children(group_hero.and_then(|hero| {
                    self.local_group_header(hero, width + 2. * margin, margin, cx)
                }))
                .when(has_group_columns, |viewport| {
                    viewport.child(
                        div()
                            .id("library-group-columns")
                            .accessibility_id("library-group-columns")
                            .role(Role::Group)
                            .aria_label(crate::tr!("library.track-columns"))
                            .absolute()
                            .top(columns_top.max(visible_hero_height))
                            .left(px(margin))
                            .right(px(margin))
                            .child(
                                columns(self.library_table(width, true), true)
                                    .border_b_1()
                                    .border_color(surface_border()),
                            ),
                    )
                })
                .child(self.library_scrollbar(&surface, page, chrome, cx))
                .child(self.observed_scrollbar_guide(
                    surface,
                    chrome,
                    Some(Self::library_scrolled),
                    cx,
                )),
            state,
            layout.height(),
        )
        .id(id)
        .accessibility_id(id)
        .role(Role::List)
        .aria_label(title);
        if !self.pinned_library_header() {
            return viewport.into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .id("library-page-layout")
            .size_full()
            .min_h_0()
            .on_drag_move(cx.listener(Self::move_track_column))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(margin))
                    .child(self.library_header(
                        width,
                        width >= WIDE_TABLE,
                        show_tabs,
                        None,
                        window,
                        cx,
                    )),
            )
            .child(viewport)
            .into_any_element()
    }

    fn library_scrollbar(
        &self,
        surface: &ScrollSurface,
        page: Page,
        chrome: ScrollChrome,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let view = cx.weak_entity();
        let id = if page == Page::Tracks {
            "liked-scrollbar"
        } else {
            "library-scrollbar"
        };
        scrollbar_element(id, crate::tr!("library.scroll"), surface, chrome)
            .tab_index(47)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let surface = ScrollSurface::VirtualList(view.music.collections.list.state.clone());
                if let Some(target) = surface.offset_for_key(
                    &event.keystroke.key,
                    view.music.collections.list.layout.height(),
                ) {
                    view.set_scrollbar_offset(
                        &surface,
                        target,
                        Some(Self::library_scrolled),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
                if let Some(ActionData::NumericValue(value)) = data
                    && value.is_finite()
                {
                    let _ = view.update(cx, |view, cx| {
                        let surface =
                            ScrollSurface::VirtualList(view.music.collections.list.state.clone());
                        view.set_scrollbar_offset(
                            &surface,
                            px(*value as f32),
                            Some(Self::library_scrolled),
                            window,
                            cx,
                        );
                    });
                }
            })
    }

    pub(super) fn scroll_library_hero_to_top(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = &mut self.music.collections.list;
        list.pending = None;
        scroll_to_hero_top(ScrollSurface::VirtualList(list.state.clone()), window, cx);
        cx.notify();
    }

    fn library_item(
        &self,
        index: usize,
        (margin, width): (f32, f32),
        show_tabs: bool,
        group_hero_height: Option<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let wide = width >= WIDE_TABLE;
        let item = if let Some(index) = index.checked_sub(HEADER_ITEMS) {
            match self.music.collections.list.layout {
                Layout::Rows(_) => self.library_row(index, width, window, cx),
                Layout::Grid(grid) => self
                    .collection_tiles(index, grid, window, cx)
                    .into_any_element(),
            }
        } else if self.pinned_library_header() {
            div().h(px(0.)).into_any_element()
        } else {
            self.library_header(width, wide, show_tabs, group_hero_height, window, cx)
                .into_any_element()
        };
        div().w_full().px(px(margin)).child(item).into_any_element()
    }

    fn library_row(
        &self,
        index: usize,
        width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let library = &self.music.collections;
        let Some(row) = library.row_at(index) else {
            return div().h(library.list.layout.height()).into_any_element();
        };
        let entry = row.entry(library.row_sources());
        let actions = library.library_action_token();
        let artwork_span = cover_span(("library", &entry.key));
        let row_span = cover_span(("library-row", &entry.key));
        if !library.list.reflow.exits.is_empty() {
            library.list.reflow.exits.forget(row_span);
        }
        let (row_motion, row_opacity) = self.collection_motion(row_span, Surface::Row, window, cx);
        let liked = entry.liked.then(|| entry.key.0.provider());
        let track = match &entry.action {
            EntryAction::Track(key, track) => Some((key, track)),
            _ => None,
        };
        let table = self.library_table(width, track.is_some());
        let cols = table.columns;
        let tracks_table = self.is_tracks_table();
        let inline_source = !tracks_table
            && cols.source.is_none()
            && self.track_column_visibility.shows(TrackColumn::Source);
        let offline_rule = library.row_smart_offline();
        let downloaded = track.is_some() && row.downloaded;
        let availability = if offline_rule {
            Some(match row.offline_availability(library.row_sources()) {
                Some(TrackAvailability::Original) => {
                    (crate::tr!("library.offline-original"), IconName::FileAudio2)
                }
                Some(TrackAvailability::Download) => {
                    (crate::tr!("library.offline-download"), IconName::Download)
                }
                Some(TrackAvailability::Cache) => {
                    (crate::tr!("library.offline-cache"), IconName::HardDrive)
                }
                _ => (
                    crate::tr!("library.offline-unavailable"),
                    IconName::CloudOff,
                ),
            })
        } else {
            downloaded.then(|| (crate::tr!("library.downloaded"), IconName::Download))
        };
        let liked_scopes = if tracks_table {
            self.track_liked_scopes(row)
        } else {
            Vec::new()
        };
        let marks = row
            .scopes()
            .chain(&liked_scopes)
            .map(Scope::label)
            .fold(Vec::new(), |mut labels, label| {
                if !labels.contains(&label) {
                    labels.push(label);
                }
                labels
            })
            .join(", ");
        let album = track
            .and_then(|(_, track)| track.album.as_deref())
            .unwrap_or("");
        let duration = track
            .and_then(|(_, track)| track.duration)
            .map(|duration| time_label(f64::from(duration)))
            .unwrap_or_else(|| "—".into());
        let added = date_label(row.added);
        let subtitle = collection_subtitle(entry);
        let inline_attribution = [
            if track.is_some() && cols.artist.is_some() {
                ""
            } else {
                &subtitle
            },
            if track.is_some() && cols.album.is_none() {
                album
            } else {
                ""
            },
        ]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let description = [
            entry.title.as_str(),
            &subtitle,
            album,
            &marks,
            &added,
            &duration,
            availability.map_or("", |(label, _)| label),
        ]
        .into_iter()
        .filter(|text| !text.is_empty() && *text != "—")
        .collect::<Vec<_>>()
        .join(" · ");
        let local_id = match &entry.action {
            EntryAction::LocalPlaylist { id, .. } => format!("local-playlist-{id}"),
            _ => format!("library-row-{index}"),
        };
        let order = 100 + index as isize * 4;
        let play_download = downloaded && library.row_downloaded_filter();
        let activation = row
            .playback_entry(library.row_sources(), play_download)
            .action
            .clone();
        let title = entry.title.clone();
        let artwork = entry.artwork.clone();
        let current = self.music_entry_is_current(&activation, cx);
        let high_contrast = self.fluid_high_contrast(cx);
        let row_style = track_row::Style::new(cx, high_contrast);
        let playable =
            matches!(&activation, EntryAction::Track(key, track) if can_resolve(key, track));
        let selectable = track.is_some();
        let selected = library.row_is_selected(index);
        let action = activation.clone();
        let activate = Rc::new(
            move |view: &mut MainView,
                  origin: Option<Point<Pixels>>,
                  window: &mut Window,
                  cx: &mut Context<MainView>| {
                if !view
                    .music
                    .collections
                    .accepts_library_action(actions.as_ref())
                {
                    return;
                }
                if let EntryAction::Track(key, track) = &action {
                    if playable {
                        if matches!(
                            view.music.collections.location.group,
                            Some(LibraryGroup::Album { .. })
                        ) {
                            view.play_from_fluid_row(origin, window, cx, |view, _, cx| {
                                view.play_library_track(key, track, cx);
                            });
                        } else {
                            view.play_library_row(index, origin, window, cx);
                        }
                    }
                } else {
                    view.navigate_from_artwork(artwork_span, window, cx, |view, window, cx| {
                        view.activate_library_entry(
                            &action,
                            &title,
                            artwork.as_deref(),
                            window,
                            cx,
                        );
                    });
                }
            },
        );
        let description = if playable {
            crate::trf!("queue.play-title", title = description)
        } else {
            description
        };
        let queue = (!tracks_table)
            .then(|| {
                self.music_queue_button(
                    format!("studio-library-queue-{index}"),
                    order + 3,
                    &activation,
                    cx,
                )
            })
            .flatten();
        let table_queue = (tracks_table && width >= 620.)
            .then(|| {
                self.music_queue_button(
                    format!("library-queue-{index}"),
                    order + 1,
                    &activation,
                    cx,
                )
            })
            .flatten()
            .map(|action| {
                action
                    .opacity(0.)
                    .group_hover(track_row::HOVER_GROUP, |action| action.opacity(1.))
                    .focus_visible(|action| action.opacity(1.))
            });
        use crate::ui::{components::entity_link, playlist::navigation};
        let title_style = div()
            .min_w_0()
            .truncate()
            .text_size(px(fluid::text::TRACK_TITLE))
            .text_color(if track.is_some() && !playable && !current {
                secondary()
            } else {
                row_style.title(current)
            })
            .font_weight(if current {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            });
        let edge = table.cover;
        let cover = self.collection_cover(entry, edge, COVER_RADIUS);
        let cover = cover
            .when(current, |cover| {
                cover.child(row_style.cover_marker(&self.player_snapshot.status))
            })
            .when(playable, |cover| {
                row_style.cover_play_preview(("library-cover-play", index), cover, edge)
            });
        let cover = painted_fragment(
            cover,
            artwork_span,
            self.collection_motion(artwork_span, Surface::Cover, window, cx)
                .0,
        );
        let album_link = |node: Div, key, track| {
            if let Some((name, target)) = navigation::album(key, track) {
                entity_link::text(
                    node,
                    &format!("library-track-album-{index}"),
                    name,
                    (!self.destination_is_current(&target)).then_some(target),
                    order,
                    cx,
                )
            } else {
                node.child(album.to_owned()).into_any_element()
            }
        };
        let row_button = button(SharedString::from(local_id), description, order)
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(ROW_INSET))
            .gap(px(8.))
            .rounded(px(6.));
        let row_button = if tracks_table {
            row_style.row_button(row_button)
        } else {
            row_style.interaction(row_button)
        };
        let row_button = row_button
            .when(current, |button| {
                button
                    .aria_description(track_row::current_description(&self.player_snapshot.status))
            })
            .aria_selected(selected)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "a" && keystroke.modifiers.control {
                    view.music.collections.selection_all_visible(window);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .when(playable, |button| button.cursor_pointer())
            .when(play_download && !current, |button| {
                button.aria_description(crate::tr!("library.listen-offline"))
            })
            .child(cover)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(title_style.child(entry.title.clone()))
                            .when(track.is_some() && !playable, |line| {
                                line.child(div().id(("library-track-unavailable", index))
                                    .flex_none()
                                    .role(Role::Image)
                                    .aria_label(crate::tr!("player.playback-unavailable"))
                                    .tooltip(guise::tooltip(crate::tr!("player.playback-unavailable")))
                                    .child(Icon::new(IconName::VolumeX).pixel_size(px(13.)).color(secondary())))
                            })
                            .when_some(availability, |text, (label, icon)| {
                                text.child(
                                    div()
                                        .id(("library-download-mark", index))
                                        .flex_none()
                                        .tooltip(guise::tooltip(label))
                                        .when(offline_rule, |badge| {
                                            badge.flex().items_center().gap(px(4.))
                                                .text_size(px(fluid::text::CAPTION))
                                                .text_color(secondary())
                                                .child(label)
                                        })
                                        .child(Icon::new(icon).pixel_size(px(12.)).color(secondary())),
                                )
                            }),
                    )
                    .when(!inline_attribution.is_empty(), |text| {
                        let body = div()
                            .text_size(px(fluid::text::CAPTION))
                            .text_color(secondary())
                            .truncate();
                        text.child(if let Some((key, track)) = track {
                            body.flex()
                                .when(tracks_table, |body| {
                                    if width < 620. {
                                        body.gap(px(6.)).line_height(px(14.))
                                    } else {
                                        body.flex_col().gap_0().line_height(px(14.))
                                    }
                                })
                                .when(!tracks_table, |body| body.gap(px(7.)))
                                .min_w_0()
                                .when(cols.artist.is_none(), |body| {
                                    body.child(entity_link::artist_names(
                                        div().min_w_0().truncate(),
                                        &format!("library-track-artist-{index}"),
                                        key,
                                        track,
                                        order,
                                        cx,
                                    ))
                                })
                                .when(cols.album.is_none() && !album.is_empty(), |body| {
                                    body.child(album_link(div().truncate().min_w_0(), key, track))
                                })

                        } else {
                            body.child(inline_attribution)
                        })
                    }),
            )
            .when_some(track, |button, (key, track)| {
                let size = fluid::text::BODY;
                button
                    .children(
                        cols.album
                            .filter(|_| tracks_table)
                            .map(|width| album_link(column(width, "", size), key, track)),
                    )
                    .children(cols.artist.map(|width| {
                        entity_link::artist_names(
                            column(width, "", size),
                            &format!("library-track-artist-{index}"),
                            key,
                            track,
                            order,
                            cx,
                        )
                    }))
                    .children(
                        cols.album
                            .filter(|_| !tracks_table)
                            .map(|width| album_link(column(width, "", size), key, track)),
                    )
            })
            .children(cols.source.map(|width| {
                if tracks_table {
                    super::tracks::track_platform_marks(row, &liked_scopes, index, width).into_any_element()
                } else {
                    source_marks(row).flex_none().w(px(width)).overflow_hidden().into_any_element()
                }
            }))
            .when(inline_source, |button| {
                button.children(track.map(|(key, _)| {
                    let (mark, label) = match key.provider() {
                        Some(provider) => (
                            provider_mark(provider, 14.).into_any_element(),
                            provider.display_name(),
                        ),
                        None => (
                            mark("mediadeka.svg", px(14.)).into_any_element(),
                            crate::tr!("playlist.local-files"),
                        ),
                    };
                    div()
                        .id(("library-inline-source", index))
                        .flex_none()
                        .tooltip(guise::tooltip(label))
                        .child(mark)
                }))
            })
            .children(
                cols.date
                    .map(|width| column(width, added, fluid::text::CAPTION)),
            )
            .when(track.is_some(), |button| {
                button.child(column(cols.duration, duration, fluid::text::CAPTION).text_right())
            })
            .on_click(cx.listener({
                let activate = activate.clone();
                move |view, event: &ClickEvent, window, cx| {
                    let modifiers = event.modifiers();
                    if selectable
                        && matches!(event, ClickEvent::Keyboard(event) if event.button == KeyboardButton::Space)
                    {
                        view.music.collections.selection_toggle(index);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if selectable && (modifiers.control || modifiers.shift) {
                        view.music
                            .collections
                            .selection_click(index, modifiers.control, modifiers.shift);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    view.music.collections.selection_clear();
                    activate(
                        view,
                        Some(activation_position(event)),
                        window,
                        cx,
                    );
                    cx.notify();
                }
            }))
            .on_a11y_action(AccessibleAction::Click, {
                let view = cx.weak_entity();
                let activate = activate.clone();
                move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| activate(view, None, window, cx));
                }
            });
        let jump_focus = self
            .music
            .collections
            .list
            .jump
            .as_ref()
            .filter(|key| *key == &entry.key)
            .and_then(|_| self.music.collections.list.jump_focus.clone());
        let row_button = match jump_focus {
            Some(focus) => row_button.track_focus(&focus.tab_index(order)),
            None => row_button,
        };
        let likes = track.map(|(key, track)| {
            div()
                .flex()
                .items_center()
                .w(px(if tracks_table {
                    super::tracks::track_action_width(table.width)
                } else {
                    LIKE_WIDTH
                }))
                .flex_none()
                .when(tracks_table, |actions| {
                    actions.justify_end().gap(px(6.)).pr(px(ROW_INSET))
                })
                .when(!tracks_table, |actions| {
                    actions.child(self.like_control_with_mark(
                        SharedString::from(format!("library-like-{index}")),
                        order + 1,
                        key,
                        track,
                        liked.as_slice(),
                        cx,
                    ))
                })
                .when(tracks_table, |actions| {
                    actions
                        .children(table_queue)
                        .child(self.like_control_with_mark(
                            SharedString::from(format!("library-like-{index}")),
                            order + 2,
                            key,
                            track,
                            liked.as_slice(),
                            cx,
                        ))
                })
                .child(self.playlist_menu_trigger(
                    SharedString::from(format!("library-track-menu-{index}")),
                    crate::trf!("track.actions-title", title = track.title),
                    IconName::Ellipsis,
                    order + if tracks_table { 3 } else { 2 },
                    MenuKind::LibraryTrack(index),
                    cx,
                ))
        });
        let collection_pin = track.is_none().then(|| {
            div()
                .flex()
                .flex_none()
                .justify_end()
                .w(px(COLLECTION_TAIL))
                .pr(px(ROW_INSET))
                .children(self.collection_pin_control(
                    entry,
                    format!("collection-row-pin-{index}"),
                    order + 1,
                    cx,
                ))
        });
        let row = div()
            .id(("library-track-surface", index))
            .relative()
            .when(playable, |row| row.group(track_row::HOVER_GROUP))
            .when(track.is_none(), |row| row.group(PIN_GROUP))
            .flex()
            .items_center()
            .h(library.list.layout.height())
            .w_full()
            .opacity(row_opacity)
            .max_w(px(table.width))
            .when(!tracks_table || high_contrast, |row| {
                row.border_b_1()
                    .border_color(gpui::Hsla::from(rgb(fluid::RULE)).alpha(0.18))
            })
            .child(row_button)
            .children(likes)
            .children(collection_pin)
            .when(tracks_table, |row| {
                row.rounded(px(track_row::RADIUS))
                    .hover(move |row| row.bg(row_style.hover_fill()))
            })
            .when(track.is_some() && !tracks_table, |row| {
                row.child(div().w(px(QUEUE_CONTROL)).flex_none().children(queue))
            })
            .children(self.prefetch_visibility_probe(entry_target(entry)));
        let row = row.when(selected, |row| row.bg(row_style.selection_fill()));
        let row = if selected {
            row_style.selected(row)
        } else {
            row
        };
        let row = row_style.surface(row, current);
        let flash = self
            .music
            .collections
            .list
            .jump_flash
            .as_ref()
            .filter(|(key, _)| key == &entry.key)
            .map(|(_, serial)| *serial)
            .filter(|_| {
                !self.reduced_motion && !cx.reduce_motion() && !self.fluid_high_contrast(cx)
            });
        let row = match flash {
            Some(serial) => {
                let fill = row_style.fill();
                let base = if selected {
                    row_style.selection_fill().a
                } else if current {
                    fill.a
                } else {
                    0.
                };
                row.with_animation(
                    ("library-jump-flash", serial),
                    Animation::new(MOTION.page()),
                    move |row, progress| row.bg(fill.alpha(base + (0.45 - base) * (1. - progress))),
                )
                .into_any_element()
            }
            None => row.into_any_element(),
        };
        painted_fragment(row, row_span, row_motion)
    }

    pub(in crate::ui) fn library_queue_recording(&self, index: usize) -> Option<QueueEntry> {
        let library = &self.music.collections;
        let row = library.row_at(index)?;
        let entry = row.playback_entry(library.row_sources(), library.row_downloaded_filter());
        let EntryAction::Track(key, track) = &entry.action else {
            return None;
        };
        Some(super::super::detail::object_entry(key, index, track))
    }

    pub(in crate::ui) fn play_library_menu_track(
        &mut self,
        rank: usize,
        entry: QueueEntry,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.music.collections.library_pages.is_some()
            && !matches!(
                self.music.collections.location.group,
                Some(LibraryGroup::Album { .. })
            )
        {
            self.play_library_row(rank, None, window, cx);
        } else {
            self.play_library_track(&entry.playlist, &entry.track, cx);
        }
    }

    pub(in crate::ui) fn library_recordings(&self, index: usize) -> Vec<QueueEntry> {
        self.music
            .collections
            .row_at(index)
            .into_iter()
            .flat_map(|row| row.entries())
            .filter_map(|entry| {
                let EntryAction::Track(key, track) = &entry.action else {
                    return None;
                };
                Some(super::super::detail::object_entry(key, index, track))
            })
            .collect()
    }

    pub(in crate::ui) fn library_recording(&self, index: usize) -> Option<QueueEntry> {
        let library = &self.music.collections;
        let row = library.row_at(index)?;
        let entry = row.entry(library.row_sources());
        let EntryAction::Track(key, track) = &entry.action else {
            return None;
        };
        Some(super::super::detail::object_entry(key, index, track))
    }

    pub(in crate::ui) fn library_local_recording_rank(&self, path: &str) -> Option<usize> {
        self.music
            .collections
            .row_rank(&EntryKey(Scope::Local, EntryId::Source(path.to_owned())))
    }

    pub(in crate::ui) fn activate_library_entry(
        &mut self,
        action: &EntryAction,
        title: &str,
        artwork: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            EntryAction::Track(key, track) => {
                if let Some(target) = crate::ui::playlist::navigation::track_target(key, track) {
                    self.open_music_target(target, window, cx);
                } else {
                    self.play_library_track(key, track, cx);
                }
            }
            EntryAction::Object {
                profile,
                object,
                item,
            } if object.kind == crate::music::ObjectKind::Playlist => {
                self.open_music_item(object.provider, Some(profile), item.clone(), window, cx);
            }
            EntryAction::Object {
                profile, object, ..
            } => self.open_music_target(
                MusicTarget {
                    object: object.clone(),
                    profile: Some(profile.clone()),
                    title: title.to_owned(),
                    artwork: artwork.map(str::to_owned),
                },
                window,
                cx,
            ),
            EntryAction::LocalPlaylist { id, .. } => {
                self.show_playlist(Target::local(*id, title.to_owned()), window, cx);
            }
            EntryAction::LocalGroup(group) => self.open_library_group(group.clone(), window, cx),
        }
    }

    pub(in crate::ui) fn play_library_track(
        &mut self,
        key: &crate::playlist::PlaylistKey,
        track: &crate::playlist::PlaylistTrack,
        cx: &mut Context<Self>,
    ) {
        if !self.play_local_album_track(track, cx) {
            self.play_music_tracks([(key.clone(), track)], PlaybackAction::Play, cx);
        }
    }
}

pub(super) fn date_label(date: Option<i64>) -> String {
    let pattern = match crate::localization::active() {
        crate::localization::Locale::Russian => "%d.%m.%Y",
        crate::localization::Locale::English => "%m/%d/%Y",
    };
    date.and_then(|value| chrono::DateTime::from_timestamp(value, 0))
        .map(|value| value.format(pattern).to_string())
        .unwrap_or_else(|| "—".into())
}

fn column(width: f32, text: impl Into<SharedString>, size: f32) -> Div {
    let text = text.into();
    div()
        .w(px(width))
        .flex_none()
        .truncate()
        .text_size(px(size))
        .text_color(secondary())
        .when(!text.is_empty(), |column| column.child(text))
}

pub(super) fn source_marks(row: &LibraryRow) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .children(row.scopes().map(|source| match source {
            Scope::Local => mark("mediadeka.svg", px(14.)).into_any_element(),
            Scope::Provider { provider, .. } => provider_mark(*provider, 14.).into_any_element(),
        }))
}

pub(super) struct Table {
    pub(super) width: f32,
    pub(super) cover: f32,
    pub(super) columns: TrackColumns,
}

pub(super) fn columns(table: Table, tracks: bool) -> Div {
    let cols = table.columns;
    let inset = ROW_INSET + BUTTON_BORDER;
    let action_width = if tracks {
        super::tracks::track_action_width(table.width)
    } else {
        COLLECTION_TAIL
    };
    let caption = fluid::text::CAPTION;
    div()
        .h(px(COLUMN_HEADER_HEIGHT))
        .w_full()
        .max_w(px(table.width))
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(inset))
        .pr(px(inset + action_width))
        .child(div().w(px(table.cover)).flex_none())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(caption))
                .text_color(secondary())
                .child(crate::tr!("library.title-column")),
        )
        .when(tracks, |row| {
            row.children(
                cols.artist
                    .map(|width| column(width, crate::tr!("library.artist-column"), caption)),
            )
            .children(
                cols.album
                    .map(|width| column(width, crate::tr!("track.album"), caption)),
            )
        })
        .children(
            cols.source
                .map(|width| column(width, crate::tr!("library.services-column"), caption)),
        )
        .children(
            cols.date
                .map(|width| column(width, crate::tr!("track.added"), caption)),
        )
        .when(tracks, |row| {
            row.child(
                column(
                    cols.duration,
                    crate::tr!("library.duration-column"),
                    caption,
                )
                .text_right(),
            )
        })
}

fn group_column_top(state: &ListState) -> Option<Pixels> {
    state
        .bounds_for_item(0)
        .map(|bounds| bounds.bottom() - state.viewport_bounds().top() - px(COLUMN_HEADER_HEIGHT))
}

#[cfg(feature = "capture")]
impl MainView {
    #[cfg(test)]
    pub(in crate::ui) fn library_scrollbar_for_test(
        &self,
        window: &Window,
    ) -> Option<(gpui::Bounds<Pixels>, Pixels)> {
        ScrollSurface::VirtualList(self.music.collections.list.state.clone())
            .track_for_capture(ScrollChrome::new(window))
    }

    pub fn first_library_row_for_capture(&self) -> Option<gpui::Point<Pixels>> {
        self.music
            .collections
            .list
            .state
            .bounds_for_item(HEADER_ITEMS)
            .map(|bounds| bounds.center())
    }

    pub fn scroll_library_home_for_capture(&mut self, cx: &mut Context<Self>) {
        self.music.collections.list.state.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: Pixels::ZERO,
        });
        cx.notify();
    }

    pub fn reveal_library_track_for_capture(
        &mut self,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let rank = self.library_rank_of_title_for_capture(title)?;
        self.music
            .collections
            .list
            .state
            .scroll_to_reveal_item(HEADER_ITEMS + rank);
        cx.notify();
        Some(rank)
    }

    pub fn reveal_album_rows_for_capture(&mut self, rows: bool, cx: &mut Context<Self>) {
        let library = &mut self.music.collections;
        library.reveal();
        if rows {
            library.list.state.scroll_to(ListOffset {
                item_ix: HEADER_ITEMS,
                offset_in_item: Pixels::ZERO,
            });
        }
        cx.notify();
    }

    pub fn liked_viewport_for_capture(&self) -> gpui::Bounds<Pixels> {
        self.music.collections.list.state.viewport_bounds()
    }

    pub fn smart_column_top_for_capture(&self) -> Option<Pixels> {
        self.music
            .collections
            .list
            .state
            .bounds_for_item(0)
            .map(|header| header.bottom() - px(COLUMN_HEADER_HEIGHT))
    }

    pub fn library_scroll_bounds_for_capture(&self) -> (gpui::Bounds<Pixels>, f32, f32) {
        let surface = ScrollSurface::VirtualList(self.music.collections.list.state.clone());
        (
            surface.viewport(),
            surface.offset().into(),
            surface.extent().into(),
        )
    }

    pub fn liked_audit_for_capture(&self) -> serde_json::Value {
        let library = &self.music.collections;
        let offset = library.list.state.logical_scroll_top();
        let bounds = library.list.state.viewport_bounds();
        serde_json::json!({
            "pending": self.music_request_pending() || library.projection_loading(),
            "error": library.collection_error(),
            "sources_with_errors": library.errors.keys().map(|provider| provider.as_str()).collect::<Vec<_>>(),
            "tracks": library.row_len(),
            "downloaded": library.results.downloaded,
            "first_added": library.results.first_added,
            "counts": library.results.scope_counts.iter().map(|(scope, count)| {
                let key = match scope {
                    Scope::Local => "local".to_owned(),
                    Scope::Provider { provider, profile } =>
                        format!("{}:{profile}", provider.as_str()),
                };
                (key, *count)
            }).collect::<std::collections::BTreeMap<_, _>>(),
            "query": library.location.query,
            "sources": library.location.sources.iter().map(Scope::label).collect::<Vec<_>>(),
            "only_downloaded": library.location.downloaded,
            "sort": library.location.sort.label(),
            "album_view": (self.music_page() == Page::Albums).then_some(match library.list.layout {
                Layout::Rows(_) => "list",
                Layout::Grid(_) => "tiles",
            }),
            "columns": library.list.layout.columns(),
            "first_item": offset.item_ix,
            "offset_in_item_dip": f32::from(offset.offset_in_item),
            "viewport_width_dip": f32::from(bounds.size.width),
            "viewport_height_dip": f32::from(bounds.size.height),
        })
    }
}
