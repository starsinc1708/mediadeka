use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Context, Task};

use crate::{
    music::library::{EntryKey, LibraryIndex, LibraryRow, PlaylistGeneration, Scope},
    storage::{CollectionKind, StoreError},
    ui::{
        MainView,
        workspace::{LibraryScroll, LibraryTab},
    },
};

use super::Library;

#[cfg(test)]
mod tests;

const PAGE_MARGIN: usize = 64;
const FIRST_WINDOW: usize = 24;
const CHUNK_SIZE: usize = 128;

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

#[derive(Default)]
pub(super) struct PlaylistPages {
    current: Option<Arc<PlaylistGeneration>>,
    candidate: Option<Arc<PlaylistGeneration>>,
    actions: Arc<()>,
    build: Option<Job>,
    read: Option<Job>,
    request: Option<Arc<PageRequest>>,
    chunks: BTreeMap<usize, Vec<LibraryRow>>,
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

impl PlaylistPages {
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
        (!missing.is_empty()).then_some(missing)
    }

    fn finish_read(&mut self, token: &Arc<AtomicBool>) -> Option<Arc<PageRequest>> {
        self.read.as_ref().filter(|job| job.is(token))?;
        self.read = None;
        self.request.take()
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
    generation: Arc<PlaylistGeneration>,
    range: Range<usize>,
    position: Option<LibraryScroll>,
    fallback: usize,
    ready: bool,
    loading: bool,
}

impl PageRequest {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.generation, &other.generation)
            && self.range == other.range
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
        Ok(Page {
            range,
            chunks,
            anchor: anchor.cloned().zip(rank),
        })
    }
}

struct Page {
    range: Range<usize>,
    chunks: BTreeMap<usize, Vec<LibraryRow>>,
    anchor: Option<(EntryKey, usize)>,
}

impl Library {
    pub(super) fn playlist_actions(&self) -> Option<Arc<()>> {
        self.playlist_pages
            .as_ref()
            .map(|pages| pages.actions.clone())
    }

    pub(super) fn accepts_playlist_actions(&self, rendered: Option<&Arc<()>>) -> bool {
        rendered.is_none_or(|rendered| {
            self.playlist_pages
                .as_ref()
                .is_some_and(|pages| Arc::ptr_eq(&pages.actions, rendered))
        })
    }

    pub(super) fn revoke_playlist_projection(&mut self) -> bool {
        if self.playlist_pages.is_none() {
            return false;
        }
        let position = self.scroll();
        self.playlist_pages = Some(PlaylistPages::default());
        self.install_playlist_results(Default::default(), position, true);
        true
    }

    pub(super) fn row_source(&self) -> Option<&Scope> {
        if let Some(source) = self
            .playlist_pages
            .as_ref()
            .and_then(|pages| pages.current.as_ref())
        {
            return source.scope.as_ref();
        }
        self.location.source.as_ref()
    }

    pub(super) fn row_len(&self) -> usize {
        self.playlist_pages.as_ref().map_or_else(
            || self.results.visible.len(),
            |pages| pages.current.as_ref().map_or(0, |source| source.total),
        )
    }

    pub(super) fn row_at(&self, rank: usize) -> Option<&LibraryRow> {
        if let Some(pages) = self.playlist_pages.as_ref() {
            return pages.chunks.get(&chunk_start(rank))?.get(rank % CHUNK_SIZE);
        }
        self.index.rows.get(*self.results.visible.get(rank)?)
    }

    pub(super) fn row_rank(&self, key: &EntryKey) -> Option<usize> {
        let contains = |row: &LibraryRow| row.entries().any(|entry| &entry.key == key);
        if let Some(pages) = self.playlist_pages.as_ref() {
            return pages
                .restored_anchor
                .as_ref()
                .filter(|(candidate, _)| candidate == key)
                .map(|(_, rank)| *rank)
                .or_else(|| {
                    pages.chunks.iter().find_map(|(&start, rows)| {
                        rows.iter().position(contains).map(|row| row + start)
                    })
                });
        }
        self.results
            .visible
            .iter()
            .position(|&index| contains(&self.index.rows[index]))
    }

    pub(super) fn playlist_loading(&self) -> bool {
        self.playlist_pages
            .as_ref()
            .is_some_and(|pages| pages.build.is_some() || pages.candidate.is_some())
    }

    pub(super) fn playlist_position_waiting(&self) -> bool {
        self.playlist_loading()
            || self.playlist_pages.as_ref().is_some_and(|pages| {
                pages.current.is_none() && matches!(pages.failure, Some(PageFailure::Projection(_)))
            })
    }

    pub(super) fn collection_error(&self) -> Option<&String> {
        self.error.as_ref().or_else(|| {
            self.playlist_pages
                .as_ref()?
                .failure
                .as_ref()
                .map(PageFailure::message)
        })
    }

    pub(super) fn retry_playlist_window(&mut self) -> bool {
        self.playlist_pages
            .as_mut()
            .and_then(|pages| pages.failure.take())
            .is_some_and(|failure| matches!(failure, PageFailure::Projection(_)))
    }

    fn apply_playlist_page(&mut self, request: &PageRequest, page: Page, loading: bool) {
        let Some(pages) = self.playlist_pages.as_mut() else {
            return;
        };
        if request.position.is_some() {
            pages.chunks.clear();
            pages.failure = None;
        } else {
            pages.chunks.retain(|start, _| page.range.contains(start));
        }
        pages.chunks.extend(page.chunks);
        if let Some(position) = request.position.as_ref() {
            pages.candidate = None;
            pages.current = Some(request.generation.clone());
            pages.restored_anchor = page.anchor;
            self.install_playlist_results(
                request.generation.results.clone(),
                position.clone(),
                loading,
            );
        }
    }

    fn finish_playlist_read(
        &mut self,
        token: &Arc<AtomicBool>,
        result: Result<Page, StoreError>,
        loading: bool,
    ) -> bool {
        let Some(pages) = self.playlist_pages.as_mut() else {
            return false;
        };
        let Some(request) = pages.finish_read(token) else {
            return false;
        };
        match result {
            Ok(page) => self.apply_playlist_page(&request, page, loading),
            Err(error) if request.position.is_some() => {
                pages.candidate = None;
                pages.failure = Some(PageFailure::Projection(error.to_string()));
            }
            Err(error) => pages.failure = Some(PageFailure::Window(error.to_string())),
        }
        true
    }

    #[cfg(test)]
    pub(super) fn publish_test_playlist_snapshot(&mut self, loading: bool) {
        let mut index = LibraryIndex::build_with_changes(
            std::iter::once(self.local.clone())
                .chain(self.sources.values().map(|source| source.entries.clone())),
            &self.matches,
            &self.changes,
        );
        index.apply_downloads(&self.downloads);
        let generation = PlaylistGeneration::new(
            index,
            self.location.source.as_ref(),
            &self.location.query,
            self.location.downloaded,
            self.location.sort,
        )
        .unwrap();
        self.playlist_pages.as_mut().unwrap().build = None;
        let position = self.scroll();
        let request = PageRequest {
            generation: Arc::new(generation),
            range: 0..FIRST_WINDOW,
            fallback: self.absolute_index(position.offset),
            position: Some(position),
            ready: self.layout_ready(),
            loading,
        };
        let page = request.load(Vec::new()).unwrap();
        self.apply_playlist_page(&request, page, loading);
    }
}

impl MainView {
    pub(super) fn rebuild_active_library(&mut self, cx: &mut Context<Self>) {
        let loading = self.music_request_pending();
        let library = &mut self.music.collections;
        let Some(pages) = library.playlist_pages.as_mut() else {
            library.rebuild(loading);
            return;
        };
        pages.candidate = None;
        pages.cancel_read();
        let batches: Vec<_> = std::iter::once(library.local.clone())
            .chain(
                library
                    .sources
                    .values()
                    .map(|source| source.entries.clone()),
            )
            .collect();
        let matches = library.matches.clone();
        let changes = library.changes.clone();
        let downloads = library.downloads.clone();
        let location = library.location.clone();
        let selection = self.workspace.routes.selection().0;
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = token.clone();
            let result = crate::runtime::database()
                .spawn(move || {
                    if check.load(Ordering::Acquire) {
                        return None;
                    }
                    let mut index = LibraryIndex::build_with_changes(batches, &matches, &changes);
                    index.apply_downloads(&downloads);
                    if check.load(Ordering::Acquire) {
                        return None;
                    }
                    Some(PlaylistGeneration::new(
                        index,
                        location.source.as_ref(),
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
                let Some(pages) = library
                    .playlist_pages
                    .as_mut()
                    .filter(|pages| pages.build.as_ref().is_some_and(|job| job.is(&token)))
                else {
                    return;
                };
                pages.build = None;
                match result {
                    Ok(generation) => pages.candidate = Some(Arc::new(generation)),
                    Err(error) => pages.failure = Some(PageFailure::Projection(error.to_string())),
                }
                view.request_playlist_window(cx);
                cx.notify();
            });
        });
        pages.build = Some(Job {
            cancelled,
            _task: task,
        });
    }

    pub(in crate::ui) fn request_playlist_window(&mut self, cx: &mut Context<Self>) {
        if self.music_page().library_tab() != Some(LibraryTab::Playlists) {
            return;
        }
        let loading = self.music_request_pending();
        let display_ready = self
            .music
            .collection_views
            .layout_ready(CollectionKind::Playlists);
        let library = &mut self.music.collections;
        let visible = library.visible_window();
        let position = library.scroll();
        let fallback = library.absolute_index(position.offset);
        let ready = library.layout_ready() || display_ready;
        let Some(pages) = library.playlist_pages.as_mut() else {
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
                if view
                    .music
                    .collections
                    .finish_playlist_read(&token, result, loading)
                {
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
