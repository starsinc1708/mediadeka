use crate::{tr, trf};

use gpui::{AnyElement, Context, Div, Role, Stateful, Window, div, prelude::*, px, rgb};

use crate::ui::{
    MainView,
    components::{artwork::remote_rounded_for_transition, music::fluid_cover_slot},
    fluid_glass::{Geometry, PageAtmosphere, artwork, tokens},
    music::detail::hero_motion::{IMMERSIVE_ARTWORK_SPAN, paint_offset, shared_artwork},
};

use super::reveal;

use super::{ListeningMode, WIDE_TEXT, track_heading};

impl MainView {
    pub(super) fn fluid_listening_view(
        &self,
        mode: ListeningMode,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lyrics = mode == ListeningMode::Lyrics;
        if window.is_fullscreen()
            && let Some(session) = self.listening.session.as_ref()
        {
            session.native_seen.set(true);
        }
        let geometry = Geometry::for_window(window);
        let high_contrast = self.fluid_high_contrast(cx);
        let player = self.player.read(cx);
        let entry = player.current();
        let title = entry.map_or(tr!("listening.nothing-playing"), |entry| {
            entry.track.title.as_str()
        });
        let artist = entry
            .map(|entry| entry.track.artist.as_str())
            .filter(|name| !name.is_empty());
        let layout = Stage::for_window(geometry, window, mode);
        let compact = layout.compact;
        let compact_lyrics = lyrics && compact;
        let motion = self.listening.artwork_motion.filter(|motion| {
            motion.sampled() || (!layout.short && !self.reduced_motion && !cx.reduce_motion())
        });
        let cover = entry
            .filter(|_| layout.artwork >= 24.)
            .map(|entry| {
                let radius = px(layout.radius);
                let seed = artwork::Seed::track(&entry.track);
                let artwork = fluid_cover_slot(layout.artwork, layout.radius)
                    .when_some(seed, |art, seed| {
                        art.child(artwork::pattern(seed, radius, 1.))
                    })
                    .when_some(player.current_artwork(), |art, url| {
                        let target = px(layout.artwork);
                        let painted =
                            motion.map_or(target, |motion| motion.painted_square_edge(target));
                        art.child(remote_rounded_for_transition(
                            url,
                            radius,
                            painted,
                            player.displayed_cover_image(),
                        ))
                    });
                div()
                    .id("fluid-listening-artwork")
                    .accessibility_id("fluid-listening-artwork")
                    .role(Role::Image)
                    .aria_label(trf!("listening.artwork-name", title))
                    .size(px(layout.artwork))
                    .flex_none()
                    .child(artwork)
            })
            .map(|cover| shared_artwork(cover, IMMERSIVE_ARTWORK_SPAN, motion));
        let headings = track_heading(
            title,
            artist,
            layout.title,
            layout.title + 7.,
            if compact_lyrics { 1 } else { 2 },
            if high_contrast {
                tokens::contrast::SECONDARY
            } else {
                tokens::SECONDARY
            },
        );
        let headings: AnyElement = match motion {
            Some(motion) => {
                let (opacity, offset) = reveal::metadata(Some(motion));
                paint_offset(div().opacity(opacity).child(headings), px(offset))
            }
            None => headings.into_any_element(),
        };
        let stage = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .max_w(px(1520.))
            .mx_auto()
            .relative()
            .flex()
            .gap(px(layout.gap))
            .px(px(layout.gutter));
        let stage = if lyrics {
            stage
                .pt(px(layout.top))
                .pb(px(layout.bottom))
                .children((layout.lyrics_caption_width >= 24.).then(|| {
                    div()
                        .w(px(layout.lyrics_caption_width))
                        .min_w_0()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(if layout.short {
                            4.
                        } else if compact {
                            10.
                        } else {
                            26.
                        }))
                        .children(cover)
                        .child(headings)
                }))
                .child(self.lyrics.clone())
        } else {
            stage
                .items_center()
                .justify_center()
                .pb(px(layout.bottom))
                .children(cover)
                .child(div().min_w_0().max_w(px(680.)).child(headings))
        };
        let backdrop = self.fluid_scene_backdrop(
            cx,
            if lyrics {
                tokens::atmosphere::LYRICS
            } else {
                tokens::atmosphere::NOW_PLAYING
            },
            true,
            lyrics.then(PageAtmosphere::lyrics),
        );
        self.listening_container(mode)
            .bg(rgb(if high_contrast {
                tokens::contrast::CANVAS
            } else {
                tokens::CANVAS
            }))
            .text_color(rgb(if high_contrast {
                tokens::contrast::PRIMARY
            } else {
                tokens::PRIMARY
            }))
            .child(backdrop)
            .child(self.listening_header(mode, compact, layout.short, window, cx))
            .child(stage)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .px(px(geometry.inset()))
                    .pb(px(geometry.inset()))
                    .child(self.player.clone()),
            )
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn fluid_listening_artwork_edge(
        &self,
        window: &Window,
    ) -> Option<gpui::Pixels> {
        let mode = self.listening.mode()?;
        let stage = Stage::for_window(Geometry::for_window(window), window, mode);
        Some(px(stage.artwork))
    }
}

struct Stage {
    compact: bool,
    short: bool,
    artwork: f32,
    title: f32,
    gutter: f32,
    gap: f32,
    radius: f32,
    top: f32,
    bottom: f32,
    lyrics_caption_width: f32,
}

const COMPACT_LYRICS_CAPTION_WIDTH: f32 = 144.;
const LYRICS_WIDTH_RESERVE: f32 = 258.;

impl Stage {
    fn for_window(geometry: Geometry, window: &Window, mode: ListeningMode) -> Self {
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let short = height < 450.;
        let compact = width < WIDE_TEXT || short;
        let tight = width < 680.;
        let lyrics = mode == ListeningMode::Lyrics;
        let gutter = if tight {
            14.
        } else if compact {
            26.
        } else {
            76.
        };
        let gap = if tight {
            12.
        } else if compact {
            24.
        } else {
            66.
        };
        let top = if !lyrics || short {
            0.
        } else if compact {
            4.
        } else {
            40.
        };
        let bottom = if short {
            4.
        } else if compact {
            8.
        } else if lyrics {
            20.
        } else {
            40.
        };
        let available_height = (height
            - geometry.player()
            - geometry.inset()
            - super::listening_header_height(compact, short)
            - top
            - bottom)
            .max(0.);
        let available_width = (width - 2. * gutter - gap).max(0.);
        let (fraction, maximum, vertical, title) = match (lyrics, compact, short) {
            (false, _, true) => (0.32, 186., 0.78, 28.),
            (false, true, false) => (0.34, 270., 0.91, 38.),
            (false, false, false) => (0.33, 490., 0.83, 66.),
            (true, _, true) => (0.18, 100., 0.52, 16.),
            (true, true, false) => (0.20, 175., 0.49, 18.),
            (true, false, false) => (0.24, 368., 0.66, 43.),
        };
        let rail_limit = if lyrics {
            (available_width - LYRICS_WIDTH_RESERVE).max(0.)
        } else {
            available_width
        };
        let artwork = (width * fraction)
            .min(available_height * vertical)
            .min(rail_limit)
            .min(maximum)
            .round();
        let lyrics_caption_width = if compact {
            artwork
                .max(if short {
                    104.
                } else {
                    COMPACT_LYRICS_CAPTION_WIDTH
                })
                .min(rail_limit)
        } else {
            artwork
        };
        Self {
            compact,
            short,
            artwork,
            title,
            gutter,
            gap,
            top,
            bottom,
            lyrics_caption_width,
            radius: if compact { 10. } else { 16. },
        }
    }
}
