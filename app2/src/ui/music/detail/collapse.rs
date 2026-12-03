use gpui::{Context, Div, IntoElement, Role, div, prelude::*, px};
use guise::{Button, IconName, Size, Variant};

use crate::{
    music::ObjectKind,
    playback::{Status, can_resolve},
    ui::{
        MainView,
        components::{
            Activate,
            music::control,
            scrollbar::{ScrollSurface, scroll_offset},
        },
        design_system::{controls, icons},
        fluid_glass::{
            artist_portrait::ArtistPortrait,
            artwork::{self, Seed},
        },
        playlist::popup::MenuKind,
    },
};

use super::super::{PlaybackAction, detail_style};
use super::{
    artist_artwork, artist_banner,
    hero_motion::{HERO_ARTWORK_SPAN, cover_span, shared_artwork},
    playlist_key,
    sticky_hero::{CollapsingMediaHero, HeroHeader, blend_hero_artwork, scroll_to_hero_top},
};

pub(super) fn artist_sources_fit(hero: CollapsingMediaHero) -> bool {
    hero.expanded_height() >= px(212.)
}

impl MainView {
    pub(in crate::ui) fn object_hero_scroll(
        &self,
        width: f32,
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<CollapsingMediaHero> {
        let detail = self.displayed_music_object()?;
        let page = &detail.data.as_ref()?.page;
        if detail.hidden
            || !matches!(
                page.reference.kind,
                ObjectKind::Album
                    | ObjectKind::Artist
                    | ObjectKind::Playlist
                    | ObjectKind::Collection
            )
        {
            return None;
        }
        let size = match page.reference.kind {
            ObjectKind::Album => {
                detail_style::HeroSize::release(width, compact, detail.release_presentation())
            }
            kind => detail_style::HeroSize::fluid(width, compact, kind == ObjectKind::Artist),
        };
        let cover = size.cover.min(340.);
        let height = cover + size.vertical_inset * 2. + if compact { 8. } else { 0. };
        let offset = scroll_offset(&self.scroll);
        let reduced = self.reduced_motion || self.fluid_high_contrast(cx);
        let title = size.title.min(64.);
        Some(if page.reference.kind == ObjectKind::Album {
            let headroom = if compact || self.has_selected_release() {
                0.
            } else {
                28.
            };
            CollapsingMediaHero::for_release(
                height + headroom,
                cover,
                title,
                offset,
                self.scroll.max_offset().y,
                reduced,
            )
        } else {
            CollapsingMediaHero::new(height, cover, title, offset, reduced)
        })
    }

    pub(in crate::ui) fn object_collapsing_header(
        &self,
        hero: CollapsingMediaHero,
        width: f32,
        margin: f32,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let detail = self.displayed_music_object()?;
        let data = detail.data.as_ref()?;
        let page = &data.page;
        let target = &detail.target;
        let kind = page.reference.kind;
        let artist = kind == ObjectKind::Artist;
        let profile = detail.artist.as_ref();
        let title = if page.title.is_empty() {
            target.title.as_str()
        } else {
            &page.title
        };
        let standalone_release = kind == ObjectKind::Album && !self.has_selected_release();
        let kind_label = if standalone_release {
            detail.release_kind_label()
        } else {
            self.displayed_kind_label(kind, Some(page))
        };
        let key = playlist_key(data);
        let byline = self.object_header_credits(div(), page, &key, cx);
        let audience = page
            .artist_details
            .as_ref()
            .filter(|_| profile.is_none())
            .and_then(detail_style::monthly_audience)
            .map(|label| {
                div()
                    .id("music-artist-audience")
                    .accessibility_id("music-artist-audience")
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .min_w_0()
                    .truncate()
                    .child(label)
                    .into_any_element()
            });
        let subtitle = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.))
            .when_some(byline, |row, links| {
                row.child(links).child(div().child("·"))
            })
            .child(audience.unwrap_or_else(|| {
                let label = div().flex_none().child(kind_label);
                if standalone_release {
                    label
                        .id("music-object-release-kind")
                        .accessibility_id("music-object-release-kind")
                        .role(Role::Label)
                        .aria_label(kind_label)
                        .into_any_element()
                } else {
                    label.into_any_element()
                }
            }))
            .into_any_element();
        let playable = page.tracks.iter().any(|track| can_resolve(&key, track));
        let status = (self.player_snapshot.key.as_ref() == Some(&key))
            .then_some(&self.player_snapshot.status);
        let playing = matches!(status, Some(Status::Playing));
        let paused = matches!(status, Some(Status::Paused));
        let loading = matches!(status, Some(Status::Loading));
        let (label, state) = if loading {
            (crate::tr!("status.loading"), icons::GlyphState::Loading)
        } else if playing {
            (crate::tr!("action.pause"), icons::GlyphState::Rest)
        } else {
            (crate::tr!("action.listen"), icons::GlyphState::Rest)
        };
        let radius = hero.artwork_radius();
        let edge = hero.artwork_size();
        let high_contrast = self.fluid_high_contrast(cx);
        let image = profile
            .and_then(artist_artwork)
            .or(page.artwork.as_deref())
            .or_else(|| detail.release_artwork())
            .or_else(|| {
                detail
                    .source_hints_visible()
                    .then_some(target.artwork.as_deref())
                    .flatten()
            });
        let panorama = profile
            .and_then(artist_banner)
            .or_else(|| page.artist_details.as_ref()?.banner.as_deref());
        let seed = Seed::object(&page.reference);
        let artwork = div().relative().size(px(edge)).child(blend_hero_artwork(
            cover_span(("object-hero", &target.object)),
            (image.map(str::to_owned), panorama.map(str::to_owned)),
            !self.reduced_motion && !high_contrast,
            move |(image, panorama), previous| {
                if artist && (image.is_some() || panorama.is_some()) {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ArtistPortrait {
                            portrait: image.as_deref().map(Into::into),
                            panorama: panorama.as_deref().map(Into::into),
                            fallback: seed,
                            width: edge,
                            height: edge,
                            compact: edge < 160.,
                            high_contrast,
                            decorative: previous,
                            decode_edge: Some(artwork::HERO_IMAGE_EDGE),
                        })
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .relative()
                        .child(artwork::hero_thumbnail(
                            image.as_deref(),
                            Some(seed),
                            px(radius),
                        ))
                        .into_any_element()
                }
            },
        ));
        let artwork = if artist {
            artwork.into_any_element()
        } else {
            artwork
                .id("music-object-artwork")
                .accessibility_id("music-object-artwork")
                .role(Role::Image)
                .aria_label(crate::tr!("catalog.cover-art"))
                .into_any_element()
        };
        let artwork = shared_artwork(artwork, HERO_ARTWORK_SPAN, self.music_hero_motion());
        let controls = self.glass_controls(cx);
        let compact = hero.play_size() < 50.;
        let mut secondary = Vec::new();
        if playable {
            secondary.push(
                detail_style::secondary_icon(
                    control(
                        "music-object-shuffle",
                        crate::tr!("playlist.shuffle-play"),
                        IconName::Shuffle,
                        38,
                        true,
                        false,
                        false,
                    )
                    .pixel_size(px(32.)),
                    controls,
                )
                .on_click(
                    cx.listener(|view, _, _, cx| {
                        view.play_object(None, PlaybackAction::Shuffle, cx)
                    }),
                )
                .into_any_element(),
            );
        }
        secondary.push(
            self.playlist_menu_trigger(
                "music-object-hero-menu",
                crate::tr!("catalog.page-actions"),
                IconName::Ellipsis,
                39,
                MenuKind::ObjectHero { playable },
                cx,
            )
            .into_any_element(),
        );
        let actions = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .when(playable, |actions| {
                actions.child(
                    icons::hero_play_icon(
                        "music-object-play",
                        label,
                        playing,
                        hero.play_size(),
                        37,
                        state,
                        cx,
                    )
                    .when(!loading, |button| {
                        button.on_activate(cx.listener(move |view, _, _, cx| {
                            if playing || paused {
                                view.player.update(cx, |bar, cx| {
                                    bar.command(cx, crate::playback::Playback::toggle_pause)
                                });
                            } else {
                                view.play_object(None, PlaybackAction::Play, cx);
                            }
                        }))
                    }),
                )
            });
        let actions = actions.child(controls::action_cluster(
            "music-object-secondary-actions",
            controls,
            compact,
            secondary,
        ));
        let ink = detail_style::Ink::new(true, high_contrast);
        let facts = page
            .year
            .or_else(|| detail.release_year())
            .map(|year| year.to_string())
            .into_iter()
            .chain(
                (!page.tracks.is_empty())
                    .then(|| crate::ui::labels::track_count(page.tracks.len())),
            )
            .chain(
                page.tracks
                    .iter()
                    .map(|track| track.duration.map(u64::from))
                    .sum::<Option<u64>>()
                    .filter(|total| *total > 0)
                    .map(detail_style::duration_label),
            )
            .collect::<Vec<_>>()
            .join(" · ");
        let station = crate::ui::station::yandex_radio_target(
            &page.reference,
            data.profile.as_deref(),
            title,
            image,
        );
        let release_links = (standalone_release && hero.release_has_room_for_links())
            .then(|| self.music_link_actions(detail, title, cx))
            .flatten();
        let hero = if standalone_release {
            let facts_height = if facts.is_empty() { 0. } else { 23. };
            let station_height = if station.is_some() { 32. } else { 0. };
            let links_height = if release_links.is_none() {
                0.
            } else {
                let lines = if width < 1000. && detail.links.len() > 2 {
                    2.
                } else {
                    1.
                };
                lines * 26. + if detail.search_open { 62. } else { 0. }
            };
            hero.with_extras_height(facts_height + station_height + links_height)
        } else {
            hero
        };
        let extras = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!facts.is_empty(), |extras| {
                extras.child(
                    div()
                        .text_size(px(13.))
                        .text_color(ink.secondary)
                        .child(facts),
                )
            })
            .children(station.map(|target| {
                Button::new("music-object-station", crate::tr!("catalog.yandex-station"))
                    .size(Size::Xs)
                    .variant(Variant::Subtle)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_and_start_station(target.clone(), window, cx)
                    }))
            }))
            .children(release_links)
            .when(
                !standalone_release && !self.has_selected_release(),
                |extras| match profile {
                    Some(profile) if artist_sources_fit(hero) => {
                        extras.child(self.artist_sources(profile, detail, cx))
                    }
                    Some(_) => extras,
                    None => extras.children(self.music_link_actions(detail, title, cx)),
                },
            );
        let surface = ScrollSurface::Area(self.scroll.clone());
        let on_scroll = self.workspace_scroll_input(cx);
        Some(hero.render(
            HeroHeader {
                id: "music-object-hero",
                title_id: "music-object-title",
                title,
                subtitle: Some(subtitle),
                width,
                margin,
                action_width: if playable {
                    hero.play_size() + 84.
                } else {
                    36.
                },
                high_contrast,
            },
            artwork,
            actions,
            extras,
            move |_, window, cx| {
                on_scroll(cx);
                scroll_to_hero_top(surface.clone(), window, cx);
            },
            cx,
        ))
    }

    pub(in crate::ui) fn enqueue_open_object(&mut self, cx: &mut Context<Self>) {
        self.play_object(None, PlaybackAction::Append, cx);
    }

    pub(in crate::ui) fn object_radio_available(&self) -> bool {
        self.music
            .object
            .as_ref()
            .and_then(|detail| detail.data.as_ref())
            .is_some_and(|data| {
                data.page.reference.kind == ObjectKind::Artist && self.can_start_artist_radio(data)
            })
    }

    pub(in crate::ui) fn start_open_object_radio(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.object_radio_available()
            && let Some(data) = self
                .music
                .object
                .as_ref()
                .and_then(|detail| detail.data.clone())
        {
            self.start_artist_radio(data, window, cx);
        }
    }
}
