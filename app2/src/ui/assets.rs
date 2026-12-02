use std::{borrow::Cow, collections::HashMap, sync::Arc};

use gpui::{
    App, AssetSource, DevicePixels, Global, IntoElement, ObjectFit, Pixels, RenderImage,
    RenderOnce, SharedString, Styled, SvgSize, Window, div, img, prelude::*, px, size,
};

pub(super) use crate::model::provider_index;
use crate::providers::ProviderId;

pub struct Assets;

pub(super) const BRAND_MARKS: [&str; 5] = [
    "spotify.svg",
    "youtubemusic.svg",
    "yandex.svg",
    "soundcloud.svg",
    "jellyfin.svg",
];
const MARK_CACHE_ENTRIES: usize = 128;
const MAX_MARK_RASTER_EDGE: i32 = 320;

pub(super) fn provider_mark(provider: ProviderId, edge: f32) -> impl IntoElement {
    mark(BRAND_MARKS[provider_index(provider)], px(edge))
}

macro_rules! embedded_assets {
    ($($icon:literal),* $(,)?) => {
        const FILES: &[(&str, &[u8])] = &[
            $((concat!($icon, ".svg"), include_bytes!(concat!("../../assets/", $icon, ".svg"))),)*
        ];
    };
}

embedded_assets!(
    "mediadeka",
    "spotify",
    "youtubemusic",
    "yandex",
    "soundcloud",
    "jellyfin",
    "applemusic",
    "deezer",
    "tidal",
    "diagnostics",
);

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES
            .iter()
            .find_map(|&(name, bytes)| (name == path).then_some(Cow::Borrowed(bytes))))
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|&(name, _)| SharedString::from(name))
            .collect())
    }
}

pub(super) fn mark(path: &'static str, edge: Pixels) -> impl IntoElement {
    colored_mark(path, edge, false)
}

pub(super) fn colored_mark(path: &'static str, edge: Pixels, monochrome: bool) -> impl IntoElement {
    Mark {
        path,
        edge,
        monochrome,
    }
}

#[derive(IntoElement)]
struct Mark {
    path: &'static str,
    edge: Pixels,
    monochrome: bool,
}

#[derive(Default)]
struct MarkCache(HashMap<(&'static str, i32), Arc<RenderImage>>);

impl Global for MarkCache {}

fn mark_raster_side(edge: Pixels, scale: f32) -> i32 {
    ((f32::from(edge) * scale).round() as i32).clamp(1, MAX_MARK_RASTER_EDGE)
}

impl RenderOnce for Mark {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let side = mark_raster_side(self.edge, window.scale_factor());
        let key = (self.path, side);
        let cached = cx
            .try_global::<MarkCache>()
            .and_then(|cache| cache.0.get(&key).cloned());
        let image = cached.or_else(|| {
            let bytes = Assets.load(self.path).ok()??;
            let renderer = cx.svg_renderer();
            let svg = renderer.parse_svg(&bytes).ok()?;
            let edge = DevicePixels(side);
            let image = renderer
                .render_parsed(&svg, SvgSize::ExactSize(size(edge, edge)))
                .ok()?;
            let cache = &mut cx.default_global::<MarkCache>().0;
            let evicted = (cache.len() >= MARK_CACHE_ENTRIES).then(|| std::mem::take(cache));
            cache.insert(key, image.clone());
            if let Some(evicted) = evicted {
                cx.refresh_windows();
                cx.defer(move |cx| {
                    for image in evicted.into_values() {
                        cx.drop_image(image, None);
                    }
                });
            }
            Some(image)
        });
        div()
            .size(self.edge)
            .flex_none()
            .children(image.map(|image| {
                img(image)
                    .grayscale(self.monochrome)
                    .size_full()
                    .object_fit(ObjectFit::Fill)
            }))
    }
}

#[cfg(test)]
mod tests;
