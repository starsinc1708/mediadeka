use crate::tr;

use super::{Content, MainView, OpenPlaylist, SourceFailure};
use crate::ui::components::{
    content_state::{
        ContentActivity, ContentAvailability, ContentPresentation, NoticeTone, empty_state,
    },
    scroll_viewport::{Density, FluidScrollViewport},
    scrollbar::{ScrollChrome, ScrollSurface, with_list_height_hints},
};
use crate::ui::design_system::adaptive_layout::{AdaptiveContent, TrackColumns};
use crate::ui::design_system::controls::ControlVariant;
use crate::ui::fluid_glass::{ShellGeometry, tokens::space};
use crate::ui::music::detail::sticky_hero::CollapsingMediaHero;
use crate::ui::music::detail_style::HeroSize;
use crate::ui::theme::playlist::{INK_SECONDARY, metrics};
use crate::{
    appearance::{PlaylistColumn, TrackDensity},
    playlist::PlaylistKey,
    storage::LocalChange,
};
use gpui::{
    AnyElement, Context, Div, IntoElement, Pixels, Role, Window, div, list, prelude::*, px, rgb,
};
use guise::{Button, IconName, Size, Variant};

pub(super) const PREFIX_ROWS: usize = 2;
pub(super) const TOOLBAR_ITEM: usize = 1;
const COMPACT_HEIGHT: f32 = 560.;
pub(super) const PINNED_SEARCH_ROW: f32 = 36.;

fn compact_workspace(window: &Window, adaptive: Option<AdaptiveContent>) -> bool {
    window.viewport_size().height < px(COMPACT_HEIGHT)
        || adaptive.is_some_and(|layout| layout.compact())
}

pub(super) fn column_header_height(compact: bool) -> f32 {
    if compact { 24. } else { 28. }
}

fn playlist_hero_size(width: f32, compact: bool) -> HeroSize {
    let mut hero = HeroSize::catalog(width, compact);
    if !compact {
        hero.cover = hero.cover.clamp(160., 200.);
        hero.vertical_inset = space::LG;
    }
    hero
}

fn pinned_toolbar_height(compact: bool) -> Pixels {
    px(PINNED_SEARCH_ROW + column_header_height(compact))
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) margin: f32,
    pub(super) width: f32,
    pub(super) cover: f32,
    pub(super) title_size: f32,
    pub(super) artist: Option<f32>,
    pub(super) album: Option<f32>,
    pub(super) added: Option<f32>,
    pub(super) album_available: bool,
    pub(super) date_available: bool,
    pub(super) duration: f32,
    pub(super) index_width: Option<f32>,
    pub(super) cell_gap: f32,
    pub(super) compact: bool,
    pub(super) fluid_hero: Option<HeroSize>,
    pub(super) fluid_ledger: bool,
    pub(super) row_height: f32,
    pub(super) row_cover: f32,
    table_width: Option<f32>,
}

impl Layout {
    /// Fluid Glass uses the current content width for its column availability.
    fn new(width: f32, columns_width: f32, margin: f32, window: &Window, view: &MainView) -> Self {
        let adaptive = Some(view.adaptive_content(window));
        let compact = compact_workspace(window, adaptive);
        let usable_width = (width - 2. * margin).min(columns_width).max(0.);
        let table_width = adaptive.map(|layout| layout.table_width().min(usable_width));
        let columns = table_width.map(|width| TrackColumns::playlist(width, Default::default()));
        let album_available =
            columns.map_or(columns_width >= 760., |columns| columns.album.is_some());
        let date_available =
            columns.map_or(columns_width >= 935., |columns| columns.date.is_some());
        let columns = columns.map(|columns| columns.with_visibility(view.track_column_visibility));
        let narrow = usable_width < 560.;
        let fluid_hero = adaptive.map(|content| playlist_hero_size(content.width, compact));
        let fluid_ledger = !compact && usable_width >= 1280.;
        let widths = view.playlist.column_widths;
        let mut room = (table_width.unwrap_or(usable_width) - 330.).max(0.);
        let duration = if narrow {
            44.
        } else {
            let width = widths
                .width(PlaylistColumn::Duration)
                .unwrap_or_else(|| columns.map_or(57., |columns| columns.duration));
            room -= (width - 44.).max(0.);
            width
        };
        let mut fitted = |column: PlaylistColumn, default: Option<f32>| {
            let default = default?;
            let width = widths.width(column).unwrap_or(default).min(room);
            if width < f32::from(column.width_bounds().0) {
                return None;
            }
            room -= width;
            Some(width)
        };
        let artist = fitted(
            PlaylistColumn::Artist,
            columns.and_then(|columns| columns.artist),
        );
        let album = fitted(
            PlaylistColumn::Album,
            columns.and_then(|columns| columns.album),
        );
        let added = fitted(
            PlaylistColumn::Date,
            columns.and_then(|columns| columns.date),
        );
        Self {
            margin,
            width,
            cover: fluid_hero.map_or(0., |hero| hero.cover),
            title_size: fluid_hero.map_or(0., |hero| hero.title),
            artist,
            album: album.filter(|_| album_available),
            added: added.filter(|_| date_available),
            album_available,
            date_available,
            duration,
            index_width: (!narrow).then_some(28.),
            cell_gap: if narrow { space::XS } else { metrics::PAD },
            compact,
            fluid_hero,
            fluid_ledger,
            row_height: view.track_density.row_height(),
            row_cover: view
                .track_density
                .cover()
                .min(if narrow { 32. } else { 44. }),
            table_width,
        }
    }

    fn inset(self, element: impl IntoElement) -> Div {
        div().w_full().px(px(self.margin)).child(element)
    }

    fn table_inset(self, element: impl IntoElement) -> Div {
        self.inset(
            div()
                .w_full()
                .when_some(self.table_width, |table, width| table.max_w(px(width)))
                .child(element),
        )
    }

    pub(super) fn cells(self) -> Div {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(self.cell_gap))
            .px(px(metrics::PAD))
    }
}

impl OpenPlaylist {
    pub(super) fn follows_folder(&self) -> bool {
        self.snapshot()
            .is_some_and(|snapshot| snapshot.folder_online.is_some())
    }

    pub(super) fn is_empty_local(&self) -> bool {
        matches!(self.target.key, PlaylistKey::Local(_))
            && self
                .playlist()
                .is_some_and(|playlist| playlist.tracks.is_empty())
    }

    pub(super) fn presentation(&self) -> ContentPresentation {
        let has_snapshot = self.snapshot().is_some();
        let notice = match &self.content {
            Content::Error(_) => Some(NoticeTone::Error),
            _ => self.refresh_error.as_ref().map(|_| NoticeTone::Warning),
        };
        ContentPresentation::resolve(
            ContentAvailability::from(has_snapshot),
            ContentActivity::new(
                matches!(self.content, Content::Loading) || self.request.is_some(),
                notice,
            ),
        )
    }

    fn shows_track_toolbar(&self) -> bool {
        self.snapshot().is_some() && !self.is_empty_local()
    }
}

impl MainView {
    pub(in crate::ui) fn apply_track_density(&mut self, density: TrackDensity) {
        if self.track_density != density {
            self.track_density = density;
            let ui = &mut self.playlist;
            let mut anchor = ui.list.logical_scroll_top();
            let height = px(density.row_height());
            if anchor.item_ix >= PREFIX_ROWS {
                anchor.offset_in_item *= f32::from(height) / f32::from(ui.row_height);
            }
            ui.row_height = height;
            let count = ui.list.item_count();
            ui.list.splice_focusable(
                0..count,
                (0..count).map(|i| {
                    i.checked_sub(PREFIX_ROWS)
                        .and_then(|i| ui.row_focus.get(i))
                        .cloned()
                }),
            );
            ui.list.clone().with_uniform_item_height(ui.row_height);
            ui.list.scroll_to(anchor);
        }
    }

    pub(in crate::ui) fn choose_track_density(
        &mut self,
        density: TrackDensity,
        cx: &mut Context<Self>,
    ) {
        if self.track_density != density {
            self.apply_track_density(density);
            self.persist_appearance(LocalChange::TrackDensity(density), cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn focus_playlist_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .playlist
            .open
            .as_ref()
            .is_some_and(OpenPlaylist::shows_track_toolbar)
        {
            if let Some(offset) = self.playlist.filter_anchor.get() {
                self.playlist.list.scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: offset,
                });
            }
            self.playlist
                .search
                .update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
        }
    }

    pub(in crate::ui) fn playlist_viewport(
        &self,
        width: f32,
        columns_width: f32,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let layout = Layout::new(width, columns_width, margin, window, self);
        let open = self.playlist.open.as_ref();
        let collapsing =
            layout.fluid_hero.is_some() && open.is_some_and(OpenPlaylist::shows_track_toolbar);
        div().flex().flex_1().min_h_0().w_full().relative().child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .children(
                    self.spotify_playlist_editor(window, cx)
                        .map(|editor| layout.inset(editor)),
                )
                .when(collapsing, |column| {
                    column.children(self.local_editor(cx).map(|editor| editor.pb(px(12.))))
                })
                .when_some(open.filter(|_| collapsing), |column, open| {
                    column.children(
                        self.playlist_hero_notices(open, cx)
                            .map(|notices| layout.inset(notices)),
                    )
                })
                .child(self.playlist_table(layout, window, cx)),
        )
    }

    fn playlist_table(
        &self,
        layout: Layout,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let state = &self.playlist.list;
        let hero = self.playlist_media_hero(layout.fluid_hero, cx);
        let toolbar_height = pinned_toolbar_height(layout.compact);
        let top_inset = hero.map_or(Pixels::ZERO, |hero| hero.height() + toolbar_height);
        self.playlist.filter_anchor.set(
            hero.filter(|_| state.logical_scroll_top().item_ix > 0)
                .map(|hero| hero.expanded_height() - hero.height()),
        );
        let surface = ScrollSurface::VirtualList(state.clone());
        let chrome = ScrollChrome::new(window);
        let shell = ShellGeometry::for_workspace(window, self.docked_panel_width(window));
        let mut bottom_padding = shell.scroll_content_padding();
        if self.playlist.is_filtered()
            && let Some(open) = self.playlist.open.as_ref()
        {
            // A short result set must not pull the hidden hero back above the
            // focused filter. Reserve the rest of the viewport below the rows.
            let rows_height = layout.row_height * open.visible.len().max(1) as f32;
            let viewport_height = f32::from(state.viewport_bounds().size.height);
            bottom_padding = bottom_padding.max(viewport_height - rows_height);
        }
        with_list_height_hints(div(), state, px(layout.row_height))
            .id("playlist-viewport")
            .on_drag_move(cx.listener(Self::move_playlist_column))
            .accessibility_id("playlist-viewport")
            .role(Role::List)
            .aria_label(tr!("playlist.tracks-label"))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .w_full()
            .overflow_hidden()
            .child(
                FluidScrollViewport::new(
                    list(state.clone(), move |index, window, cx| {
                        view.update(cx, |view, cx| {
                            view.playlist_item(index, layout, hero, window, cx)
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full()
                    .pb(px(bottom_padding)),
                    surface.clone(),
                    true,
                    Density::Rows(px(layout.row_height)),
                )
                .under_header(top_inset),
            )
            .child(
                self.prefetch_after_list_layout(
                    state.clone(),
                    PREFIX_ROWS,
                    self.playlist
                        .open
                        .as_ref()
                        .map_or(0, |open| open.visible.len()),
                    top_inset,
                    Self::prefetch_playlist_window,
                    cx,
                ),
            )
            .children(
                hero.zip(self.playlist.open.as_ref())
                    .map(|(hero, open)| self.playlist_hero(open, layout, Some(hero), cx)),
            )
            .children(hero.map(|hero| {
                div()
                    .absolute()
                    .top(hero.height())
                    .left_0()
                    .right_0()
                    .h(toolbar_height)
                    .child(layout.table_inset(self.playlist_toolbar(layout, window, cx)))
            }))
            .child(super::scrollbar::scrollbar(cx, &surface, chrome).tab_index(38))
            .child(self.scrollbar_guide(surface, chrome, cx))
    }

    fn prefetch_playlist_window(
        &mut self,
        rows: std::ops::Range<usize>,
        backwards: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let (covers, targets) = self
            .playlist
            .open
            .as_ref()
            .and_then(|open| {
                let tracks = &open.playlist()?.tracks;
                let mut rows = open.visible.get(rows)?.to_vec();
                if backwards {
                    rows.reverse();
                }
                let entries = rows.into_iter().map(|index| &tracks[index]);
                let covers = entries
                    .clone()
                    .filter_map(|track| track.artwork.clone())
                    .collect();
                let targets = entries
                    .flat_map(|track| {
                        super::navigation::row_prefetch_targets(&open.target.key, track)
                    })
                    .collect::<Vec<_>>();
                Some((covers, targets))
            })
            .unwrap_or_default();
        let artwork = crate::ui::components::artwork::ArtworkPrefetch::PlaylistRow(
            self.track_density.cover(),
        );
        self.prefetch_list_window(covers, targets, scale, artwork, cx);
    }

    pub(in crate::ui) fn playlist_hero_light(&self, window: &Window, cx: &Context<Self>) -> f32 {
        self.playlist_collapsing_hero(window, cx)
            .map_or(1., |hero| hero.hero_light())
    }

    pub(in crate::ui) fn playlist_collapsing_hero(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<CollapsingMediaHero> {
        let adaptive = self.adaptive_content(window);
        let compact = compact_workspace(window, Some(adaptive));
        self.playlist.open.as_ref()?.playlist()?;
        self.playlist_media_hero(Some(playlist_hero_size(adaptive.width, compact)), cx)
    }

    #[cfg(feature = "capture")]
    pub fn playlist_scroll_content_bounds_for_capture(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Bounds<Pixels> {
        let mut bounds = self.playlist.list.viewport_bounds();
        if let Some(hero) = self.playlist_collapsing_hero(window, cx) {
            let compact = compact_workspace(window, Some(self.adaptive_content(window)));
            let inset = (hero.height() + pinned_toolbar_height(compact)).min(bounds.size.height);
            bounds.origin.y += inset;
            bounds.size.height -= inset;
        }
        bounds
    }

    fn playlist_media_hero(
        &self,
        metrics: Option<HeroSize>,
        cx: &Context<Self>,
    ) -> Option<CollapsingMediaHero> {
        let metrics = metrics?;
        if !self.playlist.open.as_ref()?.shows_track_toolbar() {
            return None;
        }
        let height = metrics.expanded_height();
        let offset = self.playlist.list.logical_scroll_top();
        Some(CollapsingMediaHero::new(
            height,
            metrics.cover,
            metrics.title,
            if offset.item_ix == 0 {
                offset.offset_in_item
            } else {
                px(height)
            },
            self.reduced_motion || self.fluid_high_contrast(cx),
        ))
    }

    fn playlist_item(
        &self,
        index: usize,
        layout: Layout,
        hero: Option<CollapsingMediaHero>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(open) = &self.playlist.open else {
            return div().into_any_element();
        };
        if index == 0 {
            return if let Some(hero) = hero {
                div().h(hero.expanded_height()).into_any_element()
            } else {
                layout
                    .inset(self.playlist_hero(open, layout, None, cx))
                    .into_any_element()
            };
        }
        if index == TOOLBAR_ITEM {
            return layout
                .table_inset(
                    self.playlist_intro(open, layout, hero.is_some(), window, cx)
                        .when(hero.is_some(), |intro| {
                            intro.pt(pinned_toolbar_height(layout.compact))
                        }),
                )
                .into_any_element();
        }
        let Some(snapshot) = open.snapshot() else {
            return div().into_any_element();
        };
        let playlist = &snapshot.playlist;
        let Some(&original) = open.visible.get(index - PREFIX_ROWS) else {
            if playlist.tracks.len() == 1 && self.playlist.projected_removed_track(open).is_some() {
                return div().into_any_element();
            }
            let filtered = self.playlist.is_filtered() && !playlist.tracks.is_empty();
            let title = if self
                .playlist
                .file_filter
                .as_ref()
                .is_some_and(|filter| filter.unavailable.is_none())
            {
                tr!("playlist.checking-files")
            } else if matches!(open.content, Content::Partial { .. }) {
                tr!("playlist.no-loaded-matches")
            } else if playlist.tracks.is_empty() && snapshot.folder_online == Some(false) {
                tr!("playlist.folder.connect-drive")
            } else if playlist.tracks.is_empty() && open.follows_folder() {
                tr!("playlist.folder.add-audio")
            } else if playlist.tracks.is_empty() {
                tr!("playlist.no-tracks")
            } else {
                tr!("playlist.no-search-matches")
            };
            let empty = empty_state(
                "playlist-empty",
                title,
                None,
                if filtered {
                    IconName::Search
                } else {
                    IconName::ListMusic
                },
                cx,
            )
            .when(filtered, |empty| {
                empty.child(
                    ControlVariant::TextAction
                        .text_button(
                            Button::new("playlist-clear-search", tr!("search.clear"))
                                .size(Size::Xs)
                                .tab_order(39),
                            self.glass_controls(cx),
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.playlist.clear_filters(cx);
                            view.playlist
                                .search
                                .update(cx, |field, cx| field.focus(window, cx));
                            view.reset_list_prefetch(cx);
                            cx.notify();
                        })),
                )
            });
            return layout.table_inset(empty).into_any_element();
        };
        let track = &playlist.tracks[original];
        let player = &self.player_snapshot;
        let matching_recording = self
            .player
            .read(cx)
            .recording_status(&open.target.key, track)
            .is_some();
        let same_snapshot = player.key.as_ref() == Some(&open.target.key)
            && player.playlist_revision == snapshot.revision;
        let active = matching_recording
            && (!same_snapshot || player.identifies(&open.target.key, snapshot.revision, original));
        let selected = if self.playlist.selection.is_empty() {
            open.selected == Some(original)
        } else {
            self.playlist.selection.contains(original)
        };
        layout
            .table_inset(self.playlist_row(
                (original, index - PREFIX_ROWS),
                track,
                layout,
                active,
                selected,
                cx,
            ))
            .into_any_element()
    }

    fn playlist_intro(
        &self,
        open: &OpenPlaylist,
        layout: Layout,
        pinned_toolbar: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let presentation = open.presentation();
        match &open.content {
            Content::Loading => div().children(presentation.render_status(
                "playlist-loading",
                tr!("playlist.loading"),
                None,
                cx,
            )),
            Content::Error(error) => {
                let action =
                    self.playlist_error_action("playlist-retry", &open.target.key, error, cx);
                div().children(
                    presentation
                        .render_status("playlist-unavailable", error.message.clone(), None, cx)
                        .map(|status| status.child(action)),
                )
            }
            Content::Loaded(_) | Content::Partial { .. } => div()
                .when(!pinned_toolbar, |intro| {
                    intro.children(self.local_editor(cx).map(|editor| editor.pb(px(space::SM))))
                })
                .when(!pinned_toolbar && open.shows_track_toolbar(), |intro| {
                    intro.child(self.playlist_toolbar(layout, window, cx))
                })
                .when(
                    presentation == ContentPresentation::Refreshing && !open.shows_track_toolbar(),
                    |intro| {
                        intro.children(presentation.render_status(
                            "playlist-refreshing",
                            tr!("playlist.refreshing"),
                            None,
                            cx,
                        ))
                    },
                )
                .when_some(open.refresh_error.as_ref(), |intro, error| {
                    let status = presentation.render_status(
                        "playlist-refresh-error",
                        error.message.clone(),
                        None,
                        cx,
                    );
                    intro.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::SM))
                            .children(status)
                            .child(self.playlist_error_action(
                                "playlist-refresh-retry",
                                &open.target.key,
                                error,
                                cx,
                            )),
                    )
                }),
        }
    }

    fn playlist_error_action(
        &self,
        button_id: &'static str,
        key: &PlaylistKey,
        error: &SourceFailure,
        cx: &Context<Self>,
    ) -> Button {
        let action = if let Some(provider) = key.provider().filter(|_| error.needs_sign_in) {
            self.provider_recovery_action("playlist-connect", provider, 34, cx)
                .variant(Variant::Light)
        } else {
            Button::new(button_id, tr!("action.retry"))
                .variant(Variant::Subtle)
                .color(gpui::Hsla::from(rgb(INK_SECONDARY)))
                .tab_order(34)
                .on_click(cx.listener(|view, _, _, cx| view.refresh_playlist(cx)))
        };
        ControlVariant::TextAction.text_button(action.size(Size::Xs), self.glass_controls(cx))
    }
}
