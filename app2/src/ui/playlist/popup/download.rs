use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::Task;

use super::*;

pub(super) struct DownloadCheck {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
    pub(super) ready: bool,
}

impl Drop for DownloadCheck {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl MainView {
    pub(super) fn check_track_download(
        &self,
        entry: &QueueEntry,
        cx: &mut Context<Self>,
    ) -> Option<DownloadCheck> {
        let Some(Media::Provider { provider, .. }) = &entry.track.media else {
            return None;
        };
        if provider.is_profile_scoped() {
            return None;
        }
        let track = entry.track.clone();
        let has_open = !track.title.trim().is_empty() || !track.artist.trim().is_empty();
        let preference = self.original_quality_preference();
        let cancelled = Arc::new(AtomicBool::new(false));
        let pending = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let work = pending.clone();
            let ready = crate::runtime::disk()
                .spawn(move || {
                    let closed =
                        crate::storage::Store::profile_directory()
                            .ok()
                            .is_some_and(|profile| {
                                crate::acquisition::plan_collection_offline(
                                    &profile,
                                    &[track],
                                    preference,
                                    &work,
                                )
                                .is_ok_and(|plan| plan.ready != 0)
                            });
                    closed || has_open
                })
                .await;
            if !ready {
                return;
            }
            let _ = view.update(cx, |view, cx| {
                if !view.playlist.menu.as_ref().is_some_and(|menu| {
                    view.current_track_menu(menu, cx)
                        && menu
                            .download
                            .as_ref()
                            .is_some_and(|check| Arc::ptr_eq(&pending, &check.cancelled))
                }) {
                    return;
                }
                if let Some(check) = view
                    .playlist
                    .menu
                    .as_mut()
                    .and_then(|menu| menu.download.as_mut())
                {
                    check.ready = true;
                }
                view.keep_menu_selection_after_insert(|command| {
                    matches!(command, Command::DownloadTrack)
                });
                cx.notify();
            });
        });
        Some(DownloadCheck {
            cancelled,
            _task: task,
            ready: false,
        })
    }
}
