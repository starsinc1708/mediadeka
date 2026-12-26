use gpui::{Context, Div, IntoElement, Role, div, prelude::*, px};

use crate::{
    music::library::{EntryAction, LibraryGroup},
    playback::{Playback, Status},
    playlist::PlaylistKey,
    ui::{
        MainView,
        components::{Activate, entity_link, music::fluid_cover_slot},
        design_system::icons::{self, Glyph, GlyphState},
        fluid_glass::{artwork, artwork::Seed},
        labels::track_count,
        music::{
            PlaybackAction,
            detail::{
                hero_motion::{HERO_ARTWORK_SPAN, cover_span, shared_artwork},
                sticky_hero::{
                    CatalogPlayControl, CollapsingMediaHero, HeroHeader, blend_hero_artwork,
                    catalog_hero_actions,
                },
            },
            detail_style::{self, HeroSize},
        },
        playlist::navigation::Destination,
    },
};

const ACTION_EDGE: f32 = 32.;

impl MainView {
    pub(super) fn local_group_hero(
        &self,
        width: f32,
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<CollapsingMediaHero> {
        let library = &self.music.collections;
        library.location.group.as_ref()?;
        let size = HeroSize::catalog(width, compact);
        let cover = size.cover;
        let expanded_height = size.expanded_height();
        Some(CollapsingMediaHero::new(
            expanded_height,
            cover,
            size.title.min(64.),
            library.group_scroll_offset(px(expanded_height)),
            self.reduced_motion || cx.reduce_motion() || self.fluid_high_contrast(cx),
        ))
    }

    pub(super) fn local_group_header(
        &self,
        hero: CollapsingMediaHero,
        width: f32,
        margin: f32,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let library = &self.music.collections;
        let group = library.location.group.as_ref()?;
        let subtitle = match group {
            LibraryGroup::Album { artist, .. } => div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(crate::tr!("track.album"))
                .when(!artist.trim().is_empty(), |row| {
                    row.child("·").child(entity_link::text(
                        div().min_w_0().truncate(),
                        "local-release-artist",
                        artist,
                        Some(Destination::LocalGroup(LibraryGroup::Artist(
                            artist.clone(),
                        ))),
                        28,
                        cx,
                    ))
                }),
            LibraryGroup::Artist(_) => div().child(crate::music::ObjectKind::Artist.label()),
        };
        let (image, seed, radius) = match group {
            LibraryGroup::Album { .. } => (
                library.group_artwork(),
                Seed::entry(&EntryAction::LocalGroup(group.clone())),
                hero.artwork_radius(),
            ),
            LibraryGroup::Artist(name) => (
                None,
                Some(Seed::scene("local-artist", &[name])),
                hero.artwork_size() * 0.5,
            ),
        };
        let high_contrast = self.fluid_high_contrast(cx);
        let artwork = blend_hero_artwork(
            cover_span(("library-group-artwork", group)),
            image.map(str::to_owned),
            !self.reduced_motion && !cx.reduce_motion() && !high_contrast,
            move |url, _| {
                artwork::hero_thumbnail(url.as_deref(), seed, px(radius)).into_any_element()
            },
        );
        let cover = fluid_cover_slot(hero.artwork_size(), radius)
            .id("library-group-artwork")
            .accessibility_id("library-group-artwork")
            .role(Role::Image)
            .aria_label(crate::tr!("library.local-artwork"))
            .child(artwork);
        let cover = shared_artwork(
            detail_style::catalog_artwork_frame(
                div().size_full().child(cover),
                hero.artwork_size(),
                radius,
                hero.hero_light(),
                high_contrast,
            ),
            HERO_ARTWORK_SPAN,
            self.music_hero_motion(),
        );
        let available = library
            .local_group_projection()
            .is_some_and(|generation| generation.results.downloaded > 0);
        let current = self.player.read(cx).current_entry().is_some_and(|entry| {
            matches!(&entry.playlist, PlaylistKey::Local(_)) && group.contains(&entry.track)
        });
        let playing = current && matches!(&self.player_snapshot.status, Status::Playing);
        let paused = current && matches!(&self.player_snapshot.status, Status::Paused);
        let loading = current && matches!(&self.player_snapshot.status, Status::Loading);
        let label = if playing {
            crate::tr!("action.pause")
        } else if loading {
            crate::tr!("status.loading")
        } else {
            crate::tr!("action.listen")
        };
        let play_control = CatalogPlayControl::new(width - 2. * margin, hero.play_size());
        let primary = (available || playing || loading).then(|| {
            let play = play_control
                .render(
                    "library-group-play",
                    label,
                    playing,
                    29,
                    if loading {
                        GlyphState::Loading
                    } else {
                        GlyphState::Rest
                    },
                    cx,
                )
                .when(!loading, |control| {
                    control.on_activate(cx.listener(move |view, _, _, cx| {
                        if playing || paused {
                            view.player
                                .update(cx, |bar, cx| bar.command(cx, Playback::toggle_pause));
                        } else {
                            view.play_local_group(PlaybackAction::Play, cx);
                        }
                    }))
                });
            (play_control, play.into_any_element())
        });
        let mut secondary = Vec::new();
        if available {
            secondary.push(
                icons::ghost_icon_button(
                    "library-group-shuffle",
                    crate::tr!("playlist.shuffle-play"),
                    Glyph::Shuffle,
                    false,
                    ACTION_EDGE,
                    30,
                    true,
                    cx,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.play_local_group(PlaybackAction::Shuffle, cx);
                }))
                .into_any_element(),
            );
            secondary.push(
                icons::ghost_icon_button(
                    "library-group-queue",
                    crate::tr!("player.add-to-queue"),
                    Glyph::Queue,
                    false,
                    ACTION_EDGE,
                    32,
                    true,
                    cx,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.play_local_group(PlaybackAction::Append, cx);
                }))
                .into_any_element(),
            );
        }
        if let Some(jump) = self.library_jump_control(33, cx) {
            secondary.push(jump.into_any_element());
        }
        let compact = width - 2. * margin < 700. || hero.play_size() < 50.;
        let (actions, action_width) = catalog_hero_actions(
            "library-group-secondary-actions",
            self.glass_controls(cx),
            compact,
            primary,
            secondary,
        );
        let details = div()
            .text_size(px(13.))
            .text_color(detail_style::Ink::new(true, high_contrast).secondary)
            .when(library.local_group_projection().is_some(), |line| {
                line.child(track_count(library.row_len()))
            });
        Some(hero.render(
            HeroHeader {
                id: "library-group-hero",
                title_id: "music-liked-title",
                title: group.title(),
                subtitle: Some(subtitle.into_any_element()),
                width,
                margin,
                action_width,
                high_contrast,
            },
            cover,
            actions,
            details,
            cx.listener(|view, _, window, cx| view.scroll_library_hero_to_top(window, cx)),
            cx,
        ))
    }
}
