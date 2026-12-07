use crate::{tr, trf};

use std::{path::PathBuf, time::Duration};

use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, PathPromptOptions, PromptLevel, Role,
    Subscription, Task, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowHandle,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use guise::{VideoFrame, VideoView};

use crate::playback::video::{
    Checkpoint, Command, PlaybackError, Session, Snapshot, Status,
    source::{TorrServerStream, VideoSource},
};

use super::{
    Escape, MainView, ShiftTab, Tab,
    components::{
        Activate, button,
        music::time_label,
        slider::{Slider, slider},
    },
    fluid_glass::tokens::{self, radius, size as control_size, space, text},
    player::PlayerBar,
    theme::{primary, secondary},
};

mod library;
#[cfg(all(test, feature = "capture", windows))]
mod tests;

pub(in crate::ui) use library::VideoLibrary;

#[cfg(all(feature = "capture", windows))]
pub use library::seed_video_folder_capture;

const STATE_POLL: Duration = Duration::from_millis(80);

#[derive(Default)]
pub(super) struct LocalVideo {
    picker: Option<Task<()>>,
    window: Option<WindowHandle<VideoWindow>>,
}

#[cfg(all(test, debug_assertions))]
impl LocalVideo {
    pub(in crate::ui) fn opening_or_open(&self) -> bool {
        self.picker.is_some() || self.window.is_some()
    }
}

impl MainView {
    pub(super) fn choose_local_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.local_video.window.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        }) || self.local_video.picker.is_some()
        {
            return;
        }
        if self.video_blocked_by_room(window, cx) {
            return;
        }
        #[cfg(all(test, feature = "capture", windows))]
        if let Some(path) = tests::take_visual_selection() {
            self.open_selected_video(path, window, cx);
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("video.choose-file").into()),
        });
        self.local_video.picker = Some(cx.spawn_in(window, async move |view, cx| {
            let result = paths.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.local_video.picker = None;
                let result = result
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()))
                    .map(|paths| paths.and_then(|paths| paths.into_iter().next()));
                match result {
                    Ok(Some(path)) => view.open_selected_video(path, window, cx),
                    Ok(None) => {}
                    Err(error) => open_error(window, cx, &error),
                }
            });
        }));
    }

    pub(in crate::ui) fn open_selected_video(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_video_source(VideoSource::File(path), window, cx);
    }
    pub(in crate::ui) fn open_torrserver_video(
        &mut self,
        stream: TorrServerStream,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_video.window.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        }) || self.local_video.picker.is_some()
        {
            return;
        }
        self.open_video_source(VideoSource::TorrServer(stream), window, cx);
    }

    fn video_blocked_by_room(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.shared_room_transition_active() {
            return false;
        }
        open_error(window, cx, tr!("video.leave-room-first"));
        true
    }

    pub(in crate::ui) fn open_video_source(
        &mut self,
        source: VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.video_blocked_by_room(window, cx) {
            return;
        }
        let (handoff, stopped) = self.player.update(cx, PlayerBar::suspend_for_video);
        self.autoplay_player_changed(cx);
        self.local_video.picker = Some(cx.spawn_in(window, async move |view, cx| {
            let stopped = match stopped {
                Some(stopped) => stopped
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err(tr!("video.stop-audio-error").into())),
                None => Ok(None),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.local_video.picker = None;
                let opened = stopped.and_then(|position| {
                    view.player
                        .update(cx, |bar, cx| bar.finish_video_suspend(position, cx));
                    VideoWindow::open(source, view.player.downgrade(), handoff, cx)
                        .map_err(|error| error.to_string())
                });
                match opened {
                    Ok(handle) => view.local_video.window = Some(handle),
                    Err(error) => {
                        view.player
                            .update(cx, |bar, cx| bar.release_video(handoff, cx));
                        #[cfg(all(test, feature = "capture", windows))]
                        if tests::visual_open_active() {
                            eprintln!("Offscreen video opening failed: {error}");
                            return;
                        }
                        open_error(window, cx, &error);
                    }
                }
            });
        }));
    }
}

pub(in crate::ui) fn open_error(window: &mut Window, cx: &mut App, error: &str) {
    drop(window.prompt(
        PromptLevel::Critical,
        tr!("video.open-error"),
        Some(error),
        &[tr!("video.close")],
        cx,
    ));
}

fn video_error_label(error: &PlaybackError) -> String {
    match error {
        PlaybackError::Start(error) => trf!("video.start-error", error),
        PlaybackError::OpenFile(error) => trf!("video.open-file-error", error),
        PlaybackError::FileRequired => tr!("video.file-required").to_owned(),
        PlaybackError::InvalidPath => tr!("video.invalid-path").to_owned(),
        PlaybackError::OpenRelay => tr!("video.open-relay-error").to_owned(),
        PlaybackError::FrameTimeout => tr!("video.frame-timeout").to_owned(),
        PlaybackError::EngineStopped => tr!("video.engine-stopped").to_owned(),
        PlaybackError::Backend(error) => trf!("video.engine-error", error),
    }
}

struct VideoWindow {
    picture: Entity<VideoView>,
    playback: Option<Session>,
    status: Snapshot,
    focus: FocusHandle,
    closing: bool,
    busy: bool,
    save_error: Option<String>,
    quit_save: Option<Subscription>,
}

impl VideoWindow {
    fn open(
        source: VideoSource,
        player: WeakEntity<PlayerBar>,
        handoff: u64,
        cx: &mut App,
    ) -> gpui::Result<WindowHandle<Self>> {
        let title = match &source {
            VideoSource::File(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(tr!("video.local-title")),
            VideoSource::TorrServer(_) => "TorrServer",
        };
        let bounds = Bounds::centered(None, size(px(880.), px(560.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(520.), px(310.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.to_owned().into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        #[cfg(all(test, feature = "capture", windows))]
        let options = if tests::visual_open_active() {
            WindowOptions {
                show: false,
                focus: false,
                titlebar: options.titlebar.map(|titlebar| TitlebarOptions {
                    appears_transparent: true,
                    ..titlebar
                }),
                ..options
            }
        } else {
            options
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Self::new(source, player, handoff, window, cx))
        })
    }

    fn new(
        source: VideoSource,
        player: WeakEntity<PlayerBar>,
        handoff: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picture = cx.new(|cx| VideoView::new(cx).background(rgb(0)).placeholder(""));
        let feed = picture.update(cx, VideoView::feed);
        let publish = move |frame: crate::playback::video::Frame| {
            if let Some(frame) = VideoFrame::bgra(frame.width, frame.height, frame.bgra) {
                feed.send(frame);
            }
        };
        let backend = match source {
            VideoSource::File(path) => Session::open(path, publish),
            VideoSource::TorrServer(stream) => Session::open_torrserver(stream, publish),
        };
        let mut status = Snapshot::default();
        let playback = match backend {
            Ok(playback) => Some(playback),
            Err(error) => {
                status.status = Status::Error(PlaybackError::Start(error.to_string()));
                None
            }
        };
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |view, cx| view.begin_close(window, cx))
                .unwrap_or(true)
        });
        cx.on_release(move |view, cx| {
            if let Some(playback) = view.playback.take() {
                let finished = playback.shutdown();
                if finished.is_closed() {
                    let _ = player.update(cx, |bar, cx| bar.release_video(handoff, cx));
                    return;
                }
                cx.spawn(async move |cx| {
                    let _ = finished.recv().await;
                    cx.update(|cx| {
                        let _ = player.update(cx, |bar, cx| bar.release_video(handoff, cx));
                    });
                })
                .detach();
            } else {
                let _ = player.update(cx, |bar, cx| bar.release_video(handoff, cx));
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let quit_save = cx.on_app_quit(|view, _| {
            let checkpoint = view.playback.as_ref().and_then(Session::checkpoint_on_quit);
            async move {
                if let Some(checkpoint) = checkpoint
                    && let Err(error) = crate::runtime::database()
                        .spawn(move || checkpoint.save())
                        .await
                {
                    eprintln!(
                        "Не удалось сохранить позицию видео при завершении Mediadeka: {error}"
                    );
                }
            }
        });
        if playback.is_some() {
            cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor().timer(STATE_POLL).await;
                    if !view.update_in(cx, Self::poll).unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        Self {
            picture,
            playback,
            status,
            focus,
            closing: false,
            busy: false,
            save_error: None,
            quit_save: Some(quit_save),
        }
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(playback) = &self.playback else {
            return false;
        };
        let status = playback.snapshot();
        if status == self.status {
            return true;
        }
        self.status = status;
        cx.notify();
        match self.status.status {
            Status::Stopped(Some(checkpoint)) => {
                self.save_and_close(checkpoint, window, cx);
                false
            }
            Status::Stopped(None) => {
                window.remove_window();
                false
            }
            Status::Error(_) => {
                self.closing = false;
                false
            }
            _ => true,
        }
    }

    fn begin_close(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if matches!(self.status.status, Status::Error(_) | Status::Stopped(None)) {
            return true;
        }
        if !self.closing {
            if let Status::Stopped(Some(checkpoint)) = self.status.status {
                self.save_and_close(checkpoint, window, cx);
            } else if self.send(Command::Close, cx) {
                self.closing = true;
                cx.notify();
            }
        }
        false
    }

    fn save_and_close(&mut self, checkpoint: Checkpoint, window: &Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.save_error = None;
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || checkpoint.save())
                .await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(()) => window.remove_window(),
                Err(error) => {
                    view.closing = false;
                    view.save_error = Some(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_without_saving(&mut self, window: &mut Window) {
        if self.save_error.is_some() {
            drop(self.quit_save.take());
            window.remove_window();
        }
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        let sent = self
            .playback
            .as_ref()
            .is_some_and(|playback| playback.send(command));
        self.busy = !sent;
        cx.notify();
        sent
    }

    fn seek(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.send(Command::Seek((seconds * 1000.).round() as u64), cx);
    }
}

impl Render for VideoWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.status.status == Status::Ready && !self.closing;
        let play = if self.status.paused || self.status.ended {
            tr!("video.play")
        } else {
            tr!("video.pause")
        };
        let fullscreen = if window.is_fullscreen() {
            tr!("video.exit-fullscreen")
        } else {
            tr!("video.fullscreen")
        };
        let position = self.status.position_ms as f64 / 1000.;
        let duration = self.status.duration_ms as f64 / 1000.;
        let message = if self.closing {
            Some(tr!("video.saving-position").to_owned())
        } else {
            match &self.status.status {
                Status::Loading => Some(tr!("video.loading").to_owned()),
                Status::Error(error) => Some(video_error_label(error)),
                _ => self
                    .save_error
                    .as_ref()
                    .map(|error| trf!("video.save-error", error))
                    .or_else(|| self.busy.then(|| tr!("video.busy").to_owned())),
            }
        };
        div()
            .id("local-video")
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .font_family(tokens::FONT)
            .text_color(primary())
            .bg(rgb(tokens::CANVAS))
            .on_action(cx.listener(|_, _: &Tab, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &ShiftTab, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                if window.is_fullscreen() {
                    window.toggle_fullscreen();
                } else if view.begin_close(window, cx) {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.picture.clone()),
            )
            .children(message.map(|message| {
                div()
                    .id("video-status")
                    .role(Role::Status)
                    .px(px(space::MD))
                    .child(message)
            }))
            .when(self.save_error.is_some(), |view| {
                view.child(
                    div().px(px(space::SM)).child(
                        video_button(
                            "video-close-without-saving",
                            tr!("video.close-without-saving"),
                            4,
                        )
                        .on_activate(
                            cx.listener(|view, _, window, _| view.close_without_saving(window)),
                        ),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(space::SM))
                    .p(px(space::SM))
                    .child(
                        video_button("video-play", play, 0)
                            .when(!ready, |control| control.tab_stop(false).opacity(0.5))
                            .when(ready, |control| {
                                control.on_activate(cx.listener(|view, _, _, cx| {
                                    view.send(Command::TogglePause, cx);
                                }))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .child(time_label(position)),
                    )
                    .child(slider(
                        "video-seek",
                        tr!("video.position"),
                        1,
                        Slider {
                            min: 0.,
                            value: position,
                            max: duration,
                            step: 5.,
                            enabled: ready && self.status.seekable && duration > 0.,
                        },
                        Self::seek,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(text::CAPTION))
                            .text_color(secondary())
                            .child(time_label(duration)),
                    )
                    .child(
                        video_button("video-fullscreen", fullscreen, 2)
                            .on_activate(|_event, window, _| window.toggle_fullscreen()),
                    )
                    .child(
                        video_button(
                            "video-close",
                            if self.save_error.is_some() {
                                tr!("video.retry-save")
                            } else {
                                tr!("video.close")
                            },
                            3,
                        )
                        .when(self.closing, |control| control.tab_stop(false).opacity(0.5))
                        .when(!self.closing, |control| {
                            control.on_activate(cx.listener(|view, _, window, cx| {
                                if view.begin_close(window, cx) {
                                    window.remove_window();
                                }
                            }))
                        }),
                    ),
            )
    }
}

fn video_button(id: &'static str, label: &'static str, order: isize) -> gpui::Stateful<gpui::Div> {
    button(id, label, order)
        .flex_none()
        .h(px(control_size::SM))
        .px(px(space::SM))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::BODY))
        .hover(|style| style.bg(rgb(tokens::HOVER)))
        .child(label)
}
