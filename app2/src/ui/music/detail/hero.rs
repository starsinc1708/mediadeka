use gpui::{Div, FontWeight, Role, Stateful, div, prelude::*, px};

use crate::{
    music::ObjectKind,
    ui::fluid_glass::{artist_portrait::ArtistPortrait, artwork::Seed, tokens},
};

use super::super::detail_style::{self, HeroSize, ReleasePresentation};
use super::hero_motion::{HERO_ARTWORK_SPAN, HeroMotion, shared_artwork};

fn reveal(body: Div, motion: Option<HeroMotion>) -> Div {
    body.when_some(motion, |body, motion| body.opacity(motion.opacity()))
}

pub(super) struct Hero {
    compact: bool,
    artist: bool,
    content_width: f32,
    size: HeroSize,
    stage: bool,
    short_release: bool,
}

pub(super) struct HeroArtwork<'a> {
    pub image: Option<&'a str>,
    pub banner: Option<&'a str>,
    pub fallback: Seed,
    pub scale: f32,
}

impl Hero {
    pub(super) fn portrait_height(size: HeroSize, compact: bool) -> f32 {
        if compact {
            (size.cover + 36.).max(122.)
        } else {
            (size.cover + 32.).clamp(256., 368.)
        }
    }

    pub(super) fn new(
        kind: ObjectKind,
        content_width: f32,
        compact: bool,
        short: bool,
        release: ReleasePresentation,
    ) -> Self {
        let compact = compact || short;
        let size = match kind {
            ObjectKind::Album => HeroSize::release(content_width, compact, release),
            ObjectKind::Artist => HeroSize::fluid(content_width, compact, true),
            ObjectKind::Track | ObjectKind::Station => HeroSize::detail(content_width, compact),
            _ => HeroSize::fluid(content_width, compact, false),
        };
        Self {
            compact,
            artist: kind == ObjectKind::Artist,
            content_width,
            size,
            stage: matches!(
                kind,
                ObjectKind::Album
                    | ObjectKind::Artist
                    | ObjectKind::Playlist
                    | ObjectKind::Collection
            ),
            short_release: kind == ObjectKind::Album && release != ReleasePresentation::Album,
        }
    }

    pub(super) fn is_feature(&self) -> bool {
        !self.compact
    }

    pub(super) fn stage(&self) -> bool {
        self.stage
    }

    pub(super) fn title(&self, title: Stateful<Div>, full_title: &str) -> Stateful<Div> {
        detail_style::title(
            title,
            detail_style::title_size(self.size.title, full_title),
            2,
        )
        .when(self.artist, |title| title.font_weight(FontWeight::BOLD))
    }

    pub(super) fn body(&self) -> Div {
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

    pub(super) fn frame(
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
        let width = self.content_width.max(0.);
        let body = reveal(body, motion);
        let row = div()
            .relative()
            .w_full()
            .when(self.short_release, |row| row.max_w(px(1080.)))
            .flex()
            .items_center()
            .gap(px(size.gap))
            .py(px(size.vertical_inset));
        if self.artist {
            let body = body.max_w(px(760.));
            if image.is_none() && banner.is_none() {
                // The page atmosphere remains when no portrait is available.
                return row
                    .min_h(px(if self.compact { 110. } else { 200. }))
                    .child(body);
            }
            let portrait_width = if self.compact {
                (width * 0.40).min(286.)
            } else {
                (width * 0.55).min(760.)
            };
            let portrait_height = Self::portrait_height(size, self.compact);
            let portrait = ArtistPortrait {
                portrait: image.map(gpui::SharedString::from),
                panorama: banner.map(gpui::SharedString::from),
                fallback,
                width: portrait_width,
                height: portrait_height,
                compact: self.compact,
                high_contrast,
                decorative: false,
                decode_edge: None,
            };
            let portrait = shared_artwork(
                div().flex_none().layer_scale(scale).child(portrait),
                HERO_ARTWORK_SPAN,
                motion,
            );
            return row.child(
                div()
                    .w_full()
                    .max_w(px(tokens::ARTIST_STAGE_MAX_WIDTH))
                    .flex()
                    .items_center()
                    .gap(px(size.gap))
                    .child(body)
                    .when(portrait_width > 0., |row| row.child(portrait)),
            );
        }
        let artwork = detail_style::cover(image, Some(fallback), size)
            .id("music-object-artwork")
            .accessibility_id("music-object-artwork")
            .role(Role::Image)
            .aria_label(crate::tr!("catalog.cover-art"))
            .layer_scale(scale);
        let artwork = shared_artwork(
            artwork,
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
