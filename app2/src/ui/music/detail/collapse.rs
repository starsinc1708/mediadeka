use gpui::{Context, Div, IntoElement, Role, div, prelude::*, px};
use guise::IconName;

use crate::{
    music::ObjectKind,
    playback::{Status, can_resolve},
    ui::{
        MainView,
        components::{
            Activate,
            content_state::ContentPresentation,
            music::control,
            scrollbar::{ScrollSurface, scroll_offset},
        },
        design_system::icons,
        fluid_glass::{
            artist_portrait::ArtistPortrait,
            artwork::{self, Seed},
            tokens::size,
        },
        playlist::popup::MenuKind,
    },
};

use super::super::{PlaybackAction, detail_style};
use super::{
    ReleaseFacts, artist_artwork, artist_banner,
    hero_motion::{HERO_ARTWORK_SPAN, cover_span, shared_artwork},
    playlist_key,
    sticky_hero::{
        CatalogPlayControl, CollapsingMediaHero, HeroHeader, blend_hero_artwork,
        catalog_hero_actions, scroll_to_hero_top,
    },
};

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
            ObjectKind::Collection => detail_style::HeroSize::fluid(width, compact, false),
            ObjectKind::Artist => detail_style::HeroSize::artist(width, compact),
            _ => detail_style::HeroSize::catalog(width, compact),
        };
        let offset = scroll_offset(&self.scroll);
        let reduced = self.reduced_motion || self.fluid_high_contrast(cx);
        Some(if page.reference.kind == ObjectKind::Album {
            CollapsingMediaHero::for_release(
                size.expanded_height(),
                size.cover,
                size.title,
                offset,
                self.scroll.max_offset().y,
                reduced,
            )
        } else {
            CollapsingMediaHero::new(
                size.expanded_height(),
                size.cover,
                size.title,
                offset,
                reduced,
            )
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
        let kind_label = if kind == ObjectKind::Album {
            detail.release_kind_label()
        } else {
            self.displayed_kind_label(kind, Some(page))
        };
        let key = playlist_key(data);
        let byline = self.object_header_credits(div(), page, &key, cx);
        let audience = artist
            .then(|| {
                page.artist_details
                    .as_ref()
                    .and_then(detail_style::artist_audience)
            })
            .flatten()
            .map(|(exact, visible)| {
                let exact = format!("{} · {exact}", page.reference.provider.display_name());
                div()
                    .id("music-artist-audience")
                    .accessibility_id("music-artist-audience")
                    .role(Role::Label)
                    .aria_label(exact.clone())
                    .tooltip(guise::tooltip(exact))
                    .min_w_0()
                    .truncate()
                    .child(visible)
                    .into_any_element()
            });
        let release_facts = (kind == ObjectKind::Album).then(|| ReleaseFacts::from_detail(detail));
        let subtitle = detail_style::catalog_metadata_row()
            .children(release_facts.as_ref().map(|facts| facts.source()))
            .when(artist, |subtitle| {
                let provider = page.reference.provider;
                subtitle
                    .child(detail_style::source_mark("music-artist-source", provider))
                    .child(div().truncate().child(provider.display_name()))
                    .child(div().flex_none().child("·"))
            })
            .child(audience.unwrap_or_else(|| {
                let label = div().flex_none().child(kind_label);
                if kind == ObjectKind::Album {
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
            .when(
                matches!(kind, ObjectKind::Album | ObjectKind::Artist),
                |row| {
                    let state = detail.content_presentation(self.music_request_pending());
                    let indicator = (state == ContentPresentation::Refreshing)
                        .then(|| {
                            state.render_status(
                                "music-object-loading",
                                crate::tr!("catalog.refreshing"),
                                None,
                                cx,
                            )
                        })
                        .flatten()
                        .map(|indicator| indicator.size(px(16.)));
                    row.child(div().size(px(16.)).flex_none().children(indicator))
                },
            )
            .when_some(byline, |row, links| {
                row.child(div().child("·"))
                    .child(div().min_w_0().overflow_hidden().child(links))
            })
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
        } else if paused {
            (crate::tr!("action.continue"), icons::GlyphState::Rest)
        } else {
            (crate::tr!("action.listen"), icons::GlyphState::Rest)
        };
        let edge = hero.artwork_size();
        let radius = if artist {
            edge / 2.
        } else {
            hero.artwork_radius()
        };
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
                if artist {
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
        let artwork = detail_style::catalog_artwork_frame(
            div().size_full().child(artwork),
            edge,
            radius,
            hero.hero_light(),
            high_contrast,
        );
        let artwork = shared_artwork(artwork, HERO_ARTWORK_SPAN, self.music_hero_motion());
        let controls = self.glass_controls(cx);
        let compact = width - 2. * margin < 700. || hero.play_size() < 50.;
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
                    .pixel_size(px(size::SM)),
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
        let play_control = CatalogPlayControl::new(width - 2. * margin, hero.play_size());
        let primary = playable.then(|| {
            let play = play_control
                .render("music-object-play", label, playing, 37, state, cx)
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
                });
            (play_control, play.into_any_element())
        });
        let (actions, action_width) = catalog_hero_actions(
            "music-object-secondary-actions",
            controls,
            compact,
            primary,
            secondary,
        );
        let facts = release_facts
            .filter(|_| hero.has_room_for_metadata())
            .and_then(|facts| facts.metadata(detail_style::Ink::new(true, high_contrast), compact));
        let extras = div().children(facts);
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
                action_width,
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

    pub(in crate::ui) fn enqueue_open_object(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(data) = self
            .displayed_music_object()
            .and_then(|detail| detail.data.as_ref())
        else {
            return;
        };
        let key = super::playlist_key(data);
        let total = data.page.tracks.len();
        let entries = data
            .page
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| super::object_entry(&key, index, track))
            .collect();
        if let Some(done) = self.enqueue_tracks(entries, next, cx) {
            let notice = crate::trf!("library.selection-queued", done = done, total = total);
            self.player
                .update(cx, |bar, cx| bar.show_notice(notice, cx));
        }
    }

    pub(in crate::ui) fn object_radio_label(&self) -> Option<&'static str> {
        let detail = self.displayed_music_object()?;
        let data = detail.data.as_ref()?;
        if detail.hidden {
            return None;
        }
        match data.page.reference.kind {
            ObjectKind::Artist if self.can_start_artist_radio(data) => {
                Some(crate::tr!("catalog.artist-radio"))
            }
            kind if self.can_start_collection_radio(data) => match kind {
                ObjectKind::Album => Some(crate::tr!("catalog.album-radio")),
                ObjectKind::Playlist => Some(crate::tr!("catalog.playlist-radio")),
                ObjectKind::Collection => Some(crate::tr!("catalog.collection-radio")),
                _ => None,
            },
            _ => None,
        }
    }

    pub(in crate::ui) fn start_open_object_radio(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.object_radio_label().is_some()
            && let Some(data) = self
                .displayed_music_object()
                .and_then(|detail| detail.data.clone())
        {
            if data.page.reference.kind == ObjectKind::Artist {
                self.start_artist_radio(data, window, cx);
            } else {
                self.start_collection_radio(data, window, cx);
            }
        }
    }
}
