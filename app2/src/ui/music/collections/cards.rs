use std::borrow::Cow;

use gpui::{
    Context, Div, IntoElement, SharedString, Stateful, Toggled, Window, div, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    music::{
        ObjectKind,
        library::{Entry, EntryAction, LibraryRow, Scope},
    },
    playlist::PlaylistKey,
    providers::ProviderId,
    ui::{
        MainView,
        components::{
            Activate, button, entity_link,
            music::{card_title, fluid_cover},
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            icons::{Glyph, animated_glyph},
        },
        fluid_glass::{
            artwork::Seed,
            tokens::{self, radius, size, space, text},
        },
        labels::track_count,
        playlist::artwork::playlist_cover,
        theme::secondary,
        workspace::{
            MusicTarget, Target,
            pins::{PinRequest, pin_of_object, pin_of_target},
        },
    },
};

use super::{super::prefetch::entry_target, list::source_marks, motion::Surface};
use crate::ui::music::detail::hero_motion::{cover_span, painted_fragment, shared_artwork};

const TILE_PADDING: f32 = space::SM;
const TILE_INSET: f32 = TILE_PADDING + 1.;
const GAP: f32 = space::MD;
const PREFERRED_EDGE: f32 = 152.;
const MIN_EDGE: f32 = 124.;
const DESKTOP_COLUMNS: usize = 8;
const CAPTION_HEIGHT: f32 = 72.;
pub(super) const COLLECTION_PIN_TARGET: f32 = size::XS;
pub(super) const PIN_GROUP: &str = "collection-pinnable";

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Grid {
    pub(super) columns: usize,
    edge: f32,
    portrait: bool,
}

impl Grid {
    pub(super) fn new(width: f32) -> Self {
        let spacing = 2. * TILE_INSET + GAP;
        let fit = ((width + GAP) / (MIN_EDGE + spacing)) as usize;
        let preferred = ((width + GAP) / (PREFERRED_EDGE + spacing)) as usize;
        let columns = fit.min(preferred.max(DESKTOP_COLUMNS)).max(1);
        let edge = ((width + GAP) / columns as f32 - GAP - 2. * TILE_INSET).max(1.);
        Self {
            columns,
            edge,
            portrait: false,
        }
    }

    fn catalog(width: f32, preferred: f32, portrait: bool) -> Self {
        let available = width + GAP;
        let columns = ((available / (preferred + 2. * TILE_INSET + GAP)).round() as usize).max(1);
        let edge = (available / columns as f32 - GAP - 2. * TILE_INSET).max(1.);
        Self {
            columns,
            edge,
            portrait,
        }
    }

    pub(super) fn portraits(width: f32) -> Self {
        Self::catalog(width, 174., true)
    }

    pub(super) fn playlists(width: f32) -> Self {
        Self::catalog(width, 186., false)
    }

    pub(super) fn row_height(self) -> f32 {
        self.edge + CAPTION_HEIGHT + 2. * TILE_INSET
    }

    fn tile_width(self) -> f32 {
        self.edge + 2. * TILE_INSET
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn first_album_tile_cover_for_capture(
        &self,
        window: &gpui::Window,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let library = &self.music.collections;
        let row = library.row_at(0)?;
        let entry = row.entry(library.row_sources());
        window.rendered_span(cover_span(("library", &entry.key)))
    }

    pub(super) fn playlist_shortcuts(&self, cx: &Context<Self>) -> Option<Div> {
        let location = &self.music.collections.location;
        if !location.query.is_empty() || location.downloaded {
            return None;
        }
        let mut pins = self
            .pins
            .items()
            .iter()
            .filter(|pin| {
                pin.id.kind == crate::storage::PinnedKind::Playlist
                    && (location.sources.is_empty()
                        || location.sources.iter().any(|source| match source {
                            Scope::Local => pin.id.provider.is_none(),
                            Scope::Provider { provider, profile } => {
                                Some(*provider) == pin.id.provider && *profile == pin.id.profile
                            }
                        }))
            })
            .peekable();
        pins.peek()?;
        let material = self.glass_controls(cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(space::MD))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(text::METADATA))
                        .text_color(secondary())
                        .child(crate::tr!("navigation.pinned")),
                )
                .child(
                    div()
                        .id("playlist-shortcuts")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap(px(space::XS))
                        .children(pins.take(8).enumerate().map(|(index, pin)| {
                            let id = pin.id.clone();
                            ControlVariant::TextAction
                                .paint(
                                    button(
                                        format!("pinned-playlist-{}", cover_span(&id)),
                                        pin.title.clone(),
                                        70 + index as isize,
                                    )
                                    .flex_none()
                                    .h(px(size::MD))
                                    .max_w(px(216.))
                                    .px(px(space::SM))
                                    .gap(px(space::SM))
                                    .child(fluid_cover(
                                        pin.artwork.as_deref(),
                                        None,
                                        24.,
                                        radius::THUMB,
                                    ))
                                    .child(div().min_w_0().truncate().child(pin.title.clone())),
                                    material,
                                    ControlState::default(),
                                )
                                .on_activate(cx.listener(move |view, _, window, cx| {
                                    view.open_pinned(id.clone(), window, cx)
                                }))
                        })),
                ),
        )
    }

    pub(super) fn collection_tiles(
        &self,
        row: usize,
        grid: Grid,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let library = &self.music.collections;
        div()
            .flex()
            .gap(px(GAP))
            .pt(px(8.))
            .h(px(grid.row_height()))
            .children(
                (row * grid.columns..((row + 1) * grid.columns).min(library.row_len())).map(
                    |index| match library.row_at(index) {
                        Some(row) => self
                            .collection_tile(index, row, grid, window, cx)
                            .into_any_element(),
                        None => div()
                            .flex_none()
                            .w(px(grid.tile_width()))
                            .into_any_element(),
                    },
                ),
            )
    }

    fn collection_tile(
        &self,
        index: usize,
        row: &LibraryRow,
        grid: Grid,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let library = &self.music.collections;
        let entry = row.entry(library.row_sources());
        let actions = library.library_action_token();
        let byline = collection_subtitle(entry);
        let year = entry.year.map(|year| year.to_string()).unwrap_or_default();
        let subtitle = [byline.as_ref(), year.as_str()]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let marks = row
            .scopes()
            .map(Scope::label)
            .collect::<Vec<_>>()
            .join(", ");
        let label = [entry.title.as_str(), &subtitle, &marks]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let action = entry.action.clone();
        let title = entry.title.clone();
        let artwork = entry.artwork.clone();
        let origin_id = cover_span(("library", &entry.key));
        let (layout_motion, opacity) =
            self.collection_motion(origin_id, Surface::Cover, window, cx);
        let edge = grid.edge;
        let order = 102 + index as isize * 3;
        let id = match &entry.action {
            _ if grid.portrait => format!("library-row-{index}"),
            EntryAction::LocalPlaylist { id, .. } => format!("local-playlist-{id}"),
            EntryAction::Object { object, .. } if object.kind == ObjectKind::Playlist => {
                format!("library-playlist-{index}")
            }
            _ => format!("library-album-{index}"),
        };
        let hint = entry_target(entry);
        let visibility = self.prefetch_visibility_probe(hint.iter().cloned());
        let material = self.glass_controls(cx);
        let card = ControlVariant::TextAction
            .paint(
                button(SharedString::from(id.clone()), label, order)
                    .flex_none()
                    .opacity(opacity)
                    .flex_col()
                    .items_start()
                    .justify_start()
                    .w(px(grid.tile_width()))
                    .min_w_0()
                    .p(px(TILE_PADDING))
                    .gap(px(space::XS))
                    .rounded(px(radius::CONTROL)),
                material,
                ControlState::default(),
            )
            .text_color(rgb(if material.contrast() {
                tokens::contrast::PRIMARY
            } else {
                tokens::PRIMARY
            }))
            .child({
                let cover = if grid.portrait {
                    artist_cover(entry, edge)
                } else {
                    self.collection_cover(entry, edge, radius::CONTROL)
                };
                if let Some(motion) = self.music_hero_motion() {
                    shared_artwork(cover, origin_id, Some(motion))
                } else {
                    // Reflow stays inside the collection's scroll mask.
                    painted_fragment(cover, origin_id, layout_motion)
                }
            })
            .when(grid.portrait, |card| card.items_center())
            .when(subtitle.is_empty() || grid.portrait, |card| {
                card.child(
                    div()
                        .flex_none()
                        .w_full()
                        .h(px(38.))
                        .overflow_hidden()
                        .text_size(px(text::CARD_TITLE))
                        .line_height(px(19.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .when(grid.portrait, |title| title.text_center())
                        .child(entry.title.clone()),
                )
            })
            .when(!subtitle.is_empty() && !grid.portrait, |card| {
                card.child(card_title(entry.title.clone()).flex_none().h(px(19.)))
                    .child(
                        div()
                            .flex_none()
                            .h(px(17.))
                            .line_height(px(17.))
                            .w_full()
                            .truncate()
                            .text_color(secondary())
                            .text_size(px(text::METADATA))
                            .child(subtitle),
                    )
            })
            .child(
                source_marks(row)
                    .flex_none()
                    .h(px(16.))
                    .when(grid.portrait, |marks| marks.justify_center()),
            )
            .on_activate(cx.listener(move |view, _, window, cx| {
                if !view
                    .music
                    .collections
                    .accepts_library_action(actions.as_ref())
                {
                    return;
                }
                view.navigate_from_artwork(origin_id, window, cx, |view, window, cx| {
                    view.activate_library_entry(&action, &title, artwork.as_deref(), window, cx);
                });
            }));
        let pin = self
            .collection_pin_control(entry, format!("collection-card-pin-{index}"), order + 1, cx)
            .map(|pin| {
                pin.absolute()
                    .right(px(TILE_PADDING + space::XS))
                    .top(px(TILE_PADDING + space::XS))
                    .bg(rgb(if material.contrast() {
                        tokens::contrast::SURFACE
                    } else {
                        tokens::SURFACE
                    }))
                    .rounded(px(radius::CONTROL))
            });
        div()
            .id(("collection-card", index))
            .group(PIN_GROUP)
            .relative()
            .flex_none()
            .child(entity_link::hint(card, &id, order, hint, cx))
            .children(visibility)
            .children(pin)
    }

    pub(super) fn collection_pin_control(
        &self,
        entry: &Entry,
        id: String,
        order: isize,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let pin = collection_pin(entry)?;
        let actions = self.music.collections.library_action_token();
        let pinned = self.is_pinned(&pin.id);
        let label = if pinned {
            crate::tr!("action.unpin")
        } else {
            crate::tr!("action.pin")
        };
        let material = self.glass_controls(cx);
        let status = self.pin_status(&pin.id);
        Some(
            ControlVariant::GhostIcon
                .paint(
                    button(id.clone(), format!("{label} · {}", entry.title), order)
                        .debug_selector(|| id.clone())
                        .size(px(COLLECTION_PIN_TARGET))
                        .flex_none()
                        .block_mouse_except_scroll()
                        .justify_center()
                        .aria_toggled(Toggled::from(pinned))
                        .when_some(status, |button, status| {
                            button
                                .aria_description(status)
                                .child(Icon::new(IconName::LoaderCircle).pixel_size(px(space::LG)))
                        })
                        .when(status.is_none(), |button| {
                            button.child(animated_glyph(
                                id,
                                Glyph::Pin,
                                pinned,
                                space::LG,
                                None,
                                cx,
                            ))
                        }),
                    material,
                    ControlState {
                        active: pinned,
                        ..ControlState::default()
                    },
                )
                .when(!pinned && status.is_none() && !material.contrast(), |pin| {
                    pin.opacity(0.65)
                        .group_hover(PIN_GROUP, |style| style.opacity(1.))
                        .focus_visible(|style| style.opacity(1.))
                })
                .tooltip(guise::tooltip(status.unwrap_or(label)))
                .on_activate(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    if view
                        .music
                        .collections
                        .accepts_library_action(actions.as_ref())
                    {
                        view.toggle_pin(pin.clone(), cx);
                    }
                })),
        )
    }

    pub(super) fn collection_cover(&self, entry: &Entry, edge: f32, radius: f32) -> Div {
        let url = entry.artwork.as_deref();
        let key = match &entry.action {
            EntryAction::LocalPlaylist { id, .. } => PlaylistKey::Local(*id),
            EntryAction::Object {
                profile, object, ..
            } if object.kind == ObjectKind::Playlist => PlaylistKey::Source {
                provider: object.provider,
                profile: Some(profile.clone()),
                id: object.id.clone(),
            },
            _ => return fluid_cover(url, Seed::entry(&entry.action), edge, radius),
        };
        playlist_cover(
            url,
            self.playlist_artwork_candidates(&key),
            Seed::collection(&key),
            edge,
            radius,
        )
    }
}

fn artist_cover(entry: &Entry, edge: f32) -> Div {
    let initials = entry
        .title
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    div()
        .size(px(edge))
        .flex_none()
        .relative()
        .overflow_hidden()
        .rounded_full()
        .bg(rgb(tokens::ELEVATED))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((edge * 0.30).min(60.)))
        .text_color(rgb(tokens::PRIMARY))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(initials)
        .child(crate::ui::fluid_glass::artwork::thumbnail(
            entry.artwork.as_deref(),
            None,
            px(edge / 2.),
            false,
        ))
}

pub(super) fn collection_subtitle(entry: &Entry) -> Cow<'_, str> {
    match &entry.action {
        EntryAction::LocalPlaylist {
            track_count: count, ..
        } => Cow::Owned(track_count(*count)),
        // Older saved Spotify collections may carry an owner username in this field.
        EntryAction::Object { object, .. }
            if object.provider == ProviderId::Spotify && object.kind == ObjectKind::Playlist =>
        {
            Cow::Borrowed("")
        }
        _ => Cow::Borrowed(&entry.subtitle),
    }
}

fn collection_pin(entry: &Entry) -> Option<PinRequest> {
    match &entry.action {
        EntryAction::LocalPlaylist { id, .. } => {
            Some(pin_of_target(&Target::local(*id, entry.title.clone())))
        }
        EntryAction::Object {
            profile, object, ..
        } => pin_of_object(&MusicTarget {
            object: object.clone(),
            profile: Some(profile.clone()),
            title: entry.title.clone(),
            artwork: entry.artwork.clone(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_shrink_to_keep_eight_columns_until_the_minimum_edge() {
        let wide = Grid::new(1_552.);
        let docked = Grid::new(1_240.);
        assert_eq!(wide.columns, 8);
        assert_eq!(docked.columns, wide.columns);
        assert!(docked.edge < wide.edge);
        assert_eq!(Grid::new(1_200.).columns, 7);

        for width in [396., 800., 1_200., 1_240., 1_552., 2_500.] {
            let grid = Grid::new(width);
            let occupied = grid.columns as f32 * grid.tile_width()
                + grid.columns.saturating_sub(1) as f32 * GAP;
            assert!((occupied - width).abs() < 0.01);
        }
    }
}
