use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{Context, Task};

use super::MainView;
use crate::{
    music::library::native_watch::{self, QualityProfile, WatchEntry, WatchKind, WatchRelease},
    runtime::{self, Priority},
    storage::{Store, StoreError},
};

mod controls;
mod releases;
#[cfg(all(test, debug_assertions))]
mod tests;

#[derive(Default)]
pub(super) struct NativeLibrary {
    snapshot: Option<Snapshot>,
    store: Option<Store>,
    read: Option<Task<()>>,
    dirty: bool,
    write: Option<Task<()>>,
    timer: Option<Task<()>>,
    job: Option<Task<()>>,
    stop: Arc<AtomicBool>,
    playback: Option<Task<()>>,
    error: Option<String>,
    filter: Option<native_watch::Availability>,
    expanded: bool,
    targets_open: bool,
    targets_offset: usize,
    follow_focus: Option<gpui::FocusHandle>,
    offset: usize,
}

struct Snapshot {
    watches: Vec<WatchEntry>,
    releases: Vec<WatchRelease>,
    interval: u32,
    edition: Option<WatchRelease>,
    quality: QualityProfile,
}

impl Snapshot {
    fn read(store: &Store, edition: Option<&str>) -> Result<Self, StoreError> {
        let releases = store.native_watch_releases()?;
        let edition = edition
            .filter(|id| {
                !releases
                    .iter()
                    .any(|r| r.kind == WatchKind::Edition && r.mbid == *id)
            })
            .map(|id| store.native_edition_availability(id))
            .transpose()?
            .flatten();
        Ok(Self {
            watches: store.native_watches()?,
            releases,
            edition,
            interval: store.native_watch_interval_hours()?,
            quality: store.native_watch_quality_profile()?,
        })
    }
}

impl Drop for NativeLibrary {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl NativeLibrary {
    pub(super) fn writing(&self) -> bool {
        self.write.is_some()
    }

    pub(super) fn shutdown(&mut self) {
        self.timer.take();
        self.stop.store(true, Ordering::Release);
        self.job.take();
        self.playback.take();
    }
}

impl MainView {
    pub(in crate::ui) fn start_native_library(&mut self, store: Store, cx: &mut Context<Self>) {
        if self.native_library.store.is_some() {
            return;
        }
        self.native_library.follow_focus = Some(cx.focus_handle().tab_index(34).tab_stop(true));
        self.native_library.store = Some(store);
        self.reload_native_library(cx);
        self.tick_native_watch(cx);
        self.native_library.timer = Some(cx.spawn(async |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                if view
                    .update(cx, |view, cx| view.tick_native_watch(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn tick_native_watch(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.native_library;
        if state.job.is_some() || state.stop.load(Ordering::Acquire) {
            return;
        }
        let Some(store) = state.store.clone() else {
            return;
        };
        let stop = state.stop.clone();
        state.job = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn_with(Priority::Background, move || {
                    native_watch::run_due(&store, &stop)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.native_library.job = None;
                match result {
                    Ok(true) => view.reload_native_library(cx),
                    Ok(false) => {}
                    Err(error) => {
                        view.native_library.error = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(in crate::ui) fn reload_native_library(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.native_library;
        let Some(store) = state.store.clone() else {
            return;
        };
        if state.read.is_some() {
            state.dirty = true;
            return;
        }
        let edition = match self.workspace.routes.current() {
            super::workspace::Route::PublicMusic { link }
                if WatchKind::from_link(link) == Some(WatchKind::Edition) =>
            {
                Some(link.id.clone())
            }
            _ => None,
        };
        state.read = Some(cx.spawn(async move |view, cx| {
            let result = runtime::database()
                .spawn(move || Snapshot::read(&store, edition.as_deref()))
                .await;
            let _ = view.update(cx, |view, cx| {
                let state = &mut view.native_library;
                state.read = None;
                if std::mem::take(&mut state.dirty) {
                    view.reload_native_library(cx);
                    return;
                }
                match result {
                    Ok(snapshot) => state.snapshot = Some(snapshot),
                    Err(error) => state.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn change_native_library(
        &mut self,
        change: impl FnOnce(&Store) -> Result<(), StoreError> + Send + 'static,
        wake: bool,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.native_library;
        let Some(store) = state.store.clone() else {
            return;
        };
        if state.write.is_some() || self.shutdown_window.is_some() {
            return;
        }
        state.error = None;
        state.write = Some(cx.spawn(async move |view, cx| {
            let result = runtime::database().spawn(move || change(&store)).await;
            let _ = view.update(cx, |view, cx| {
                view.native_library.write = None;
                match result {
                    Ok(()) => {
                        view.reload_native_library(cx);
                        if wake {
                            view.tick_native_watch(cx);
                        }
                    }
                    Err(error) => view.native_library.error = Some(error.to_string()),
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}
