use std::{borrow::Cow, collections::HashMap, sync::Arc};

use gpui::{
    AnyElement, App, AssetSource, DevicePixels, Global, IntoElement, ObjectFit, Pixels,
    RenderImage, RenderOnce, SharedString, Styled, SvgSize, Window, div, img, prelude::*, px, size,
};
use guise::{Icon, IconName};

pub(super) use crate::model::provider_index;
use crate::providers::ProviderId;

pub struct Assets;

const MARK_CACHE_ENTRIES: usize = 128;
const MAX_MARK_RASTER_EDGE: i32 = 320;

pub(super) fn provider_mark(provider: ProviderId, edge: f32) -> impl IntoElement {
    colored_provider_mark(provider, px(edge), false)
}

pub(super) fn colored_provider_mark(
    provider: ProviderId,
    edge: Pixels,
    monochrome: bool,
) -> AnyElement {
    let path = match provider {
        ProviderId::Spotify => "spotify.svg",
        ProviderId::YouTubeMusic => "youtubemusic.svg",
        ProviderId::YandexMusic => "yandex.svg",
        ProviderId::SoundCloud => "soundcloud.svg",
        ProviderId::Jellyfin => "jellyfin.svg",
        ProviderId::OpenSubsonic => {
            return div()
                .size(edge)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Server).pixel_size(edge))
                .into_any_element();
        }
    };
    colored_mark(path, edge, monochrome).into_any_element()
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

pub(super) fn retire_images(
    cx: &mut App,
    images: impl Iterator<Item = Arc<RenderImage>> + 'static,
) {
    let mut images = images.peekable();
    if images.peek().is_some() {
        cx.refresh_windows();
        cx.defer(move |cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}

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
                retire_images(cx, evicted.into_values());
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
