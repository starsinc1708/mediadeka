#[path = "archive.rs"]
mod archive;
#[path = "public_index_view.rs"]
mod public_index_view;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Div, SharedString, Task, prelude::*};

use crate::{
    acquisition::{ArchiveTorrentHit, OpenDownload, OpenReleaseHit, PublicIndexHit},
    ui::{
        MainView, components::content_state::refresh_indicator, components::glass_control::Material,
    },
};

use super::{PAGE, presentation, view::action};

use public_index_view::PublicSource;

pub(super) enum State<T> {
    Pending,
    Cancelled,
    Failed,
    Ready(Vec<T>),
}

pub(super) struct Search<T> {
    pub(super) generation: u64,
    pub(super) task: Option<Task<()>>,
    pub(super) stop: Option<Arc<AtomicBool>>,
    pub(super) state: Option<State<T>>,
    pub(super) page: usize,
}

impl<T> Default for Search<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            task: None,
            stop: None,
            state: None,
            page: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct OpenQueue {
    pub(super) recovery: Option<Task<()>>,
    pub(super) recovery_failed: bool,
    pub(super) generation: u64,
    pub(super) task: Option<Task<()>>,
    pub(super) command: Option<Task<()>>,
    pub(super) command_failed: bool,
    pub(super) failed: bool,
    pub(super) updated_ms: Option<i64>,
    pub(super) items: Vec<OpenDownload>,
}

impl OpenQueue {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.task = None;
    }

    pub(super) fn apply(&mut self, result: Result<Vec<OpenDownload>, String>, now: i64) -> bool {
        self.failed = result.is_err();
        let Ok(items) = result else {
            return false;
        };
        let imported = items.iter().any(|item| {
            item.imported
                && !self.items.iter().any(|old| {
                    old.id == item.id && old.imported && old.attempt_id == item.attempt_id
                })
        });
        self.updated_ms = Some(now);
        self.items = items;
        imported
    }
}

#[derive(Default)]
pub(super) struct DiscoveryUi {
    archive: Search<ArchiveTorrentHit>,
    public: Search<PublicIndexHit>,
    open: Search<OpenReleaseHit>,
    pub(super) downloads: OpenQueue,
    open_message: Option<String>,
    source: Option<PublicSource>,
}

impl DiscoveryUi {
    pub(super) fn reset(&mut self) {
        self.archive.reset();
        self.public.reset();
        self.open.reset();
        self.downloads.reset();
        self.open_message = None;
        self.source = None;
    }
}

impl<T> Search<T> {
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.task = None;
        self.state = None;
        self.page = 0;
    }

    pub(super) fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        self.reset();
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        self.state = Some(State::Pending);
        (self.generation, stop)
    }

    fn finish(&mut self, generation: u64, result: Result<Vec<T>, String>) -> bool {
        if self.generation != generation {
            return false;
        }
        self.task = None;
        self.stop = None;
        self.state = Some(match result {
            Ok(hits) => State::Ready(hits),
            Err(_) => State::Failed,
        });
        true
    }

    fn cancel(&mut self) -> bool {
        if self.task.is_none() {
            return false;
        }
        self.reset();
        self.state = Some(State::Cancelled);
        true
    }

    fn change_page(&mut self, next: bool) -> bool {
        let Some(State::Ready(hits)) = self.state.as_ref() else {
            return false;
        };
        let pages = hits.len().div_ceil(PAGE);
        self.page = if next {
            (self.page + 1).min(pages.saturating_sub(1))
        } else {
            self.page.saturating_sub(1)
        };
        true
    }
}

impl<T> Drop for Search<T> {
    fn drop(&mut self) {
        self.reset();
    }
}

impl MainView {
    pub(super) fn acquisition_discovery(&self, interactive: bool, cx: &Context<Self>) -> Div {
        presentation::stack()
            .child(self.acquisition_public_indexes(interactive, cx))
            .child(self.acquisition_archive(interactive, cx))
    }
}

fn pending_status(id: &'static str, label: impl Into<SharedString>, cx: &Context<MainView>) -> Div {
    let label = label.into();
    presentation::actions()
        .child(refresh_indicator(id, label.clone(), cx))
        .child(presentation::note(label, cx))
}

fn pager(
    prefix: &'static str,
    order: isize,
    glass: Material,
    page: usize,
    pages: usize,
    interactive: bool,
    mut button: impl FnMut(bool, guise::Button) -> guise::Button,
) -> Div {
    presentation::actions().children([false, true].map(|next| {
        let enabled = if next { page + 1 < pages } else { page > 0 };
        button(
            next,
            action(
                glass,
                format!("{prefix}-page-{next}"),
                if next {
                    crate::tr!("acq.next")
                } else {
                    crate::tr!("acq.prev")
                },
                order + isize::from(next),
                interactive && enabled,
            ),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::{Ordering, PAGE, Search, State};

    #[test]
    fn unavailable_open_queue_preserves_the_snapshot_time_until_recovery() {
        let mut queue = super::OpenQueue::default();
        assert!(!queue.apply(Err("offline".into()), 1));
        assert!(queue.failed);
        assert_eq!(queue.updated_ms, None);
        let job = super::OpenDownload {
            id: "job".into(),
            name: "ILLIT".into(),
            state: "downloading".into(),
            progress: 10.,
            downloaded_bytes: 10,
            total_bytes: 100,
            attempt_id: 1,
            manifest_revision: 1,
            revision: 1,
            ..Default::default()
        };
        assert!(!queue.apply(Ok(vec![job.clone()]), 2));
        queue.reset();
        assert!(!queue.apply(Err("offline".into()), 3));
        assert!(queue.failed);
        assert_eq!(queue.updated_ms, Some(2));
        assert_eq!(queue.items.as_slice(), std::slice::from_ref(&job));
        let imported = super::OpenDownload {
            state: "finished".into(),
            imported: true,
            revision: 2,
            ..job
        };
        assert!(queue.apply(Ok(vec![imported.clone()]), 4));
        assert!(!queue.failed);
        assert_eq!(queue.updated_ms, Some(4));
        assert!(!queue.apply(Ok(vec![imported]), 5));
    }

    #[test]
    fn resetting_discards_in_flight_discovery_results() {
        let mut search = Search::<u8>::default();
        let (old_generation, stop) = search.begin();
        assert!(!stop.load(Ordering::Acquire));
        let (generation, _) = search.begin();
        assert!(stop.load(Ordering::Acquire));
        assert!(!search.finish(old_generation, Ok(vec![1])));
        assert!(matches!(search.state, Some(State::Pending)));
        assert!(search.finish(generation, Ok(vec![2])));
        assert!(
            matches!(search.state.as_ref(), Some(State::Ready(hits)) if hits.as_slice() == [2])
        );
    }

    #[test]
    fn discovery_paging_is_bounded_and_resets_to_first_page() {
        let mut search = Search::<u8>::default();
        let (generation, _) = search.begin();
        assert!(!search.change_page(true));
        assert!(search.finish(generation, Ok(vec![0; PAGE + 1])));
        assert!(search.change_page(true));
        assert!(search.change_page(true));
        assert_eq!(search.page, 1);
        assert!(search.change_page(false));
        assert!(search.change_page(false));
        assert_eq!(search.page, 0);
        let (generation, _) = search.begin();
        assert!(search.finish(generation, Err("fixture error".into())));
        assert!(matches!(search.state, Some(State::Failed)));
    }
}
