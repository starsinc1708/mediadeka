use crate::{tr, trf};

use gpui::{
    AccessibleAction, AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, Role, Window,
    div, prelude::*, px,
};
use guise::IconName;

use crate::playlist::PlaylistTrack;
use crate::ui::{
    components::{
        Activate, activation_position, button,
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

const INDEX_WIDTH: f32 = 28.;
const COVER_GAP: f32 = metrics::PAD;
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
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(px(PINNED_SEARCH_ROW))
                    .child(
                        div()
                            .w(px(if layout.compact { 228. } else { 300. }))
                            .min_w_0()
                            .child(search),
                    )
                    .child(div().min_w_0().flex_1())
                    .child(
                        div().w(px(24.)).flex_none().children(
                            self.playlist
                                .open
                                .as_ref()
                                .filter(|open| open.request.is_some())
                                .map(|_| {
                                    crate::ui::components::content_state::refresh_indicator(
                                        "playlist-refreshing",
                                        tr!("playlist.refreshing"),
                                        cx,
                                    )
                                }),
                        ),
                    )
                    .child(self.playlist_sort_select(window, cx))
                    .child(self.playlist_menu_trigger(
                        "playlist-columns",
                        tr!("playlist.display-settings"),
                        IconName::SlidersHorizontal,
                        37,
                        MenuKind::Columns {
                            album: layout.album_available,
                            date: layout.date_available,
                        },
                        cx,
                    )),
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
                    .child(fixed(INDEX_WIDTH).text_right().child("#"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(layout.row_cover + COVER_GAP))
                            .child(tr!("playlist.column.title")),
                    )
                    .children(
                        layout
                            .artist
                            .map(|width| fixed(width).child(tr!("playlist.column.artist"))),
                    )
                    .children(
                        layout
                            .album
                            .map(|width| fixed(width).child(tr!("playlist.column.album"))),
                    )
                    .children(
                        layout
                            .added
                            .map(|width| fixed(width).child(tr!("playlist.column.date-added"))),
                    )
                    .child(
                        fixed(layout.duration)
                            .text_right()
                            .child(tr!("playlist.column.time")),
                    )
                    .child(fixed(ACTION_WIDTH)),
            )
    }

    fn playlist_sort_select(&self, window: &Window, cx: &Context<Self>) -> Div {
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
                display: None,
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
            .when(available, |row| row.group(track_row::HOVER_GROUP))
            .children(self.prefetch_visibility_probe(related))
            .px(px(metrics::PAD - 1.))
            .gap(px(metrics::PAD))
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
            .child(
                fixed(INDEX_WIDTH)
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_size(px(12.))
                    .text_color(ink.secondary)
                    .when(active, |cell| {
                        cell.child(row_style.playback_marker(&self.player_snapshot.status))
                    })
                    .when(!active, |cell| cell.child((index + 1).to_string())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(COVER_GAP))
                    .child(artwork)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(crate::ui::components::entity_link::track(
                                div()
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
                            .when(layout.artist.is_none(), |text| {
                                text.child(crate::ui::components::entity_link::artist_names(
                                    div().text_size(px(12.)).text_color(ink.secondary),
                                    &artist_id,
                                    key,
                                    track,
                                    order,
                                    cx,
                                ))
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
                    .child(self.playlist_menu_trigger(
                        ("playlist-row-menu", index),
                        tr!("playlist.track-actions"),
                        IconName::Ellipsis,
                        102 + index as isize * 3,
                        MenuKind::Track(index),
                        cx,
                    )),
            );
        let row = row_style
            .surface(row_style.interaction(row), active)
            .when(selected, |row| row_style.selected(row));
        row.into_any_element()
    }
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
