use gpui::{
    Context, Div, FontWeight, Pixels, Role, SharedString, Stateful, accesskit::Toggled, div,
    prelude::*, px,
};
use guise::{Icon, IconName};

use crate::{
    music::{ArtistProfile, ArtistRelease, ArtistReleaseSource, ReleaseKind},
    providers::ProviderId,
    ui::{
        MainView,
        assets::provider_mark,
        components::{
            Activate, button, focus_reveal::RevealFocusedItem, glass_control::Tone,
            music::fluid_cover,
        },
        design_system::controls::{ControlDensity, ControlState, ControlVariant},
        fluid_glass::{
            artwork::Seed,
            tokens::{space, text},
        },
        playlist::navigation::Destination,
        theme::secondary,
        workspace::MusicTarget,
    },
};

use super::super::{
    detail::{
        Detail,
        artist_sections::{ARTIST_CONTENT_WIDTH, shelf_count},
    },
    virtual_rows::{LARGE_SECTION, virtual_rows},
};
use super::{ReleaseFilters, ReleaseFocus, ReleaseType};

pub(super) fn preview_layout(compact: bool, width: f32) -> (f32, usize) {
    let gap = if compact { space::SM } else { space::MD };
    let card_width = if compact { 124. } else { 156. };
    (
        gap,
        shelf_count(width.min(ARTIST_CONTENT_WIDTH), card_width, gap),
    )
}

pub(super) const FEATURED_RELEASE_ID: &str = "artist-featured-release-open";

pub(super) fn featured_release(
    profile: &ArtistProfile,
) -> Option<(&ArtistRelease, &ArtistReleaseSource)> {
    let releases = &profile.releases;
    let release = releases
        .iter()
        .find(|release| release.kind == Some(ReleaseKind::Album))
        .or_else(|| releases.first())?;
    Some((release, release.variants.first()?))
}

#[derive(Clone, Copy)]
enum Filter {
    Source(Option<ProviderId>),
    Kind(ReleaseType),
    Order(bool),
    Reset,
}

impl Filter {
    fn apply(self, state: &mut ReleaseFilters) {
        match self {
            Self::Source(None) => state.sources.clear(),
            Self::Source(Some(provider)) => {
                if !state.sources.remove(&provider) {
                    state.sources.insert(provider);
                }
            }
            Self::Kind(kind) => state.kind = kind,
            Self::Order(oldest_first) => state.oldest_first = oldest_first,
            Self::Reset => *state = ReleaseFilters::default(),
        }
    }

    fn selected(self, state: &ReleaseFilters) -> bool {
        match self {
            Self::Source(None) => state.sources.is_empty(),
            Self::Source(Some(provider)) => state.sources.contains(&provider),
            Self::Kind(kind) => state.kind == kind,
            Self::Order(oldest_first) => state.oldest_first == oldest_first,
            Self::Reset => false,
        }
    }
}

impl Detail {
    pub(in crate::ui::music) fn spotify_discography_partial(&self) -> bool {
        self.artist.as_ref().is_some_and(|profile| {
            profile.sources.iter().any(|source| {
                source.page.reference.provider == ProviderId::Spotify
                    && !source
                        .page
                        .artist_details
                        .as_ref()
                        .is_some_and(|details| details.releases_extended)
            })
        })
    }
}

impl MainView {
    pub(in crate::ui::music) fn artist_releases(
        &self,
        detail: &Detail,
        compact: bool,
        width: f32,
        top_clearance: Pixels,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = detail.artist.as_ref()?;
        let filters = &detail.release_filters;
        let spotify_partial = !self.music_request_pending()
            && (filters.sources.is_empty() || filters.sources.contains(&ProviderId::Spotify))
            && detail.spotify_discography_partial();
        if profile.releases.is_empty() && !spotify_partial {
            return None;
        }
        let providers = detail.discography.sources.union(&filters.sources).copied();
        let show_sources = detail.discography.sources.len() > 1 || !filters.sources.is_empty();
        let source_controls = std::iter::once((
            "artist-source-all".to_owned(),
            crate::tr!("catalog.all-services"),
            Filter::Source(None),
        ))
        .chain(providers.map(|provider| {
            (
                format!("artist-source-{}", provider.as_str()),
                provider.display_name(),
                Filter::Source(Some(provider)),
            )
        }));
        let type_controls = [
            ("artist-type-album", ReleaseType::Album),
            ("artist-type-ep", ReleaseType::Ep),
            ("artist-type-single", ReleaseType::Single),
            ("artist-type-other", ReleaseType::Other),
        ];
        let show_types = filters.kind != ReleaseType::All
            || detail
                .discography
                .kinds
                .into_iter()
                .filter(|&kind| kind)
                .count()
                > 1;
        let release_count = detail.discography.indices.len();
        let controls = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .when(show_sources, |controls| {
                controls.child(filter_row(
                    "artist-filter-sources",
                    crate::tr!("library.services-column"),
                    source_controls
                        .enumerate()
                        .map(|(index, (id, name, filter))| {
                            self.artist_filter(id, name, filter, 375 + index as isize, filters, cx)
                        }),
                ))
            })
            .when(show_types, |controls| {
                let all = self.artist_filter(
                    "artist-type-all",
                    crate::tr!("catalog.all-types"),
                    Filter::Kind(ReleaseType::All),
                    382,
                    filters,
                    cx,
                );
                let types = type_controls
                    .into_iter()
                    .enumerate()
                    .filter(|(_, (_, kind))| {
                        detail.discography.kinds[*kind as usize] || filters.kind == *kind
                    })
                    .map(|(index, (id, kind))| {
                        self.artist_filter(
                            id,
                            kind.group_title(),
                            Filter::Kind(kind),
                            383 + index as isize,
                            filters,
                            cx,
                        )
                    });
                controls.child(filter_row(
                    "artist-filter-types",
                    crate::tr!("catalog.release-type"),
                    std::iter::once(all).chain(types),
                ))
            })
            .when(release_count > 1 || filters.oldest_first, |controls| {
                controls.child(filter_row(
                    "artist-filter-sort",
                    crate::tr!("library.sort"),
                    [
                        self.artist_filter(
                            "artist-sort-newest",
                            crate::tr!("catalog.newest-first"),
                            Filter::Order(false),
                            387,
                            filters,
                            cx,
                        ),
                        self.artist_filter(
                            "artist-sort-oldest",
                            crate::tr!("catalog.oldest-first"),
                            Filter::Order(true),
                            388,
                            filters,
                            cx,
                        ),
                    ],
                ))
            })
            .when(filters != &ReleaseFilters::default(), |controls| {
                controls.child(div().flex().child(self.artist_filter(
                    "artist-filter-reset",
                    crate::tr!("action.reset"),
                    Filter::Reset,
                    389,
                    filters,
                    cx,
                )))
            });
        let cards = self.artist_release_grid(detail, compact, width, top_clearance, None, cx)?;
        Some(
            div().child(
                div()
                    .id("artist-discography")
                    .accessibility_id("artist-discography")
                    .role(Role::Group)
                    .aria_label(crate::tr!("catalog.discography"))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(self.artist_release_heading(
                        crate::tr!("catalog.discography"),
                        false,
                        cx,
                    ))
                    .child(controls)
                    .when(spotify_partial, |section| {
                        let label = crate::tr!("catalog.partial-spotify-discography");
                        section.child(
                            div()
                                .id("artist-discography-spotify-partial")
                                .accessibility_id("artist-discography-spotify-partial")
                                .role(Role::Label)
                                .aria_label(label)
                                .text_color(secondary())
                                .child(label),
                        )
                    })
                    .when(release_count == 0 && !spotify_partial, |section| {
                        let message = if profile.releases.is_empty() && self.music_request_pending()
                        {
                            crate::tr!("catalog.loading-releases")
                        } else if filters != &ReleaseFilters::default() {
                            crate::tr!("catalog.no-filtered-releases")
                        } else {
                            crate::tr!("catalog.no-releases")
                        };
                        section.child(
                            div()
                                .id("artist-discography-empty")
                                .accessibility_id("artist-discography-empty")
                                .role(Role::Label)
                                .aria_label(message)
                                .text_color(secondary())
                                .child(message),
                        )
                    })
                    .child(
                        div()
                            .id("artist-release-cards")
                            .when(release_count > LARGE_SECTION, |grid| {
                                grid.tab_index(400).tab_group().tab_stop(false)
                            })
                            .child(cards),
                    ),
            ),
        )
    }

    pub(in crate::ui::music) fn artist_featured_release(
        &self,
        detail: &Detail,
        top_clearance: Pixels,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (_, source) = featured_release(detail.artist.as_ref()?)?;
        let title = source.display_title();
        let provider = source.object.provider;
        let caption = source.release_date();
        let action = self
            .artist_release_action(
                detail,
                source,
                FEATURED_RELEASE_ID.into(),
                title.clone(),
                371,
                false,
                cx,
            )
            .w_full()
            .min_w_0()
            .gap(px(space::SM))
            .child(
                fluid_cover(
                    source.item.artwork.as_deref(),
                    Some(Seed::object(&source.object)),
                    64.,
                    6.,
                )
                .flex_none(),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(
                        div()
                            .line_clamp(2)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .child(caption.map_or_else(
                                || provider.display_name().to_owned(),
                                |date| format!("{date} · {}", provider.display_name()),
                            )),
                    ),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::SM))
                .child(
                    super::heading(
                        "artist-featured-release",
                        crate::tr!("catalog.featured-release"),
                    )
                    .text_size(px(text::SECTION_TITLE)),
                )
                .child(RevealFocusedItem {
                    id: "artist-featured-release-focus".into(),
                    item: action.into_any_element(),
                    scroll: self.scroll.clone(),
                    top_clearance,
                    #[cfg(all(test, windows, feature = "capture"))]
                    capture: Some(self.music.artist_release_focus_bounds.clone()),
                }),
        )
    }

    pub(in crate::ui::music) fn artist_overview_discography(
        &self,
        detail: &Detail,
        width: f32,
        top_clearance: Pixels,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let profile = detail.artist.as_ref()?;
        if profile.releases.is_empty() {
            return None;
        }
        let groups = ReleaseType::GROUPS
            .into_iter()
            .filter(|kind| !detail.discography.groups[*kind as usize].is_empty())
            .filter_map(|kind| {
                let cards =
                    self.artist_release_grid(detail, false, width, top_clearance, Some(kind), cx)?;
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::SM))
                        .child(
                            div()
                                .id(kind.heading_id())
                                .accessibility_id(kind.heading_id())
                                .role(Role::Heading)
                                .aria_label(kind.group_title())
                                .text_size(px(text::BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(kind.group_title()),
                        )
                        .child(cards),
                )
            });
        Some(
            div()
                .id("artist-overview-discography")
                .accessibility_id("artist-overview-discography")
                .role(Role::Group)
                .aria_label(crate::tr!("catalog.discography"))
                .flex()
                .flex_col()
                .gap(px(space::LG))
                .child(self.artist_release_heading(crate::tr!("catalog.discography"), true, cx))
                .children(groups),
        )
    }

    fn artist_release_grid(
        &self,
        detail: &Detail,
        compact: bool,
        width: f32,
        top_clearance: Pixels,
        group: Option<ReleaseType>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let profile = detail.artist.as_ref()?;
        let (releases, first_order, grid_id) = if let Some(kind) = group {
            let first = ReleaseType::GROUPS
                .into_iter()
                .take_while(|candidate| *candidate != kind)
                .map(|candidate| detail.discography.groups[candidate as usize].len())
                .sum::<usize>();
            (
                detail.discography.groups[kind as usize].clone(),
                400 + first as isize * 8,
                kind.grid_id(),
            )
        } else {
            (
                detail.discography.indices.clone(),
                400,
                ReleaseType::All.grid_id(),
            )
        };
        let release_count = releases.len();
        let gap = if compact { 8. } else { 12. };
        let render_card = move |view: &MainView,
                                detail: &Detail,
                                position,
                                index: usize,
                                cx: &Context<MainView>| {
            let release = detail.artist.as_ref()?.releases.get(index)?;
            let mut variants = release
                .variants
                .iter()
                .filter(|source| group.is_some() || detail.release_filters.accepts_source(source));
            let first = variants.next()?;
            Some(view.artist_release_card(
                detail,
                release,
                first,
                variants,
                compact,
                top_clearance,
                first_order + position as isize * 8,
                cx,
            ))
        };
        let cards =
            if release_count > LARGE_SECTION {
                let edge = if compact { 112. } else { 144. };
                let columns = ((width + gap) / (edge + 12. + gap)).floor().max(1.) as usize;
                let controls_per_line = ((edge + 2.) / 27.).floor() as usize;
                let max_actions = if group.is_some() {
                    detail.discography.overview_max_actions
                } else {
                    detail.discography.max_actions
                };
                let controls_height = 27. * max_actions.div_ceil(controls_per_line) as f32;
                let caption = if group.is_some() || detail.discography.has_caption {
                    21.
                } else {
                    0.
                };
                let stride = px(edge + 54. + caption + controls_height + gap);
                let restore = detail
                    .artist_restore
                    .as_ref()
                    .and_then(|focus| {
                        releases.iter().position(|&i| {
                            profile.releases[i]
                                .variants
                                .iter()
                                .any(|source| focus.source.targets(source))
                        })
                    })
                    .map(|i| i / columns);
                let view = cx.weak_entity();
                virtual_rows(
                    grid_id,
                    release_count.div_ceil(columns),
                    stride,
                    px(gap),
                    restore,
                    move |row, cx| {
                        view.update(cx, |view, cx| {
                            let start = row * columns;
                            let Some(detail) = view.displayed_music_object() else {
                                return div().into_any_element();
                            };
                            let children = releases[start..(start + columns).min(release_count)]
                                .iter()
                                .enumerate()
                                .filter_map(|(offset, &index)| {
                                    render_card(view, detail, start + offset, index, cx)
                                });
                            div()
                                .flex()
                                .gap(px(gap))
                                .children(children)
                                .into_any_element()
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    },
                )
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(gap))
                    .children(releases.iter().copied().enumerate().filter_map(
                        |(position, index)| render_card(self, detail, position, index, cx),
                    ))
                    .into_any_element()
            };
        Some(cards)
    }

    pub(in crate::ui::music) fn artist_release_preview(
        &self,
        detail: &Detail,
        compact: bool,
        width: f32,
        top_clearance: Pixels,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let profile = detail.artist.as_ref()?;
        if profile.releases.is_empty() {
            return None;
        }
        let (gap, limit) = preview_layout(compact, width);
        let groups = ReleaseType::GROUPS
            .into_iter()
            .enumerate()
            .filter_map(|(section, kind)| {
                let entries = detail.discography.shelf(kind, limit);
                if entries.is_empty() {
                    return None;
                }
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::XS))
                        .child(
                            super::heading(kind.heading_id(), kind.group_title())
                                .text_size(px(text::BODY)),
                        )
                        .child(div().flex().flex_wrap().gap(px(gap)).children(
                            entries.iter().enumerate().filter_map(|(index, &entry)| {
                                let release = &profile.releases[entry];
                                let (first, others) = release.variants.split_first()?;
                                Some(self.artist_release_card(
                                    detail,
                                    release,
                                    first,
                                    others.iter(),
                                    compact,
                                    top_clearance,
                                    400 + ((section * limit + index) * 8) as isize,
                                    cx,
                                ))
                            }),
                        )),
                )
            });
        Some(
            div().child(
                div()
                    .id("artist-overview-discography")
                    .accessibility_id("artist-overview-discography")
                    .role(Role::Group)
                    .aria_label(crate::tr!("catalog.discography"))
                    .flex()
                    .flex_col()
                    .gap(px(space::SM))
                    .child(self.artist_release_heading(crate::tr!("catalog.discography"), true, cx))
                    .children(groups),
            ),
        )
    }

    fn artist_filter(
        &self,
        id: impl Into<SharedString>,
        name: &str,
        filter: Filter,
        order: isize,
        state: &ReleaseFilters,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selected = filter.selected(state);
        let name = name.to_owned();
        let material = self.glass_controls(cx);
        let variant = if matches!(filter, Filter::Reset) {
            ControlVariant::TextAction
        } else {
            ControlVariant::SecondaryButton
        };
        let button = variant
            .with_density(
                button(id.into(), name.clone(), order),
                ControlDensity::Compact,
            )
            .text_size(px(text::CAPTION))
            .when(!matches!(filter, Filter::Reset), |button| {
                button.aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
            });
        variant
            .paint(
                button,
                material,
                ControlState {
                    active: selected,
                    ..Default::default()
                },
            )
            .child(name)
            .on_activate(cx.listener(move |view, _, _, cx| {
                if let Some(detail) = view.music.object.as_mut() {
                    let previous = detail.release_filters.clone();
                    filter.apply(&mut detail.release_filters);
                    if previous == detail.release_filters {
                        return;
                    }
                    detail.update_discography();
                    detail.artist_return = None;
                    detail.artist_restore = None;
                    view.reset_list_prefetch(cx);
                    cx.notify();
                }
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn artist_release_card<'a>(
        &self,
        detail: &Detail,
        release: &ArtistRelease,
        first: &ArtistReleaseSource,
        others: impl Iterator<Item = &'a ArtistReleaseSource>,
        compact: bool,
        top_clearance: Pixels,
        order: isize,
        cx: &Context<Self>,
    ) -> Div {
        let edge = if compact { 112. } else { 144. };
        let title = first.display_title();
        let provider = first.object.provider;
        let play_name = crate::trf!("catalog.play-on", title, service = provider.display_name());
        let cover = fluid_cover(
            first.item.artwork.as_deref(),
            Some(Seed::object(&first.object)),
            edge,
            8.,
        );
        let open = self
            .artist_release_action(
                detail,
                first,
                open_id(first),
                title.clone(),
                order,
                false,
                cx,
            )
            .w_full()
            .min_w_0()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .child(cover)
            .child(
                div()
                    .w_full()
                    .line_height(px(17.))
                    .line_clamp(2)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        let kind = match release.kind {
            Some(ReleaseKind::Album) => Some(crate::tr!("track.album")),
            Some(ReleaseKind::Single) => Some(crate::tr!("catalog.single")),
            Some(ReleaseKind::Ep) => Some("EP"),
            None => None,
        };
        let caption = first
            .release_date()
            .into_iter()
            .chain(kind)
            .collect::<Vec<_>>()
            .join(" · ");
        let play = self
            .artist_release_action(
                detail,
                first,
                play_id(first),
                play_name.clone(),
                order + 1,
                true,
                cx,
            )
            .size(px(25.))
            .justify_center()
            .tooltip(guise::tooltip(play_name))
            .child(Icon::new(IconName::Play).pixel_size(px(13.)));
        let reveal = |id: SharedString, item: Stateful<Div>| RevealFocusedItem {
            id: format!("{id}-focus").into(),
            item: item.into_any_element(),
            scroll: self.scroll.clone(),
            top_clearance,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: Some(self.music.artist_release_focus_bounds.clone()),
        };
        let sources = others.enumerate().map(|(index, variant)| {
            let provider = variant.object.provider;
            let name = crate::trf!(
                "catalog.open-release-by-name",
                title = variant.display_title(),
                subtitle = provider.display_name()
            );
            let id = source_id(variant);
            let action = self
                .artist_release_action(
                    detail,
                    variant,
                    id.clone(),
                    name.clone(),
                    order + 2 + index as isize,
                    false,
                    cx,
                )
                .size(px(25.))
                .justify_center()
                .tooltip(guise::tooltip(name))
                .child(provider_mark(provider, 15.));
            reveal(id, action)
        });
        div()
            .w(px(edge + 12.))
            .flex_none()
            .p(px(5.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(reveal(open_id(first), open))
            .when(!caption.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(11.))
                        .text_color(secondary())
                        .child(caption),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(2.))
                    .child(reveal(play_id(first), play))
                    .child(provider_mark(provider, 15.))
                    .children(sources),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn artist_release_action(
        &self,
        detail: &Detail,
        source: &ArtistReleaseSource,
        id: SharedString,
        name: String,
        order: isize,
        play: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let target = MusicTarget {
            object: source.object.clone(),
            profile: source.profile.clone(),
            title: source.display_title(),
            artwork: source.item.artwork.clone(),
        };
        let intent = Destination::Object(target.clone());
        let restore_handle = detail
            .artist_restore
            .as_ref()
            .filter(|restore| restore.source.control == id && restore.source.targets(source))
            .map(|restore| &restore.handle);
        let return_to = ReleaseFocus {
            control: id.clone(),
            object: target.object.clone(),
            profile: target.profile.clone(),
            order,
        };
        let restore_button = button(id, name, order)
            .rounded(px(6.))
            .when_some(restore_handle, |button, handle| button.track_focus(handle));
        self.glass_controls(cx)
            .paint(restore_button, Tone::Quiet)
            .children(self.prefetch_visibility_probe([intent]))
            .on_activate(cx.listener(move |view, _, window, cx| {
                let Some(detail) = view.music.object.as_mut() else {
                    return;
                };
                detail.artist_return = Some(return_to.clone());
                if let Some(source) = detail.artist.as_ref().and_then(|artist| {
                    artist.sources.iter().find(|source| {
                        source.page.reference.provider == target.object.provider
                            && source.profile == target.profile
                    })
                }) {
                    view.music.artist_discography = Some(source.clone());
                }
                if play {
                    view.music.artist_play = Some(target.clone());
                }
                view.open_music_target(target.clone(), window, cx);
                if view.workspace.routes.current().music_target() != Some(&target) {
                    view.music.artist_play = None;
                }
            }))
    }
}

fn filter_row(
    id: &'static str,
    label: &'static str,
    buttons: impl IntoIterator<Item = Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(label)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::XS))
        .child(
            div()
                .flex_none()
                .pr(px(space::XS))
                .text_size(px(text::CAPTION))
                .text_color(secondary())
                .child(label),
        )
        .children(buttons)
}

fn release_id(action: &str, source: &ArtistReleaseSource) -> SharedString {
    let provider = source.object.provider.as_str();
    let id = &source.object.id;
    SharedString::from(format!("artist-release-{action}-{provider}-{id}"))
}

pub(super) fn open_id(source: &ArtistReleaseSource) -> SharedString {
    release_id("open", source)
}
pub(super) fn source_id(source: &ArtistReleaseSource) -> SharedString {
    release_id("source", source)
}
pub(super) fn play_id(source: &ArtistReleaseSource) -> SharedString {
    release_id("play", source)
}
