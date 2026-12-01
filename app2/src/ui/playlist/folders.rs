use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Task};

use crate::{
    playlist::library::folders::{FolderMonitor, WATCH_INTERVAL},
    storage::Store,
    ui::workspace::Page,
};

use super::MainView;

pub(super) struct FolderWatch {
    reload: async_channel::Sender<()>,
    cancelled: Arc<AtomicBool>,
    pending_playlist_refresh: bool,
    _task: Task<()>,
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl MainView {
    pub(in crate::ui) fn start_local_folder_watch(&mut self, store: Store, cx: &mut Context<Self>) {
        let (reload, requests) = async_channel::bounded(1);
        let (updates, receiver) = async_channel::bounded(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let executor = cx.background_executor().clone();
        let timer = executor.clone();
        let worker = executor.spawn(async move {
            let mut monitor = FolderMonitor::new(store);
            let mut reload = true;
            while !worker_cancelled.load(Ordering::Relaxed) {
                reload |= requests.try_recv().is_ok();
                if reload {
                    reload = monitor.reload().is_err();
                }
                let changed = monitor.poll(&worker_cancelled);
                if !changed.is_empty() && updates.send(changed).await.is_err() {
                    break;
                }
                if !reload && monitor.is_empty() {
                    if requests.recv().await.is_err() {
                        break;
                    }
                    reload = true;
                } else {
                    timer.timer(WATCH_INTERVAL).await;
                }
            }
        });
        let task = cx.spawn(async move |view, cx| {
            let _worker = worker;
            while let Ok(changed) = receiver.recv().await {
                if view
                    .update(cx, |view, cx| view.local_folders_updated(&changed, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.playlist.folder_watch = Some(FolderWatch {
            reload,
            cancelled,
            pending_playlist_refresh: false,
            _task: task,
        });
    }

    pub(super) fn reload_local_folder_watch(&self) {
        if let Some(watch) = &self.playlist.folder_watch {
            let _ = watch.reload.try_send(());
        }
    }

    fn local_folders_updated(&mut self, changed: &[i64], cx: &mut Context<Self>) {
        self.refresh_folder_playlists(changed, cx);
        self.refresh_local_folder_library(cx);
        if self.music_page() == Page::Playlists {
            if let Some(watch) = &mut self.playlist.folder_watch {
                watch.pending_playlist_refresh = true;
            }
            self.refresh_folder_playlist_list(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_folder_playlist_list(&mut self, cx: &mut Context<Self>) {
        if !self.playlist.local_busy
            && let Some(watch) = &mut self.playlist.folder_watch
            && std::mem::take(&mut watch.pending_playlist_refresh)
            && self.music_page() == Page::Playlists
        {
            self.refresh_local_playlists(cx);
        }
    }
}
