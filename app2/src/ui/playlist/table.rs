use std::{cell::Cell, time::Duration};

use crate::{appearance::PlaylistColumn, storage::LocalChange, tr, trf};

use gpui::{
    AccessibleAction, AnyElement, ClickEvent, Context, CursorStyle, Div, DragMoveEvent, FontWeight,
    IntoElement, KeyDownEvent, KeyboardButton, Role, Window, div, prelude::*, px,
};
use guise::{Icon, IconName};

use crate::playlist::PlaylistTrack;
use crate::ui::{
    assets::{mark, provider_mark},
    components::{
        Activate, activation_position, button,
        content_state::ContentPresentation,
        music::{fluid_cover_slot, time_label},
        overlay::{SelectChoice, SelectLabel},
        search_input::{Scope, SearchInput},
        track_row,
    },
    fluid_glass::{
        artwork::{Seed, playlist_row_thumbnail},
        tokens::text,
    },
    labels::readable_date,
    music::detail_style::Ink,
    theme::playlist::*,
};

use super::{
    MainView, Sort,
    actions::QueueAction,
    page::{Layout, PINNED_SEARCH_ROW, column_header_height},
    popup::MenuKind,
};

const COLUMN_SAVE_DELAY: Duration = Duration::from_millis(250);

pub(super) struct ResizeColumn {
    column: PlaylistColumn,
    width: f32,
    start: Cell<f32>,
}

struct ResizeCursor;

impl gpui::Render for ResizeCursor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().cursor(CursorStyle::ResizeLeftRight)
    }
}

const SOURCE_WIDTH: f32 = 26.;
const ACTION_WIDTH: f32 = metrics::CONTROL_SMALL * 2. + metrics::GAP_SMALL;

impl MainView {
    pub(super) fn playlist_toolbar(
        &self,
        layout: Layout,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let controls = self.glass_controls(cx);
        let ink = Ink::new(true, self.fluid_high_contrast(cx));
        let selected = !self.playlist.selection.is_empty();
        let search = SearchInput::new(
            "playlist-search",
            self.playlist.search.clone(),
            controls,
            Scope::Local,
            35,
            layout.compact,
        )
        .into_any_element();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("playlist-track-toolbar")
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(layout.cell_gap))
                    .role(Role::Toolbar)
                    .aria_label(tr!("playlist.track-columns"))
                    .h(px(PINNED_SEARCH_ROW))
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(if layout.compact { 250. } else { 320. }))
                            .min_w_0()
                            .child(search),
                    )
                    .child(div().min_w_0().flex_1())
                    .child(
                        div().w(px(24.)).flex_none().children(
                            self.playlist
                                .open
                                .as_ref()
                                .map(|open| open.presentation())
                                .filter(|presentation| {
                                    *presentation == ContentPresentation::Refreshing
                                })
                                .and_then(|presentation| {
                                    presentation.render_status(
                                        "playlist-refreshing",
                                        tr!("playlist.refreshing"),
                                        None,
                                        cx,
                                    )
                                }),
                        ),
                    )
                    .when(selected, |row| {
                        row.child(self.playlist_selection_actions(cx))
                    })
                    .when(high_contrast && !selected, |row| {
                        row.child(div().flex_none().child(self.playlist_sort_select(
                            layout.compact,
                            window,
                            cx,
                        )))
                        .child(self.playlist_menu_trigger(
                            "playlist-columns",
                            tr!("playlist.display-settings"),
                            if self.playlist.playable_only {
                                IconName::ListFilter
                            } else {
                                IconName::SlidersHorizontal
                            },
                            37,
                            MenuKind::Columns {
                                album: layout.album_available,
                                date: layout.date_available,
                            },
                            cx,
                        ))
                    }),
            )
            .child(
                layout
                    .cells()
                    .id("playlist-track-columns")
                    .accessibility_id("playlist-track-columns")
                    .role(Role::Group)
                    .aria_label(tr!("playlist.track-columns"))
                    .h(px(column_header_height(layout.compact)))
                    .border_b_1()
                    .border_color(ink.rule)
                    .text_size(px(12.))
                    .text_color(ink.secondary)
                    .children(
                        layout
                            .index_width
                            .map(|width| fixed(width).text_right().child("#")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(layout.row_cover + layout.cell_gap))
                            .child(tr!("playlist.column.title")),
                    )
                    .children(
                        [
                            (
                                PlaylistColumn::Artist,
                                layout.artist,
                                tr!("playlist.column.artist"),
                            ),
                            (
                                PlaylistColumn::Album,
                                layout.album,
                                tr!("playlist.column.album"),
                            ),
                            (
                                PlaylistColumn::Date,
                                layout.added,
                                tr!("playlist.column.date-added"),
                            ),
                            (
                                PlaylistColumn::Duration,
                                Some(layout.duration),
                                tr!("playlist.column.time"),
                            ),
                        ]
                        .into_iter()
                        .filter_map(|(column, width, label)| {
                            Some(self.playlist_column_header(
                                column,
                                width?,
                                label,
                                !layout.compact,
                                cx,
                            ))
                        }),
                    )
                    .child(
                        fixed(SOURCE_WIDTH).flex().justify_center().child(
                            div()
                                .id("playlist-source-column")
                                .role(Role::ColumnHeader)
                                .aria_label(tr!("track.source"))
                                .tooltip(guise::tooltip(tr!("track.source")))
                                .child(Icon::new(IconName::Layers).pixel_size(px(14.))),
                        ),
                    )
                    .child(fixed(ACTION_WIDTH)),
            )
    }

    fn playlist_column_header(
        &self,
        column: PlaylistColumn,
        width: f32,
        label: &'static str,
        resize: bool,
        cx: &Context<Self>,
    ) -> Div {
        let header = fixed(width)
            .relative()
            .h_full()
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .truncate()
                    .when(column == PlaylistColumn::Duration, |label| {
                        label.text_right()
                    })
                    .child(label),
            );
        header.when(resize, |header| {
            let name = trf!("library.resize-column", label);
            header.child(
                button(
                    ("playlist-column-grip", column as usize),
                    name.clone(),
                    60 + column as isize,
                )
                .absolute()
                .left(px(-8.))
                .top_0()
                .bottom_0()
                .w(px(10.))
                .justify_center()
                .cursor(CursorStyle::ResizeLeftRight)
                .tooltip(guise::tooltip(name))
                .hover(|control| control.bg(crate::ui::theme::surface_border()))
                .focus_visible(|control| control.bg(crate::ui::theme::surface_border()))
                .on_drag(
                    ResizeColumn {
                        column,
                        width,
                        start: Cell::new(0.),
                    },
                    |value, _, window, cx| {
                        value.start.set(f32::from(window.mouse_position().x));
                        cx.new(|_| ResizeCursor)
                    },
                )
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    let delta = match event.keystroke.key.as_str() {
                        "left" => 12.,
                        "right" => -12.,
                        _ => return,
                    };
                    view.resize_playlist_column(column, width + delta, cx);
                    window.refresh();
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .w(px(1.))
                        .h(px(10.))
                        .bg(crate::ui::theme::surface_border()),
                ),
            )
        })
    }

    pub(super) fn move_playlist_column(
        &mut self,
        event: &DragMoveEvent<ResizeColumn>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        let x = f32::from(event.event.position.x);
        self.resize_playlist_column(drag.column, drag.width - (x - drag.start.get()), cx);
        window.refresh();
    }

    fn resize_playlist_column(
        &mut self,
        column: PlaylistColumn,
        width: f32,
        cx: &mut Context<Self>,
    ) {
        let previous = self.playlist.column_widths;
        self.playlist.column_widths.set(column, width);
        let widths = self.playlist.column_widths;
        if widths != previous {
            self.playlist.column_widths_changed = true;
            self.playlist.column_save = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(COLUMN_SAVE_DELAY).await;
                let _ = view.update(cx, |view, cx| {
                    view.playlist.column_save = None;
                    view.persist_appearance(LocalChange::PlaylistColumnWidths(widths), cx);
                });
            }));
            cx.notify();
        }
    }

    fn playlist_sort_select(&self, compact: bool, window: &Window, cx: &Context<Self>) -> Div {
        let choices = Sort::ALL
            .into_iter()
            .map(|sort| {
                SelectChoice::new(
                    format!("playlist-sort-{}", sort.id()),
                    sort.label(),
                    self.playlist.sort == sort,
                )
            })
            .collect();
        self.playlist.sort_select.view(
            SelectLabel {
                trigger: "playlist-sort",
                menu: "playlist-sort-options",
                label: tr!("playlist.sort"),
                value: self.playlist.sort.label().into(),
                display: compact.then(|| tr!("playlist.sort").into()),
                enabled: true,
            },
            choices,
            |view| &mut view.playlist.sort_select,
            |view, index, _, cx| {
                let sort = Sort::ALL[index];
                if view.playlist.sort != sort {
                    view.playlist.sort = sort;
                    view.playlist.project(true, cx);
                    view.reset_list_prefetch(cx);
                }
            },
            self.glass_controls(cx),
            !self.reduced_motion && !self.fluid_high_contrast(cx),
            window,
            cx,
        )
    }

    pub(super) fn playlist_row(
        &self,
        (index, position): (usize, usize),
        track: &PlaylistTrack,
        layout: Layout,
        active: bool,
        selected: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(open) = &self.playlist.open else {
            return div().into_any_element();
        };
        let available = open.can_play_track(track);
        let mut title = track.localized_title().to_owned();
        if !track.artist.trim().is_empty() {
            title.push_str(" · ");
            title.push_str(&track.artist);
        }
        if !available {
            title = trf!("playlist.track-unavailable", title);
        }
        let high_contrast = self.fluid_high_contrast(cx);
        let row_style = track_row::Style::new(cx, high_contrast);
        let ink = Ink::new(true, high_contrast);
        let key = &open.target.key;
        let related = super::navigation::row_prefetch_targets(key, track);
        let art_span = crate::ui::panel::playlist_track_artwork_span(key, index);
        let order = 100 + index as isize * 3;
        let title_id = format!("playlist-track-title-{index}");
        let artist_id = format!("playlist-track-artist-{index}");
        let cover = fluid_cover_slot(layout.row_cover, 5.)
            .child(playlist_row_thumbnail(
                track.artwork.as_deref(),
                Seed::track(track),
                px(5.),
            ))
            .when(available, |cover| {
                cover.child(
                    row_style
                        .cover_play_button(
                            format!("playlist-cover-play-{index}"),
                            trf!("playlist.play-track", title = track.title),
                            order,
                            layout.row_cover,
                        )
                        .on_activate_at(cx.listener(move |view, origin, window, cx| {
                            cx.stop_propagation();
                            view.select_track(index, window, cx);
                            view.play_from_fluid_row(*origin, window, cx, |view, _, cx| {
                                view.playlist_queue(QueueAction::Play, Some(index), cx)
                            });
                        })),
                )
            })
            .when(self.inspector_is_moving(art_span), |art| art.opacity(0.));
        let artwork = crate::ui::music::detail::hero_motion::shared_artwork(cover, art_span, None);
        let activate = cx.listener(move |view, _: &(), window, cx| {
            view.select_track(index, window, cx);
            if available {
                view.playlist_queue(QueueAction::Play, Some(index), cx);
            }
        });
        let row = button(("playlist-row", index), title, 100 + index as isize * 3)
            .when_some(self.playlist.row_focus.get(position), |row, handle| {
                row.track_focus(&handle.clone().tab_index(order))
            })
            .accessibility_id(format!("playlist-row-{index}"))
            .role(Role::ListItem)
            .aria_selected(selected)
            .when(active, |row| {
                row.aria_description(track_row::current_description(&self.player_snapshot.status))
            })
            .w_full()
            .h(px(layout.row_height))
            .relative()
            .group(track_row::HOVER_GROUP)
            .children(self.prefetch_visibility_probe(related))
            .px(px(metrics::PAD - 1.))
            .gap(px(layout.cell_gap))
            .justify_start()
            .border_color(gpui::transparent_black())
            .when(!selected, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(1.))
                        .bg(ink.rule.opacity(if !high_contrast { 0.40 } else { 1. })),
                )
            })
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                let modifiers = event.modifiers();
                let toggle = modifiers.control || modifiers.platform
                    || matches!(event, ClickEvent::Keyboard(event) if event.button == KeyboardButton::Space);
                if toggle || modifiers.shift {
                    view.playlist_selection_click(index, toggle, modifiers.shift, cx);
                    cx.stop_propagation();
                    return;
                }
                view.playlist.selection.reset(index);
                view.select_track(index, window, cx);
                if available
                    && (matches!(event, ClickEvent::Keyboard(_)) || event.click_count() > 1)
                {
                    let origin = activation_position(event);
                    view.play_from_fluid_row(Some(origin), window, cx, |view, _, cx| {
                        view.playlist_queue(QueueAction::Play, Some(index), cx)
                    });
                }
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                activate(&(), window, cx)
            })
            .children(layout.index_width.map(|width| {
                fixed(width)
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_size(px(12.))
                    .text_color(ink.secondary)
                    .when(active, |cell| {
                        cell.child(row_style.playback_marker(&self.player_snapshot.status))
                    })
                    .when(!active, |cell| cell.child((index + 1).to_string()))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(layout.cell_gap))
                    .child(artwork)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .gap(px(layout.cell_gap))
                                    .items_center()
                                    .child(crate::ui::components::entity_link::track(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(if !layout.compact {
                                                text::TRACK_TITLE
                                            } else {
                                                14.
                                            }))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if active {
                                                row_style.title(true)
                                            } else if available {
                                                ink.primary
                                            } else {
                                                ink.secondary
                                            }),
                                        &title_id,
                                        key,
                                        track,
                                        order,
                                        cx,
                                    ))
                                    .when(!available, |line| {
                                        line.child(
                                            div()
                                                .id(("playlist-track-unavailable", index))
                                                .flex_none()
                                                .tooltip(guise::tooltip(tr!(
                                                    "player.playback-unavailable"
                                                )))
                                                .child(
                                                    Icon::new(IconName::VolumeX)
                                                        .pixel_size(px(13.))
                                                        .color(ink.secondary),
                                                ),
                                        )
                                    }),
                            )
                            .when(layout.artist.is_none() || layout.album.is_none(), |text| {
                                let mut attributions = div()
                                    .flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(layout.cell_gap))
                                    .text_size(px(text::CAPTION))
                                    .text_color(ink.secondary);
                                if layout.artist.is_none() {
                                    attributions = attributions.child(
                                        crate::ui::components::entity_link::artist_names(
                                            div().min_w_0().truncate(),
                                            &artist_id,
                                            key,
                                            track,
                                            order,
                                            cx,
                                        ),
                                    );
                                }
                                if layout.album.is_none()
                                    && let Some((name, target)) =
                                        super::navigation::album(key, track)
                                {
                                    attributions = attributions.child(
                                        crate::ui::components::entity_link::text(
                                            div().min_w_0().truncate(),
                                            &format!("playlist-track-album-{index}"),
                                            name,
                                            Some(target),
                                            order,
                                            cx,
                                        ),
                                    );
                                }
                                text.child(attributions)
                            }),
                    ),
            )
            .children(layout.artist.map(|width| {
                crate::ui::components::entity_link::artist_names(
                    fixed(width).text_size(px(13.)).text_color(ink.secondary),
                    &artist_id,
                    key,
                    track,
                    order,
                    cx,
                )
            }))
            .children(layout.album.map(|width| {
                if let Some((name, target)) = super::navigation::album(key, track) {
                    crate::ui::components::entity_link::text(
                        fixed(width)
                            .truncate()
                            .text_size(px(12.))
                            .text_color(ink.secondary),
                        &format!("playlist-track-album-{index}"),
                        name,
                        Some(target),
                        order,
                        cx,
                    )
                } else {
                    cell(width, None, ink.secondary).into_any_element()
                }
            }))
            .children(layout.added.map(|width| {
                let added = track.added.as_deref().map(readable_date);
                cell(width, added.as_deref(), ink.secondary)
            }))
            .child(
                fixed(layout.duration)
                    .text_size(px(12.))
                    .text_color(ink.secondary)
                    .text_right()
                    .child(
                        track
                            .duration
                            .map_or_else(|| "—".into(), |time| time_label(f64::from(time))),
                    ),
            )
            .child(track_source(index, key, track))
            .child(
                div()
                    .w(px(ACTION_WIDTH))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(metrics::GAP_SMALL))
                    .child(
                        self.like_control(
                            ("playlist-like", index),
                            101 + index as isize * 3,
                            key,
                            track,
                            cx,
                        )
                        .debug_selector(|| format!("playlist-like-{index}")),
                    )
                    .child(quiet_row_action(div().id(("playlist-row-action", index)), high_contrast)
                        .child(self.playlist_menu_trigger(
                            ("playlist-row-menu", index),
                            tr!("playlist.track-actions"),
                            IconName::Ellipsis,
                            102 + index as isize * 3,
                            MenuKind::Track(index),
                            cx,
                        ))),
            );
        let row = row_style
            .surface(row_style.interaction(row), active)
            .when(selected, |row| row_style.selected(row));
        row.into_any_element()
    }
}

fn quiet_row_action(control: gpui::Stateful<Div>, high_contrast: bool) -> gpui::Stateful<Div> {
    control.when(!high_contrast, |control| {
        control
            .opacity(0.65)
            .group_hover(track_row::HOVER_GROUP, |control| control.opacity(1.))
            .focusable()
            .tab_stop(false)
            .in_focus(|control| control.opacity(1.))
    })
}

fn track_source(index: usize, key: &crate::playlist::PlaylistKey, track: &PlaylistTrack) -> Div {
    use crate::playlist::Media;

    let provider = match track.media.as_ref() {
        Some(Media::Provider { provider, .. }) => Some(*provider),
        Some(Media::File(_)) => None,
        _ => key.provider(),
    };
    let (label, glyph) = if let Some(provider) = provider {
        (
            provider.display_name(),
            provider_mark(provider, 14.).into_any_element(),
        )
    } else if matches!(track.media.as_ref(), Some(Media::Url(_))) {
        (
            tr!("track.source"),
            Icon::new(IconName::Link)
                .pixel_size(px(14.))
                .into_any_element(),
        )
    } else {
        (
            tr!("playlist.local-files"),
            mark("mediadeka.svg", px(14.)).into_any_element(),
        )
    };
    fixed(SOURCE_WIDTH)
        .flex()
        .justify_center()
        .items_center()
        .child(
            div()
                .id(("playlist-track-source", index))
                .role(Role::Image)
                .aria_label(label)
                .tooltip(guise::tooltip(label))
                .child(glyph),
        )
}

fn cell(width: f32, value: Option<&str>, ink: gpui::Hsla) -> Div {
    fixed(width)
        .truncate()
        .text_size(px(12.))
        .text_color(ink)
        .child(value.unwrap_or("—").to_owned())
}

fn fixed(width: f32) -> Div {
    div().w(px(width)).min_w_0().flex_none()
}
