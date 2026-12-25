use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{SyncSender, sync_channel},
};

use gpui::{Context, Task};

use crate::{playlist::library::folders, storage::Store, ui::workspace::Page};

use super::MainView;

pub(super) struct FolderWatch {
    reload: SyncSender<()>,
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
        let (reload, requests) = sync_channel(1);
        let (updates, receiver) = async_channel::bounded(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        if let Err(error) = folders::watch(store, requests, updates, cancelled.clone()) {
            eprintln!("Не удалось запустить монитор музыкальных папок Mediadeka: {error}");
            return;
        }
        let task = cx.spawn(async move |view, cx| {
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

    pub(in crate::ui) fn reload_local_folder_watch(&self) {
        if let Some(watch) = &self.playlist.folder_watch {
            let _ = watch.reload.try_send(());
        }
    }

    pub(in crate::ui) fn local_folders_updated(&mut self, changed: &[i64], cx: &mut Context<Self>) {
        self.refresh_folder_playlists(changed, cx);
        self.refresh_track_file(true, cx);
        self.refresh_local_folder_library(cx);
        self.reload_native_library(cx);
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
