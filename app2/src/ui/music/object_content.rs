use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Pixels, Point, Role, Window,
    accesskit::Toggled, div, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    appearance::TrackColumn,
    music::{ArtistDetails, MusicPage, ObjectKind, ObjectRef, ScopedPage},
    playback::can_resolve,
    playlist::{PlaylistKey, PlaylistTrack},
    providers::{HomeItem, ProviderId},
    ui::{
        MainView,
        components::{
            Activate, button, entity_link,
            focus_reveal::RevealFocusedItem,
            glass_control::Tone,
            music::{card_title, fluid_cover, time_label},
            paint_section_tab, track_row,
        },
        design_system::adaptive_layout::TrackColumns,
        fluid_glass::{
            artwork::Seed,
            tokens::{space, text},
        },
        labels::play_count,
        playlist::{
            navigation::{Destination, credits},
            popup::MenuKind,
        },
        theme::{ACTIVE, SURFACE, secondary},
        workspace::MusicTarget,
    },
};

use super::{
    PlaybackAction,
    detail::{
        Detail,
        artist_sections::{ARTIST_CONTENT_WIDTH, ArtistTab},
    },
    detail_style::{self, Ink},
    heading,
    virtual_rows::{LARGE_SECTION, virtual_rows},
};

mod artist_track;

const ARTIST_PREVIEW_TRACKS: usize = 5;
const TRACK_ACTION_WIDTH: f32 = 76.;
const HERO_COLUMNS_HEIGHT: f32 = 33.;
const TABLE_COVER: f32 = 30.;
const TABLE_GAP: f32 = 9.;

pub(super) struct TrackListLayout {
    pub compact: bool,
    pub width: f32,
    pub overview: bool,
}

struct TrackRow<'a> {
    index: usize,
    key: &'a PlaylistKey,
    track: &'a PlaylistTrack,
    compact: bool,
    artist_presentation: bool,
    album_row: bool,
    show_credit: bool,
    animate_artist_mark: bool,
    playable: bool,
    active: bool,
    play_count: Option<(u64, Option<ProviderId>)>,
}

#[derive(Clone, Copy)]
struct TrackTable {
    columns: TrackColumns,
    row_height: f32,
    artist_inline: bool,
    artwork: bool,
}

impl TrackTable {
    fn artist_column(self) -> Option<Div> {
        let column = div().flex_none().min_w_0();
        self.columns.artist.map(|width| column.w(px(width)))
    }

    fn time_column(self) -> Div {
        div().w(px(self.columns.duration)).flex_none().text_right()
    }
}

impl MainView {
    pub(in crate::ui) fn object_hero_columns_height(&self) -> Pixels {
        if self
            .displayed_music_object()
            .and_then(|detail| detail.data.as_ref())
            .is_some_and(|data| {
                data.page.reference.kind != ObjectKind::Artist && !data.page.tracks.is_empty()
            })
        {
            px(HERO_COLUMNS_HEIGHT)
        } else {
            Pixels::ZERO
        }
    }

    pub(in crate::ui) fn object_hero_columns(&self, width: f32, cx: &Context<Self>) -> Option<Div> {
        let data = self.displayed_music_object()?.data.as_ref()?;
        if self.object_hero_columns_height() == Pixels::ZERO {
            return None;
        }
        let table = self.object_track_table(&data.page, width, false);
        Some(
            div().child(
                div()
                    .id("music-object-columns")
                    .accessibility_id("music-object-columns")
                    .role(Role::Group)
                    .aria_label(crate::tr!("catalog.track-table-columns"))
                    .child(object_columns(
                        table,
                        Ink::new(true, self.fluid_high_contrast(cx)),
                    )),
            ),
        )
    }

    fn object_track_table(&self, page: &MusicPage, width: f32, compact: bool) -> TrackTable {
        let album = page.reference.kind == ObjectKind::Album;
        let mut columns = TrackColumns::playlist(width, self.track_column_visibility);
        if album {
            columns.artist = None;
        }
        TrackTable {
            artist_inline: (album || compact && columns.artist.is_none())
                && self.track_column_visibility.shows(TrackColumn::Artist),
            columns,
            row_height: self.track_density.row_height(),
            artwork: !album,
        }
    }

    pub(super) fn object_tracks(
        &self,
        detail: &Detail,
        page: &MusicPage,
        key: &PlaylistKey,
        TrackListLayout {
            compact,
            width,
            overview,
        }: TrackListLayout,
        pinned_header: Option<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if page.tracks.is_empty() || page.reference.kind == ObjectKind::Track {
            return None;
        }
        let artist = page.reference.kind == ObjectKind::Artist;
        let pinned_columns = pinned_header.is_some();
        let release_selection = self.selected_release_index();
        let artist_presentation = artist;
        let album = page.reference.kind == ObjectKind::Album;
        let table = self.object_track_table(page, width, compact);
        let high_contrast = self.fluid_high_contrast(cx);
        let ink = Ink::new(true, high_contrast);
        let row_style = track_row::Style::new(cx, high_contrast);
        let visible = if overview {
            page.tracks.len().min(ARTIST_PREVIEW_TRACKS)
        } else {
            page.tracks.len()
        };
        let animate_artist_mark =
            !high_contrast && crate::ui::fluid_glass::transition_motion_configured();
        let has_more_tracks = overview && page.tracks.len() > ARTIST_PREVIEW_TRACKS;
        let all_tracks = has_more_tracks.then(|| {
            self.open_artist_tab_action(
                "music-artist-show-tracks",
                crate::tr!("catalog.all-tracks"),
                90,
                ArtistTab::Tracks,
                cx,
            )
        });
        let large = visible > LARGE_SECTION;
        let row =
            move |view: &Self, detail: &Detail, key: &PlaylistKey, index, cx: &Context<Self>| {
                let Some(data) = &detail.data else {
                    return div().into_any_element();
                };
                let Some(track) = data.page.tracks.get(index) else {
                    return div().into_any_element();
                };
                let playable = can_resolve(key, track);
                let order = object_track_order(index);
                let active = view.player.read(cx).recording_status(key, track).is_some();
                let selected = view.selected_release_index() == Some(index);
                let play_count = detail.release.play_count(data, &track.id, index);
                let row = div()
                    .flex()
                    .items_center()
                    .relative()
                    .when(!artist_presentation && high_contrast, |row| {
                        row.border_t_1().border_color(ink.rule)
                    })
                    .child(div().flex_1().min_w_0().child(view.object_track_row(
                        TrackRow {
                            index,
                            key,
                            track,
                            compact,
                            album_row: album,
                            show_credit: !album || !repeats_album_artist(&data.page, track),
                            artist_presentation,
                            animate_artist_mark,
                            playable,
                            active,
                            play_count,
                        },
                        row_style,
                        table,
                        cx,
                    )))
                    .child(
                        div()
                            .w(px(TRACK_ACTION_WIDTH))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(view.like_control(
                                ("music-track-like", index),
                                order + 1,
                                key,
                                track,
                                cx,
                            ))
                            .child(view.playlist_menu_trigger(
                                format!("music-track-menu-{index}"),
                                crate::trf!("catalog.track-action-quoted", title = track.title),
                                IconName::Ellipsis,
                                order + 2,
                                MenuKind::ObjectTrack(index),
                                cx,
                            )),
                    );
                let row = row_style.surface(row, active || selected);
                if selected {
                    view.release_selected_row(
                        row,
                        key,
                        track,
                        index,
                        pinned_header.unwrap_or(Pixels::ZERO),
                        cx,
                    )
                    .into_any_element()
                } else if artist_presentation || large {
                    RevealFocusedItem {
                        id: ("artist-track-focus-scope", index).into(),
                        item: row.into_any_element(),
                        scroll: view.scroll.clone(),
                        top_clearance: pinned_header.unwrap_or(Pixels::ZERO),
                        #[cfg(all(test, windows, feature = "capture"))]
                        capture: None,
                    }
                    .into_any_element()
                } else {
                    row.into_any_element()
                }
            };
        let disc_ranges = page
            .release_details
            .as_ref()
            .filter(|_| album)
            .map(|release| {
                super::release_layout::disc_ranges(&release.disc_lengths, page.tracks.len())
            })
            .unwrap_or_default();
        let mut track_sections = Vec::new();
        let push_range = |range: std::ops::Range<usize>, sections: &mut Vec<AnyElement>| {
            if !large {
                sections.extend(range.map(|index| row(self, detail, key, index, cx)));
                return;
            }
            let gap = px(if artist && !compact { 3. } else { 0. });
            let body_height = if artist {
                if compact { 42. } else { 55. }
            } else {
                self.track_density.row_height()
            };
            let stride = px(body_height + 2. + f32::from(!artist && high_contrast)) + gap;
            let section = |range: std::ops::Range<usize>| {
                let view = cx.weak_entity();
                let key = key.clone();
                (!range.is_empty()).then(|| {
                    virtual_rows(
                        ("object-track-rows", range.start),
                        range.len(),
                        stride,
                        gap,
                        None,
                        move |local, cx| {
                            view.update(cx, |view, cx| {
                                let detail = view.displayed_music_object()?;
                                Some(row(view, detail, &key, range.start + local, cx))
                            })
                            .ok()
                            .flatten()
                            .unwrap_or_else(|| div().into_any_element())
                        },
                    )
                })
            };
            if let Some(selected) = release_selection.filter(|index| range.contains(index)) {
                sections.extend(section(range.start..selected));
                sections.push(row(self, detail, key, selected, cx));
                sections.extend(section(selected + 1..range.end));
            } else {
                sections.extend(section(range));
            }
        };
        if disc_ranges.is_empty() {
            push_range(0..visible, &mut track_sections);
        } else {
            for (disc, range) in disc_ranges {
                if range.start >= visible {
                    break;
                }
                track_sections.push(
                    super::release_profile::disc_heading(
                        format!("music-release-disc-{disc}"),
                        disc,
                    )
                    .into_any_element(),
                );
                push_range(range.start..range.end.min(visible), &mut track_sections);
            }
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(if compact { 4. } else { 9. }))
                .when(artist_presentation, |list| {
                    list.w_full().max_w(px(if overview {
                        width
                    } else {
                        ARTIST_CONTENT_WIDTH
                    }))
                })
                .when(!pinned_columns || artist, |list| {
                    list.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(9.))
                            .child(
                                heading(
                                    "music-object-tracks",
                                    if overview || !artist && page.artist_details.is_some() {
                                        crate::tr!("catalog.popular")
                                    } else {
                                        crate::tr!("library.tracks")
                                    },
                                )
                                .text_size(px(
                                    if artist_presentation && !compact {
                                        24.
                                    } else {
                                        22.
                                    },
                                )),
                            )
                            .children(all_tracks),
                    )
                })
                .child(
                    div()
                        .id("object-track-table")
                        .when(large, |list| {
                            list.tab_index(100).tab_group().tab_stop(false)
                        })
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .border_color(ink.rule)
                        .when(artist_presentation && !compact, |list| list.gap(px(3.)))
                        .when(
                            !pinned_columns && !artist_presentation && (!compact || album),
                            |list| list.child(object_columns(table, ink)),
                        )
                        .children(track_sections),
                ),
        )
    }

    fn object_track_row(
        &self,
        row: TrackRow<'_>,
        row_style: track_row::Style,
        table: TrackTable,
        cx: &Context<Self>,
    ) -> AnyElement {
        let TrackRow {
            index,
            key,
            track,
            compact,
            artist_presentation,
            album_row,
            show_credit,
            playable,
            active,
            ..
        } = row;
        let duration = track
            .duration
            .map(|seconds| time_label(f64::from(seconds)))
            .unwrap_or_else(|| "—".into());
        let name = format!("{} · {} · {duration}", track.title, track.artist);
        let high_contrast = self.fluid_high_contrast(cx);
        let mut ink = Ink::new(true, high_contrast);
        if active {
            ink.primary = row_style.title(true);
        }
        let status = &self.player_snapshot.status;
        let order = object_track_order(index);
        let title_id = format!("music-track-title-{index}");
        let artist_id = format!("music-track-artist-{index}");
        let play = move |view: &mut Self,
                         origin: &Option<Point<Pixels>>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            view.play_from_fluid_row(*origin, window, cx, |view, _, cx| {
                view.play_object(Some(index), PlaybackAction::Play, cx)
            });
        };
        let cover = table.artwork.then(|| {
            let edge = if artist_presentation {
                if compact { 32. } else { 42. }
            } else {
                TABLE_COVER
            };
            fluid_cover(
                track.artwork.as_deref(),
                Seed::track(track),
                edge,
                if artist_presentation { 4. } else { 5. },
            )
            .when(playable, |cover| {
                cover.child(
                    row_style
                        .cover_play_button(
                            format!("music-track-cover-play-{index}"),
                            crate::trf!("queue.play-title", title = track.title),
                            order,
                            edge,
                        )
                        .on_activate_at(cx.listener(move |view, origin, window, cx| {
                            cx.stop_propagation();
                            play(view, origin, window, cx);
                        })),
                )
            })
        });
        let body = if artist_presentation {
            artist_track::body(
                &row,
                duration,
                ink,
                status,
                (row_style, &self.player),
                cover,
                cx,
            )
        } else {
            let credits = (table.artist_inline
                && show_credit
                && (!track.artist.is_empty()
                    || !track.artists.is_empty()
                    || !track.artist_credits.is_empty()))
            .then(|| {
                self.object_track_credits(
                    div().text_color(ink.secondary).text_size(px(12.)),
                    &artist_id,
                    key,
                    track,
                    order,
                    cx,
                )
            });
            track_columns()
                .h(px(table.row_height))
                .child(
                    div()
                        .w(px(28.))
                        .h(px(28.))
                        .flex_none()
                        .relative()
                        .flex()
                        .items_center()
                        .text_color(ink.secondary)
                        .text_size(px(12.))
                        .when(!active, |cell| cell.child((index + 1).to_string()))
                        .when(active, |cell| cell.child(row_style.playback_marker(status)))
                        .when(album_row && playable, |cell| {
                            cell.child(
                                row_style
                                    .cover_play_button(
                                        format!("music-track-number-play-{index}"),
                                        crate::trf!("queue.play-title", title = track.title),
                                        order,
                                        28.,
                                    )
                                    .on_activate_at(cx.listener(
                                        move |view, origin, window, cx| {
                                            cx.stop_propagation();
                                            play(view, origin, window, cx);
                                        },
                                    )),
                            )
                        }),
                )
                .children(cover)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            self.object_release_link(
                                div()
                                    .truncate()
                                    .text_size(px(if !compact { text::TRACK_TITLE } else { 14. }))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if playable || active {
                                        ink.primary
                                    } else {
                                        ink.secondary
                                    }),
                                &title_id,
                                &track.title,
                                crate::ui::playlist::navigation::track_destination(key, track),
                                order,
                                cx,
                            ),
                        )
                        .children(track_caption(&row, credits, ink)),
                )
                .children(table.artist_column().map(|column| {
                    self.object_track_credits(
                        column.text_color(ink.secondary).text_size(px(13.)),
                        &artist_id,
                        key,
                        track,
                        order,
                        cx,
                    )
                }))
                .child(
                    table
                        .time_column()
                        .text_color(ink.secondary)
                        .text_size(px(13.))
                        .child(duration),
                )
        };
        if playable {
            row_style
                .interaction(
                    button(("music-track", index), name, object_track_order(index))
                        .p_0()
                        .w_full()
                        .when(artist_presentation, |row| row.rounded(px(7.)))
                        .when(!artist_presentation, |row| row.rounded_none()),
                )
                .group(track_row::HOVER_GROUP)
                .when(active, |row| {
                    row.aria_description(track_row::current_description(status))
                })
                .child(body)
                .on_activate_at(cx.listener(play))
                .into_any_element()
        } else {
            div()
                .id(("music-track", index))
                .accessibility_id(format!("music-track-{index}"))
                .role(Role::ListItem)
                .aria_label(name)
                .aria_description(if active {
                    track_row::current_description(status)
                } else {
                    crate::tr!("catalog.audio-unavailable")
                })
                .child(body)
                .into_any_element()
        }
    }

    fn object_track_credits(
        &self,
        node: Div,
        id: &str,
        key: &PlaylistKey,
        track: &PlaylistTrack,
        order: isize,
        cx: &Context<Self>,
    ) -> Div {
        entity_link::artist_list(
            node,
            id,
            order,
            crate::ui::playlist::navigation::artists(key, track),
            |node, id, name, destination, order| {
                let destination =
                    (!self.destination_is_current(&destination)).then_some(destination);
                self.object_release_link(node, id, name, destination, order, cx)
            },
        )
    }

    pub(super) fn has_artist_release_cards(&self, data: &ScopedPage) -> bool {
        data.page
            .releases
            .iter()
            .any(|item| ObjectRef::from_item(data.page.reference.provider, item).is_some())
    }

    pub(super) fn object_releases(
        &self,
        detail: &Detail,
        data: &ScopedPage,
        compact: bool,
        preview_width: Option<f32>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let page = &data.page;
        let provider = page.reference.provider;
        let controls = self.glass_controls(cx);
        let short_release = page.reference.kind == ObjectKind::Album
            && matches!(
                detail.confirmed_release_presentation(),
                Some(
                    detail_style::ReleasePresentation::Single
                        | detail_style::ReleasePresentation::Ep
                )
            );
        let discography = self.music.artist_discography.as_ref().filter(|artist| {
            short_release
                && artist.profile == data.profile
                && artist.page.reference.provider == provider
                && artist.page.releases.iter().any(|release| {
                    ObjectRef::from_item(provider, release).as_ref() == Some(&page.reference)
                })
        });
        let (items, linked_releases) = if page.releases.is_empty() {
            (discography?.page.releases.as_slice(), true)
        } else {
            (page.releases.as_slice(), false)
        };
        if !items.iter().any(|item| {
            ObjectRef::from_item(provider, item).is_some_and(|object| {
                !linked_releases || object.kind == ObjectKind::Album && object != page.reference
            })
        }) {
            return None;
        }
        let edge = if compact { 112. } else { 144. };
        let gap = if compact { space::SM } else { space::MD };
        let limit = preview_width.map_or(if linked_releases { 8 } else { usize::MAX }, |width| {
            super::detail::artist_sections::shelf_count(width, edge + 16., gap)
        });
        let title = if linked_releases {
            crate::tr!("catalog.other-releases")
        } else if page.reference.kind == ObjectKind::Collection {
            crate::tr!("catalog.in-collection")
        } else {
            crate::tr!("catalog.releases")
        };
        let types = page
            .artist_details
            .as_ref()
            .map(|data| &data.release_is_single);
        let can_filter = types.is_some_and(|types| {
            types.values().any(|&single| single) && types.values().any(|&single| !single)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(11.))
                .pt(px(5.))
                .child(self.artist_release_heading(title, preview_width.is_some(), cx))
                .when(can_filter && preview_width.is_none(), |releases| {
                    releases.child(
                        div().flex().gap(px(6.)).children(
                            [
                                (None, crate::tr!("action.all")),
                                (Some(true), crate::tr!("catalog.singles")),
                                (Some(false), crate::tr!("library.albums")),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(index, (filter, label))| {
                                let selected = detail.singles_filter == filter;
                                let tab =
                                    button(("music-release-filter", index), label, 375 + index as isize)
                                        .h(px(29.))
                                        .px(px(11.))
                                        .rounded_full()
                                        .bg(rgb(if detail.singles_filter == filter {
                                            ACTIVE
                                        } else {
                                            SURFACE
                                        }))
                                        .text_size(px(12.))
                                        .aria_description(if detail.singles_filter == filter {
                                            crate::tr!("action.selected")
                                        } else {
                                            ""
                                        });
                                paint_section_tab(tab, controls, selected)
                                    .aria_toggled(if selected {
                                        Toggled::True
                                    } else {
                                        Toggled::False
                                    })
                                    .child(label)
                                    .on_activate(cx.listener(move |view, _, _, cx| {
                                        if let Some(detail) = view.music.object.as_mut() {
                                            detail.singles_filter = filter;
                                            cx.notify();
                                        }
                                    }))
                            }),
                        ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .when(preview_width.is_none(), |cards| cards.flex_wrap())
                        .gap(px(gap))
                        .children(
                            items
                                .iter()
                                .enumerate()
                                .filter_map(|(index, item)| {
                                    if preview_width.is_none()
                                        && let Some(filter) = detail.singles_filter
                                        && types.and_then(|types| types.get(&item.id))
                                            != Some(&filter)
                                    {
                                        return None;
                                    }
                                    let object = ObjectRef::from_item(provider, item)?;
                                    if linked_releases
                                        && (object.kind != ObjectKind::Album
                                            || object == page.reference)
                                    {
                                        return None;
                                    }
                                    let album_origin =
                                        item.artwork.is_some().then(|| {
                                            super::detail::hero_motion::cover_span((
                                                "release", &object,
                                            ))
                                        });
                                    let item = item.clone();
                                    let profile = data.profile.clone();
                                    let intent = Destination::Object(MusicTarget {
                                        object: object.clone(),
                                        profile: profile.clone(),
                                        title: item.title.clone(),
                                        artwork: item.artwork.clone(),
                                    });
                                    let visibility =
                                        self.prefetch_visibility_probe([intent.clone()]);
                                    let order = 400 + index as isize;
                                    let tile =
                                        button(("music-release", index), item.title.clone(), order)
                                        .relative()
                                        .w(px(edge + 16.))
                                        .flex_none()
                                        .flex_col()
                                        .items_start()
                                        .gap(px(5.))
                                        .p(px(7.))
                                        .rounded(px(12.));
                                    let tile = controls
                                        .paint(tile, Tone::Quiet)
                                        .child({
                                            let artwork = fluid_cover(
                                                item.artwork.as_deref(),
                                                Some(Seed::object(&object)),
                                                edge,
                                                8.,
                                            );
                                            match album_origin {
                                                Some(id) => super::detail::hero_motion::shared_artwork(
                                                    artwork, id, self.music_hero_motion(),
                                                ),
                                                None => artwork.into_any_element(),
                                            }
                                        })
                                        .child(card_title(item.title.clone()))
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(secondary())
                                                .child(item.subtitle.clone()),
                                        )
                                        .children(visibility)
                                        .on_activate(
                                            cx.listener(move |view, _, window, cx| {
                                                let open = |view: &mut Self, window: &gpui::Window, cx: &mut Context<Self>| {
                                                    view.open_music_item(
                                                        provider, profile.as_deref(), item.clone(), window, cx,
                                                    );
                                                };
                                                if let Some(id) = album_origin {
                                                    view.navigate_from_artwork(id, window, cx, open);
                                                } else {
                                                    open(view, window, cx);
                                                }
                                            }),
                                        );
                                    Some(entity_link::hint(
                                        tile,
                                        &format!("music-release-{index}"),
                                        order,
                                        Some(intent),
                                        cx,
                                    ))
                                })
                                .take(limit),
                        ),
                ),
        )
    }

    pub(super) fn artist_related_items(&self, data: &ScopedPage) -> Vec<HomeItem> {
        let Some(details) = &data.page.artist_details else {
            return Vec::new();
        };
        ArtistDetails::related_preview(&data.page.reference, details.related.iter().cloned())
    }

    pub(super) fn related_artists(
        &self,
        data: &ScopedPage,
        related: Vec<HomeItem>,
        width: f32,
        preview: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let source = data.page.reference.provider;
        if related.is_empty() {
            return None;
        }
        let controls = self.glass_controls(cx);
        let gap = 8.;
        let columns = ((width + gap) / (214. + gap)).floor().clamp(1., 3.);
        let limit = if preview {
            columns as usize
        } else {
            usize::MAX
        };
        let card_width = ((width - gap * (columns - 1.)) / columns).max(0.);
        Some(
            div()
                .id("music-related-artists")
                .accessibility_id("music-related-artists")
                .role(Role::Group)
                .aria_label(crate::tr!("catalog.related-artists"))
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.))
                .w_full()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::SM))
                        .child(
                            heading("music-related-title", crate::tr!("catalog.related-artists"))
                                .text_size(px(text::SECTION_TITLE)),
                        )
                        .when(preview && related.len() > limit, |header| {
                            header.child(self.open_artist_tab_action(
                                "artist-show-related",
                                crate::tr!("catalog.all-related-artists"),
                                super::detail::artist_sections::RELATED_TAB_ORDER - 1,
                                ArtistTab::Information,
                                cx,
                            ))
                        }),
                )
                .child(
                    div().w_full().flex().flex_wrap().gap(px(gap)).children(
                        related
                            .into_iter()
                            .take(limit)
                            .enumerate()
                            .filter_map(|(index, item)| {
                                let target = MusicTarget {
                                    object: ObjectRef::from_item(source, &item)?,
                                    profile: data.profile.clone(),
                                    title: item.title.clone(),
                                    artwork: item.artwork.clone(),
                                };
                                let intent = Destination::Object(target.clone());
                                let visibility = self.prefetch_visibility_probe([intent.clone()]);
                                let order = super::detail::artist_sections::RELATED_TAB_ORDER
                                    + index as isize;
                                let id = super::detail::hero_motion::cover_span((
                                    "related-artist",
                                    &data.page.reference,
                                    index,
                                ));
                                let artwork = fluid_cover(
                                    item.artwork.as_deref(),
                                    Some(Seed::object(&target.object)),
                                    40.,
                                    20.,
                                );
                                let row = button(
                                    ("music-related-artist", index),
                                    item.title.clone(),
                                    order,
                                )
                                .relative()
                                .w(px(card_width))
                                .max_w_full()
                                .gap(px(8.))
                                .px(px(5.))
                                .h(px(48.))
                                .rounded(px(7.));
                                let row = controls
                                    .paint(row, Tone::Quiet)
                                    .child(if item.artwork.is_some() {
                                        super::detail::hero_motion::shared_artwork(
                                            artwork,
                                            id,
                                            self.music_hero_motion(),
                                        )
                                    } else {
                                        artwork.into_any_element()
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .child(item.title.clone()),
                                    )
                                    .child(
                                        Icon::new(IconName::ChevronRight)
                                            .pixel_size(px(14.))
                                            .color(secondary()),
                                    )
                                    .children(visibility)
                                    .on_activate(cx.listener(move |view, _, window, cx| {
                                        let open =
                                    |view: &mut Self,
                                     window: &gpui::Window,
                                     cx: &mut Context<Self>| {
                                        view.open_music_target(target.clone(), window, cx);
                                    };
                                        if item.artwork.is_some() {
                                            view.navigate_from_artwork(id, window, cx, open);
                                        } else {
                                            open(view, window, cx);
                                        }
                                    }));
                                Some(entity_link::hint(
                                    row,
                                    &format!("music-related-artist-{index}"),
                                    order,
                                    Some(intent),
                                    cx,
                                ))
                            }),
                    ),
                ),
        )
    }

    pub(super) fn artist_biography(
        &self,
        page: &MusicPage,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let biography = page
            .artist_details
            .as_ref()?
            .biography
            .as_ref()
            .filter(|biography| !biography.trim().is_empty())?;
        let ink = Ink::new(true, self.fluid_high_contrast(cx));
        Some(
            div()
                .id("music-artist-biography")
                .accessibility_id("music-artist-biography")
                .role(Role::Group)
                .aria_label(crate::tr!("catalog.biography"))
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(8.))
                .max_w(px(760.))
                .child(
                    heading("music-artist-about-title", crate::tr!("catalog.biography"))
                        .text_size(px(16.)),
                )
                .child(
                    div()
                        .id("music-artist-biography-text")
                        .accessibility_id("music-artist-biography-text")
                        .role(Role::Label)
                        .aria_label(biography.clone())
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(ink.secondary)
                        .child(biography.clone()),
                ),
        )
    }
}

fn repeats_album_artist(page: &MusicPage, track: &PlaylistTrack) -> bool {
    let album = credits(&page.artists, "", &page.artist_credits);
    let track = credits(&track.artists, &track.artist, &track.artist_credits);
    same_single_artist(album, track)
}

fn same_single_artist<'a>(
    mut album: impl Iterator<Item = (&'a str, Option<&'a ObjectRef>)>,
    mut track: impl Iterator<Item = (&'a str, Option<&'a ObjectRef>)>,
) -> bool {
    let (Some((album_name, album_id)), Some((track_name, track_id))) = (album.next(), track.next())
    else {
        return false;
    };
    if album_name.trim().is_empty() || album.next().is_some() || track.next().is_some() {
        return false;
    }
    if let (Some(album_id), Some(track_id)) = (album_id, track_id) {
        return album_id == track_id;
    }
    let album_name = crate::model::normalized(album_name);
    !album_name.is_empty() && album_name == crate::model::normalized(track_name)
}

fn track_caption(row: &TrackRow<'_>, credits: Option<Div>, ink: Ink) -> Option<Div> {
    let Some((count, provider)) = row.play_count else {
        return credits;
    };
    let mut label = play_count(count);
    let mut visible = if row.compact || row.album_row {
        detail_style::editorial_count(count, "count.play-short")
    } else {
        detail_style::editorial_count(count, "count.play")
    };
    if let Some(provider) = provider {
        let source = format!(" · {}", provider.display_name());
        label.push_str(&source);
        visible.push_str(&source);
    }
    let id = format!("music-track-play-count-{}", row.index);
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .min_w_0()
            .overflow_hidden()
            .text_color(ink.secondary)
            .text_size(px(text::CAPTION))
            .children(credits.map(|credits| {
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(5.))
                    .child(credits)
                    .child(div().flex_none().child("·"))
            }))
            .child(
                div()
                    .id(id.clone())
                    .accessibility_id(id)
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .tooltip(guise::tooltip(label))
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .child(visible),
            ),
    )
}

const TRACK_COLUMN_PADDING: f32 = 13.;

fn object_track_order(index: usize) -> isize {
    100 + index as isize * 3
}

fn object_columns(table: TrackTable, ink: Ink) -> Div {
    track_columns()
        .pr(px(TRACK_ACTION_WIDTH + TRACK_COLUMN_PADDING))
        .h(px(HERO_COLUMNS_HEIGHT))
        .text_color(ink.secondary)
        .text_size(px(12.))
        .child(div().w(px(28.)).flex_none().child("#"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(table.artwork, |column| {
                    column.pl(px(TABLE_COVER + TABLE_GAP))
                })
                .child(crate::tr!("library.title-column")),
        )
        .children(
            table
                .artist_column()
                .map(|column| column.child(crate::tr!("library.artist-column"))),
        )
        .child(
            table
                .time_column()
                .child(crate::tr!("library.duration-column")),
        )
}

fn track_columns() -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(TABLE_GAP))
        .px(px(TRACK_COLUMN_PADDING))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_rows_keep_guests_various_artists_and_distinct_native_credits() {
        let page_credit = [("Main Name", None)];
        assert!(same_single_artist(
            page_credit.into_iter(),
            [("main name", None)].into_iter()
        ));
        assert!(!same_single_artist(
            page_credit.into_iter(),
            [("main name", None), ("Guest", None)].into_iter()
        ));
        assert!(!same_single_artist(
            [("Various Artists", None)].into_iter(),
            page_credit.into_iter()
        ));
        assert!(!same_single_artist(
            [("", None)].into_iter(),
            [("", None)].into_iter()
        ));
        let same =
            ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Artist, "101".into()).unwrap();
        let other =
            ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Artist, "102".into()).unwrap();
        assert!(!same_single_artist(
            [("Main Name", Some(&same))].into_iter(),
            [("Main Name", Some(&other))].into_iter()
        ));
        assert!(same_single_artist(
            [("Main Name", Some(&same))].into_iter(),
            [("Alternate spelling", Some(&same))].into_iter()
        ));
    }
}
