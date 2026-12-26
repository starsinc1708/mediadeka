#[path = "listen/selection.rs"]
mod selection;

#[cfg(test)]
use crate::acquisition;
#[cfg(test)]
use std::time::{Duration, Instant};

use gpui::{Context, Window};

use crate::{
    playback::{PlayIntent, Status},
    runtime,
    ui::MainView,
};

use super::{OriginalRequest, Tone};
use selection::{Problem, Selection};

#[cfg(test)]
fn loopback_fixture() -> bool {
    std::env::var("MEDIADEKA_Q1_URL").is_ok_and(|base| {
        base.strip_prefix("http://127.0.0.1:")
            .and_then(|port| port.parse::<u16>().ok())
            .is_some_and(|port| port != 0)
    })
}

impl MainView {
    fn acquisition_notice(&mut self, message: String, tone: Tone, cx: &mut Context<Self>) {
        self.acquisition.notice = Some((message.clone(), tone));
        self.player
            .update(cx, |bar, cx| bar.show_notice(message, cx));
        cx.notify();
    }

    fn begin_public_action(&mut self, cx: &mut Context<Self>) -> u64 {
        self.acquisition.notice_epoch = self.acquisition.notice_epoch.wrapping_add(1);
        self.acquisition_notice(
            crate::tr!("acq.public-search-started").into(),
            Tone::Neutral,
            cx,
        );
        self.acquisition.notice_epoch
    }

    pub(super) fn show_registered_originals(
        &mut self,
        request: OriginalRequest,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.acquisition;
        pane.notice_epoch = pane.notice_epoch.wrapping_add(1);
        pane.network.cancel();
        pane.network.state = None;
        pane.request = Some(request);
        pane.queue_jump = false;
        pane.jump = true;
        self.player.update(cx, |bar, cx| {
            bar.clear_localized_notice("acq.public-search-started", cx);
        });
        self.start_original_search(cx);
    }

    pub(in crate::ui) fn open_original_acquisition(
        &mut self,
        request: OriginalRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        if loopback_fixture() {
            return self.queue_fixture(request, cx);
        }
        self.open_registered_originals(request, window, cx);
    }

    fn open_registered_originals(
        &mut self,
        request: OriginalRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_section(crate::ui::settings::Section::Downloads, window, cx);
        if self.workspace.on_settings() && !self.is_settings_login() && !self.soloist.is_open() {
            self.acquisition.bulk.clear();
            self.show_registered_originals(request, cx);
        } else {
            self.acquisition_notice(
                crate::tr!("acq.music-search-failed").into(),
                Tone::Error,
                cx,
            );
        }
    }

    #[cfg(test)]
    fn queue_fixture(&mut self, request: OriginalRequest, cx: &mut Context<Self>) {
        let enqueued = Instant::now();
        let epoch = self.begin_public_action(cx);
        let query = request.query();
        let ids = request.ids.clone();
        cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || acquisition::queue_open_download(&query, &ids, enqueued))
                .await;
            let _ = view.update(cx, |view, cx| {
                if result.is_ok() && view.workspace.on_settings() {
                    view.refresh_open_downloads(cx);
                }
                if view.acquisition.notice_epoch != epoch {
                    return;
                }
                match result {
                    Ok(download) => view.acquisition_notice(
                        Self::open_download_message(&download),
                        if download.state == "failed" {
                            Tone::Error
                        } else {
                            Tone::Neutral
                        },
                        cx,
                    ),
                    Err(_) => view.acquisition_notice(
                        crate::tr!("acq.public-download-failed").into(),
                        Tone::Error,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn listen_original(
        &mut self,
        request: OriginalRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let window = window.window_handle();
        #[cfg(test)]
        let enqueued = Instant::now();
        let intent = self.player.update(cx, |bar, _| bar.begin_play_intent());
        let epoch = self.begin_public_action(cx);
        self.acquisition.listen_task = Some(cx.spawn(async move |view, cx| {
            let lookup = request.clone();
            let local = runtime::disk().spawn(move || lookup.local()).await;
            #[cfg(test)]
            if matches!(local, Ok(None)) && loopback_fixture() {
                if !view
                    .update(cx, |view, cx| view.waiting_for_listen(&intent, epoch, cx))
                    .unwrap_or(false)
                {
                    return;
                }
                let query = request.query();
                let ids = request.ids.clone();
                let queued = runtime::disk()
                    .spawn(move || acquisition::queue_open_download(&query, &ids, enqueued))
                    .await;
                let Ok(job) = queued else {
                    let _ = view.update(cx, |view, cx| {
                        view.finish_listen(&intent, epoch, &request, Err(Problem::Unavailable), cx)
                    });
                    return;
                };
                let _ = view.update(cx, |view, cx| {
                    if view.workspace.on_settings() {
                        view.refresh_open_downloads(cx);
                    }
                    if view.waiting_for_listen(&intent, epoch, cx)
                        && view.acquisition.notice_epoch == epoch
                    {
                        view.acquisition_notice(
                            if job.state == "paused" || job.state == "failed" {
                                Self::open_download_message(&job)
                            } else {
                                crate::tr!("acq.public-playback-waiting").into()
                            },
                            Tone::Neutral,
                            cx,
                        );
                    }
                });
                loop {
                    if !view
                        .update(cx, |view, cx| view.waiting_for_listen(&intent, epoch, cx))
                        .unwrap_or(false)
                    {
                        return;
                    }
                    let lookup = request.clone();
                    let job_id = job.id.clone();
                    let cancelled = intent.cancelled.clone();
                    let selection = runtime::disk()
                        .spawn(move || lookup.imported(&job_id, &cancelled))
                        .await;
                    if !matches!(selection, Ok(None)) {
                        let _ = view.update(cx, |view, cx| {
                            view.refresh_local_folder_library(cx);
                            view.finish_listen(&intent, epoch, &request, selection, cx);
                        });
                        return;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                }
            }
            if matches!(local, Ok(None) | Err(Problem::Ambiguous)) {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        if view.waiting_for_listen(&intent, epoch, cx)
                            && view.acquisition.notice_epoch == epoch
                        {
                            view.open_registered_originals(request, window, cx);
                        }
                    });
                });
            } else {
                let _ = view.update(cx, |view, cx| {
                    view.finish_listen(&intent, epoch, &request, local, cx)
                });
            }
        }));
    }

    fn waiting_for_listen(
        &mut self,
        intent: &PlayIntent,
        epoch: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let active = self.player.read(cx).accepts_play_intent(intent);
        if !active && self.acquisition.notice_epoch == epoch {
            self.acquisition.notice = None;
            self.player.update(cx, |bar, cx| {
                bar.clear_localized_notice("acq.public-playback-waiting", cx);
                bar.clear_localized_notice("acq.public-search-started", cx);
            });
            cx.notify();
        }
        active
    }

    fn finish_listen(
        &mut self,
        intent: &PlayIntent,
        epoch: u64,
        request: &OriginalRequest,
        selection: Result<Option<Selection>, Problem>,
        cx: &mut Context<Self>,
    ) {
        if !self.waiting_for_listen(intent, epoch, cx) {
            return;
        }
        let selection = match selection {
            Ok(Some(selection)) => selection,
            result => {
                let message = match result {
                    Err(Problem::Ambiguous) => {
                        crate::tr!("acq.public-playback-ambiguous").to_owned()
                    }
                    #[cfg(test)]
                    Err(Problem::Download(message)) => message,
                    _ => crate::tr!("acq.public-playback-failed").to_owned(),
                };
                if self.acquisition.notice_epoch == epoch {
                    self.acquisition_notice(message, Tone::Error, cx);
                }
                return;
            }
        };
        let Selection { entries, handles } = selection;
        let Some(first) = entries.first() else { return };
        self.ensure_playlist_favorites(&first.playlist, cx);
        let generation = self.player.update(cx, |bar, cx| {
            let mut generation = None;
            bar.command(cx, |playback| {
                if playback.consume_play_intent(intent) {
                    playback.play(entries, 0);
                    generation = Some(playback.generation());
                }
            });
            generation
        });
        let Some(generation) = generation else { return };
        let name = request.title().to_owned();
        if self.acquisition.notice_epoch == epoch {
            self.acquisition.notice = None;
        }
        self.acquisition.opening = Some(cx.observe(&self.player, move |view, player, cx| {
            let _pins = &handles;
            let bar = player.read(cx);
            let current = bar.playback_generation() == generation;
            let confirmed = bar.sound_confirmed(generation);
            if current
                && !confirmed
                && !matches!(bar.playback_status(), Status::Failed(_) | Status::Idle)
            {
                return;
            }
            view.acquisition.opening = None;
            if current && view.acquisition.notice_epoch == epoch {
                if confirmed {
                    view.acquisition_notice(
                        crate::trf!("acq.public-playback-started", name = name.clone()),
                        Tone::Neutral,
                        cx,
                    );
                } else {
                    view.acquisition_notice(
                        crate::tr!("acq.public-playback-failed").into(),
                        Tone::Error,
                        cx,
                    );
                }
            }
        }));
        cx.notify();
    }
}
