use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Context, Pixels, Point, Task, Window};

use crate::{
    music::library::{
        EntryKey, LIBRARY_PAGE_SIZE, LibraryGeneration, LibraryIndex, LibraryRow, Scope,
        SmartProjection,
    },
    playback::QueuePlaybackRevision,
    storage::StoreError,
    ui::{MainView, music::PlaybackAction, workspace::LibraryScroll},
};

use super::Library;

#[cfg(test)]
mod tests;

const PAGE_MARGIN: usize = 64;
const FIRST_WINDOW: usize = 24;
const CHUNK_SIZE: usize = LIBRARY_PAGE_SIZE;

struct Job {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Job {
    fn is(&self, token: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.cancelled, token)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

struct GroupPlayback {
    job: Job,
    action: PlaybackAction,
    playback_revision: QueuePlaybackRevision,
}

#[derive(Default)]
pub(super) struct LibraryPages {
    current: Option<Arc<LibraryGeneration>>,
    candidate: Option<Arc<LibraryGeneration>>,
    compiled_smart: Option<Arc<SmartProjection>>,
    encodings: Arc<std::sync::OnceLock<crate::music::library::TrackEncodings>>,
    actions: Arc<()>,
    build: Option<Job>,
    read: Option<Job>,
    group_playback: Option<GroupPlayback>,
    row_playback: Option<Job>,
    library_queue: Option<u64>,
    request: Option<Arc<PageRequest>>,
    chunks: BTreeMap<usize, Vec<LibraryRow>>,
    current_row: Option<(EntryKey, Option<usize>)>,
    failure: Option<PageFailure>,
    restored_anchor: Option<(EntryKey, usize)>,
}

enum PageFailure {
    Projection(String),
    Window(String),
}

impl PageFailure {
    fn message(&self) -> &String {
        match self {
            Self::Projection(message) | Self::Window(message) => message,
        }
    }
}

impl LibraryPages {
    fn cancel_read(&mut self) {
        self.read = None;
        self.request = None;
    }

    fn prepare_read(&mut self, request: &PageRequest) -> Option<Vec<usize>> {
        if self
            .request
            .as_ref()
            .is_some_and(|active| active.matches(request))
        {
            return None;
        }
        let stale_current =
            self.current_row.as_ref().map(|(key, _)| key) != request.current.as_ref();
        self.cancel_read();
        if request.position.is_some() {
            return Some(Vec::new());
        }
        if matches!(self.failure, Some(PageFailure::Window(_))) {
            return None;
        }
        let missing: Vec<_> = chunk_starts(&request.range)
            .filter(|start| !self.chunks.contains_key(start))
            .collect();
        (!missing.is_empty() || stale_current).then_some(missing)
    }

    fn finish_read(&mut self, token: &Arc<AtomicBool>) -> Option<Arc<PageRequest>> {
        self.read.as_ref().filter(|job| job.is(token))?;
        self.read = None;
        self.request.take()
    }

    fn finish_build(
        &mut self,
        token: &Arc<AtomicBool>,
        result: Result<LibraryGeneration, StoreError>,
    ) -> bool {
        if !self.build.as_ref().is_some_and(|job| job.is(token)) {
            return false;
        }
        self.build = None;
        match result {
            Ok(generation) => {
                self.compiled_smart = generation.compiled_smart().cloned();
                self.candidate = Some(Arc::new(generation));
            }
            Err(error) => self.failure = Some(PageFailure::Projection(error.to_string())),
        }
        true
    }

    fn finish_group_playback(
        &mut self,
        token: &Arc<AtomicBool>,
        playback_revision: QueuePlaybackRevision,
    ) -> Option<PlaybackAction> {
        self.group_playback
            .as_ref()
            .filter(|pending| pending.job.is(token))?;
        let pending = self.group_playback.take()?;
        (matches!(pending.action, PlaybackAction::Append)
            || pending.playback_revision == playback_revision)
            .then_some(pending.action)
    }
}

fn chunk_start(rank: usize) -> usize {
    rank - rank % CHUNK_SIZE
}

fn chunk_starts(range: &Range<usize>) -> impl Iterator<Item = usize> {
    range.clone().step_by(CHUNK_SIZE)
}

fn chunk_window(viewport: &Range<usize>, total: usize) -> Range<usize> {
    let start = chunk_start(viewport.start.min(total).saturating_sub(PAGE_MARGIN));
    let end = viewport
        .end
        .saturating_add(PAGE_MARGIN)
        .div_ceil(CHUNK_SIZE)
        .saturating_mul(CHUNK_SIZE)
        .min(total);
    start..end
}

struct PageRequest {
    generation: Arc<LibraryGeneration>,
    range: Range<usize>,
    current: Option<EntryKey>,
    position: Option<LibraryScroll>,
    fallback: usize,
    ready: bool,
    loading: bool,
}

impl PageRequest {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generation, &other.generation)
            && self.range == other.range
            && self.current == other.current
            && match (&self.position, &other.position) {
                (Some(a), Some(b)) => {
                    self.fallback == other.fallback
                        && self.ready == other.ready
                        && self.loading == other.loading
                        && a.row == b.row
                        && a.offset.item_ix == b.offset.item_ix
                        && a.offset.offset_in_item == b.offset.offset_in_item
                }
                (None, None) => true,
                _ => false,
            }
    }

    fn load(&self, mut missing: Vec<usize>) -> Result<Page, StoreError> {
        let anchor = self
            .position
            .as_ref()
            .and_then(|position| position.row.as_ref());
        let rank = match anchor {
            Some(key) => self.generation.anchor_rank(key)?,
            None => None,
        };
        let viewport = if self.position.is_some() && self.ready && (rank.is_some() || !self.loading)
        {
            let first = rank
                .unwrap_or(self.fallback)
                .min(self.generation.total.saturating_sub(1));
            first..first.saturating_add(self.range.len())
        } else {
            self.range.clone()
        };
        let range = if self.position.is_some() {
            let range = chunk_window(&viewport, self.generation.total);
            missing = chunk_starts(&range).collect();
            range
        } else {
            viewport
        };
        let chunks = missing
            .into_iter()
            .map(|start| {
                let end = start.saturating_add(CHUNK_SIZE).min(self.generation.total);
                self.generation.window(start..end).map(|rows| (start, rows))
            })
            .collect::<Result<_, _>>()?;
        let current = match &self.current {
            Some(key) => Some((key.clone(), self.generation.anchor_rank(key)?)),
            None => None,
        };
        Ok(Page {
            range,
            chunks,
            anchor: anchor.cloned().zip(rank),
            current,
        })
    }
}

struct Page {
    range: Range<usize>,
    chunks: BTreeMap<usize, Vec<LibraryRow>>,
    anchor: Option<(EntryKey, usize)>,
    current: Option<(EntryKey, Option<usize>)>,
}

impl Library {
    pub(super) fn library_action_token(&self) -> Option<Arc<()>> {
        self.library_pages
            .as_ref()
            .map(|pages| pages.actions.clone())
    }

    pub(super) fn accepts_library_action(&self, rendered: Option<&Arc<()>>) -> bool {
        rendered.is_none_or(|rendered| {
            self.library_pages
                .as_ref()
                .is_some_and(|pages| Arc::ptr_eq(&pages.actions, rendered))
        })
    }

    pub(super) fn revoke_library_projection(&mut self) -> bool {
        if self.library_pages.is_none() {
            return false;
        }
        let position = self.scroll();
        self.library_pages = Some(LibraryPages::default());
        self.clear_projection_motion();
        self.install_projected_results(Default::default(), position, true);
        true
    }

    pub(super) fn row_sources(&self) -> &[Scope] {
        self.library_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
            .map_or(self.location.sources.as_slice(), |generation| {
                &generation.scopes
            })
    }

    pub(super) fn row_downloaded_filter(&self) -> bool {
        self.library_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
            .map_or(self.location.downloaded, |generation| {
                generation.only_downloaded
            })
    }

    pub(super) fn smart_source_unavailable(&self) -> bool {
        self.library_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
            .is_some_and(|generation| generation.smart_source_unavailable())
    }

    pub(super) fn row_smart_offline(&self) -> bool {
        self.library_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
            .is_some_and(|generation| generation.smart_offline())
    }

    pub(super) fn row_len(&self) -> usize {
        self.library_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
            .map_or(0, |source| source.total)
    }

    pub(super) fn row_at(&self, rank: usize) -> Option<&LibraryRow> {
        let pages = self.library_pages.as_ref()?;
        pages.chunks.get(&chunk_start(rank))?.get(rank % CHUNK_SIZE)
    }

    pub(super) fn shows_library_queue(&self, revision: u64) -> bool {
        self.library_pages
            .as_ref()
            .is_some_and(|pages| pages.library_queue == Some(revision))
    }

    fn mark_library_queue(&mut self, revision: u64) {
        if let Some(pages) = self.library_pages.as_mut() {
            pages.library_queue = Some(revision);
        }
    }

    pub(super) fn current_rank(&self, key: &EntryKey) -> Option<usize> {
        let pages = self.library_pages.as_ref()?;
        match &pages.current_row {
            Some((cached, rank)) if cached == key => *rank,
            _ => self.row_rank(key),
        }
    }

    pub(super) fn row_rank(&self, key: &EntryKey) -> Option<usize> {
        let contains = |row: &LibraryRow| row.entries().any(|entry| &entry.key == key);
        let pages = self.library_pages.as_ref()?;
        pages
            .restored_anchor
            .as_ref()
            .filter(|(candidate, _)| candidate == key)
            .map(|(_, rank)| *rank)
            .or_else(|| {
                pages.chunks.iter().find_map(|(&start, rows)| {
                    rows.iter().position(contains).map(|row| row + start)
                })
            })
    }

    pub(super) fn projection_loading(&self) -> bool {
        self.library_pages
            .as_ref()
            .is_some_and(|pages| pages.build.is_some() || pages.candidate.is_some())
    }

    pub(super) fn local_group_projection(&self) -> Option<&Arc<LibraryGeneration>> {
        let group = self.location.group.as_ref()?;
        let pages = self.library_pages.as_ref()?;
        if self.projection_loading() || matches!(pages.failure, Some(PageFailure::Projection(_))) {
            return None;
        }
        pages.current.as_ref().filter(|generation| {
            generation.group.as_ref() == Some(group)
                && generation.scopes == self.location.sources
                && generation.only_downloaded == self.location.downloaded
        })
    }

    pub(super) fn projection_position_waiting(&self) -> bool {
        self.projection_loading()
            || self.library_pages.as_ref().is_some_and(|pages| {
                pages.current.is_none() && matches!(pages.failure, Some(PageFailure::Projection(_)))
            })
    }

    pub(super) fn collection_error(&self) -> Option<&String> {
        self.error.as_ref().or_else(|| {
            self.library_pages
                .as_ref()?
                .failure
                .as_ref()
                .map(PageFailure::message)
        })
    }

    pub(super) fn retry_library_projection(&mut self) -> bool {
        self.library_pages
            .as_mut()
            .and_then(|pages| pages.failure.take())
            .is_some_and(|failure| matches!(failure, PageFailure::Projection(_)))
    }

    fn apply_library_page(&mut self, request: &PageRequest, page: Page, loading: bool) {
        let Some(pages) = self.library_pages.as_mut() else {
            return;
        };
        if request.position.is_some() {
            pages.chunks.clear();
            pages.failure = None;
        } else {
            pages.chunks.retain(|start, _| page.range.contains(start));
        }
        pages.chunks.extend(page.chunks);
        pages.current_row = page.current;
        if let Some(position) = request.position.as_ref() {
            pages.candidate = None;
            pages.actions = Arc::new(());
            pages.current = Some(request.generation.clone());
            pages.library_queue = None;
            pages.restored_anchor = page.anchor;
            self.install_projected_results(
                request.generation.results.clone(),
                position.clone(),
                loading,
            );
        }
    }

    fn finish_library_read(
        &mut self,
        token: &Arc<AtomicBool>,
        result: Result<Page, StoreError>,
        loading: bool,
    ) -> bool {
        let Some(pages) = self.library_pages.as_mut() else {
            return false;
        };
        let Some(request) = pages.finish_read(token) else {
            return false;
        };
        match result {
            Ok(page) => self.apply_library_page(&request, page, loading),
            Err(error) if request.position.is_some() => {
                pages.candidate = None;
                pages.failure = Some(PageFailure::Projection(error.to_string()));
            }
            Err(error) => pages.failure = Some(PageFailure::Window(error.to_string())),
        }
        true
    }

    #[cfg(test)]
    pub(super) fn publish_test_library_snapshot(&mut self, loading: bool) {
        let mut index = LibraryIndex::build_with_changes(
            std::iter::once(self.local.clone())
                .chain(self.sources.values().map(|source| source.entries.clone())),
            &self.matches,
            &self.changes,
        );
        index.apply_downloads(&self.downloads);
        let generation = LibraryGeneration::new(
            index,
            &self.location.sources,
            self.location.group.as_ref(),
            &self.location.query,
            self.location.downloaded,
            self.location.sort,
        )
        .unwrap();
        self.library_pages.as_mut().unwrap().build = None;
        let position = self.scroll();
        let request = PageRequest {
            generation: Arc::new(generation),
            range: 0..FIRST_WINDOW,
            current: None,
            fallback: self.absolute_index(position.offset),
            position: Some(position),
            ready: self.layout_ready(),
            loading,
        };
        let page = request.load(Vec::new()).unwrap();
        self.apply_library_page(&request, page, loading);
    }
}

impl MainView {
    pub(in crate::ui) fn smart_freeze_snapshot(&self) -> Option<&Arc<LibraryGeneration>> {
        self.smart_playlist()?;
        let library = &self.music.collections;
        let pages = library.library_pages.as_ref()?;
        if self.music_request_pending()
            || library.projection_loading()
            || library.collection_error().is_some()
        {
            return None;
        }
        pages.current.as_ref().filter(|generation| {
            generation.total > 0
                && generation
                    .compiled_smart()
                    .is_some_and(|compiled| compiled.is_fresh())
        })
    }

    pub(in crate::ui) fn library_action_token(&self) -> Option<Arc<()>> {
        self.music.collections.library_action_token()
    }

    pub(in crate::ui) fn accepts_library_action(&self, rendered: Option<&Arc<()>>) -> bool {
        self.music.collections.accepts_library_action(rendered)
    }

    pub(super) fn play_library_row(
        &mut self,
        rank: usize,
        origin: Option<Point<Pixels>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pages) = self.music.collections.library_pages.as_mut() else {
            return;
        };
        let Some(generation) = pages.current.clone() else {
            return;
        };
        if pages
            .group_playback
            .as_ref()
            .is_some_and(|pending| !matches!(pending.action, PlaybackAction::Append))
        {
            pages.group_playback = None;
        }
        let revision = self.player.read(cx).queue_playback_revision();
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let check = token.clone();
            let result = crate::runtime::database()
                .spawn(move || generation.track_queue(Some(rank), &check))
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                let library = &mut view.music.collections;
                let Some(pages) = library.library_pages.as_mut() else {
                    return;
                };
                if !pages
                    .row_playback
                    .as_ref()
                    .is_some_and(|job| job.is(&token))
                {
                    return;
                }
                pages.row_playback = None;
                if view.player.read(cx).queue_playback_revision() != revision {
                    return;
                }
                match result {
                    Ok(Some((entries, index))) => {
                        view.ensure_playlist_favorites(&entries[index].playlist, cx);
                        view.play_from_fluid_row(origin, window, cx, move |view, _, cx| {
                            view.player.update(cx, |bar, cx| {
                                bar.command(cx, |playback| playback.play(entries, index));
                            });
                            view.music.collections.mark_library_queue(
                                view.player.read(cx).queue_replacement_revision(),
                            );
                        });
                    }
                    Ok(None) => {}
                    Err(error) => {
                        library.error = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
        });
        pages.row_playback = Some(Job {
            cancelled,
            _task: task,
        });
    }

    pub(super) fn play_local_group(&mut self, action: PlaybackAction, cx: &mut Context<Self>) {
        let library = &mut self.music.collections;
        let Some(generation) = library.local_group_projection().cloned() else {
            return;
        };
        let Some(pages) = library.library_pages.as_mut() else {
            return;
        };
        if !matches!(action, PlaybackAction::Append) {
            pages.row_playback = None;
        }
        let playback_revision = self.player.read(cx).queue_playback_revision();
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            let result = crate::runtime::database()
                .spawn(move || generation.local_group_tracks(&check))
                .await;
            let _ = view.update(cx, |view, cx| {
                let revision = view.player.read(cx).queue_playback_revision();
                let library = &mut view.music.collections;
                let Some(action) = library
                    .library_pages
                    .as_mut()
                    .and_then(|pages| pages.finish_group_playback(&token, revision))
                else {
                    return;
                };
                let tracks = match result {
                    Ok(tracks) => tracks,
                    Err(error) => {
                        library.error = Some(error.to_string());
                        cx.notify();
                        return;
                    }
                };
                if matches!(action, PlaybackAction::Play)
                    && let Some((_, first)) = tracks.first()
                    && view.play_local_album_track(first, cx)
                {
                    return;
                }
                view.play_music_tracks(
                    tracks.iter().map(|(key, track)| (key.clone(), track)),
                    action,
                    cx,
                );
            });
        });
        pages.group_playback = Some(GroupPlayback {
            job: Job {
                cancelled,
                _task: task,
            },
            action,
            playback_revision,
        });
    }

    pub(super) fn play_library_all(&mut self, action: PlaybackAction, cx: &mut Context<Self>) {
        let library = &mut self.music.collections;
        let Some(generation) = library
            .library_pages
            .as_ref()
            .and_then(|pages| pages.current.clone())
        else {
            return;
        };
        let Some(pages) = library.library_pages.as_mut() else {
            return;
        };
        pages.row_playback = None;
        let revision = self.player.read(cx).queue_playback_revision();
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            let expected = generation.clone();
            let result = crate::runtime::database()
                .spawn(move || generation.track_queue(None, &check))
                .await;
            let _ = view.update(cx, |view, cx| {
                let playback_revision = view.player.read(cx).queue_playback_revision();
                let library = &mut view.music.collections;
                let current = library.library_pages.as_ref().is_some_and(|pages| {
                    pages
                        .current
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &expected))
                });
                if !current {
                    return;
                }
                let Some(action) = library
                    .library_pages
                    .as_mut()
                    .and_then(|pages| pages.finish_group_playback(&token, playback_revision))
                else {
                    return;
                };
                let (entries, index) = match result {
                    Ok(Some(found)) => found,
                    Ok(None) => return,
                    Err(error) => {
                        library.error = Some(error.to_string());
                        cx.notify();
                        return;
                    }
                };
                view.ensure_playlist_favorites(&entries[index].playlist, cx);
                let before = view.player.read(cx).queue_replacement_revision();
                view.player.update(cx, |bar, cx| {
                    bar.command(cx, |playback| match action {
                        PlaybackAction::Shuffle => playback.play_shuffled(entries),
                        _ => playback.play(entries, index),
                    })
                });
                let replaced = view.player.read(cx).queue_replacement_revision();
                if replaced != before {
                    view.music.collections.mark_library_queue(replaced);
                }
            });
        });
        pages.group_playback = Some(GroupPlayback {
            job: Job {
                cancelled,
                _task: task,
            },
            action,
            playback_revision: revision,
        });
    }

    pub(super) fn rebuild_active_library(&mut self, cx: &mut Context<Self>) {
        self.schedule_library_projection(false, cx);
    }

    pub(super) fn rerank_active_library(&mut self, cx: &mut Context<Self>) {
        self.schedule_library_projection(true, cx);
    }

    fn schedule_library_projection(&mut self, view_only: bool, cx: &mut Context<Self>) {
        let rules = self.smart_playlist().map(|playlist| playlist.rules.clone());
        let track_filters = if self.is_tracks_table() {
            self.music.collections.location.track_filters
        } else {
            Default::default()
        };
        let library = &mut self.music.collections;
        let Some(pages) = library.library_pages.as_mut() else {
            return;
        };
        pages.candidate = None;
        pages.cancel_read();
        pages.group_playback = None;
        if !view_only
            || rules.is_none()
            || pages
                .compiled_smart
                .as_ref()
                .is_some_and(|compiled| !compiled.is_fresh())
        {
            pages.compiled_smart = None;
        }
        if !view_only {
            pages.encodings = Default::default();
        }
        let cached_encodings = pages.encodings.clone();
        let compiled = pages.compiled_smart.clone();
        let inputs = compiled.is_none().then(|| {
            let batches = std::iter::once(library.local.clone())
                .chain(
                    library
                        .sources
                        .values()
                        .map(|source| source.entries.clone()),
                )
                .collect::<Vec<_>>();
            (batches, library.matches.clone(), library.changes.clone())
        });
        let downloads = rules.is_none().then(|| library.downloads.clone());
        let location = library.location.clone();
        let selection = self.workspace.routes.selection().0;
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            if track_filters.quality.is_some() && cached_encodings.get().is_none() {
                let batches = inputs
                    .as_ref()
                    .map(|(batches, _, _)| batches.clone())
                    .unwrap_or_default();
                let cancelled = check.clone();
                let encodings = crate::runtime::disk()
                    .spawn(move || {
                        crate::music::library::inspect_track_encodings(&batches, &cancelled)
                    })
                    .await;
                if check.load(Ordering::Acquire) {
                    return;
                }
                let _ = cached_encodings.set(encodings);
            }
            let result = crate::runtime::database()
                .spawn(move || {
                    if check.load(Ordering::Acquire) {
                        return None;
                    }
                    if let Some(compiled) = compiled {
                        return Some(compiled.rank(&location.query, location.sort));
                    }
                    let (batches, matches, changes) = inputs?;
                    if let Some(rules) = rules {
                        return Some(crate::storage::Store::open_default().and_then(|store| {
                            SmartProjection::compile(&store, batches, &matches, &changes, &rules)?
                                .rank(&location.query, location.sort)
                        }));
                    }
                    let mut index = LibraryIndex::build_with_changes(batches, &matches, &changes);
                    if let Some(downloads) = downloads {
                        index.apply_downloads(&downloads);
                    }
                    index.filter_tracks(track_filters, cached_encodings.get(), &location.sources);
                    if check.load(Ordering::Acquire) {
                        return None;
                    }
                    Some(LibraryGeneration::new(
                        index,
                        &location.sources,
                        location.group.as_ref(),
                        &location.query,
                        location.downloaded,
                        location.sort,
                    ))
                })
                .await;
            let Some(result) = result else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                if view.workspace.routes.selection().0 != selection {
                    return;
                }
                let library = &mut view.music.collections;
                let Some(pages) = library.library_pages.as_mut() else {
                    return;
                };
                if pages.finish_build(&token, result) {
                    view.request_library_window(cx);
                    cx.notify();
                }
            });
        });
        pages.build = Some(Job {
            cancelled,
            _task: task,
        });
    }

    pub(in crate::ui) fn request_library_window(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_collection_tab() else {
            return;
        };
        let loading = self.music_request_pending();
        let display_ready = tab
            .collection_kind()
            .is_none_or(|kind| self.music.collection_views.layout_ready(kind));
        let current = self.library_current_key(cx);
        let library = &mut self.music.collections;
        let visible = library.visible_window();
        let position = library.scroll();
        let fallback = library.absolute_index(position.offset);
        let ready = library.layout_ready() || display_ready;
        let Some(pages) = library.library_pages.as_mut() else {
            return;
        };
        let replace = pages.candidate.is_some();
        let Some(generation) = pages.candidate.as_ref().or(pages.current.as_ref()).cloned() else {
            return;
        };
        let range = visible.start..visible.end.max(visible.start.saturating_add(FIRST_WINDOW));
        let request = PageRequest {
            range: if replace {
                range
            } else {
                chunk_window(&range, generation.total)
            },
            generation,
            current,
            position: replace.then_some(position),
            fallback: if replace { fallback } else { 0 },
            ready,
            loading,
        };
        let Some(missing) = pages.prepare_read(&request) else {
            return;
        };
        let request = Arc::new(request);
        let selection = self.workspace.routes.selection().0;
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let load = request.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            let result = crate::runtime::database()
                .spawn(move || {
                    if check.load(Ordering::Acquire) {
                        None
                    } else {
                        Some(load.load(missing))
                    }
                })
                .await;
            let Some(result) = result else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                if view.workspace.routes.selection().0 != selection {
                    return;
                }
                let loading = view.music_request_pending();
                let actions = view.library_action_token();
                if view
                    .music
                    .collections
                    .finish_library_read(&token, result, loading)
                {
                    if !view.accepts_library_action(actions.as_ref()) {
                        view.refresh_library_track_menu(cx);
                        if view.smart_playlist().is_some() {
                            let expiry = view
                                .music
                                .collections
                                .library_pages
                                .as_ref()
                                .and_then(|pages| pages.current.as_ref())
                                .and_then(|generation| generation.next_smart_refresh_at());
                            view.schedule_smart_expiry(expiry, cx);
                        }
                    }
                    cx.notify();
                }
            });
        });
        pages.request = Some(request);
        pages.read = Some(Job {
            cancelled,
            _task: task,
        });
    }
}
