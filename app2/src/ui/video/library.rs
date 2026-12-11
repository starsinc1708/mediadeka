use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
#[cfg(all(test, feature = "capture"))]
mod list_focus_tests;
mod remote;
mod torrents;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, Role, ScrollHandle, Stateful, Window, div,
    prelude::*, px, relative, rgb,
};
use guise::{Icon, IconName};

use crate::{
    state::ActiveSession,
    storage::{ContinueRow, Store, VideoDetail, VideoHistoryRow, VideoSourceRow, VideoTitleRow},
    tr, trf,
    video::{
        Source, SourceId, SourceKind, TitleId, TitleKind, VideoSection, folder_watch,
        has_jellyfin_locator_prefix,
    },
};

#[cfg(test)]
use crate::video::VideoRoute;
#[cfg(all(feature = "capture", windows))]
use crate::video::{cache_posters, scan_folder};

use super::super::{
    MainView,
    components::{Activate, artwork, button, focus_reveal::RevealFocusedItem},
    fluid_glass::tokens::{self, radius, space, text},
    theme::{primary, secondary},
};

const POSTER_WIDTH: f32 = 150.;
const COMPACT_VIEWPORT: f32 = 340.;
const COMPACT_MIN_WIDTH: f32 = 36.;
const DETAIL_COMPACT_WINDOW_WIDTH: f32 = 900.;
const CARD_ORDER: isize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
struct CardSizing {
    width: f32,
    compact: bool,
}

fn card_sizing(viewport_height: f32) -> CardSizing {
    let compact = viewport_height < COMPACT_VIEWPORT;
    if !compact {
        return CardSizing {
            width: POSTER_WIDTH,
            compact: false,
        };
    }
    let reserve = text::CAPTION * 1.25
        + space::XS
        + text::CARD_TITLE * 1.25
        + space::XS
        + space::SM
        + space::MD;
    let width = ((viewport_height - reserve) / 1.5).clamp(COMPACT_MIN_WIDTH, POSTER_WIDTH);
    CardSizing { width, compact }
}

fn source_reachable(source: &VideoSourceRow) -> bool {
    match source.kind {
        SourceKind::LocalFolder => Path::new(&source.location).is_dir(),
        SourceKind::LocalFile => Path::new(&source.location).is_file(),
        _ => true,
    }
}

fn remote_shelf_is_empty(rows: usize, loading: bool, failed: bool, incomplete: bool) -> bool {
    rows == 0 && !loading && !failed && !incomplete
}

struct VideoLibraryData {
    sources: Vec<VideoSourceRow>,
    movies: Vec<VideoTitleRow>,
    series: Vec<VideoTitleRow>,
    continue_watching: Vec<ContinueRow>,
    history: Vec<VideoHistoryRow>,
    detail: Option<VideoDetail>,
}

#[derive(Default)]
pub(in crate::ui) struct VideoLibrary {
    remote: remote::Shelf,
    torrents: torrents::Shelf,
    data_scope: Option<(String, String)>,
    section: VideoSection,
    title: Option<(TitleId, TitleKind)>,
    movies: Vec<VideoTitleRow>,
    series: Vec<VideoTitleRow>,
    continue_watching: Vec<ContinueRow>,
    history: Vec<VideoHistoryRow>,
    sources: Vec<VideoSourceRow>,
    detail: Option<VideoDetail>,
    local_open: Option<gpui::Task<()>>,
    sidebar_scroll: ScrollHandle,
    scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    loading: bool,
    reload: bool,
    busy: bool,
    watch: Option<folder_watch::Watch>,
    scan_cancel: Option<ScanCancellation>,
    error: Option<String>,
}

struct ScanCancellation(Arc<AtomicBool>);

impl Drop for ScanCancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl VideoLibrary {
    fn receive(&mut self, requested: Option<&TitleId>, data: VideoLibraryData) {
        self.sources = data.sources;
        self.movies = data.movies;
        self.series = data.series;
        self.continue_watching = data.continue_watching;
        self.history = data.history;
        if self.title.as_ref().map(|(id, _)| id) == requested {
            self.detail = data.detail;
        }
        self.error = None;
    }

    #[cfg(test)]
    pub(in crate::ui) fn route(&self) -> VideoRoute {
        match &self.title {
            Some((id, TitleKind::Movie)) => VideoRoute::Movie(id.clone()),
            Some((id, TitleKind::Series)) => VideoRoute::Series(id.clone()),
            None => VideoRoute::Library(self.section),
        }
    }

    fn select_section(&mut self, section: VideoSection, cx: &mut Context<MainView>) {
        self.local_open = None;
        self.section = section;
        self.title = None;
        self.detail = None;
        self.reset_scroll();
        cx.notify();
    }

    fn open_title(&mut self, id: TitleId, kind: TitleKind, cx: &mut Context<MainView>) {
        self.local_open = None;
        self.title = Some((id, kind));
        self.detail = None;
        self.detail_scroll
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<MainView>) {
        self.local_open = None;
        self.title = None;
        self.detail = None;
        cx.notify();
    }

    fn content_scroll(&self) -> &ScrollHandle {
        if self.title.is_some() {
            &self.detail_scroll
        } else {
            &self.scroll
        }
    }

    fn reset_scroll(&mut self) {
        self.scroll
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
    }

    fn can_report_empty_list(&self) -> bool {
        !self.loading && !self.busy && self.error.is_none()
    }

    fn can_report_empty_catalog(&self) -> bool {
        self.can_report_empty_list() && !self.sources.iter().any(|source| source.unreachable)
    }

    fn title_rows(&self, kind: TitleKind) -> &[VideoTitleRow] {
        match kind {
            TitleKind::Movie => &self.movies,
            TitleKind::Series => &self.series,
        }
    }
}

impl MainView {
    pub(in crate::ui) fn video_scope(&self) -> (String, String) {
        match self.state.home_view().map(|(view, _)| &view.session) {
            Some(ActiveSession::Account {
                provider, profile, ..
            }) => (provider.as_str().to_owned(), profile.id.clone()),
            _ => (String::new(), String::new()),
        }
    }

    pub(in crate::ui) fn show_video_page(&mut self, window: &Window, cx: &mut Context<Self>) {
        let already_here = self.music_page() == super::super::workspace::Page::Video;
        self.navigate(super::super::workspace::Route::Video, window, cx);
        if already_here {
            self.video_library.back(cx);
            self.load_video_library(cx);
        }
    }

    pub(in crate::ui) fn load_video_library(&mut self, cx: &mut Context<Self>) {
        let scope = self.video_scope();
        if self.video_library.data_scope.as_ref() != Some(&scope) {
            self.video_library.local_open = None;
            self.video_library.history.clear();
            self.video_library.continue_watching.clear();
            self.video_library.title = None;
            self.video_library.detail = None;
            self.video_library.remote = remote::Shelf::default();
            self.video_library.torrents = torrents::Shelf::default();
            self.video_library.data_scope = Some(scope.clone());
        }
        if self.video_library.loading {
            self.video_library.reload = true;
            return;
        }
        let (provider, profile) = self.video_scope();
        let detail = self.video_library.title.as_ref().map(|(id, _)| id.clone());
        let requested = detail.clone();
        self.video_library.loading = true;
        self.video_library.reload = false;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || -> Result<VideoLibraryData, String> {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let sources = store.video_sources().map_err(|error| error.to_string())?;
                    let movies = store
                        .video_titles(TitleKind::Movie)
                        .map_err(|error| error.to_string())?;
                    let series = store
                        .video_titles(TitleKind::Series)
                        .map_err(|error| error.to_string())?;
                    let continue_watching = store
                        .video_continue(&provider, &profile)
                        .map_err(|error| error.to_string())?;
                    let history = store
                        .video_history(&provider, &profile)
                        .map_err(|error| error.to_string())?;
                    let detail = match detail {
                        Some(id) => store
                            .video_detail(&id, &provider, &profile)
                            .map_err(|error| error.to_string())?,
                        None => None,
                    };
                    Ok(VideoLibraryData {
                        sources,
                        movies,
                        series,
                        continue_watching,
                        history,
                        detail,
                    })
                })
                .await;
            let result = match result {
                Ok(mut data) => {
                    let sources = data.sources.clone();
                    data.sources = crate::runtime::disk()
                        .spawn(move || {
                            sources
                                .into_iter()
                                .map(|mut source| {
                                    if !source_reachable(&source) {
                                        source.unreachable = true;
                                    }
                                    source
                                })
                                .collect()
                        })
                        .await;
                    Ok(data)
                }
                Err(error) => Err(error),
            };
            let _ = view.update(cx, |view, cx| {
                view.video_library.loading = false;
                if view.video_scope() != scope {
                    view.load_video_library(cx);
                    return;
                }
                match result {
                    Ok(data) => {
                        view.video_library.receive(requested.as_ref(), data);
                    }
                    Err(error) => view.video_library.error = Some(error),
                }
                cx.notify();
                if std::mem::take(&mut view.video_library.reload) {
                    view.load_video_library(cx);
                }
            });
        })
        .detach();
    }

    fn open_video_title(&mut self, id: TitleId, kind: TitleKind, cx: &mut Context<Self>) {
        self.video_library.open_title(id, kind, cx);
        self.load_video_library(cx);
    }

    fn add_video_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_library.busy {
            return;
        }
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("video.library.choose-folder").into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = paths.await;
            let path = result
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .map(|paths| paths.and_then(|paths| paths.into_iter().next()));
            let _ = view.update_in(cx, |view, window, cx| match path {
                Ok(Some(path)) => view.index_video_folder(path, window, cx),
                Ok(None) => {}
                Err(error) => {
                    view.video_library.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn index_video_folder(&mut self, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let locator = path.to_string_lossy().into_owned();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&locator)
            .to_owned();
        let source = match Source::local_folder(SourceId::stable(&[&locator]), &path, name) {
            Ok(source) => source,
            Err(error) => {
                self.video_library.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        self.run_video_scan(source, window, cx);
    }

    fn reindex_video_source(
        &mut self,
        source: VideoSourceRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(source) = Source::local_folder(source.id, &source.location, source.name) else {
            self.video_library.error = Some(tr!("video.library.invalid-folder").to_owned());
            cx.notify();
            return;
        };
        self.run_video_scan(source, window, cx);
    }

    pub(in crate::ui) fn start_video_folder_watch(
        &mut self,
        store: Option<Store>,
        cx: &mut Context<Self>,
    ) {
        if self.video_library.watch.is_some() {
            return;
        }
        let (watch, updates) = match folder_watch::start(store) {
            Ok(started) => started,
            Err(error) => {
                self.video_library.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        self.video_library.watch = Some(watch);
        cx.spawn(async move |view, cx| {
            while let Ok(update) = updates.recv().await {
                if view
                    .update(cx, |view, cx| match update {
                        Ok(()) if view.music_page() == super::super::workspace::Page::Video => {
                            view.load_video_library(cx)
                        }
                        Ok(()) => {}
                        Err(error) => {
                            view.video_library.error = Some(error);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = view.update(cx, |view, _| {
                view.video_library.watch = None;
            });
        })
        .detach();
    }

    fn run_video_scan(&mut self, source: Source, _: &Window, cx: &mut Context<Self>) {
        if self.video_library.busy {
            return;
        }
        self.start_video_folder_watch(None, cx);
        let Some(watch) = &self.video_library.watch else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let (reply, result) = async_channel::bounded(1);
        if !watch.scan(folder_watch::Request {
            source,
            cancelled: cancelled.clone(),
            reply,
        }) {
            self.video_library.error = Some(tr!("video.library.source-unavailable").to_owned());
            cx.notify();
            return;
        }
        self.video_library.busy = true;
        self.video_library.scan_cancel = Some(ScanCancellation(cancelled.clone()));
        self.video_library.error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = result
                .recv()
                .await
                .unwrap_or_else(|_| Err(tr!("video.library.source-unavailable").to_owned()));
            let _ = view.update(cx, |view, cx| {
                view.video_library.busy = false;
                let was_cancelled = cancelled.load(Ordering::Acquire);
                view.video_library.scan_cancel = None;
                match result {
                    Ok(()) => view.load_video_library(cx),
                    Err(_) if was_cancelled => {}
                    Err(error) => view.video_library.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn play_video_locator(&mut self, locator: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.video_library.local_open = None;
        if locator.is_empty() {
            return;
        }
        if has_jellyfin_locator_prefix(locator) {
            self.open_saved_jellyfin(locator, window, cx);
            return;
        }
        let Some(title) = self
            .video_library
            .detail
            .as_ref()
            .map(|detail| detail.id.clone())
        else {
            return;
        };
        let selection = self.workspace.routes.selection().0;
        let scope = self.video_scope();
        let path = PathBuf::from(locator);
        let locator = locator.to_owned();
        self.video_library.local_open = Some(cx.spawn_in(window, async move |view, cx| {
            let probe = path.clone();
            let available = crate::runtime::disk().spawn(move || probe.is_file()).await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.video_library.local_open = None;
                if view.workspace.routes.selection().0 != selection || view.video_scope() != scope {
                    return;
                }
                let still_listed = view.video_library.detail.as_ref().is_some_and(|detail| {
                    detail.id == title
                        && (detail.videos.iter().any(|video| video.locator == locator)
                            || detail
                                .seasons
                                .iter()
                                .flat_map(|season| &season.episodes)
                                .any(|episode| {
                                    episode.locator.as_deref() == Some(locator.as_str())
                                }))
                });
                if !still_listed {
                    return;
                }
                if available {
                    view.open_selected_video(path, window, cx);
                } else {
                    super::open_error(window, cx, tr!("video.library.unavailable"));
                }
            });
        }));
    }

    pub(in crate::ui) fn video_library_view(
        &self,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let scroll = self.video_library.content_scroll();
        let measured = f32::from(scroll.bounds().size.height);
        let fallback = f32::from(window.viewport_size().height) * 0.45;
        let sizing = card_sizing(if measured > 0. { measured } else { fallback });
        div()
            .id("video-library")
            .role(Role::Group)
            .aria_label(tr!("video.library.title"))
            .size_full()
            .flex()
            .flex_col()
            .font_family(tokens::FONT)
            .text_color(primary())
            .child(self.video_library_header(window, cx))
            .child(
                div()
                    .id("video-library-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .px(px(margin))
                    .child(self.video_library_body(sizing, cx)),
            )
            .into_any_element()
    }

    pub(in crate::ui) fn video_sidebar(
        &self,
        compact: bool,
        row_height: f32,
        gap: f32,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let high_contrast = self.fluid_high_contrast(cx);
        let on_video_page = self.music_page() == crate::ui::workspace::Page::Video;
        div()
            .id("video-navigation")
            .role(Role::Group)
            .aria_label(tr!("video.library.title"))
            .tab_index(11)
            .tab_group()
            .tab_stop(false)
            .flex()
            .flex_col()
            .track_scroll(&self.video_library.sidebar_scroll)
            .child(
                div().flex_none().flex().flex_col().gap(px(gap)).children(
                    [
                        (
                            VideoSection::Overview,
                            tr!("video.library.overview"),
                            IconName::House,
                        ),
                        (
                            VideoSection::Movies,
                            tr!("video.library.movies"),
                            IconName::Video,
                        ),
                        (
                            VideoSection::Series,
                            tr!("video.library.series"),
                            IconName::Library,
                        ),
                        (
                            VideoSection::Continue,
                            tr!("video.library.continue"),
                            IconName::Play,
                        ),
                        (
                            VideoSection::History,
                            tr!("video.library.history"),
                            IconName::History,
                        ),
                        (
                            VideoSection::Folders,
                            tr!("video.library.local-files"),
                            IconName::Folder,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (section, label, glyph))| {
                        let selected = self.video_library.section == section;
                        let link = crate::ui::design_system::controls::ControlVariant::TextAction
                            .paint(
                                button(("video-section", index), label, index as isize)
                                    .when(on_video_page, |link| {
                                        link.aria_toggled(gpui::accesskit::Toggled::from(selected))
                                    })
                                    .when(on_video_page && selected, |link| {
                                        link.aria_description(tr!("navigation.current-section"))
                                    })
                                    .h(px(row_height))
                                    .flex_none()
                                    .gap(px(space::SM))
                                    .rounded(px(radius::CONTROL))
                                    .text_size(px(text::NAVIGATION))
                                    .when(compact, |link| {
                                        link.justify_center().tooltip(guise::tooltip(label))
                                    })
                                    .when(!compact, |link| link.px(px(space::MD)))
                                    .child(Icon::new(glyph).pixel_size(px(18.)))
                                    .when(!compact, |link| link.child(label)),
                                self.glass_controls(cx),
                                Default::default(),
                            )
                            .when(selected, |link| {
                                link.relative()
                                    .bg(rgb(if high_contrast {
                                        tokens::contrast::SELECTED
                                    } else {
                                        tokens::ACTIVE
                                    }))
                                    .child(crate::ui::components::fluid_selection_marker(
                                        high_contrast,
                                    ))
                            })
                            .on_activate(cx.listener(move |view, _, window, cx| {
                                if view.music_page() != crate::ui::workspace::Page::Video {
                                    view.show_video_page(window, cx);
                                }
                                if view.video_library.section != section
                                    || view.video_library.title.is_some()
                                {
                                    view.video_library.select_section(section, cx);
                                }
                            }));
                        RevealFocusedItem {
                            id: ("video-section-focus", index).into(),
                            item: link.into_any_element(),
                            scroll: self.video_library.sidebar_scroll.clone(),
                            top_clearance: gpui::Pixels::ZERO,
                            #[cfg(all(test, windows, feature = "capture"))]
                            capture: None,
                        }
                    }),
                ),
            )
    }

    fn video_library_header(&self, window: &Window, cx: &Context<Self>) -> Div {
        let library = &self.video_library;
        let detail = library.title.is_some();
        let compact = detail && window.viewport_size().width <= px(DETAIL_COMPACT_WINDOW_WIDTH);
        let unreachable = library.sources.iter().any(|source| source.unreachable);
        let title = library.detail.as_ref().map_or_else(
            || tr!("video.library.title").to_owned(),
            |detail| detail.name.clone(),
        );
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .px(px(space::LG))
            .pt(px(space::LG))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if compact { space::SM } else { space::MD }))
                    .when(detail, |header| {
                        header.child(
                            video_header_action(
                                "video-back",
                                tr!("video.library.back"),
                                20,
                                IconName::ChevronLeft,
                                compact,
                            )
                            .on_activate(cx.listener(
                                |view, _, _, cx| {
                                    view.video_library.back(cx);
                                },
                            )),
                        )
                    })
                    .child(
                        div()
                            .id("video-library-title")
                            .flex_1()
                            .min_w_0()
                            .text_size(px(if compact {
                                text::PAGE_TITLE_COMPACT
                            } else {
                                text::PAGE_TITLE
                            }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .when(detail, |heading| {
                                heading
                                    .role(Role::Heading)
                                    .aria_label(title.clone())
                                    .tooltip(guise::tooltip(title.clone()))
                            })
                            .child(title),
                    )
                    .child(
                        video_header_action(
                            "video-add-folder",
                            tr!("video.library.add-folder"),
                            21,
                            IconName::FolderPlus,
                            compact,
                        )
                        .on_activate(cx.listener(|view, _, window, cx| {
                            view.add_video_folder(window, cx);
                        })),
                    ),
            )
            .when(library.busy || library.loading, |header| {
                header.child(
                    div()
                        .id("video-library-status")
                        .role(Role::Status)
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(if library.busy {
                            tr!("video.library.indexing")
                        } else {
                            tr!("video.library.loading")
                        }),
                )
            })
            .when(library.busy, |header| {
                header.child(
                    button("video-cancel-scan", tr!("action.cancel"), 22)
                        .text_size(px(text::CAPTION))
                        .child(tr!("action.cancel"))
                        .on_activate(cx.listener(|view, _, _, _| {
                            if let Some(cancelled) = &view.video_library.scan_cancel {
                                cancelled.0.store(true, Ordering::Release);
                            }
                        })),
                )
            })
            .when(!library.busy && !library.loading && unreachable, |header| {
                header.child(
                    div()
                        .id("video-library-source-status")
                        .role(Role::Status)
                        .text_size(px(text::CAPTION))
                        .text_color(rgb(tokens::ERROR))
                        .child(tr!("video.library.unreachable")),
                )
            })
            .when_some(library.error.as_deref(), |header, error| {
                header.child(
                    div()
                        .id("video-library-error")
                        .role(Role::Status)
                        .text_size(px(text::CAPTION))
                        .text_color(rgb(tokens::ERROR))
                        .child(trf!("video.library.error", error)),
                )
            })
    }

    fn video_library_body(&self, sizing: CardSizing, cx: &Context<Self>) -> AnyElement {
        let library = &self.video_library;
        if let Some(detail) = &library.detail {
            return self.video_detail_body(detail, cx).into_any_element();
        }
        if library.title.is_some() {
            if library.loading {
                return div().into_any_element();
            }
            return div()
                .p(px(space::LG))
                .text_size(px(text::BODY))
                .text_color(secondary())
                .child(tr!("video.library.not-found"))
                .into_any_element();
        }
        match library.section {
            VideoSection::Overview => {
                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(if sizing.compact {
                        space::MD
                    } else {
                        space::SECTION
                    }))
                    .pb(px(space::BLOCK));
                if let Some(torrents) = self.torrents_shelf(cx) {
                    body = body.child(torrents);
                }
                if let Some(remote) = self.jellyfin_shelf(cx) {
                    body = body.child(remote);
                }
                if !library.continue_watching.is_empty() {
                    body = body.child(self.video_continue_block(cx));
                }
                if !library.movies.is_empty() {
                    body = body.child(self.video_title_section(
                        tr!("video.library.movies"),
                        TitleKind::Movie,
                        sizing,
                        cx,
                    ));
                }
                if !library.series.is_empty() {
                    body = body.child(self.video_title_section(
                        tr!("video.library.series"),
                        TitleKind::Series,
                        sizing,
                        cx,
                    ));
                }
                if library.movies.is_empty()
                    && library.series.is_empty()
                    && library.continue_watching.is_empty()
                    && library.can_report_empty_catalog()
                {
                    let has_folder = library
                        .sources
                        .iter()
                        .any(|source| source.kind == SourceKind::LocalFolder);
                    body = body.child(local_empty_state(!has_folder));
                }
                body.into_any_element()
            }
            VideoSection::Movies => self
                .video_title_section(tr!("video.library.movies"), TitleKind::Movie, sizing, cx)
                .into_any_element(),
            VideoSection::Series => self
                .video_title_section(tr!("video.library.series"), TitleKind::Series, sizing, cx)
                .into_any_element(),
            VideoSection::Continue => self.video_continue_block(cx).into_any_element(),
            VideoSection::History => self.video_history_block(cx).into_any_element(),
            VideoSection::Folders => self.video_folders(cx).into_any_element(),
        }
    }

    fn video_title_section(
        &self,
        label: &'static str,
        kind: TitleKind,
        sizing: CardSizing,
        cx: &Context<Self>,
    ) -> Div {
        let rows = self.video_library.title_rows(kind);
        let section = div()
            .flex()
            .flex_col()
            .gap(px(if sizing.compact { space::XS } else { space::MD }))
            .when(!sizing.compact, |section| section.pt(px(space::LG)))
            .child(
                div()
                    .text_size(px(if sizing.compact {
                        text::CAPTION
                    } else {
                        text::SECTION_TITLE
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            );
        if rows.is_empty() {
            return section.when(self.video_library.can_report_empty_catalog(), |section| {
                section.child(
                    div()
                        .text_size(px(text::BODY))
                        .text_color(secondary())
                        .child(match kind {
                            TitleKind::Movie => tr!("video.library.empty-movies"),
                            TitleKind::Series => tr!("video.library.empty-series"),
                        }),
                )
            });
        }
        section.child(
            div().flex().flex_wrap().gap(px(space::LG)).children(
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| self.video_title_card(row, kind, index, sizing, cx)),
            ),
        )
    }

    fn video_title_card(
        &self,
        row: &VideoTitleRow,
        kind: TitleKind,
        index: usize,
        sizing: CardSizing,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = row.id.clone();
        let name = row.name.clone();
        let year = row.year.map(|year| year.to_string()).unwrap_or_default();
        let initial = name
            .chars()
            .next()
            .map(|character| character.to_uppercase().to_string())
            .unwrap_or_default();
        let mut poster = div()
            .w_full()
            .aspect_ratio(2. / 3.)
            .rounded(px(radius::CONTROL))
            .overflow_hidden()
            .bg(rgb(tokens::ELEVATED))
            .flex()
            .items_center()
            .justify_center();
        match row.poster_uri.as_deref() {
            Some(uri) if uri.starts_with("http") => {
                poster = poster.child(artwork::remote(uri, false, true));
            }
            Some(uri) => {
                poster = poster.child(artwork::local(Path::new(uri)));
            }
            None => {
                poster = poster.child(
                    div()
                        .text_size(px(40.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens::ACCENT))
                        .child(initial),
                );
            }
        }
        let (element, order) = if kind == TitleKind::Movie {
            ("video-movie", CARD_ORDER + index as isize)
        } else {
            ("video-series", CARD_ORDER + 100 + index as isize)
        };
        let mut card = button((element, index), name.clone(), order)
            .w(px(sizing.width))
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(poster)
            .child(
                div()
                    .text_size(px(text::CARD_TITLE))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name),
            );
        if !sizing.compact {
            card = card.child(
                div()
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(year),
            );
        }
        RevealFocusedItem {
            id: format!("{element}-focus-{}", id.as_str()).into(),
            item: card
                .on_activate(cx.listener(move |view, _, _, cx| {
                    view.open_video_title(id.clone(), kind, cx);
                }))
                .into_any_element(),
            scroll: self.video_library.scroll.clone(),
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .into_any_element()
    }

    fn video_history_block(&self, cx: &Context<Self>) -> Div {
        let entries = &self.video_library.history;
        let block = div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .pt(px(space::LG))
            .child(
                div()
                    .text_size(px(text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("video.library.history")),
            );
        if entries.is_empty() {
            return block.when(self.video_library.can_report_empty_list(), |block| {
                block.child(
                    div()
                        .text_size(px(text::BODY))
                        .text_color(secondary())
                        .child(tr!("video.library.empty-history")),
                )
            });
        }
        block.child(
            div().flex().flex_col().gap(px(space::SM)).children(
                entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| self.video_history_row(entry, index, cx)),
            ),
        )
    }

    fn video_history_row(
        &self,
        entry: &VideoHistoryRow,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let title = entry.title.clone();
        let kind = if entry.episode.is_some() {
            TitleKind::Series
        } else {
            TitleKind::Movie
        };
        let detail = match (entry.season, entry.number) {
            (Some(season), Some(number)) => trf!(
                "video.library.episode-label",
                season = season,
                number = number
            ),
            _ => entry.episode_name.clone().unwrap_or_default(),
        };
        let trailing = if entry.completed {
            tr!("video.library.watched").to_owned()
        } else {
            trf!(
                "video.library.stopped-at",
                position = position_label(entry.position_ms)
            )
        };
        let id = format!("video-history-{}", entry.id);
        let row = button(
            id.clone(),
            playback_row_label(&entry.title_name, &detail, &trailing),
            65 + index as isize,
        )
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::MD))
        .p(px(space::SM))
        .rounded(px(radius::CONTROL))
        .bg(rgb(tokens::SURFACE))
        .hover(|row| row.bg(rgb(tokens::HOVER)))
        .child(
            div()
                .w(px(40.))
                .aspect_ratio(2. / 3.)
                .rounded(px(radius::THUMB))
                .bg(rgb(tokens::ELEVATED)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    div()
                        .text_size(px(text::BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(entry.title_name.clone()),
                )
                .when(!detail.trim().is_empty(), |column| {
                    column.child(
                        div()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .truncate()
                            .child(detail),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(text::CAPTION))
                .text_color(secondary())
                .child(trailing),
        )
        .on_activate(cx.listener(move |view, _, _, cx| {
            view.open_video_title(title.clone(), kind, cx);
        }));
        self.reveal_video_list_row(id, row)
    }

    fn video_continue_block(&self, cx: &Context<Self>) -> Div {
        let entries = &self.video_library.continue_watching;
        let block = div()
            .flex()
            .flex_col()
            .gap(px(space::MD))
            .pt(px(space::LG))
            .child(
                div()
                    .text_size(px(text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("video.library.continue")),
            );
        if entries.is_empty() {
            return block.when(self.video_library.can_report_empty_catalog(), |block| {
                block.child(
                    div()
                        .text_size(px(text::BODY))
                        .text_color(secondary())
                        .child(tr!("video.library.empty-continue")),
                )
            });
        }
        block.child(
            div().flex().flex_col().gap(px(space::SM)).children(
                entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| self.video_continue_row(entry, index, cx)),
            ),
        )
    }

    fn video_continue_row(
        &self,
        entry: &ContinueRow,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let title = entry.title.clone();
        let kind = if entry.episode.is_some() {
            TitleKind::Series
        } else {
            TitleKind::Movie
        };
        let detail = match (entry.season, entry.number) {
            (Some(season), Some(number)) => {
                trf!(
                    "video.library.episode-label",
                    season = season,
                    number = number
                )
            }
            _ => entry.episode_name.clone().unwrap_or_default(),
        };
        let ratio = (entry.position_ms as f32 / entry.duration_ms.max(1) as f32).clamp(0., 1.);
        let trailing = if entry.duration_ms == 0 {
            position_label(entry.position_ms)
        } else {
            remaining_label(entry.position_ms, entry.duration_ms)
        };
        let label = if entry.duration_ms == 0 {
            let progress = trf!("video.library.stopped-at", position = trailing.as_str());
            playback_row_label(&entry.title_name, &detail, &progress)
        } else {
            playback_row_label(&entry.title_name, &detail, &trailing)
        };
        let id = format!(
            "video-continue-{}-{}",
            entry.title,
            entry
                .episode
                .as_ref()
                .map_or("", |episode| episode.as_str())
        );
        let row = button(id.clone(), label, 60 + index as isize)
            .w_full()
            .flex()
            .items_center()
            .gap(px(space::MD))
            .p(px(space::SM))
            .rounded(px(radius::CONTROL))
            .bg(rgb(tokens::SURFACE))
            .hover(|row| row.bg(rgb(tokens::HOVER)))
            .child(
                div()
                    .w(px(54.))
                    .aspect_ratio(2. / 3.)
                    .rounded(px(radius::THUMB))
                    .bg(rgb(tokens::ELEVATED)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(
                        div()
                            .text_size(px(text::BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(entry.title_name.clone()),
                    )
                    .when(!detail.trim().is_empty(), |column| {
                        column.child(
                            div()
                                .text_size(px(text::CAPTION))
                                .text_color(secondary())
                                .truncate()
                                .child(detail),
                        )
                    })
                    .when(entry.duration_ms > 0, |column| {
                        column.child(
                            div()
                                .h(px(3.))
                                .w_full()
                                .rounded_full()
                                .bg(rgb(tokens::RULE))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(rgb(tokens::ACCENT)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(trailing),
            )
            .on_activate(cx.listener(move |view, _, _, cx| {
                view.open_video_title(title.clone(), kind, cx);
            }));
        self.reveal_video_list_row(id, row)
    }

    fn reveal_video_list_row(&self, id: String, row: Stateful<Div>) -> AnyElement {
        RevealFocusedItem {
            id: (gpui::ElementId::from("video-list-focus"), id).into(),
            item: row.into_any_element(),
            scroll: self.video_library.scroll.clone(),
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .keyboard_only()
        .into_any_element()
    }

    fn video_detail_body(&self, detail: &VideoDetail, cx: &Context<Self>) -> Div {
        use crate::ui::components::content_state::empty_state;
        let (provider, profile) = self.video_scope();
        let material = self.glass_controls(cx);
        let detail_row = |key: &str,
                          index,
                          label,
                          accessible_label,
                          target: Option<DetailTarget<'_>>,
                          source_path: Option<&Path>,
                          progress| {
            let tab_order = 80 + index as isize;
            let item = detail_video_row(
                ("video-play", index),
                tab_order,
                DetailRow {
                    label,
                    accessible_label,
                    target,
                    source_path,
                    progress,
                },
                material,
                detail.kind,
                cx,
            );
            if target.is_none() {
                return item.into_any_element();
            }
            FocusableDetailPlayback {
                key: key.to_owned(),
                item,
                tab_order,
                scroll: self.video_library.detail_scroll.clone(),
            }
            .into_any_element()
        };
        let kind = if detail.kind == TitleKind::Movie {
            tr!("video.library.movie-kind")
        } else {
            tr!("video.library.series-kind")
        };
        let empty = |id: &'static str, label: &'static str| {
            empty_state(id, label, None, IconName::Video, cx)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(space::MD))
            .pt(px(space::LG))
            .pb(px(space::BLOCK))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM))
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(kind)
                    .children(detail.year.map(|year| div().child(year.to_string()))),
            );
        if let Some(overview) = detail
            .overview
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            body = body.child(
                div()
                    .max_w(px(720.))
                    .min_w_0()
                    .text_size(px(text::BODY))
                    .text_color(secondary())
                    .child(overview.to_owned()),
            );
        }
        if detail.kind == TitleKind::Movie {
            return if detail.videos.is_empty() {
                body.child(empty(
                    "video-detail-empty-sources",
                    tr!("video.library.detail-no-source"),
                ))
            } else {
                let mut local_names = std::collections::HashMap::new();
                let variants: Vec<_> = detail
                    .videos
                    .iter()
                    .map(|video| {
                        let target = detail_target(Some(&video.locator), &provider, &profile);
                        let path = target
                            .filter(|target| target.local)
                            .map(|target| Path::new(target.locator));
                        let name = path.and_then(|path| path.file_name()?.to_str());
                        if let Some(name) = name {
                            *local_names.entry(name).or_insert(0) += 1;
                        }
                        (video, target, path, name)
                    })
                    .collect();
                body.child(
                    div().flex().flex_col().gap(px(space::SM)).children(
                        variants.into_iter().enumerate().map(
                            |(index, (video, target, path, name))| {
                                let source_path = name
                                    .filter(|name| {
                                        local_names.get(name).is_some_and(|count| *count > 1)
                                    })
                                    .and_then(|_| path?.parent());
                                detail_row(
                                    video.video.as_str(),
                                    index,
                                    name.unwrap_or(&detail.name).to_owned(),
                                    None,
                                    target,
                                    source_path,
                                    progress_label(
                                        video.position_ms,
                                        video.duration_ms,
                                        video.completed,
                                    ),
                                )
                            },
                        ),
                    ),
                )
            };
        }
        let mut index = 0;
        for season in detail
            .seasons
            .iter()
            .filter(|season| !season.episodes.is_empty())
        {
            let name = season
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| trf!("video.library.season", number = season.number));
            let mut season_block = div()
                .id(("video-detail-season", season.number as usize))
                .role(Role::Group)
                .aria_label(name.clone())
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .pt(px(space::SM))
                .child(
                    div()
                        .id(("video-detail-season-heading", season.number as usize))
                        .role(Role::Heading)
                        .aria_label(name.clone())
                        .min_w_0()
                        .line_clamp(2)
                        .text_ellipsis()
                        .tooltip(guise::tooltip(name.clone()))
                        .text_size(px(text::SECTION_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name),
                );
            for episode in &season.episodes {
                let target = detail_target(episode.locator.as_deref(), &provider, &profile);
                let progress =
                    progress_label(episode.position_ms, episode.duration_ms, episode.completed);
                let number = trf!(
                    "video.library.episode-label",
                    season = season.number,
                    number = episode.number
                );
                let name = episode.name.trim();
                let (label, accessible_label) = if name.is_empty() {
                    (number, None)
                } else {
                    (
                        trf!("video.library.episode-name", number = episode.number, name),
                        Some(format!("{number} · {name}")),
                    )
                };
                season_block = season_block.child(detail_row(
                    episode.id.as_str(),
                    index,
                    label,
                    accessible_label,
                    target,
                    None,
                    progress,
                ));
                index += 1;
            }
            body = body.child(season_block);
        }
        if index == 0 {
            body = body.child(empty(
                "video-detail-empty-episodes",
                tr!("video.library.detail-no-episodes"),
            ));
        }
        body
    }

    fn video_folders(&self, cx: &Context<Self>) -> Div {
        use crate::ui::design_system::controls::{ControlState, control_availability};

        let sources = &self.video_library.sources;
        let scanning = self.video_library.busy;
        let block = div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .pt(px(space::LG))
            .child(
                div()
                    .text_size(px(text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("video.library.local-files")),
            );
        if sources.is_empty() {
            return block.when(self.video_library.can_report_empty_list(), |block| {
                block.child(
                    div()
                        .text_size(px(text::BODY))
                        .text_color(secondary())
                        .child(tr!("video.library.empty-folders")),
                )
            });
        }
        block.child(div().flex().flex_col().gap(px(space::SM)).children(
            sources.iter().enumerate().map(|(index, source)| {
                let source = source.clone();
                let description = if scanning {
                    format!("{} · {}", source.location, tr!("video.library.indexing"))
                } else {
                    source.location.clone()
                };
                let reindex = button(
                    format!("video-reindex-{}", source.id.as_str()),
                    format!("{} · {}", tr!("video.library.reindex"), source.name),
                    70 + index as isize,
                )
                .h(px(tokens::size::XS))
                .px(px(space::SM))
                .rounded(px(radius::CONTROL))
                .text_size(px(text::CAPTION))
                .child(tr!("video.library.reindex"));
                let reindex = control_availability(
                    reindex,
                    ControlState {
                        disabled: scanning,
                        ..ControlState::default()
                    },
                )
                .aria_description(description)
                .when(scanning, |button| button.opacity(0.5))
                .when(!scanning, |button| {
                    let source = source.clone();
                    button.on_activate(cx.listener(move |view, _, window, cx| {
                        view.reindex_video_source(source.clone(), window, cx);
                    }))
                });
                div()
                    .id(format!("video-folder-{}", source.id.as_str()))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(space::MD))
                    .p(px(space::SM))
                    .rounded(px(radius::CONTROL))
                    .bg(rgb(tokens::SURFACE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(text::BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(source.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(text::CAPTION))
                                    .text_color(secondary())
                                    .truncate()
                                    .child(source.location.clone()),
                            )
                            .when(source.unreachable, |column| {
                                column.child(
                                    div()
                                        .text_size(px(text::CAPTION))
                                        .text_color(rgb(tokens::ERROR))
                                        .truncate()
                                        .child(tr!("video.library.unreachable")),
                                )
                            }),
                    )
                    .child(reindex)
            }),
        ))
    }
}

#[cfg(all(feature = "capture", windows))]
pub fn seed_video_folder_capture(
    profile: &std::path::Path,
    folder: &std::path::Path,
) -> gpui::Result<()> {
    let name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| tr!("video.library.title").to_owned(), str::to_owned);
    let locator = folder.to_string_lossy().into_owned();
    let source = Source::local_folder(SourceId::stable(&[&locator]), folder, name)?;
    let store = Store::open(profile)?;
    store.use_guest(|| Some(()))?;
    let id = store.upsert_video_source(&source)?;
    let mut scan = scan_folder(&id, folder)?;
    cache_posters(&mut scan, &profile.join("video-posters"))?;
    store.apply_video_scan(&id, &scan)?;
    Ok(())
}

#[cfg(all(feature = "capture", windows))]
impl MainView {
    pub fn show_video_library_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_video_page(window, cx);
    }

    pub fn select_video_section_for_capture(
        &mut self,
        section: VideoSection,
        cx: &mut Context<Self>,
    ) {
        self.video_library.select_section(section, cx);
        self.load_video_library(cx);
    }

    pub fn scroll_video_library_for_capture(&mut self, offset: f32, cx: &mut Context<Self>) {
        self.video_library
            .scroll
            .set_offset(gpui::point(gpui::px(0.), gpui::px(-offset)));
        cx.notify();
    }

    pub fn video_library_viewport_for_capture(&self) -> (f32, f32, f32, f32) {
        let bounds = self.video_library.content_scroll().bounds();
        (
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        )
    }

    pub fn open_video_title_for_capture(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let found = self
            .video_library
            .movies
            .iter()
            .find(|row| row.name == name)
            .map(|row| (row.id.clone(), TitleKind::Movie))
            .or_else(|| {
                self.video_library
                    .series
                    .iter()
                    .find(|row| row.name == name)
                    .map(|row| (row.id.clone(), TitleKind::Series))
            });
        match found {
            Some((id, kind)) => {
                self.open_video_title(id, kind, cx);
                true
            }
            None => false,
        }
    }

    pub fn video_library_for_capture(&self) -> serde_json::Value {
        let library = &self.video_library;
        serde_json::json!({
            "section": library.section.as_str(),
            "loading": library.loading,
            "busy": library.busy,
            "error": library.error,
            "title_open": library.title.is_some(),
            "movies": library
                .movies
                .iter()
                .map(|row| serde_json::json!({ "name": row.name, "year": row.year }))
                .collect::<Vec<_>>(),
            "series": library
                .series
                .iter()
                .map(|row| serde_json::json!({ "name": row.name, "year": row.year }))
                .collect::<Vec<_>>(),
            "folders": library
                .sources
                .iter()
                .map(|row| serde_json::json!({
                    "name": row.name,
                    "location": row.location,
                    "unreachable": row.unreachable
                }))
                .collect::<Vec<_>>(),
            "continue": library.continue_watching.len(),
            "history": library.history.len(),
            "detail": library.detail.as_ref().map(|detail| {
                serde_json::json!({
                    "name": detail.name,
                    "kind": if detail.kind == TitleKind::Movie { "movie" } else { "series" },
                    "year": detail.year,
                    "videos": detail.videos.len(),
                    "seasons": detail
                        .seasons
                        .iter()
                        .map(|season| {
                            serde_json::json!({
                                "number": season.number,
                                "name": season.name,
                                "episodes": season
                                    .episodes
                                    .iter()
                                    .map(|episode| {
                                        serde_json::json!({
                                            "number": episode.number,
                                            "name": episode.name,
                                        })
                                    })
                                    .collect::<Vec<_>>(),
                            })
                        })
                        .collect::<Vec<_>>(),
                })
            }),
        })
    }
}

fn local_empty_state(offer_add_folder: bool) -> Stateful<Div> {
    div()
        .id("video-local-empty")
        .role(Role::Status)
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .pt(px(space::LG))
        .child(
            div()
                .text_size(px(text::SECTION_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr!("video.library.empty-local")),
        )
        .when(offer_add_folder, |state| {
            state.child(
                div()
                    .text_size(px(text::BODY))
                    .text_color(secondary())
                    .child(tr!("video.library.empty-help")),
            )
        })
}

#[derive(Clone, Copy)]
struct DetailTarget<'a> {
    locator: &'a str,
    source: &'static str,
    local: bool,
}

fn video_header_action(
    id: &'static str,
    label: &'static str,
    order: isize,
    icon: IconName,
    compact: bool,
) -> Stateful<Div> {
    button(id, label, order)
        .flex_none()
        .h(px(tokens::size::SM))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::BODY))
        .when(compact, |action| {
            action
                .w(px(tokens::size::SM))
                .justify_center()
                .tooltip(guise::tooltip(label))
                .child(Icon::new(icon).pixel_size(px(16.)))
        })
        .when(!compact, |action| action.px(px(space::SM)).child(label))
}

fn detail_target<'a>(
    locator: Option<&'a str>,
    provider: &str,
    profile: &str,
) -> Option<DetailTarget<'a>> {
    use crate::{providers::ProviderId, video::jellyfin_locator_item};
    let locator = locator.filter(|locator| !locator.trim().is_empty())?;
    if has_jellyfin_locator_prefix(locator) {
        return (provider == ProviderId::Jellyfin.as_str()
            && !profile.is_empty()
            && jellyfin_locator_item(profile, locator).is_some())
        .then_some(DetailTarget {
            locator,
            source: ProviderId::Jellyfin.display_name(),
            local: false,
        });
    }
    Path::new(locator).is_absolute().then_some(DetailTarget {
        locator,
        source: tr!("library.on-computer"),
        local: true,
    })
}

#[derive(gpui::IntoElement)]
struct FocusableDetailPlayback {
    key: String,
    item: Stateful<Div>,
    tab_order: isize,
    scroll: ScrollHandle,
}

impl gpui::RenderOnce for FocusableDetailPlayback {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            gpui::ElementId::from(format!("video-detail-button-focus-{}", self.key)),
            cx,
            |_, cx| cx.focus_handle(),
        );
        let focus = state
            .read(cx)
            .clone()
            .tab_index(self.tab_order)
            .tab_stop(true);
        RevealFocusedItem {
            id: format!("video-detail-focus-{}", self.key).into(),
            item: self.item.track_focus(&focus).into_any_element(),
            scroll: self.scroll,
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
    }
}

struct DetailRow<'a> {
    label: String,
    accessible_label: Option<String>,
    target: Option<DetailTarget<'a>>,
    source_path: Option<&'a Path>,
    progress: String,
}

fn detail_video_row(
    id: (&'static str, usize),
    tab_order: isize,
    detail: DetailRow<'_>,
    material: crate::ui::components::glass_control::Material,
    kind: TitleKind,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    use crate::ui::design_system::controls::{ControlState, ControlVariant};
    let DetailRow {
        label,
        accessible_label,
        target,
        source_path,
        progress,
    } = detail;
    let source = target.map_or(tr!("video.library.detail-no-source"), |target| {
        target.source
    });
    let mut status = source.to_owned();
    if !progress.is_empty() {
        status.push_str(" · ");
        status.push_str(&progress);
    }
    let folder = source_path.map(|path| path.display().to_string());
    let description = folder
        .as_ref()
        .map_or_else(|| status.clone(), |path| format!("{status} · {path}"));
    let accessible_label = accessible_label.unwrap_or_else(|| label.clone());
    let row =
        if let Some(target) = target {
            let locator = target.locator.to_owned();
            ControlVariant::SecondaryButton
                .paint(
                    button(id, accessible_label, tab_order),
                    material,
                    ControlState::default(),
                )
                .aria_description(description)
                .on_activate(cx.listener(move |view, _, window, cx| {
                    view.play_video_locator(&locator, window, cx)
                }))
        } else {
            div()
                .id(id)
                .role(Role::ListItem)
                .aria_label(accessible_label)
                .aria_description(description)
        };
    row.w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::SM))
        .p(px(space::SM))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    div()
                        .id("video-detail-row-title")
                        .when(kind == TitleKind::Series, |title| {
                            title.line_clamp(2).text_ellipsis()
                        })
                        .when(kind == TitleKind::Movie, |title| title.truncate())
                        .tooltip(guise::tooltip(label.clone()))
                        .text_size(px(text::BODY))
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(status),
                )
                .when_some(folder, |column, path| {
                    column.child(
                        div()
                            .id("video-detail-row-path")
                            .truncate()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .tooltip(guise::tooltip(path.clone()))
                            .child(path),
                    )
                }),
        )
        .when(target.is_some(), |row| {
            row.child(
                div()
                    .flex_none()
                    .child(Icon::new(IconName::Play).pixel_size(px(16.))),
            )
        })
}

fn playback_row_label(title: &str, episode: &str, progress: &str) -> String {
    let episode = episode.trim();
    if episode.is_empty() {
        format!("{title} · {progress}")
    } else {
        format!("{title} · {episode} · {progress}")
    }
}

fn progress_label(position_ms: u64, duration_ms: u64, completed: bool) -> String {
    if completed {
        return tr!("video.library.watched").to_owned();
    }
    if duration_ms == 0 {
        return if position_ms == 0 {
            String::new()
        } else {
            trf!(
                "video.library.stopped-at",
                position = position_label(position_ms)
            )
        };
    }
    let position = position_ms / 1000;
    let duration = duration_ms / 1000;
    format!(
        "{}:{:02} / {}:{:02}",
        position / 60,
        position % 60,
        duration / 60,
        duration % 60
    )
}

fn position_label(position_ms: u64) -> String {
    let position = position_ms / 1000;
    format!("{}:{:02}", position / 60, position % 60)
}

fn remaining_label(position_ms: u64, duration_ms: u64) -> String {
    let remaining = duration_ms.saturating_sub(position_ms) / 1000;
    trf!(
        "video.library.remaining",
        minutes = remaining / 60,
        seconds = remaining % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: &str) -> TitleId {
        TitleId::stable(&[value])
    }

    #[test]
    fn only_a_complete_idle_remote_shelf_can_report_empty() {
        assert!(remote_shelf_is_empty(0, false, false, false));
        assert!(!remote_shelf_is_empty(0, true, false, false));
        assert!(!remote_shelf_is_empty(0, false, true, false));
        assert!(!remote_shelf_is_empty(0, false, false, true));
        assert!(!remote_shelf_is_empty(1, false, true, false));
    }

    #[test]
    fn late_video_detail_does_not_replace_a_sidebar_section() {
        let requested = id("movie");
        let mut library = VideoLibrary {
            section: VideoSection::Movies,
            ..Default::default()
        };
        let data = VideoLibraryData {
            sources: Vec::new(),
            movies: Vec::new(),
            series: Vec::new(),
            continue_watching: Vec::new(),
            history: Vec::new(),
            detail: Some(VideoDetail {
                id: requested.clone(),
                kind: TitleKind::Movie,
                name: "Abandoned movie".into(),
                year: None,
                overview: None,
                poster_uri: None,
                backdrop_uri: None,
                seasons: Vec::new(),
                videos: Vec::new(),
            }),
        };
        library.receive(Some(&requested), data);
        assert!(library.detail.is_none());
        assert_eq!(library.route(), VideoRoute::Library(VideoSection::Movies));
    }

    #[test]
    fn route_follows_section_and_open_title() {
        let mut library = VideoLibrary::default();
        assert_eq!(library.route(), VideoRoute::Library(VideoSection::Overview));
        library.section = VideoSection::Movies;
        assert_eq!(library.route(), VideoRoute::Library(VideoSection::Movies));
        let title = id("movie");
        library.title = Some((title.clone(), TitleKind::Movie));
        assert_eq!(library.route(), VideoRoute::Movie(title.clone()));
        library.title = Some((title.clone(), TitleKind::Series));
        assert_eq!(library.route(), VideoRoute::Series(title));
    }

    #[test]
    fn labels_clamp_and_format_positions() {
        assert_eq!(progress_label(0, 0, false), "");
        assert_eq!(progress_label(65_000, 3_725_000, false), "1:05 / 62:05");
        assert_eq!(progress_label(0, 0, true), tr!("video.library.watched"));
        assert_eq!(progress_label(30_000, 30_000, false), "0:30 / 0:30");
        assert!(remaining_label(60_000, 3_600_000).contains("59"));
    }

    #[test]
    fn compact_cards_fit_the_scroll_viewport_without_clipping() {
        for viewport in [140., 160., 220., 299.] {
            let sizing = card_sizing(viewport);
            assert!(sizing.compact, "{viewport}");
            let poster_height = sizing.width * 1.5;
            let section_label = text::CAPTION * 1.25 + space::XS;
            assert!(
                section_label + poster_height + 34. <= viewport,
                "viewport {viewport}: label {section_label} + poster {poster_height} + caption"
            );
            let card_height = poster_height + text::CARD_TITLE * 1.25 + space::XS + space::SM;
            assert!(
                card_height + section_label <= viewport,
                "viewport {viewport}: card {card_height} + label {section_label}"
            );
            assert!((sizing.width / poster_height - 2. / 3.).abs() < 1e-3);
        }
        let full = card_sizing(640.);
        assert!(!full.compact);
        assert_eq!(full.width, POSTER_WIDTH);
    }

    #[test]
    fn source_reachability_uses_the_local_filesystem() {
        let directory = tempfile::tempdir().unwrap();
        let source = VideoSourceRow {
            id: SourceId::stable(&["source"]),
            kind: SourceKind::LocalFolder,
            name: "Library".to_owned(),
            location: directory.path().to_string_lossy().into_owned(),
            enabled: true,
            indexed_at_ms: None,
            unreachable: false,
        };
        assert!(source_reachable(&source));
        let offline = directory.path().with_extension("offline");
        std::fs::rename(directory.path(), &offline).unwrap();
        assert!(!source_reachable(&source));
        std::fs::rename(&offline, directory.path()).unwrap();
        assert!(source_reachable(&source));

        let file = VideoSourceRow {
            kind: SourceKind::LocalFile,
            ..source
        };
        assert!(!source_reachable(&file));
    }
}
