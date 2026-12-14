mod filters;

use std::cell::Cell;

use gpui::{
    Animation, AnimationExt, Context, CursorStyle, Div, DragMoveEvent, FocusHandle, KeyDownEvent,
    Role, Window, div, prelude::*, px,
};
use guise::{Icon, IconName};

use crate::{
    appearance::TrackDensity,
    music::{
        library::{EntryAction, LibraryRow, LibrarySort, Scope},
        likes::LikeIdentity,
    },
    providers::ProviderId,
    ui::{
        Escape, MainView,
        assets::{colored_mark, colored_provider_mark},
        components::{
            Activate, button,
            overlay::{self, MenuLayout},
        },
        design_system::{
            adaptive_layout::TrackColumns,
            controls::{ControlState, ControlVariant},
            motion::{MOTION, out_cubic},
        },
        fluid_glass::tokens,
        music::search_box,
        theme::{secondary, surface_border},
        workspace::Page,
    },
};

use super::list::{BUTTON_BORDER, COLUMN_HEADER_HEIGHT, ROW_INSET, Table};

const WIDE_ACTION_WIDTH: f32 = 105.;
const COMPACT_ACTION_WIDTH: f32 = 72.;

pub(super) fn track_action_width(width: f32) -> f32 {
    if width < 620. {
        COMPACT_ACTION_WIDTH
    } else {
        WIDE_ACTION_WIDTH
    }
}

const SORTS: [(LibrarySort, &str, &str); 4] = [
    (
        LibrarySort::Recent,
        "track-sort-recent",
        "library.sort-date",
    ),
    (
        LibrarySort::Title,
        "track-sort-title",
        "library.sort-alphabetical",
    ),
    (
        LibrarySort::Artist,
        "track-sort-artist",
        "library.artist-column",
    ),
    (LibrarySort::Album, "track-sort-album", "track.album"),
];
const FORMATS: [(bool, &str, &str, IconName); 2] = [
    (
        true,
        "tracks-compact",
        "library.layout-compact",
        IconName::AlignJustify,
    ),
    (false, "tracks-list", "library.layout-list", IconName::List),
];

#[derive(Clone, Copy)]
enum Column {
    Album,
    Artist,
    Source,
    Duration,
}

impl Column {
    fn label(self) -> &'static str {
        match self {
            Self::Album => crate::tr!("track.album"),
            Self::Artist => crate::tr!("library.artists"),
            Self::Source => crate::tr!("library.services-column"),
            Self::Duration => crate::tr!("library.duration-column"),
        }
    }

    fn width_range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Album | Self::Artist => 88. ..=520.,
            Self::Source => 32. ..=182.,
            Self::Duration => 40. ..=140.,
        }
    }
}

pub(super) struct ResizeColumn {
    column: Column,
    width: f32,
    start: Cell<f32>,
}

pub(in crate::ui::music) struct TrackTable {
    widths: [f32; 4],
    compact: Option<bool>,
    filters_open: bool,
    filters_anchor: overlay::TriggerBounds,
    filters_trigger: FocusHandle,
    filters_first: FocusHandle,
    #[cfg(feature = "capture")]
    search_bounds: overlay::TriggerBounds,
}

impl TrackTable {
    pub(in crate::ui::music) fn new(cx: &Context<MainView>) -> Self {
        Self {
            widths: [220., 205., 104., 52.],
            compact: None,
            filters_open: false,
            filters_anchor: overlay::TriggerBounds::default(),
            filters_trigger: cx.focus_handle().tab_index(32).tab_stop(true),
            filters_first: cx.focus_handle().tab_index(33).tab_stop(true),
            #[cfg(feature = "capture")]
            search_bounds: overlay::TriggerBounds::default(),
        }
    }
}

impl MainView {
    pub(in crate::ui) fn is_tracks_table(&self) -> bool {
        self.music_page() == Page::Tracks && self.music.collections.location.group.is_none()
    }

    fn tracks_compact(&self) -> bool {
        self.music
            .track_table
            .compact
            .unwrap_or(self.track_density == TrackDensity::Compact)
    }

    pub(super) fn tracks_table_geometry(&self, width: f32) -> Table {
        let [album, artist, source, duration] = self.music.track_table.widths;
        let narrow = width < 620.;
        let cover = if self.tracks_compact() || narrow {
            26.
        } else {
            42.
        };
        let available = (width - cover - track_action_width(width) - 48.).max(0.);
        let duration = if narrow { 42. } else { duration.min(68.) };
        let source = if narrow {
            34.
        } else {
            source.min(available * 0.18).max(36.)
        };
        let text_room = available - source - duration;
        let artist = (text_room >= 236. && width >= 620.).then_some(artist.min(text_room - 144.));
        let album = (width >= 790. && text_room - artist.unwrap_or_default() >= 264.)
            .then_some(album.min(text_room - artist.unwrap_or_default() - 144.));
        Table {
            width,
            cover,
            columns: TrackColumns {
                album,
                artist,
                source: Some(source),
                duration,
                date: None,
            },
        }
    }

    pub(super) fn tracks_table_height(&self, width: f32) -> u16 {
        if width < 620. {
            42
        } else if !self.tracks_compact() {
            54
        } else if self.tracks_table_geometry(width).columns.album.is_none() {
            43
        } else {
            36
        }
    }

    pub(super) fn track_table_header(&self, width: f32, cx: &Context<Self>) -> Div {
        let table = self.tracks_table_geometry(width);
        let columns = table.columns;
        let title = div()
            .flex_1()
            .min_w_0()
            .child(crate::tr!("library.title-column"));
        div()
            .h(px(COLUMN_HEADER_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(ROW_INSET + BUTTON_BORDER))
            .pr(px(ROW_INSET + track_action_width(width)))
            .border_b_1()
            .border_color(surface_border())
            .text_size(px(tokens::text::CAPTION))
            .text_color(secondary())
            .child(div().w(px(table.cover)).flex_none())
            .child(title)
            .children(
                [
                    (Column::Album, columns.album),
                    (Column::Artist, columns.artist),
                    (Column::Source, columns.source),
                    (Column::Duration, Some(columns.duration)),
                ]
                .into_iter()
                .filter_map(|(column, width)| {
                    let width = width?;
                    Some(self.track_column_header(column, width, cx))
                }),
            )
    }

    fn track_column_header(&self, column: Column, width: f32, cx: &Context<Self>) -> Div {
        let label = column.label();
        let name = crate::trf!("library.resize-column", label);
        let control = button(
            format!("track-column-{label}"),
            name.clone(),
            42 + column as isize,
        )
        .absolute()
        .left(px(-8.))
        .top_0()
        .bottom_0()
        .w(px(10.))
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .tooltip(guise::tooltip(name))
        .hover(|control| control.bg(surface_border()))
        .focus_visible(|control| control.bg(surface_border()))
        .on_drag(
            ResizeColumn {
                column,
                width,
                start: Cell::new(0.),
            },
            |value, _, window, cx| {
                value.start.set(f32::from(window.mouse_position().x));
                cx.new(|_| ColumnDrag)
            },
        )
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            let delta = match event.keystroke.key.as_str() {
                "left" => -12.,
                "right" => 12.,
                _ => return,
            };
            view.resize_track_column(column, width - delta);
            window.refresh();
            cx.notify();
            cx.stop_propagation();
        }))
        .child(div().w(px(1.)).h(px(12.)).bg(surface_border()));
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .truncate()
                    .when(matches!(column, Column::Duration), |text| text.text_right())
                    .child(label),
            )
            .child(control)
    }

    fn resize_track_column(&mut self, column: Column, width: f32) {
        let range = column.width_range();
        self.music.track_table.widths[column as usize] = width.clamp(*range.start(), *range.end());
    }

    pub(super) fn track_table_controls(
        &self,
        width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let material = self.glass_controls(cx);
        let query_active = !self.music.filter.read(cx).is_empty();
        let track_search = if self.music.collections.filters_open {
            let width = (width * 0.30).clamp(102., 240.);
            let field = div()
                .id("tracks-local-search")
                .w(px(width))
                .flex_none()
                .overflow_hidden()
                .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                    view.music.collections.filters_open = false;
                    if view.music.filter.read(cx).is_focused(window) {
                        window.focus(&view.music.tracks_search_focus, cx);
                    }
                    cx.notify();
                }))
                .on_action(cx.listener(|view, _: &Escape, window, cx| {
                    view.close_track_search(window, cx);
                    cx.stop_propagation();
                }))
                .child(search_box(self.music.filter.clone(), material, true));
            if self.reduced_motion || cx.reduce_motion() || material.contrast() {
                field.into_any_element()
            } else {
                field
                    .with_animation(
                        "tracks-search-reveal",
                        Animation::new(MOTION.fast()),
                        move |field, progress| {
                            let progress = out_cubic(progress);
                            field
                                .w(px(70. + (width - 70.) * progress))
                                .opacity(0.64 + 0.36 * progress)
                        },
                    )
                    .into_any_element()
            }
        } else {
            ControlVariant::GhostIcon
                .paint(
                    button(
                        "tracks-search-trigger",
                        crate::tr!("library.track-search"),
                        30,
                    )
                    .track_focus(&self.music.tracks_search_focus)
                    .size(px(32.))
                    .justify_center()
                    .when(query_active, |button| {
                        button.aria_description(crate::tr!("library.search-active"))
                    })
                    .tooltip(guise::tooltip(crate::tr!("library.track-search-hotkey")))
                    .child(Icon::new(IconName::Search).pixel_size(px(17.))),
                    material,
                    ControlState {
                        active: query_active,
                        ..ControlState::default()
                    },
                )
                .on_activate(cx.listener(|view, _, window, cx| {
                    view.reveal_library_filter();
                    view.music
                        .filter
                        .update(cx, |field, cx| field.focus(window, cx));
                    cx.notify();
                }))
                .into_any_element()
        };
        #[cfg(feature = "capture")]
        let track_search = self.music.track_table.search_bounds.capture(track_search);
        div()
            .id("tracks-toolbar")
            .accessibility_id("tracks-toolbar")
            .role(Role::Toolbar)
            .aria_label(crate::tr!("library.track-search-and-filters"))
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(tokens::space::XS))
            .when(self.music.collections.row_len() > 0, |row| {
                row.child(self.track_library_play_actions(cx))
            })
            .children(self.library_jump_control(31, cx))
            .child(track_search)
            .child(self.track_filters_trigger(window, cx))
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex_none()
                    .child(self.track_sort_menu(width, window, cx)),
            )
    }

    pub(super) fn move_track_column(
        &mut self,
        event: &DragMoveEvent<ResizeColumn>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        let delta = f32::from(event.event.position.x) - drag.start.get();
        self.resize_track_column(drag.column, drag.width - delta);
        window.refresh();
        cx.notify();
    }

    #[cfg(feature = "capture")]
    pub fn track_search_width_for_capture(&self) -> f32 {
        self.music.track_table.search_bounds.get().size.width.into()
    }

    pub(super) fn close_track_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.music.collections.filters_open = false;
        window.focus(&self.music.tracks_search_focus, cx);
        cx.notify();
    }

    fn track_source_filters(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let home = self.state.home_view();
        let accounts = home.into_iter().flat_map(|(home, _)| &home.accounts);
        let material = self.glass_controls(cx);
        let selected = &self.music.collections.location.sources;
        div()
            .id("track-source-filters")
            .accessibility_id("track-source-filters")
            .role(Role::Group)
            .aria_label(crate::tr!("library.track-source-and-downloads"))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .items_center()
            .gap(px(5.))
            .children(
                std::iter::once(Scope::Local)
                    .chain(accounts.map(|account| Scope::Provider {
                        provider: account.provider,
                        profile: account.profile.id.clone(),
                    }))
                    .enumerate()
                    .map(|(index, scope)| {
                        let active = selected.contains(&scope);
                        let label = scope.label();
                        let key = scope.provider().map_or("local", ProviderId::as_str);
                        let icon = scope_mark(&scope, 15., !active);
                        ControlVariant::GhostIcon
                            .paint(
                                button(format!("liked-source-{key}"), label, 48 + index as isize)
                                    .size(px(tokens::size::XS))
                                    .flex_none()
                                    .justify_center()
                                    .rounded(px(5.))
                                    .role(Role::CheckBox)
                                    .aria_toggled(gpui::Toggled::from(active))
                                    .tooltip(guise::tooltip(label))
                                    .child(
                                        div().when(!active, |icon| icon.opacity(0.65)).child(icon),
                                    ),
                                material,
                                ControlState {
                                    active,
                                    ..ControlState::default()
                                },
                            )
                            .on_activate(cx.listener(move |view, _, _, cx| {
                                view.change_library_filters(
                                    |location| {
                                        if let Some(index) = location
                                            .sources
                                            .iter()
                                            .position(|source| source == &scope)
                                        {
                                            location.sources.remove(index);
                                        } else {
                                            location.sources.push(scope.clone());
                                        }
                                    },
                                    cx,
                                );
                            }))
                    }),
            )
    }

    #[cfg(feature = "capture")]
    pub fn track_column_grip_for_capture(
        &self,
        window: &Window,
    ) -> Option<(gpui::Point<gpui::Pixels>, f32)> {
        let (row, _) = self.library_track_geometry_for_capture(0, window)?;
        let width = self.adaptive_content(window).width;
        let duration = self.tracks_table_geometry(width).columns.duration;
        Some((
            gpui::point(
                row.right() - px(ROW_INSET + track_action_width(width) + duration + 3.),
                row.top() - px(COLUMN_HEADER_HEIGHT / 2.),
            ),
            duration,
        ))
    }

    pub(super) fn track_liked_scopes(&self, row: &LibraryRow) -> Vec<Scope> {
        let identities = row
            .entries()
            .filter_map(|entry| match &entry.action {
                EntryAction::Track(key, track) => LikeIdentity::from_track(key, track),
                _ => None,
            })
            .collect::<Vec<_>>();
        let accounts = self
            .state
            .home_view()
            .map_or(&[][..], |(home, _)| home.accounts.as_slice());
        [Scope::Local]
            .into_iter()
            .chain(accounts.iter().map(|account| Scope::Provider {
                provider: account.provider,
                profile: account.profile.id.clone(),
            }))
            .chain(
                row.scopes()
                    .filter(|scope| {
                        !accounts
                            .iter()
                            .any(|account| Some(account.provider) == scope.provider())
                    })
                    .cloned(),
            )
            .fold(Vec::new(), |mut scopes, scope| {
                if !scopes
                    .iter()
                    .any(|marked: &Scope| marked.provider() == scope.provider())
                    && self.track_destination_mark(
                        &identities,
                        &scope,
                        row.entries()
                            .any(|entry| entry.key.0 == scope && entry.liked),
                    )
                {
                    scopes.push(scope);
                }
                scopes
            })
    }
}

pub(super) fn track_platform_marks(
    row: &LibraryRow,
    liked: &[Scope],
    index: usize,
    width: f32,
) -> gpui::Stateful<Div> {
    let scopes = liked
        .iter()
        .chain(row.scopes())
        .fold(Vec::new(), |mut scopes, scope| {
            if !scopes
                .iter()
                .any(|other: &&Scope| other.provider() == scope.provider())
            {
                scopes.push(scope);
            }
            scopes
        });
    let count = (width / 18.).floor() as usize;
    let visible = if scopes.len() <= count {
        scopes.len()
    } else {
        count.saturating_sub(1).max(1)
    };
    let hidden = scopes.len() - visible;
    let tooltip = scopes
        .iter()
        .map(|scope| scope.label())
        .collect::<Vec<_>>()
        .join(", ");
    div()
        .id(("library-track-platforms", index))
        .role(Role::Group)
        .aria_label(tooltip.clone())
        .flex()
        .flex_none()
        .w(px(width))
        .items_center()
        .gap(px(3.))
        .tooltip(guise::tooltip(tooltip))
        .children(
            scopes
                .into_iter()
                .take(visible)
                .enumerate()
                .map(|(mark, scope)| {
                    let marked = liked.iter().any(|like| like.provider() == scope.provider());
                    div()
                        .id((
                            if marked {
                                "library-liked-platform"
                            } else {
                                "library-available-platform"
                            },
                            index * 16 + mark,
                        ))
                        .flex_none()
                        .tooltip(guise::tooltip(scope.label()))
                        .child(scope_mark(scope, 14., !marked))
                }),
        )
        .when(hidden > 0, |marks| {
            marks.child(
                div()
                    .text_size(px(10.))
                    .text_color(secondary())
                    .child(format!("+{hidden}")),
            )
        })
}

fn scope_mark(scope: &Scope, edge: f32, monochrome: bool) -> impl IntoElement {
    if let Some(provider) = scope.provider() {
        colored_provider_mark(provider, px(edge), monochrome)
    } else {
        colored_mark("mediadeka.svg", px(edge), monochrome).into_any_element()
    }
}

struct ColumnDrag;

impl gpui::Render for ColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().cursor(CursorStyle::ResizeLeftRight)
    }
}
impl MainView {
    fn track_library_play_actions(&self, cx: &Context<Self>) -> Div {
        use crate::{
            playback::{Playback, Status},
            ui::{
                design_system::icons::{self, Glyph, GlyphState},
                music::PlaybackAction,
            },
        };
        let active = self
            .music
            .collections
            .shows_library_queue(self.player.read(cx).queue_replacement_revision());
        let playing = active && self.player_snapshot.status == Status::Playing;
        let label = if playing {
            crate::tr!("action.pause")
        } else {
            crate::tr!("action.listen")
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .child(
                icons::hero_play_icon(
                    "tracks-play-all",
                    label,
                    playing,
                    32.,
                    28,
                    GlyphState::Rest,
                    cx,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    let active = view
                        .music
                        .collections
                        .shows_library_queue(view.player.read(cx).queue_replacement_revision());
                    if active
                        && matches!(
                            view.player_snapshot.status,
                            Status::Playing | Status::Paused
                        )
                    {
                        view.player
                            .update(cx, |bar, cx| bar.command(cx, Playback::toggle_pause));
                    } else {
                        view.play_library_all(PlaybackAction::Play, cx);
                    }
                })),
            )
            .child(
                icons::ghost_icon_button(
                    "tracks-play-all-shuffle",
                    crate::tr!("playlist.shuffle-play"),
                    Glyph::Shuffle,
                    false,
                    32.,
                    29,
                    true,
                    cx,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.play_library_all(PlaybackAction::Shuffle, cx);
                })),
            )
    }

    fn track_sort_menu(&self, width: f32, window: &Window, cx: &Context<Self>) -> Div {
        use crate::ui::{ShiftTab, Tab};
        let menu = &self.music.collection_menu;
        let current = self.music.collections.location.sort;
        let compact = self.tracks_compact();
        let opened = menu.cursor.is_some();
        let material = self.glass_controls(cx);
        let trigger = self
            .library_track_order_trigger(width < 850., opened, cx)
            .on_toggle(
                opened,
                cx.listener(|view, _, window, cx| {
                    if !view.dismiss_collection_menu(window, cx) {
                        let current = view.music.collections.location.sort;
                        let menu = &mut view.music.collection_menu;
                        menu.cursor = SORTS.iter().position(|&(sort, _, _)| sort == current);
                        window.focus(&menu.focus, cx);
                        cx.notify();
                    }
                }),
            );
        menu.bounds
            .capture(trigger)
            .when_some(menu.cursor, |trigger, cursor| {
                let layout = MenuLayout::new(window, 216.);
                let heading = |label| {
                    div()
                        .flex_none()
                        .px(px(8.))
                        .h(px(layout.item_height))
                        .flex()
                        .items_center()
                        .text_color(secondary())
                        .text_size(px(tokens::text::CAPTION))
                        .child(label)
                };
                let rows =
                    SORTS
                        .into_iter()
                        .map(|(value, id, label)| (id, label, None, current == value))
                        .chain(FORMATS.into_iter().map(|(value, id, label, icon)| {
                            (id, label, Some(icon), compact == value)
                        }));
                let panel = layout
                    .frame(
                        "tracks-sort-menu",
                        crate::tr!("library.sort-and-format"),
                        material,
                    )
                    .track_focus(&menu.focus)
                    .on_action(cx.listener(|view, _: &Escape, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                        cx.stop_propagation();
                    }))
                    .on_action(cx.listener(|view, _: &Tab, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                    }))
                    .on_action(cx.listener(|view, _: &ShiftTab, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let count = SORTS.len() + FORMATS.len();
                        let next = match event.keystroke.key.as_str() {
                            "up" => (cursor + count - 1) % count,
                            "down" => (cursor + 1) % count,
                            "home" => 0,
                            "end" => count - 1,
                            "enter" | "space" => {
                                view.choose_tracks_sort(cursor, window, cx);
                                cx.stop_propagation();
                                return;
                            }
                            _ => return,
                        };
                        view.music.collection_menu.cursor = Some(next);
                        cx.notify();
                        cx.stop_propagation();
                    }))
                    .child(heading(crate::tr!("library.sort")))
                    .children(rows.enumerate().map(|(index, (id, title, icon, checked))| {
                        let title = crate::localization::text(title);
                        let item = overlay::active_descendant(
                            button(id, title, 0)
                                .tab_stop(false)
                                .role(Role::MenuItem)
                                .aria_selected(checked),
                            cursor == index,
                            &menu.focus,
                            window,
                        );
                        div()
                            .when(index == SORTS.len(), |section| {
                                section
                                    .child(layout.rule(overlay::menu_colors(material).1))
                                    .child(heading(crate::tr!("library.layout")))
                            })
                            .child(
                                overlay::menu_value(
                                    overlay::menu_item(item, layout, material, cursor == index)
                                        .when_some(icon, |item, icon| {
                                            item.child(overlay::menu_icon(icon))
                                        }),
                                    title.into(),
                                    checked,
                                )
                                .on_activate(cx.listener(
                                    move |view, _, window, cx| {
                                        view.choose_tracks_sort(index, window, cx)
                                    },
                                )),
                            )
                    }));
                trigger.child(layout.place(
                    menu.bounds.get(),
                    true,
                    (SORTS.len() + FORMATS.len() + 2, 1),
                    panel,
                    !self.reduced_motion && !material.contrast(),
                    cx.listener(|view, _, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                        cx.stop_propagation();
                    }),
                ))
            })
    }

    fn choose_tracks_sort(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_collection_menu(window, cx);
        if let Some(&(sort, _, _)) = SORTS.get(index) {
            if self.music.collections.location.sort != sort {
                self.change_library_filters(|location| location.sort = sort, cx);
            }
        } else if let Some(&(compact, _, _, _)) = FORMATS.get(index - SORTS.len()) {
            self.music.track_table.compact = Some(compact);
            cx.notify();
        }
    }
}
