use crate::{tr, trf};

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{
    App, AppContext, Bounds, Context, Div, Entity, FocusHandle, Hsla, KeyDownEvent,
    PathPromptOptions, PromptLevel, Role, ScrollHandle, Subscription, Task, TitlebarOptions,
    Toggled, WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions, div, linear_color_stop,
    linear_gradient, prelude::*, px, rgb, size,
};
use guise::{VideoFrame, VideoView};

use crate::playback::video::{
    ChapterInfo, Checkpoint, Command, HardwareDecode, NoticeKind, PlaybackError, PlaybackScope,
    PlaybackSettings, Session, Snapshot, Status, TrackInfo, TrackKind,
    source::{TorrServerStream, VideoSource},
};

use super::{
    MainView, ShiftTab, Tab,
    components::{
        Activate, button,
        focus_reveal::RevealFocusedItem,
        music::time_label,
        slider::{Slider, slider},
    },
    design_system::controls::{ControlState, control_availability},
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
        if self.video_open_blocked(cx) {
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
        self.open_video_source(VideoSource::TorrServer(stream), window, cx);
    }

    fn video_open_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.local_video.window.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        }) {
            return true;
        }
        self.local_video.picker.is_some() || self.player.read(cx).video_holds_audio()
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
        if self.video_open_blocked(cx) {
            return;
        }
        if self.video_blocked_by_room(window, cx) {
            return;
        }
        let (provider, profile_id) = self.video_scope();
        let (audio_device, volume) = self.player.read(cx).video_audio_settings();
        let settings = PlaybackSettings {
            scope: PlaybackScope::new(provider, profile_id),
            audio_device: Some(audio_device),
            volume: Some(volume),
        };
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
                    VideoWindow::open(source, view.player.downgrade(), handoff, settings, cx)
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

struct VideoAudioHandoff {
    player: WeakEntity<PlayerBar>,
    token: u64,
}

async fn wait_for_video_worker(finished: async_channel::Receiver<()>) {
    while finished.recv().await.is_ok() {}
}

impl VideoAudioHandoff {
    fn release(self, finished: Option<async_channel::Receiver<()>>, cx: &mut App) {
        if let Some(finished) = finished.filter(|finished| !finished.is_closed()) {
            cx.spawn(async move |cx| {
                wait_for_video_worker(finished).await;
                cx.update(|cx| self.release_current(cx));
            })
            .detach();
        } else {
            self.release_current(cx);
        }
    }

    fn release_current(self, cx: &mut App) {
        let _ = self
            .player
            .update(cx, |bar, cx| bar.release_video(self.token, cx));
    }
}

fn video_session_start(
    backend: std::io::Result<Session>,
    audio_handoff: &mut Option<VideoAudioHandoff>,
    cx: &mut App,
) -> (Option<Session>, Snapshot) {
    let mut status = Snapshot::default();
    match backend {
        Ok(playback) => (Some(playback), status),
        Err(error) => {
            status.status = Status::Error(PlaybackError::Start(error.to_string()));
            if let Some(handoff) = audio_handoff.take() {
                handoff.release(None, cx);
            }
            (None, status)
        }
    }
}

struct VideoWindow {
    picture: Entity<VideoView>,
    audio_handoff: Option<VideoAudioHandoff>,
    playback: Option<Session>,
    status: Snapshot,
    focus: FocusHandle,
    closing: bool,
    busy: bool,
    save_error: Option<String>,
    quit_save: Option<Subscription>,
    ambient: Arc<Mutex<Option<u32>>>,
    tint: Option<u32>,
    ambilight: bool,
    subtitle_picker: Option<Task<()>>,
    accepts_external_subtitles: bool,
    details_scroll: ScrollHandle,
    window_title: String,
}

impl VideoWindow {
    fn open(
        source: VideoSource,
        player: WeakEntity<PlayerBar>,
        handoff: u64,
        settings: PlaybackSettings,
        cx: &mut App,
    ) -> gpui::Result<WindowHandle<Self>> {
        let title = match &source {
            VideoSource::File(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(tr!("video.local-title")),
            VideoSource::TorrServer(_) => "TorrServer",
            VideoSource::Jellyfin { .. } => "Jellyfin",
        }
        .to_owned();
        let bounds = Bounds::centered(None, size(px(880.), px(560.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(520.), px(310.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.clone().into()),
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
            cx.new(|cx| Self::new(source, player, handoff, settings, title, window, cx))
        })
    }

    fn new(
        source: VideoSource,
        player: WeakEntity<PlayerBar>,
        handoff: u64,
        settings: PlaybackSettings,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picture = cx.new(|cx| VideoView::new(cx).background(rgb(0)).placeholder(""));
        let feed = picture.update(cx, VideoView::feed);
        let ambient = Arc::new(Mutex::new(None));
        let sampled = Arc::clone(&ambient);
        let publish = move |frame: crate::playback::video::Frame| {
            if let Some(tint) = ambient_tint(&frame.bgra) {
                *sampled
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tint);
            }
            if let Some(frame) = VideoFrame::bgra(frame.width, frame.height, frame.bgra) {
                feed.send(frame);
            }
        };
        let accepts_external_subtitles = matches!(&source, VideoSource::File(_));
        let backend = match source {
            VideoSource::File(path) => Session::open(path, settings, publish),
            VideoSource::TorrServer(stream) => Session::open_torrserver(stream, settings, publish),
            source @ VideoSource::Jellyfin { .. } => {
                Session::open_source(source, settings, publish)
            }
        };
        let mut audio_handoff = Some(VideoAudioHandoff {
            player,
            token: handoff,
        });
        let (playback, status) = video_session_start(backend, &mut audio_handoff, cx);
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |view, cx| view.begin_close(window, cx))
                .unwrap_or(true)
        });
        cx.on_release(|view, cx| view.release_audio(cx)).detach();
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
            audio_handoff,
            playback,
            status,
            focus,
            closing: false,
            busy: false,
            save_error: None,
            quit_save: Some(quit_save),
            ambient,
            tint: None,
            ambilight: false,
            subtitle_picker: None,
            accepts_external_subtitles,
            details_scroll: ScrollHandle::default(),
            window_title: title,
        }
    }

    fn release_audio(&mut self, cx: &mut App) {
        let finished = self.playback.take().map(Session::shutdown);
        if let Some(handoff) = self.audio_handoff.take() {
            handoff.release(finished, cx);
        }
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(playback) = &self.playback else {
            return false;
        };
        let status = playback.snapshot();
        if let Some(title) = status.title.as_deref()
            && title != self.window_title
        {
            self.window_title = title.to_owned();
            window.set_window_title(title);
        }
        let tint = if self.ambilight {
            *self
                .ambient
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        } else {
            None
        };
        if tint != self.tint {
            self.tint = tint;
            cx.notify();
        }
        if status == self.status {
            return true;
        }
        self.status = status;
        cx.notify();
        match self.status.status.clone() {
            Status::Stopped(Some(checkpoint)) => {
                self.save_and_close(*checkpoint, window, cx);
                false
            }
            Status::Stopped(None) => {
                window.remove_window();
                false
            }
            Status::Error(_) => {
                self.closing = false;
                self.release_audio(cx);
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
            if let Status::Stopped(Some(checkpoint)) = self.status.status.clone() {
                self.save_and_close(*checkpoint, window, cx);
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

    fn select_audio(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.send(Command::SelectAudio(id), cx);
    }

    fn select_subtitle(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.send(Command::SelectSubtitle(id), cx);
    }

    fn seek_chapter(&mut self, index: usize, cx: &mut Context<Self>) {
        self.send(Command::SeekChapter(index), cx);
    }

    fn detail_button(
        &self,
        id: (&'static str, usize),
        label: String,
        selected: Option<bool>,
        order: isize,
        activate: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> RevealFocusedItem {
        RevealFocusedItem {
            id: format!("{}-focus-{}", id.0, id.1).into(),
            item: track_button(id, label, selected, order)
                .on_activate(activate)
                .into_any_element(),
            scroll: self.details_scroll.clone(),
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
    }

    fn toggle_ambilight(&mut self, cx: &mut Context<Self>) {
        self.ambilight = !self.ambilight;
        if !self.ambilight {
            self.tint = None;
        } else {
            self.tint = *self
                .ambient
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        cx.notify();
    }

    fn add_subtitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_external_subtitles || self.subtitle_picker.is_some() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("video.add-subtitle").into()),
        });
        self.subtitle_picker = Some(cx.spawn_in(window, async move |view, cx| {
            let result = paths.await;
            let _ = view.update_in(cx, |view, _, cx| {
                view.subtitle_picker = None;
                let selected = result
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()))
                    .map(|paths| paths.and_then(|paths| paths.into_iter().next()));
                if let Ok(Some(path)) = selected {
                    view.send(Command::AddSubtitle(path), cx);
                }
            });
        }));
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
                    .or_else(|| self.status.notice.as_ref().map(notice_label))
                    .or_else(|| self.busy.then(|| tr!("video.busy").to_owned())),
            }
        };
        let ambient = self
            .ambilight
            .then_some(self.tint)
            .flatten()
            .filter(|_| !cx.reduce_motion());
        let background = ambient.map_or_else(
            || {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla::from(rgb(tokens::CANVAS)).alpha(1.), 0.),
                    linear_color_stop(Hsla::from(rgb(tokens::CANVAS)).alpha(1.), 1.),
                )
            },
            |tint| {
                linear_gradient(
                    180.,
                    linear_color_stop(Hsla::from(rgb(tint)).alpha(0.55), 0.),
                    linear_color_stop(Hsla::from(rgb(tokens::CANVAS)).alpha(1.), 0.9),
                )
            },
        );
        let audio: Vec<TrackInfo> = self
            .status
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Audio)
            .cloned()
            .collect();
        let subtitles: Vec<TrackInfo> = self
            .status
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Subtitle)
            .cloned()
            .collect();
        let audio_order = 10;
        let subtitle_order = audio_order + audio.len() as isize;
        let add_subtitle_order = subtitle_order + 1 + subtitles.len() as isize;
        let chapter_order = add_subtitle_order + 1;
        let ambilight_order = chapter_order + self.status.chapters.len() as isize;
        let mut details = div()
            .id("video-details")
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .px(px(space::SM))
            .max_h(px(96.))
            .overflow_y_scroll()
            .track_scroll(&self.details_scroll);
        if ready && !audio.is_empty() {
            let mut row = detail_row(tr!("video.audio-track"));
            for (index, track) in audio.iter().enumerate() {
                let id = track.id;
                row = row.child(self.detail_button(
                    ("video-audio", index),
                    track_label(track),
                    Some(track.selected),
                    audio_order + index as isize,
                    cx.listener(move |view, _, _, cx| view.select_audio(Some(id), cx)),
                ));
            }
            details = details.child(row);
        }
        if ready {
            let mut row = detail_row(tr!("video.subtitle-track"));
            if !subtitles.is_empty() {
                row = row.child(self.detail_button(
                    ("video-subtitle", usize::MAX),
                    tr!("video.track-off").to_owned(),
                    Some(self.status.subtitle.is_none()),
                    subtitle_order,
                    cx.listener(|view, _, _, cx| view.select_subtitle(None, cx)),
                ));
                for (index, track) in subtitles.iter().enumerate() {
                    let id = track.id;
                    row = row.child(self.detail_button(
                        ("video-subtitle", index),
                        track_label(track),
                        Some(track.selected),
                        subtitle_order + 1 + index as isize,
                        cx.listener(move |view, _, _, cx| view.select_subtitle(Some(id), cx)),
                    ));
                }
            }
            if self.accepts_external_subtitles {
                row = row.child(self.detail_button(
                    ("video-subtitle", usize::MAX - 1),
                    tr!("video.add-subtitle").to_owned(),
                    None,
                    add_subtitle_order,
                    cx.listener(|view, _, window, cx| view.add_subtitle(window, cx)),
                ));
            } else {
                row = row.child(
                    div()
                        .id("video-subtitle-source-limit")
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(tr!("video.subtitle-stream-unsupported")),
                );
            }
            details = details.child(row);
        }
        if ready && !self.status.chapters.is_empty() {
            let mut row = detail_row(tr!("video.chapters"));
            for (index, chapter) in self.status.chapters.iter().enumerate() {
                let id = ("video-chapter", index);
                let label = chapter_label(chapter);
                let order = chapter_order + index as isize;
                row = if self.status.seekable {
                    row.child(self.detail_button(
                        id,
                        label,
                        None,
                        order,
                        cx.listener(move |view, _, _, cx| view.seek_chapter(index, cx)),
                    ))
                } else {
                    row.child(control_availability(
                        track_button(id, label, None, order).opacity(0.5),
                        ControlState {
                            disabled: true,
                            ..ControlState::default()
                        },
                    ))
                };
            }
            details = details.child(row);
        }
        let mut summary = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::SM))
            .px(px(space::SM))
            .text_size(px(text::CAPTION))
            .text_color(secondary());
        if ready {
            if let Some(label) = hardware_label(&self.status.hardware) {
                summary = summary.child(div().id("video-hardware").role(Role::Status).child(label));
            }
            if let Some(next) = &self.status.next {
                summary = summary.child(div().id("video-next-episode").role(Role::Status).child(
                    trf!(
                        "video.next-episode",
                        number = next.number,
                        name = next.name.as_str()
                    ),
                ));
            }
        }
        summary = summary.child(
            track_button(
                ("video-ambilight", 0),
                tr!("video.ambilight").to_owned(),
                Some(self.ambilight),
                ambilight_order,
            )
            .on_activate(cx.listener(|view, _, _, cx| {
                view.toggle_ambilight(cx);
            })),
        );
        if self.ambilight && cx.reduce_motion() {
            summary = summary.child(tr!("video.ambilight-reduced").to_owned());
        }

        div()
            .id("local-video")
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .font_family(tokens::FONT)
            .text_color(primary())
            .bg(background)
            .on_action(cx.listener(|_, _: &Tab, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &ShiftTab, window, cx| window.focus_prev(cx)))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
                    return;
                }
                cx.stop_propagation();
                if event.is_held {
                    return;
                }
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
            .child(details)
            .child(summary)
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
                            true,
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
                        video_button("video-play", play, 0, ready).when(ready, |control| {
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
                        video_button("video-fullscreen", fullscreen, 2, true)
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
                            !self.closing,
                        )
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

fn detail_row(label: &'static str) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::XS))
        .child(
            div()
                .flex_none()
                .text_size(px(text::CAPTION))
                .text_color(secondary())
                .child(label),
        )
}

fn track_button(
    id: (&'static str, usize),
    label: String,
    selected: Option<bool>,
    order: isize,
) -> gpui::Stateful<gpui::Div> {
    button(id, label.clone(), order)
        .flex_none()
        .h(px(control_size::XS))
        .px(px(space::XS))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::CAPTION))
        .when_some(selected, |control, selected| {
            control
                .aria_toggled(Toggled::from(selected))
                .when(selected, |control| control.bg(rgb(tokens::ACTIVE)))
        })
        .hover(|style| style.bg(rgb(tokens::HOVER)))
        .child(label)
}

fn notice_label(notice: &crate::playback::video::Notice) -> String {
    match notice.kind {
        NoticeKind::Audio => trf!(
            "video.audio-track-error",
            error = notice.message.as_deref().unwrap_or_default()
        ),
        NoticeKind::Subtitle => trf!(
            "video.subtitle-error",
            error = notice.message.as_deref().unwrap_or_default()
        ),
        NoticeKind::UnsupportedSubtitle => tr!("video.subtitle-stream-unsupported").to_owned(),
    }
}

fn track_label(track: &TrackInfo) -> String {
    let mut label = track
        .title
        .clone()
        .or_else(|| track.lang.clone())
        .unwrap_or_else(|| trf!("video.track-number", number = track.id));
    if let Some(codec) = &track.codec {
        label.push_str(&format!(" · {codec}"));
    }
    if track.external {
        label.push_str(&format!(" · {}", tr!("video.external-track")));
    }
    label
}

fn chapter_label(chapter: &ChapterInfo) -> String {
    chapter.title.clone().unwrap_or_else(|| {
        trf!(
            "video.chapter",
            number = u64::try_from(chapter.index + 1).unwrap_or(u64::MAX)
        )
    })
}

fn hardware_label(hardware: &HardwareDecode) -> Option<String> {
    match hardware {
        HardwareDecode::Pending => None,
        HardwareDecode::Unavailable => Some(tr!("video.hardware-off").to_owned()),
        HardwareDecode::Active { decoder, interop } => Some(match interop {
            Some(interop) => trf!(
                "video.hardware-on-interop",
                decoder = decoder.as_str(),
                interop = interop.as_str()
            ),
            None => trf!("video.hardware-on", decoder = decoder.as_str()),
        }),
    }
}

fn ambient_tint(bgra: &[u8]) -> Option<u32> {
    let pixels = bgra.len() / 4;
    if pixels == 0 {
        return None;
    }
    let stride = pixels.div_ceil(256).max(1);
    let (mut red, mut green, mut blue, mut count) = (0_u64, 0_u64, 0_u64, 0_u64);
    for index in (0..pixels).step_by(stride) {
        let offset = index * 4;
        blue += u64::from(bgra[offset]);
        green += u64::from(bgra[offset + 1]);
        red += u64::from(bgra[offset + 2]);
        count += 1;
    }
    Some(((red / count) as u32) << 16 | ((green / count) as u32) << 8 | ((blue / count) as u32))
}

fn video_button(
    id: &'static str,
    label: &'static str,
    order: isize,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let control = button(id, label, order)
        .flex_none()
        .h(px(control_size::SM))
        .px(px(space::SM))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::BODY))
        .when(enabled, |button| {
            button.hover(|style| style.bg(rgb(tokens::HOVER)))
        })
        .when(!enabled, |button| button.opacity(0.5))
        .child(label);
    control_availability(
        control,
        ControlState {
            disabled: !enabled,
            ..ControlState::default()
        },
    )
}

#[cfg(all(test, feature = "capture"))]
mod guard_tests {
    use std::time::{Duration, Instant};

    use gpui::TestAppContext;

    use super::*;
    use crate::appearance::Appearance;

    #[test]
    fn opening_waits_for_the_previous_video_audio_lease_to_be_released() {
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut context, |view, window, cx| {
                let (handoff, _) = view.player.update(cx, PlayerBar::suspend_for_video);
                assert!(view.local_video.window.is_none());
                assert!(view.local_video.picker.is_none());
                assert!(view.video_open_blocked(cx));
                view.open_selected_video(PathBuf::from("fixture.mkv"), window, cx);
                assert!(view.local_video.picker.is_none());

                view.player
                    .update(cx, |bar, cx| bar.release_video(handoff.wrapping_add(1), cx));
                assert!(view.video_open_blocked(cx));
                view.player
                    .update(cx, |bar, cx| bar.release_video(handoff, cx));
                assert!(!view.video_open_blocked(cx));
            })
            .unwrap();
    }

    #[test]
    fn failed_video_releases_only_the_matching_lease_after_worker_exit() {
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let (sender, finished) = async_channel::bounded(1);
        let token = window
            .update(&mut context, |view, _, cx| {
                let (token, _) = view.player.update(cx, PlayerBar::suspend_for_video);
                VideoAudioHandoff {
                    player: view.player.downgrade(),
                    token,
                }
                .release(Some(finished), cx);
                token
            })
            .unwrap();
        sender.try_send(()).unwrap();
        context.run_until_parked();
        assert!(
            window
                .update(&mut context, |view, _, cx| view
                    .player
                    .read(cx)
                    .video_holds_audio())
                .unwrap()
        );
        drop(sender);
        context.run_until_parked();
        assert!(
            !window
                .update(&mut context, |view, _, cx| view
                    .player
                    .read(cx)
                    .video_holds_audio())
                .unwrap()
        );

        let (stale_sender, finished) = async_channel::bounded(1);
        let next = window
            .update(&mut context, |view, _, cx| {
                let (next, _) = view.player.update(cx, PlayerBar::suspend_for_video);
                assert_ne!(token, next);
                VideoAudioHandoff {
                    player: view.player.downgrade(),
                    token,
                }
                .release(Some(finished), cx);
                next
            })
            .unwrap();
        drop(stale_sender);
        context.run_until_parked();
        assert!(
            window
                .update(&mut context, |view, _, cx| view
                    .player
                    .read(cx)
                    .video_holds_audio())
                .unwrap()
        );
        window
            .update(&mut context, |view, _, cx| {
                view.player
                    .update(cx, |bar, cx| bar.release_video(next, cx));
            })
            .unwrap();
    }

    #[test]
    fn synchronous_video_start_failure_reports_error_and_returns_audio_immediately() {
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut context, |view, _, cx| {
                let (token, _) = view.player.update(cx, PlayerBar::suspend_for_video);
                assert!(view.player.read(cx).video_holds_audio());
                let mut handoff = Some(VideoAudioHandoff {
                    player: view.player.downgrade(),
                    token,
                });
                let (playback, status) = video_session_start(
                    Err(std::io::Error::other("fixture worker cannot start")),
                    &mut handoff,
                    cx,
                );
                assert!(playback.is_none());
                assert!(handoff.is_none());
                assert_eq!(
                    status.status,
                    Status::Error(PlaybackError::Start("fixture worker cannot start".into()))
                );
                assert!(!view.player.read(cx).video_holds_audio());
            })
            .unwrap();
    }

    #[test]
    fn a_failed_video_window_keeps_error_visible_without_holding_audio() {
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing-video.mkv");
        window
            .update(&mut context, |view, window, cx| {
                view.open_selected_video(path.clone(), window, cx);
                assert!(view.local_video.picker.is_some());
                view.open_selected_video(path.clone(), window, cx);
                assert!(view.local_video.picker.is_some());
                assert!(view.player.read(cx).video_holds_audio());
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            context.run_until_parked();
            if window
                .update(&mut context, |view, _, _| view.local_video.window.is_some())
                .unwrap_or(false)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let handle = window
            .update(&mut context, |view, _, _| view.local_video.window)
            .unwrap()
            .expect("video window");
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            context.executor().advance_clock(STATE_POLL);
            context.run_until_parked();
            let terminal_error = handle
                .update(&mut context, |view, _, _| {
                    matches!(view.status.status, Status::Error(_))
                })
                .unwrap();
            let held = window
                .update(&mut context, |view, _, cx| {
                    view.player.read(cx).video_holds_audio()
                })
                .unwrap();
            if terminal_error && !held {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "failed video kept the audio lease"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let player = window
            .update(&mut context, |view, _, _| view.player.clone())
            .unwrap();
        let (next, _) = player.update(&mut context, PlayerBar::suspend_for_video);
        handle
            .update(&mut context, |_, window, _| window.remove_window())
            .unwrap();
        context.run_until_parked();
        assert!(context.read(|cx| player.read(cx).video_holds_audio()));
        player.update(&mut context, |bar, cx| bar.release_video(next, cx));
    }
}

#[cfg(test)]
mod tint_tests {
    use super::*;

    #[test]
    fn ambient_tint_averages_the_frame_and_rejects_empty_input() {
        let bgra = [0_u8, 0, 255, 255, 255, 0, 0, 255];
        assert_eq!(ambient_tint(&bgra), Some(0x7f007f));
        assert_eq!(ambient_tint(&[]), None);
        assert_eq!(
            ambient_tint(&[10, 20, 30, 255, 10, 20, 30, 255]),
            Some(0x1e140a)
        );
    }
}
