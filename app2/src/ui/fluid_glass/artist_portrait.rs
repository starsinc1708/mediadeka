mod geometry;

use std::sync::Arc;

use gpui::{
    App, Corners, IntoElement, ObjectFit, Pixels, RenderImage, Role, SharedString, Window, canvas,
    div, prelude::*, px, rgb,
};

use crate::ui::{components::artwork, design_system::materials::SMOKED_BASE};

use super::{
    artwork::{Seed, hero_thumbnail},
    effects_enabled,
};

#[derive(IntoElement)]
pub(in crate::ui) struct ArtistPortrait {
    pub portrait: Option<SharedString>,
    pub panorama: Option<SharedString>,
    pub fallback: Seed,
    pub width: f32,
    pub height: f32,
    pub compact: bool,
    pub high_contrast: bool,
    pub decorative: bool,
    pub decode_edge: Option<Pixels>,
}

impl RenderOnce for ArtistPortrait {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let effects = !self.high_contrast && effects_enabled();
        let edge = self.width.min(self.height);
        let radius = edge / 2.;
        let decode_edge = self.decode_edge.unwrap_or_else(|| {
            if self.compact {
                px(edge)
            } else {
                px(edge.max(artwork::MIN_FEATHER_EDGE as f32))
            }
        });
        let (url, label) = if let Some(portrait) = self.portrait.as_deref() {
            (Some(portrait), crate::tr!("catalog.artist-portrait"))
        } else {
            (
                self.panorama.as_deref(),
                crate::tr!("catalog.artist-panorama"),
            )
        };
        let image =
            url.and_then(|url| artwork::artist_photo(url, decode_edge, effects, window, cx));
        let label = if image.is_some() {
            label
        } else {
            crate::tr!("catalog.artist-artwork")
        };
        let cover = div()
            .size(px(edge))
            .flex_none()
            .overflow_hidden()
            .rounded(px(radius))
            .bg(rgb(SMOKED_BASE))
            .relative()
            .flex()
            .items_center()
            .justify_center();
        let cover = match image {
            Some((image, dimensions)) => {
                let decoded = image.size(0);
                let pixels = [
                    dimensions[0].min(decoded.width.0 as u32),
                    dimensions[1].min(decoded.height.0 as u32),
                ];
                let diameter = geometry::photo_diameter(edge, pixels, window.scale_factor());
                cover.child(div().size(px(diameter)).child(photo(image)))
            }
            None => cover.child(hero_thumbnail(None, Some(self.fallback), px(radius))),
        };
        if self.decorative {
            cover.into_any_element()
        } else {
            cover
                .id("music-object-artwork")
                .accessibility_id("music-object-artwork")
                .role(Role::Image)
                .aria_label(label)
                .into_any_element()
        }
    }
}

fn photo(image: Arc<RenderImage>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if bounds.intersects(&window.content_mask().bounds) {
                let fitted = ObjectFit::Cover.get_bounds(bounds, image.size(0));
                let corners = Corners::all(bounds.size.width.min(bounds.size.height) * 0.5);
                let _ = window.paint_image(bounds, fitted, corners, image.clone(), 0, false);
            }
        },
    )
    .size_full()
}
