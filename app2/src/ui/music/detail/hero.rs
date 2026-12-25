use gpui::{Div, Role, Stateful, div, prelude::*, px};

use crate::{
    music::ObjectKind,
    ui::fluid_glass::{artist_portrait::ArtistPortrait, artwork::Seed, tokens},
};

use super::super::detail_style::{self, HeroSize};
use super::hero_motion::{HERO_ARTWORK_SPAN, HeroMotion, shared_artwork};

fn reveal(body: Div, motion: Option<HeroMotion>) -> Div {
    body.when_some(motion, |body, motion| body.opacity(motion.opacity()))
}

pub(in crate::ui::music) struct Hero {
    compact: bool,
    artist: bool,
    size: HeroSize,
    stage: bool,
}

pub(in crate::ui::music) struct HeroArtwork<'a> {
    pub image: Option<&'a str>,
    pub banner: Option<&'a str>,
    pub fallback: Seed,
    pub scale: f32,
}

impl Hero {
    pub(in crate::ui::music) fn new(kind: ObjectKind, content_width: f32, compact: bool) -> Self {
        let stage = kind != ObjectKind::Station;
        let size = match kind {
            ObjectKind::Track | ObjectKind::Artist | ObjectKind::Album | ObjectKind::Playlist => {
                HeroSize::catalog(content_width, compact)
            }
            ObjectKind::Station => HeroSize::detail(content_width, compact),
            ObjectKind::Collection => HeroSize::fluid(content_width, compact, false),
        };
        Self {
            compact,
            artist: kind == ObjectKind::Artist,
            size,
            stage,
        }
    }

    pub(super) fn is_feature(&self) -> bool {
        !self.compact
    }

    pub(super) fn stage(&self) -> bool {
        self.stage
    }

    pub(in crate::ui::music) fn title(
        &self,
        title: Stateful<Div>,
        full_title: &str,
    ) -> Stateful<Div> {
        detail_style::title(
            title,
            detail_style::title_size(self.size.title, full_title),
            2,
        )
        .min_w_0()
    }

    pub(in crate::ui::music) fn body(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!self.compact, |body| body.gap(px(10.)))
            .when(self.stage, |body| {
                body.gap(px(if self.compact { 4. } else { 12. }))
            })
    }

    pub(in crate::ui::music) fn frame(
        &self,
        art: HeroArtwork<'_>,
        body: Div,
        aside: Option<Div>,
        high_contrast: bool,
        motion: Option<HeroMotion>,
    ) -> Div {
        if self.stage {
            return self.stage_frame(self.size, art, body, aside, high_contrast, motion);
        }
        let HeroArtwork {
            image, fallback, ..
        } = art;
        self.fluid_frame(self.size, image, fallback, body, motion)
    }

    fn stage_frame(
        &self,
        size: HeroSize,
        art: HeroArtwork<'_>,
        body: Div,
        aside: Option<Div>,
        high_contrast: bool,
        motion: Option<HeroMotion>,
    ) -> Div {
        let HeroArtwork {
            image,
            banner,
            fallback,
            scale,
        } = art;
        let body = reveal(body, motion);
        let radius = (size.cover * 0.035).clamp(6., 12.);
        let row = div()
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(size.gap))
            .py(px(size.vertical_inset));
        if self.artist {
            let edge = size.cover;
            let portrait = ArtistPortrait {
                portrait: image.map(gpui::SharedString::from),
                panorama: banner.map(gpui::SharedString::from),
                fallback,
                width: edge,
                height: edge,
                compact: self.compact,
                high_contrast,
                decorative: false,
                decode_edge: None,
            };
            let portrait = shared_artwork(
                div()
                    .size(px(edge))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .layer_scale(scale)
                    .child(detail_style::catalog_artwork_frame(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(portrait),
                        edge,
                        edge / 2.,
                        0.72,
                        high_contrast,
                    )),
                HERO_ARTWORK_SPAN,
                motion.filter(|_| image.is_some() || banner.is_some()),
            );
            return row.child(
                div()
                    .w_full()
                    .max_w(px(tokens::ARTIST_STAGE_MAX_WIDTH))
                    .flex()
                    .items_center()
                    .gap(px(size.gap))
                    .when(edge > 0., |row| row.child(portrait))
                    .child(body.max_w(px(760.))),
            );
        }
        let artwork = detail_style::cover(image, Some(fallback), size)
            .id("music-object-artwork")
            .accessibility_id("music-object-artwork")
            .role(Role::Image)
            .aria_label(crate::tr!("catalog.cover-art"))
            .layer_scale(scale);
        let artwork = shared_artwork(
            detail_style::catalog_artwork_frame(
                div().size_full().child(artwork),
                size.cover,
                radius,
                0.72,
                high_contrast,
            ),
            HERO_ARTWORK_SPAN,
            motion.filter(|_| image.is_some()),
        );
        row.child(artwork)
            .child(body.when(aside.is_some(), |body| body.max_w(px(700.))))
            .children(aside)
    }

    fn fluid_frame(
        &self,
        size: HeroSize,
        image: Option<&str>,
        fallback: Seed,
        body: Div,
        motion: Option<HeroMotion>,
    ) -> Div {
        let artwork = detail_style::cover(image, Some(fallback), size)
            .id("music-object-artwork")
            .accessibility_id("music-object-artwork")
            .role(Role::Image)
            .aria_label(crate::tr!("catalog.cover-art"));
        let artwork = shared_artwork(
            artwork,
            HERO_ARTWORK_SPAN,
            motion.filter(|_| image.is_some()),
        );
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(size.gap))
            .py(px(size.vertical_inset))
            .child(artwork)
            .child(reveal(body, motion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_entities_use_the_same_compact_and_full_geometry() {
        for (width, compact) in [(360., true), (800., true), (1120., false), (1650., false)] {
            let reference = HeroSize::catalog(width, compact);
            for kind in [
                ObjectKind::Track,
                ObjectKind::Album,
                ObjectKind::Playlist,
                ObjectKind::Artist,
            ] {
                let hero = Hero::new(kind, width, compact);
                assert!(hero.stage);
                assert_eq!(hero.artist, kind == ObjectKind::Artist);
                assert_eq!(hero.size.cover, reference.cover);
                assert_eq!(hero.size.title, reference.title);
                assert_eq!(hero.size.expanded_height(), reference.expanded_height());
                assert!(hero.size.cover + hero.size.gap < width);
            }
        }
    }
}
