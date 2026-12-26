use std::sync::Arc;

use gpui::{
    App, Bounds, Corners, IntoElement, ObjectFit, Pixels, RenderImage, SharedString, Styled,
    StyledImage, Window, canvas,
};

use crate::providers::soundcloud_card_artwork;

#[cfg(all(test, feature = "capture", windows))]
pub(in crate::ui) use cache::clear_artwork_cache;
use cache::{Artwork, ArtworkCache, ArtworkImage, ArtworkRequest};
pub(in crate::ui) use cache::{
    ArtworkClearStatus, artwork_cache_budget, artwork_clear_status, artwork_disk_usage,
    clear_artwork_cache_when_finished, retire_unretained_images,
};
pub(in crate::ui) use colors::ArtworkColors;
use decode::ArtworkEdge;

const RESPONSE_LIMIT: u64 = 1024 * 1024;

pub(in crate::ui) fn remote(url: &str, circular: bool, card: bool) -> impl IntoElement {
    remote_rounded(url, circular, Pixels::ZERO, card)
}

pub(in crate::ui) fn local(path: &std::path::Path) -> impl IntoElement {
    gpui::img(path.to_path_buf())
        .object_fit(ObjectFit::Cover)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

pub(in crate::ui) fn remote_rounded(
    url: &str,
    circular: bool,
    radius: Pixels,
    card: bool,
) -> impl IntoElement {
    remote_rounded_or(Some(url), circular, radius, card, |_, _, _| None)
}

pub(in crate::ui) fn remote_rounded_or(
    url: Option<&str>,
    circular: bool,
    radius: Pixels,
    card: bool,
    fallback: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<std::sync::Arc<RenderImage>>
    + 'static,
) -> impl IntoElement {
    remote_rounded_or_at_edge(url, circular, radius, card, None, fallback)
}

pub(in crate::ui) fn remote_rounded_or_at_edge(
    url: Option<&str>,
    circular: bool,
    radius: Pixels,
    card: bool,
    decode_edge: Option<Pixels>,
    fallback: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<std::sync::Arc<RenderImage>>
    + 'static,
) -> impl IntoElement {
    let source = url.map(|url| ArtworkSource::new(url, card));
    rounded_image(circular, radius, move |bounds, window, cx| {
        let painted = bounds.size.width.max(bounds.size.height);
        let logical = decode_edge.unwrap_or(painted).max(painted);
        let edge = ArtworkEdge::for_render(logical, window);
        let pixels = physical_edge(f32::from(painted), window.scale_factor());
        source
            .as_ref()
            .and_then(|source| {
                if let Some(sizes) = catalog::sizes(&source.url, edge) {
                    return sizes.load(pixels, |url| {
                        use_artwork_result(&ArtworkSource::new(url, false), edge, window, cx)
                    });
                }
                use_artwork(source, edge, window, cx)
            })
            .map(|artwork| artwork.image)
            .filter(|image| image.frame_count() > 0)
            .or_else(|| fallback(bounds, window, cx))
    })
}

pub(in crate::ui) fn remote_playlist_row(
    url: Option<&str>,
    radius: Pixels,
    fallback: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<Arc<RenderImage>> + 'static,
) -> impl IntoElement {
    let source = url.map(|url| ArtworkSource::new(url, false));
    rounded_image(false, radius, move |bounds, window, cx| {
        let logical = bounds.size.width.max(bounds.size.height);
        let scale = window.scale_factor();
        let pixels = physical_edge(f32::from(logical), scale);
        let edge = ArtworkEdge::for_render(logical, window);
        let reduced = source
            .as_ref()
            .and_then(|source| playlist_row_source(&source.url, pixels));
        let result = match reduced
            .as_ref()
            .map(|source| use_artwork_result(source, edge, window, cx))
        {
            Some(Some(Some(image))) if image.dimensions.into_iter().all(|edge| edge >= pixels) => {
                Some(image)
            }
            Some(None) => None,
            Some(Some(_)) | None => source
                .as_ref()
                .and_then(|source| use_artwork(source, edge, window, cx)),
        };
        result
            .map(|artwork| artwork.image)
            .filter(|image| image.frame_count() > 0)
            .or_else(|| fallback(bounds, window, cx))
    })
}

fn physical_edge(logical_edge: f32, scale: f32) -> u32 {
    (logical_edge * scale).ceil() as u32
}

fn playlist_row_source(url: &str, pixels: u32) -> Option<ArtworkSource> {
    crate::providers::youtube_row_artwork(url, pixels)
        .map(|smaller| ArtworkSource::new(&smaller, false))
}

pub(in crate::ui) fn remote_rounded_for_transition(
    url: &str,
    radius: Pixels,
    painted_edge: Pixels,
    fallback: Option<Arc<RenderImage>>,
) -> impl IntoElement {
    let source = ArtworkSource::new(url, false);
    rounded_image(false, radius, move |bounds, window, cx| {
        let target = bounds.size.width.max(bounds.size.height);
        let target_edge = ArtworkEdge::for_render(target, window);
        let required_edge = ArtworkEdge::for_render(painted_edge, window);
        let exact = use_artwork(&source, target_edge, window, cx)
            .map(|artwork| artwork.image)
            .filter(|image| image.frame_count() > 0);
        if required_edge == target_edge && exact.is_some() {
            return exact;
        }
        cx.try_global::<ArtworkCache>()
            .and_then(|cache| cache.ready_cover(&source, required_edge))
            .or(exact)
            .or(fallback)
    })
}

fn rounded_image(
    circular: bool,
    radius: Pixels,
    load: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<Arc<RenderImage>> + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            // Long feeds should not fetch or evict covers outside the scroll viewport.
            if bounds.intersects(&window.content_mask().bounds) {
                load(bounds, window, cx)
            } else {
                None
            }
        },
        move |bounds, image, window, _| {
            if let Some(image) = image {
                let fitted = ObjectFit::Cover.get_bounds(bounds, image.size(0));
                let radii = if circular {
                    Corners::all(bounds.size.width.min(bounds.size.height) * 0.5)
                } else {
                    Corners::all(radius)
                };
                let _ = window.paint_image(bounds, fitted, radii, image, 0, false);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn use_artwork(
    source: &ArtworkSource,
    edge: ArtworkEdge,
    window: &mut Window,
    cx: &mut App,
) -> Option<ArtworkImage> {
    use_artwork_result(source, edge, window, cx).flatten()
}

fn use_artwork_result(
    source: &ArtworkSource,
    edge: ArtworkEdge,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<ArtworkImage>> {
    use_artwork_variant(source, edge, decode::Treatment::Original, window, cx)
}

fn use_artwork_variant(
    source: &ArtworkSource,
    edge: ArtworkEdge,
    treatment: decode::Treatment,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<ArtworkImage>> {
    if artwork_clear_status(cx) == ArtworkClearStatus::Clearing {
        return Some(None);
    }
    let request = ArtworkRequest {
        source: source.clone(),
        edge,
        treatment,
    };
    cache::expire_miss(&request, cx);
    let result = window.use_asset::<Artwork>(&request, cx);
    retain_variant(request, result, cx)
}

pub(in crate::ui) fn prefetch(url: &str, edge: ArtworkPrefetch, scale: f32, cx: &mut App) {
    if artwork_clear_status(cx) == ArtworkClearStatus::Clearing {
        return;
    }
    let pixels = match edge {
        ArtworkPrefetch::Row => 40.,
        ArtworkPrefetch::PlaylistRow(edge) => edge,
        ArtworkPrefetch::Hero => f32::from(crate::ui::fluid_glass::artwork::HERO_IMAGE_EDGE),
    };
    let target = ArtworkEdge::new(pixels, scale);
    let source = match edge {
        ArtworkPrefetch::Hero => {
            catalog::sizes(url, target).map(|sizes| ArtworkSource::new(&sizes.primary, false))
        }
        ArtworkPrefetch::PlaylistRow(_) => playlist_row_source(url, physical_edge(pixels, scale)),
        ArtworkPrefetch::Row => None,
    }
    .unwrap_or_else(|| ArtworkSource::new(url, false));
    let request = ArtworkRequest {
        source,
        edge: target,
        treatment: decode::Treatment::Original,
    };
    cache::expire_miss(&request, cx);
    let result = cx.fetch_asset::<Artwork>(&request);
    retain_prefetched(request, result, cx);
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ArtworkPrefetch {
    Row,
    PlaylistRow(f32),
    Hero,
}

fn retain_variant(
    request: ArtworkRequest,
    result: Option<Option<ArtworkImage>>,
    cx: &mut App,
) -> Option<Option<ArtworkImage>> {
    retain_variant_with(request, result, false, cx)
}

fn retain_prefetched(
    request: ArtworkRequest,
    result: Option<Option<ArtworkImage>>,
    cx: &mut App,
) -> Option<Option<ArtworkImage>> {
    retain_variant_with(request, result, true, cx)
}

fn retain_variant_with(
    request: ArtworkRequest,
    result: Option<Option<ArtworkImage>>,
    prefetch: bool,
    cx: &mut App,
) -> Option<Option<ArtworkImage>> {
    let missed = matches!(&result, Some(None));
    let ready = result.as_ref().and_then(Option::as_ref).cloned();
    let (presented, bytes) = cache::present_result(&request, result, cx);
    let evicted = cx
        .default_global::<ArtworkCache>()
        .touch_result(request, bytes, ready, prefetch, missed);
    for variant in evicted {
        cache::discard_variant(variant, cx);
    }
    presented
}

/// Distinguishes an unfinished request from a decoded cover or a permanent miss.
pub(in crate::ui) fn decoded_cover(
    url: &str,
    edge: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<std::sync::Arc<RenderImage>>> {
    decoded_variant(url, edge, decode::Treatment::Original, window, cx)
}

pub(in crate::ui) fn artist_photo(
    url: &str,
    edge: Pixels,
    feather: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<(std::sync::Arc<RenderImage>, [u32; 2])> {
    let treatment = if feather {
        decode::Treatment::ArtistFeather
    } else {
        decode::Treatment::Original
    };
    let edge = ArtworkEdge::for_render(edge, window);
    let art = if let Some(sizes) = catalog::sizes(url, edge) {
        sizes.load(0, |url| {
            use_artwork_variant(&ArtworkSource::new(url, false), edge, treatment, window, cx)
        })?
    } else {
        use_artwork_variant(&ArtworkSource::new(url, false), edge, treatment, window, cx)??
    };
    (art.image.frame_count() > 0).then_some((art.image, art.dimensions))
}

fn decoded_variant(
    url: &str,
    edge: Pixels,
    treatment: decode::Treatment,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<std::sync::Arc<RenderImage>>> {
    let source = ArtworkSource::new(url, false);
    let edge = ArtworkEdge::for_render(edge, window);
    use_artwork_variant(&source, edge, treatment, window, cx).map(|result| {
        result
            .filter(|artwork| artwork.image.frame_count() > 0)
            .map(|artwork| artwork.image)
    })
}

pub(in crate::ui) fn cover_colors(
    url: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<ArtworkColors>> {
    let source = ArtworkSource::new(url, false);
    if let Some(colors) = cache::resident_colors(&source, cx) {
        return Some(colors);
    }
    // Use the same small image for analysis across viewport sizes and DPI.
    let edge = ArtworkEdge::new(colors::SAMPLE_EDGE as f32, 1.);
    let artwork = use_artwork_result(&source, edge, window, cx)?;
    if let Some(artwork) = &artwork
        && cache::cover_revision(url, cx).is_some_and(|current| current != artwork.content)
    {
        return None;
    }
    Some(artwork.and_then(|artwork| artwork.colors))
}

pub(in crate::ui) fn cover_revision(url: &str, cx: &App) -> Option<[u8; 32]> {
    cache::cover_revision(url, cx).or_else(|| {
        let edge = f32::from(crate::ui::fluid_glass::artwork::HERO_IMAGE_EDGE);
        let sizes = catalog::sizes(url, ArtworkEdge::new(edge, 1.))?;
        cache::cover_revision(&sizes.primary, cx)
            .or_else(|| cache::cover_revision(&sizes.fallback, cx))
    })
}

#[cfg(feature = "capture")]
pub(in crate::ui) fn seed_cover_for_capture(
    profile: &std::path::Path,
    url: &str,
    fixture: &std::path::Path,
) -> std::io::Result<()> {
    let source = ArtworkSource::new(url, true);
    let path = disk::path(profile, &source.url, source.larger.as_deref())
        .ok_or_else(|| std::io::Error::other("Неверная ссылка на обложку."))?;
    let image = disk::read(fixture)
        .ok_or_else(|| std::io::Error::other("Не прочиталась обложка проверки."))?;
    disk::save(&path, &image);
    if path.is_file() {
        Ok(())
    } else {
        Err(std::io::Error::other("Обложка проверки не попала в кэш."))
    }
}

#[cfg(feature = "capture")]
pub(in crate::ui) fn decoded_for_capture(url: &str, cx: &mut App) -> bool {
    loaded_for_capture(&ArtworkSource::new(url, true), cx).unwrap_or(false)
}

#[cfg(feature = "capture")]
pub(in crate::ui) fn decoded_edge_for_capture(
    url: &str,
    edge: Pixels,
    window: &Window,
    cx: &mut App,
) -> bool {
    let request = ArtworkRequest {
        source: ArtworkSource::new(url, true),
        edge: ArtworkEdge::for_render(edge, window),
        treatment: decode::Treatment::Original,
    };
    cx.fetch_asset::<Artwork>(&request).flatten().is_some()
}

#[cfg(feature = "capture")]
fn loaded_for_capture(source: &ArtworkSource, cx: &mut App) -> Option<bool> {
    let request = cx
        .default_global::<ArtworkCache>()
        .request_for_capture(source)?;
    cx.fetch_asset::<Artwork>(&request)
        .map(|artwork| artwork.is_some())
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct ArtworkSource {
    url: SharedString,
    larger: Option<SharedString>,
}

impl ArtworkSource {
    fn new(url: &str, card: bool) -> Self {
        Self {
            url: url.to_owned().into(),
            larger: if card {
                soundcloud_card_artwork(url).map(SharedString::from)
            } else {
                None
            },
        }
    }
}

mod cache;
mod catalog;
mod colors;
mod decode;
pub(in crate::ui) use decode::MIN_FEATHER_EDGE;
mod disk;
mod http;
mod palette;
mod source;
#[cfg(all(test, feature = "capture"))]
mod tests;
