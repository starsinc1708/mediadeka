use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{App, Asset, Global, Image, RenderImage, Task};

use crate::{storage::Store, ui::assets::retire_images};

use super::{ArtworkColors, ArtworkEdge, ArtworkSource, decode, disk, palette, source};

mod refresh;
mod variants;

pub(super) const CACHE_ENTRIES: usize = 64;
const DECODED_BYTE_BUDGET: usize = 24 * 1024 * 1024;
const ORIGINAL_ENTRIES: usize = 24;
const ORIGINAL_BYTE_BUDGET: usize = 20 * 1024 * 1024;
const STALE_ENTRIES: usize = 16;
const STALE_BYTE_BUDGET: usize = 8 * 1024 * 1024;

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) struct ArtworkRequest {
    pub(super) source: ArtworkSource,
    pub(super) edge: ArtworkEdge,
    pub(super) treatment: decode::Treatment,
}

pub(super) enum Artwork {}

#[derive(Clone)]
pub(super) struct ArtworkImage {
    pub(super) image: Arc<RenderImage>,
    pub(super) bytes: usize,
    pub(super) dimensions: [u32; 2],
    pub(super) colors: Option<ArtworkColors>,
    pub(super) content: disk::ContentId,
    watch: Option<Arc<Mutex<refresh::Watch>>>,
}

impl ArtworkImage {
    fn new(image: Arc<RenderImage>, original: &OriginalArtwork) -> Self {
        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
        Self {
            image,
            bytes,
            dimensions: original.dimensions,
            colors: original.colors,
            content: original.content,
            watch: original.watch.clone(),
        }
    }
}

struct OriginalArtwork {
    image: Image,
    dimensions: [u32; 2],
    colors: Option<ArtworkColors>,
    content: disk::ContentId,
    watch: Option<Arc<Mutex<refresh::Watch>>>,
}

impl OriginalArtwork {
    fn prepare(
        source::Ready {
            image,
            decoded,
            content,
            revalidation,
        }: source::Ready,
        palette_store: &Arc<OnceLock<Store>>,
        profile_directory: Option<&std::path::Path>,
        cancelled: &Arc<AtomicBool>,
    ) -> Option<(Self, image::DynamicImage)> {
        let dimensions = [decoded.width(), decoded.height()];
        let location = revalidation
            .as_ref()
            .map(|check| (check.path.clone(), check.generation));
        let palette_store = Arc::clone(palette_store);
        let profile = profile_directory.map(std::path::Path::to_owned);
        let cancelled = Arc::clone(cancelled);
        let (decoded, palette) = crate::runtime::wait(crate::runtime::database().spawn_with(
            crate::runtime::Priority::Interactive,
            move || {
                if palette_store.get().is_none()
                    && let Some(profile) = profile.as_deref()
                    && let Ok(store) = Store::open(profile)
                {
                    let _ = palette_store.set(store);
                }
                let location = location
                    .as_ref()
                    .map(|(path, generation)| (path.as_path(), *generation));
                let palette = palette::resolve(
                    palette_store.get(),
                    location,
                    &content,
                    &decoded,
                    cancelled.as_ref(),
                )?;
                Some((decoded, palette))
            },
        ))?;
        let watch = revalidation.map(|check| Arc::new(Mutex::new(refresh::Watch::new(check))));
        Some((
            Self {
                image,
                dimensions,
                colors: palette.colors,
                content,
                watch,
            },
            decoded,
        ))
    }
}

fn decode_on_compute(image: Image) -> Option<image::DynamicImage> {
    crate::runtime::wait(
        crate::runtime::compute().spawn_with(crate::runtime::Priority::Interactive, move || {
            decode::decode(&image)
        }),
    )
}

fn render_on_compute(
    decoded: image::DynamicImage,
    edge: ArtworkEdge,
    treatment: decode::Treatment,
) -> Arc<gpui::RenderImage> {
    crate::runtime::wait(
        crate::runtime::compute().spawn_with(crate::runtime::Priority::Interactive, move || {
            edge.render(decoded, treatment)
        }),
    )
}

/// A failed download must not poison the source for the whole session. The
/// original is cached on success; a failure is remembered only for a short
/// retry window, and concurrent variants load it once.
const ORIGINAL_RETRY: Duration = Duration::from_secs(20);

#[derive(Default)]
struct OriginalSlotState {
    value: OnceLock<OriginalArtwork>,
    failed_at: Mutex<Option<Instant>>,
    loading: Mutex<()>,
}

impl OriginalSlotState {
    fn ready(&self) -> Option<&OriginalArtwork> {
        self.value.get()
    }

    fn installed(original: OriginalArtwork) -> Self {
        let value = OnceLock::new();
        let _ = value.set(original);
        Self {
            value,
            ..Self::default()
        }
    }

    fn failure_is_fresh(&self) -> bool {
        self.failed_at
            .lock()
            .ok()
            .and_then(|failed| *failed)
            .is_some_and(|at| at.elapsed() < ORIGINAL_RETRY)
    }
}

type OriginalSlot = Arc<OriginalSlotState>;

fn render_cached_variant_on_compute(
    slot: OriginalSlot,
    edge: ArtworkEdge,
    treatment: decode::Treatment,
) -> Option<ArtworkImage> {
    crate::runtime::wait(crate::runtime::compute().spawn_with(
        crate::runtime::Priority::Interactive,
        move || {
            let original = slot.ready()?;
            let decoded = decode::decode(&original.image)?;
            Some(ArtworkImage::new(edge.render(decoded, treatment), original))
        },
    ))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum ArtworkClearStatus {
    #[default]
    Idle,
    Clearing,
    Cleared,
    Failed,
}

pub(super) struct ArtworkCache {
    recent: VecDeque<RecentVariant>,
    decoded_bytes: usize,
    originals: VecDeque<(ArtworkSource, OriginalSlot)>,
    live_originals: HashMap<ArtworkSource, Weak<OriginalSlotState>>,
    profile_directory: Option<PathBuf>,
    palette_store: Arc<OnceLock<Store>>,
    cancelled: Arc<AtomicBool>,
    clear_status: ArtworkClearStatus,
    clear_task: Option<Task<()>>,
    refreshing: Option<Task<()>>,
    stale_variants: Vec<(ArtworkRequest, ArtworkImage)>,
    stale_bytes: usize,
}

pub(super) struct RecentVariant {
    request: ArtworkRequest,
    bytes: usize,
    ready: Option<ArtworkImage>,
    failed_at: Option<Instant>,
    prefetch: bool,
}

impl Global for ArtworkCache {}

impl Default for ArtworkCache {
    fn default() -> Self {
        Self::new(Store::profile_directory().ok())
    }
}

impl ArtworkCache {
    pub(super) fn new(profile_directory: Option<PathBuf>) -> Self {
        Self {
            recent: VecDeque::new(),
            decoded_bytes: 0,
            originals: VecDeque::new(),
            live_originals: HashMap::new(),
            profile_directory,
            palette_store: Arc::new(OnceLock::new()),
            cancelled: Arc::new(AtomicBool::new(false)),
            clear_status: ArtworkClearStatus::Idle,
            clear_task: None,
            refreshing: None,
            stale_variants: Vec::new(),
            stale_bytes: 0,
        }
    }

    #[cfg(test)]
    pub(super) fn touch(
        &mut self,
        request: ArtworkRequest,
        bytes: usize,
        ready: Option<ArtworkImage>,
    ) -> Vec<RecentVariant> {
        self.touch_result(request, bytes, ready, false, false)
    }

    #[cfg(test)]
    pub(super) fn touch_prefetched(
        &mut self,
        request: ArtworkRequest,
        bytes: usize,
        ready: Option<ArtworkImage>,
    ) -> Vec<RecentVariant> {
        self.touch_result(request, bytes, ready, true, false)
    }

    pub(super) fn touch_result(
        &mut self,
        request: ArtworkRequest,
        bytes: usize,
        ready: Option<ArtworkImage>,
        prefetch: bool,
        missed: bool,
    ) -> Vec<RecentVariant> {
        let previous = self
            .recent
            .iter()
            .position(|entry| entry.request == request)
            .and_then(|index| self.recent.remove(index));
        let prefetch = prefetch && previous.as_ref().is_none_or(|entry| entry.prefetch);
        if ready.is_some()
            && previous
                .as_ref()
                .is_none_or(|previous| previous.ready.is_none())
        {
            self.trim_originals();
        }
        let failed_at = missed.then(|| {
            previous
                .as_ref()
                .and_then(|entry| entry.failed_at)
                .unwrap_or_else(Instant::now)
        });
        if let Some(previous) = previous {
            self.decoded_bytes -= previous.bytes;
        }
        self.recent.push_back(RecentVariant {
            request,
            bytes,
            ready,
            failed_at,
            prefetch,
        });
        self.decoded_bytes += bytes;
        let mut evicted = Vec::new();
        while self.decoded_bytes > DECODED_BYTE_BUDGET || self.recent.len() > CACHE_ENTRIES {
            let Some(index) = self
                .recent
                .iter()
                .position(|entry| entry.prefetch)
                .or_else(|| (!self.recent.is_empty()).then_some(0))
            else {
                break;
            };
            let Some(variant) = self.recent.remove(index) else {
                break;
            };
            self.decoded_bytes -= variant.bytes;
            evicted.push(variant);
        }
        evicted
    }

    #[cfg(feature = "capture")]
    pub(super) fn request_for_capture(&self, source: &ArtworkSource) -> Option<ArtworkRequest> {
        self.recent
            .iter()
            .rev()
            .find_map(|entry| (&entry.request.source == source).then(|| entry.request.clone()))
    }

    fn original(&mut self, source: &ArtworkSource) -> OriginalSlot {
        let slot = self
            .originals
            .iter()
            .position(|(entry, _)| entry == source)
            .and_then(|index| self.originals.remove(index))
            .map(|(_, slot)| slot)
            .or_else(|| self.live_originals.get(source).and_then(Weak::upgrade))
            .unwrap_or_default();
        self.retain_original(source, Arc::clone(&slot));
        slot
    }

    fn retain_original(&mut self, source: &ArtworkSource, slot: OriginalSlot) {
        self.live_originals
            .retain(|_, slot| slot.strong_count() > 0);
        self.live_originals
            .insert(source.clone(), Arc::downgrade(&slot));
        self.originals.push_back((source.clone(), slot));
        while self.originals.len() > ORIGINAL_ENTRIES {
            self.originals.pop_front();
        }
    }

    fn trim_originals(&mut self) {
        let resident_bytes =
            |slot: &OriginalSlot| slot.ready().map_or(0, |item| item.image.bytes.capacity());
        let mut bytes = self
            .originals
            .iter()
            .map(|(_, slot)| resident_bytes(slot))
            .sum::<usize>();
        self.originals.retain(|(_, slot)| {
            let size = resident_bytes(slot);
            if size > 0 && bytes > ORIGINAL_BYTE_BUDGET {
                bytes -= size;
                false
            } else {
                true
            }
        });
        while self.originals.len() > ORIGINAL_ENTRIES {
            self.originals.pop_front();
        }
    }

    fn take_stale(&mut self, request: &ArtworkRequest) -> Option<ArtworkImage> {
        let index = self
            .stale_variants
            .iter()
            .position(|(old, _)| old == request)?;
        let (_, image) = self.stale_variants.remove(index);
        self.stale_bytes -= image.bytes;
        Some(image)
    }

    fn retains_image(&self, image: &Arc<RenderImage>) -> bool {
        self.recent
            .iter()
            .filter_map(|variant| variant.ready.as_ref())
            .chain(self.stale_variants.iter().map(|(_, artwork)| artwork))
            .any(|artwork| Arc::ptr_eq(&artwork.image, image))
    }
}

pub(in crate::ui) fn retire_unretained_images(
    images: impl Iterator<Item = Arc<RenderImage>>,
    cx: &mut App,
) {
    let cache = cx.try_global::<ArtworkCache>();
    let retired: Vec<_> = images
        .filter(|image| cache.is_none_or(|cache| !cache.retains_image(image)))
        .collect();
    retire_images(cx, retired.into_iter());
}

pub(super) fn park_stale(request: ArtworkRequest, image: ArtworkImage, cx: &mut App) {
    let mut dropped = Vec::new();
    {
        let cache = cx.default_global::<ArtworkCache>();
        if let Some(previous) = cache.take_stale(&request) {
            dropped.push(previous);
        }
        cache.stale_bytes += image.bytes;
        cache.stale_variants.push((request, image));
        while cache.stale_variants.len() > STALE_ENTRIES || cache.stale_bytes > STALE_BYTE_BUDGET {
            let (_, old) = cache.stale_variants.remove(0);
            cache.stale_bytes -= old.bytes;
            dropped.push(old);
        }
    }
    retire_images(cx, dropped.into_iter().map(|artwork| artwork.image));
}

pub(super) fn resident_colors(
    source: &ArtworkSource,
    cx: &mut App,
) -> Option<Option<ArtworkColors>> {
    let cache = cx.try_global::<ArtworkCache>()?;
    let (_, slot) = cache.originals.iter().find(|(key, _)| key == source)?;
    let original = slot.ready()?;
    let colors = original.colors;
    let watch = original.watch.clone();
    refresh::start_source(source, watch.as_ref(), cx);
    Some(colors)
}

pub(super) fn cover_revision(url: &str, cx: &App) -> Option<disk::ContentId> {
    let cache = cx.try_global::<ArtworkCache>()?;
    let (_, slot) = cache
        .originals
        .iter()
        .find(|(source, _)| source.larger.is_none() && source.url.as_ref() == url)?;
    Some(slot.ready()?.content)
}

pub(in crate::ui) fn artwork_clear_status(cx: &App) -> ArtworkClearStatus {
    cx.try_global::<ArtworkCache>()
        .map_or(ArtworkClearStatus::Idle, |cache| cache.clear_status)
}

pub(in crate::ui) const fn artwork_cache_budget() -> u64 {
    disk::MAX_BYTES
}

pub(in crate::ui) fn artwork_disk_usage(
    profile_directory: &std::path::Path,
) -> std::io::Result<u64> {
    disk::usage(profile_directory)
}

#[cfg(test)]
pub(in crate::ui) fn clear_artwork_cache(cx: &mut App) {
    clear_artwork_cache_when_finished(cx, |_| {});
}

pub(in crate::ui) fn clear_artwork_cache_when_finished(
    cx: &mut App,
    finished: impl FnOnce(&mut App) + 'static,
) {
    let cache = cx.default_global::<ArtworkCache>();
    if cache.clear_task.is_some() {
        return;
    }
    let Some(profile) = cache.profile_directory.clone() else {
        cache.clear_status = ArtworkClearStatus::Failed;
        cx.defer(finished);
        cx.refresh_windows();
        return;
    };
    cache.clear_status = ArtworkClearStatus::Clearing;
    cache.cancelled.store(true, Ordering::Release);
    cache.refreshing = None;
    cache.originals.clear();
    cache.live_originals.clear();
    cache.decoded_bytes = 0;
    for variant in std::mem::take(&mut cache.recent) {
        discard_variant(variant, cx);
    }
    let stale = std::mem::take(&mut cx.default_global::<ArtworkCache>().stale_variants);
    cx.default_global::<ArtworkCache>().stale_bytes = 0;
    retire_images(cx, stale.into_iter().map(|(_, artwork)| artwork.image));

    let task = cx.spawn(async move |cx| {
        let result = crate::runtime::disk()
            .spawn(move || disk::clear(&profile))
            .await;
        cx.update(|cx| {
            let cache = cx.default_global::<ArtworkCache>();
            cache.cancelled = Arc::new(AtomicBool::new(false));
            cache.clear_status = if result.is_ok() {
                ArtworkClearStatus::Cleared
            } else {
                ArtworkClearStatus::Failed
            };
            cache.clear_task = None;
            finished(cx);
            cx.refresh_windows();
        });
    });
    cx.default_global::<ArtworkCache>().clear_task = Some(task);
    cx.refresh_windows();
}

pub(super) fn discard_variant(variant: RecentVariant, cx: &mut App) {
    let previous = cx
        .default_global::<ArtworkCache>()
        .take_stale(&variant.request);
    cx.remove_asset::<Artwork>(&variant.request);
    retire_images(
        cx,
        [previous, variant.ready]
            .into_iter()
            .flatten()
            .map(|artwork| artwork.image),
    );
}

#[cfg(all(test, feature = "capture"))]
pub(super) fn request_revalidation_for_capture(request: &ArtworkRequest, cx: &mut App) -> bool {
    let Some(image) = cx.fetch_asset::<Artwork>(request).flatten() else {
        return false;
    };
    refresh::request_for_capture(&image, request, cx)
}

pub(super) fn expire_miss(request: &ArtworkRequest, cx: &mut App) {
    if let Some(entry) = cx
        .default_global::<ArtworkCache>()
        .recent
        .iter_mut()
        .find(|entry| &entry.request == request)
        && entry
            .failed_at
            .is_some_and(|at| at.elapsed() >= ORIGINAL_RETRY)
    {
        entry.failed_at = None;
        cx.remove_asset::<Artwork>(request);
    }
}

pub(super) fn present_result(
    request: &ArtworkRequest,
    value: Option<Option<ArtworkImage>>,
    cx: &mut App,
) -> (Option<Option<ArtworkImage>>, usize) {
    if let Some(current) = &value {
        if let Some(previous) = cx.default_global::<ArtworkCache>().take_stale(request) {
            retire_images(cx, std::iter::once(previous.image));
        }
        if let Some(image) = current {
            refresh::start(request, image, cx);
        }
        let bytes = current.as_ref().map_or(0, |artwork| artwork.bytes);
        return (value, bytes);
    }
    let stale = cx
        .default_global::<ArtworkCache>()
        .stale_variants
        .iter()
        .find(|(old, _)| old == request)
        .map(|(_, image)| image.clone());
    (stale.map(Some), request.edge.byte_bound())
}

impl Asset for Artwork {
    type Source = ArtworkRequest;
    type Output = Option<ArtworkImage>;

    fn load(
        request: ArtworkRequest,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let cache = cx.default_global::<ArtworkCache>();
        let profile_directory = cache.profile_directory.clone();
        let palette_store = Arc::clone(&cache.palette_store);
        let slot = cache.original(&request.source);
        let cancelled = Arc::clone(&cache.cancelled);
        async move {
            crate::runtime::network()
                .spawn(move || {
                    if cancelled.load(Ordering::Acquire) {
                        return None;
                    }
                    let mut first_variant = None;
                    if slot.ready().is_none() {
                        let _loading = slot
                            .loading
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if slot.ready().is_none() {
                            if slot.failure_is_fresh() {
                                return None;
                            }
                            let loaded = (|| {
                                let stored =
                                    crate::runtime::wait(crate::runtime::disk().spawn_with(
                                        crate::runtime::Priority::Interactive,
                                        {
                                            let source = request.source.clone();
                                            let profile = profile_directory.clone();
                                            move || source::cached(&source, profile.as_deref())
                                        },
                                    ));
                                let prior = stored.as_ref().map(|entry| entry.receipt.clone());
                                let ready = match stored {
                                    Some(entry) => match decode_on_compute(entry.image.clone()) {
                                        Some(decoded) => Some(source::Ready {
                                            image: entry.image,
                                            decoded,
                                            content: entry.content,
                                            revalidation: entry.revalidation,
                                        }),
                                        None => source::remote(
                                            &request.source,
                                            profile_directory.as_deref(),
                                            prior.as_ref(),
                                            &cancelled,
                                            |image| decode_on_compute(image.clone()),
                                        ),
                                    },
                                    None => source::remote(
                                        &request.source,
                                        profile_directory.as_deref(),
                                        None,
                                        &cancelled,
                                        |image| decode_on_compute(image.clone()),
                                    ),
                                }?;
                                let (original, decoded) = OriginalArtwork::prepare(
                                    ready,
                                    &palette_store,
                                    profile_directory.as_deref(),
                                    &cancelled,
                                )?;
                                first_variant = Some(ArtworkImage::new(
                                    render_on_compute(decoded, request.edge, request.treatment),
                                    &original,
                                ));
                                Some(original)
                            })();
                            match loaded {
                                Some(original) => {
                                    let _ = slot.value.set(original);
                                }
                                None => {
                                    if let Ok(mut failed) = slot.failed_at.lock() {
                                        *failed = Some(Instant::now());
                                    }
                                    return None;
                                }
                            }
                        }
                    }
                    let result = first_variant.or_else(|| {
                        render_cached_variant_on_compute(slot, request.edge, request.treatment)
                    });
                    if cancelled.load(Ordering::Acquire) {
                        None
                    } else {
                        result
                    }
                })
                .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_discards_resident_variants_and_prevents_old_loads_from_being_reused() {
        let profile = tempfile::tempdir().unwrap();
        let url = "https://i.scdn.co/image/cache-clear-fixture";
        let path = disk::path(profile.path(), url, None).unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([32, 64, 128, 255]),
        ))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
        let image = Image::from_bytes(gpui::ImageFormat::Png, bytes.into_inner());
        let content = disk::image_content(&image).unwrap();
        disk::save(&path, &image);
        let store = Store::open(profile.path()).unwrap();

        let request = ArtworkRequest {
            source: ArtworkSource::new(url, false),
            edge: ArtworkEdge::new(40., 1.),
            treatment: decode::Treatment::Original,
        };
        let context = gpui::TestAppContext::single();
        context.update(|cx| {
            cx.set_global(ArtworkCache::new(Some(profile.path().to_owned())));
            assert!(cx.fetch_asset::<Artwork>(&request).is_none());
            cx.default_global::<ArtworkCache>().touch(
                request.clone(),
                request.edge.byte_bound(),
                None,
            );
        });
        context.run_until_parked();
        let version = super::super::colors::ALGORITHM_VERSION;
        assert!(
            store
                .artwork_palette(&content, version, 0)
                .unwrap()
                .is_some()
        );
        let old = context.update(|cx| {
            let artwork = cx.fetch_asset::<Artwork>(&request).flatten().unwrap();
            assert!(artwork.colors.is_some());
            let old = Arc::clone(&cx.default_global::<ArtworkCache>().cancelled);
            clear_artwork_cache(cx);
            assert_eq!(artwork_clear_status(cx), ArtworkClearStatus::Clearing);
            assert!(old.load(Ordering::Acquire));
            assert!(!cx.has_asset::<Artwork>(&request));
            let cache = cx.default_global::<ArtworkCache>();
            assert!(cache.originals.is_empty());
            assert_eq!(cache.decoded_bytes, 0);
            old
        });
        context.run_until_parked();
        context.update(|cx| {
            assert_eq!(artwork_clear_status(cx), ArtworkClearStatus::Cleared);
            assert!(old.load(Ordering::Acquire));
            assert!(
                !cx.default_global::<ArtworkCache>()
                    .cancelled
                    .load(Ordering::Acquire)
            );
            assert!(!cx.has_asset::<Artwork>(&request));
        });
        assert!(
            store
                .artwork_palette(&content, version, 0)
                .unwrap()
                .is_none()
        );
        assert_eq!(artwork_disk_usage(profile.path()).unwrap(), 0);
    }

    #[test]
    fn decoded_budget_reserves_pending_large_images_and_distinguishes_sizes() {
        let mut cache = ArtworkCache::new(None);
        let source = |id| ArtworkSource::new(&format!("https://i.scdn.co/image/{id}"), true);
        let large = ArtworkEdge::new(1500., 1.);
        let small = ArtworkEdge::new(40., 1.);
        let first = ArtworkRequest {
            source: source(0),
            edge: small,
            treatment: decode::Treatment::Original,
        };
        assert!(
            cache
                .touch(first.clone(), small.byte_bound(), None)
                .is_empty()
        );
        for id in 0..3 {
            let request = ArtworkRequest {
                source: source(id),
                edge: large,
                treatment: decode::Treatment::Original,
            };
            cache.touch(request, large.byte_bound(), None);
        }
        assert_eq!(cache.recent.len(), 2);
        assert!(!cache.recent.iter().any(|entry| entry.request == first));
        assert!(cache.decoded_bytes <= DECODED_BYTE_BUDGET);
    }

    #[test]
    fn prefetched_variants_yield_the_decoded_budget_to_visible_artwork() {
        let mut cache = ArtworkCache::new(None);
        let source =
            |id| ArtworkSource::new(&format!("https://i.scdn.co/image/prefetch-{id}"), true);
        let edge = ArtworkEdge::new(1500., 1.);
        let request = |id| ArtworkRequest {
            source: source(id),
            edge,
            treatment: decode::Treatment::Original,
        };
        let visible = request(0);
        assert!(
            cache
                .touch(visible.clone(), edge.byte_bound(), None)
                .is_empty()
        );
        assert!(
            cache
                .touch_prefetched(visible.clone(), edge.byte_bound(), None)
                .is_empty()
        );
        let mut evicted = Vec::new();
        for id in 1..=2 {
            evicted.extend(cache.touch_prefetched(request(id), edge.byte_bound(), None));
        }
        assert!(cache.recent.iter().any(|entry| entry.request == visible));
        assert!(evicted.iter().any(|entry| entry.prefetch));
        assert!(cache.decoded_bytes <= DECODED_BYTE_BUDGET);
    }

    #[test]
    fn evicting_resident_original_does_not_duplicate_a_pending_load() {
        let mut cache = ArtworkCache::new(None);
        let source = ArtworkSource::new("https://i.scdn.co/image/pending", false);
        let worker = cache.original(&source);
        let loading = worker.loading.lock().unwrap();
        for index in 0..ORIGINAL_ENTRIES {
            let other = ArtworkSource::new(&format!("https://i.scdn.co/image/{index}"), false);
            cache.original(&other);
        }
        assert!(!cache.originals.iter().any(|(key, _)| key == &source));
        let next = cache.original(&source);
        assert!(Arc::ptr_eq(&worker, &next));
        assert!(next.loading.try_lock().is_err());
        assert_eq!(cache.originals.len(), ORIGINAL_ENTRIES);
        drop(loading);
    }

    #[test]
    fn compressed_budget_discards_the_oldest_ready_originals() {
        let mut cache = ArtworkCache::new(None);
        for id in 0..3 {
            let source = ArtworkSource::new(&format!("https://i.scdn.co/image/{id}"), true);
            let image =
                Image::from_bytes(gpui::ImageFormat::Png, vec![id; ORIGINAL_BYTE_BUDGET / 2]);
            let content = disk::image_content(&image).unwrap();
            let slot = if id == 1 {
                OriginalSlotState::default()
            } else {
                OriginalSlotState::installed(OriginalArtwork {
                    image,
                    dimensions: [1, 1],
                    colors: None,
                    content,
                    watch: None,
                })
            };
            cache.originals.push_back((source, Arc::new(slot)));
        }
        let next = ArtworkSource::new("https://i.scdn.co/image/extra", true);
        let image = Image::from_bytes(gpui::ImageFormat::Png, vec![42]);
        let content = disk::image_content(&image).unwrap();
        cache.originals.push_back((
            next,
            Arc::new(OriginalSlotState::installed(OriginalArtwork {
                image,
                dimensions: [1, 1],
                colors: None,
                content,
                watch: None,
            })),
        ));

        cache.trim_originals();

        assert_eq!(cache.originals.len(), 3);
        assert!(cache.originals[0].0.url.ends_with("/1"));
        assert!(cache.originals[0].1.ready().is_none());
        assert!(cache.originals[1].0.url.ends_with("/2"));
    }
}
