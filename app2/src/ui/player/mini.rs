use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Context, CursorStyle, Decorations, Div, Entity, FocusHandle,
    FontWeight, MouseButton, Pixels, ResizeEdge, Role, Subscription, Task, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, div, point,
    prelude::*, px, rgb, size,
};
use guise::{ActionIcon, IconName};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{ControlKind, PlayerBar, PositionChanged, SharedRoomUserAction, sound_details};
use crate::{
    playback::Status,
    storage::{LocalChange, MiniPlayerGeometry, MiniPlayerMode, Store},
    ui::{
        MainView, ShiftTab, Tab,
        components::{
            music::{compact_control, fluid_cover, time_label},
            slider::{Slider, slider_in_window},
        },
        design_system::{
            controls,
            materials::{Interaction, Kind},
        },
        fluid_glass::{artwork::Seed, tokens},
        native,
    },
};

const MIN_SIZE: (f32, f32) = (320., 96.);
const SAVE_INTERVAL: Duration = Duration::from_millis(250);

impl MiniPlayerMode {
    fn next(self) -> Self {
        match self {
            Self::Wide => Self::Compact,
            Self::Compact => Self::Minimal,
            Self::Minimal => Self::Wide,
        }
    }

    fn size(self) -> (f32, f32) {
        match self {
            Self::Wide => (420., 200.),
            Self::Compact => (320., 144.),
            Self::Minimal => (320., 128.),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wide => crate::tr!("player.mini-mode-wide"),
            Self::Compact => crate::tr!("player.mini-mode-compact"),
            Self::Minimal => crate::tr!("player.mini-mode-minimal"),
        }
    }
}

#[derive(Default)]
pub(in crate::ui) struct MiniPlayerWindow {
    window: Option<WindowHandle<MiniPlayer>>,
    geometry: Option<MiniPlayerGeometry>,
    dirty: bool,
    failed: bool,
    writer: Option<Task<()>>,
}

impl MiniPlayerWindow {
    pub(in crate::ui) fn restore(&mut self, geometry: Option<MiniPlayerGeometry>) {
        self.geometry = geometry;
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut App) {
        if let Some(window) = self.window {
            let _ = window.update(cx, |_, window, _| {
                window.set_window_title(crate::tr!("window.mini-title"));
            });
        }
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.writer.is_some()
    }

    pub(in crate::ui) fn has_failed(&self) -> bool {
        self.failed
    }

    pub(in crate::ui) fn restored_for_capture(&self) -> bool {
        self.geometry.is_some()
    }
}

impl MainView {
    pub(in crate::ui) fn retry_mini_player_save(&mut self, cx: &mut Context<Self>) {
        self.mini_player.failed = false;
        self.mini_player.dirty = true;
        self.save_mini_player_geometry(None, cx);
        cx.notify();
    }
    pub(in crate::ui) fn mini_player_window(&self) -> Option<WindowHandle<MiniPlayer>> {
        self.mini_player.window
    }

    pub(in crate::ui) fn show_mini_player(&mut self, parent: &Window, cx: &mut Context<Self>) {
        if self.shutdown_window.is_some() || self.waiting_for_workspace_frame() {
            return;
        }
        if let Some(window) = self.mini_player.window
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }

        let options = mini_player_options(self.mini_player.geometry, parent, cx);
        let owner = cx.weak_entity();
        let player = self.player.clone();
        let mode = self
            .mini_player
            .geometry
            .map_or_default(|geometry| geometry.mode);
        let pinned = self
            .mini_player
            .geometry
            .is_some_and(|geometry| geometry.pinned);
        let result = cx.open_window(options, move |window, cx| {
            cx.new(|cx| MiniPlayer::new(player, Some(owner), mode, pinned, window, cx))
        });
        self.mini_player.window = match result {
            Ok(window) => Some(window),
            Err(error) => {
                let notice = crate::trf!("player.mini-open-failed", error);
                self.player
                    .update(cx, |player, cx| player.show_notice(notice, cx));
                None
            }
        };
    }

    pub(in crate::ui) fn checkpoint_mini_player(&mut self, cx: &mut Context<Self>) {
        let geometry = self.mini_player.window.and_then(|handle| {
            handle
                .update(cx, |mini, window, cx| mini.geometry(window, cx))
                .ok()
                .flatten()
        });
        self.save_mini_player_geometry(geometry, cx);
    }

    pub(in crate::ui) fn close_mini_player(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.mini_player.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn save_mini_player_geometry(
        &mut self,
        geometry: Option<MiniPlayerGeometry>,
        cx: &mut Context<Self>,
    ) {
        let mini = &mut self.mini_player;
        if geometry.is_some() && geometry != mini.geometry {
            mini.geometry = geometry;
            mini.dirty = true;
            self.settings_saved = false;
        }
        if !mini.dirty || mini.writer.is_some() {
            return;
        }
        mini.writer = Some(cx.spawn(async move |owner, cx| {
            loop {
                cx.background_executor().timer(SAVE_INTERVAL).await;
                let Ok(Some(geometry)) = owner.update(cx, |view, _| {
                    let mini = &mut view.mini_player;
                    std::mem::take(&mut mini.dirty)
                        .then_some(mini.geometry)
                        .flatten()
                }) else {
                    break;
                };
                let result = crate::runtime::database()
                    .spawn(move || {
                        Store::open_default()?
                            .write_local_change(LocalChange::MiniPlayerGeometry(geometry))?;
                        Ok::<_, crate::storage::StoreError>(())
                    })
                    .await;
                let Ok(more) = owner.update(cx, |view, _| {
                    let mini = &mut view.mini_player;
                    let newer = mini.dirty;
                    if let Err(error) = result {
                        eprintln!("Не удалось сохранить геометрию мини-плеера: {error}");
                        mini.dirty = true;
                        mini.failed = true;
                    } else {
                        mini.failed = false;
                        view.settings_saved = true;
                    }
                    newer
                }) else {
                    break;
                };
                if !more {
                    break;
                }
            }
            let _ = owner.update(cx, |view, cx| {
                view.mini_player.writer = None;
                view.finish_shutdown(cx);
            });
        }));
    }
}

pub(in crate::ui) struct MiniPlayer {
    player: Entity<PlayerBar>,
    owner: Option<WeakEntity<MainView>>,
    mode: MiniPlayerMode,
    pinned: bool,
    mode_focus: FocusHandle,
    pin_focus: FocusHandle,
    _subscriptions: [Subscription; 4],
}

impl MiniPlayer {
    fn new(
        player: Entity<PlayerBar>,
        owner: Option<WeakEntity<MainView>>,
        mode: MiniPlayerMode,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mini = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = mini.update(cx, |view, cx| view.checkpoint(window, true, cx));
            true
        });
        if pinned {
            native::topmost(window, true);
        }
        let subscriptions = [
            cx.observe(&player, |_, _, cx| cx.notify()),
            cx.observe_global::<guise::Theme>(|_, cx| cx.notify()),
            cx.subscribe(&player, |_, _, _: &PositionChanged, cx| cx.notify()),
            cx.observe_window_bounds(window, |view, window, cx| {
                view.checkpoint(window, false, cx)
            }),
        ];
        Self {
            player,
            owner,
            mode,
            pinned,
            mode_focus: cx.focus_handle().tab_index(4).tab_stop(true),
            pin_focus: cx.focus_handle().tab_index(6).tab_stop(true),
            _subscriptions: subscriptions,
        }
    }

    fn geometry(&self, window: &Window, cx: &App) -> Option<MiniPlayerGeometry> {
        window_geometry(window, cx).map(|geometry| MiniPlayerGeometry {
            mode: self.mode,
            pinned: self.pinned,
            ..geometry
        })
    }

    fn checkpoint(&self, window: &Window, closed: bool, cx: &mut Context<Self>) {
        let Some(owner) = &self.owner else {
            return;
        };
        let geometry = self.geometry(window, cx);
        let _ = owner.update(cx, |view, cx| {
            if closed {
                view.mini_player.window = None;
            }
            view.save_mini_player_geometry(geometry, cx);
        });
    }

    pub(in crate::ui) fn mode(&self) -> MiniPlayerMode {
        self.mode
    }

    pub(in crate::ui) fn pinned_for_capture(&self) -> bool {
        self.pinned
    }

    pub(in crate::ui) fn cycle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = self.mode.next();
        let (width, height) = self.mode.size();
        window.resize(size(px(width), px(height)));
        self.checkpoint(window, false, cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_pinned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        native::topmost(window, self.pinned);
        self.checkpoint(window, false, cx);
        cx.notify();
    }

    fn mode_control(&self, cx: &Context<Self>) -> ActionIcon {
        let mode = self.mode;
        ControlKind::Tool
            .editorial_style(
                compact_control(
                    "mini-player-mode",
                    crate::trf!("player.mini-mode", mode = mode.label()),
                    IconName::Layers2,
                    4,
                    true,
                    false,
                ),
                true,
                false,
                cx,
            )
            .track_focus(&self.mode_focus)
            .on_click(cx.listener(|view, _, window, cx| view.cycle_mode(window, cx)))
    }

    fn pin_control(&self, cx: &Context<Self>) -> ActionIcon {
        let pinned = self.pinned;
        ControlKind::toggle(pinned)
            .editorial_style(
                compact_control(
                    "mini-player-pin",
                    crate::tr!("player.mini-pin"),
                    if pinned {
                        IconName::Pin
                    } else {
                        IconName::PinOff
                    },
                    6,
                    true,
                    pinned,
                ),
                true,
                false,
                cx,
            )
            .track_focus(&self.pin_focus)
            .on_click(cx.listener(|view, _, window, cx| view.toggle_pinned(window, cx)))
    }

    fn transport_button(&self, transport: Transport, cx: &Context<Self>) -> ActionIcon {
        let player = self.player.read(cx);
        let (id, label, icon, order, kind) = transport.presentation(player);
        let enabled = player.transport_available(transport.action());
        let control = compact_control(id, label, icon, order, enabled, false);
        kind.editorial_style(control, true, !player.reduced_motion(), cx)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |view, _, _, cx| {
                    view.player
                        .update(cx, |player, cx| transport.run(player, cx));
                }))
            })
    }

    fn progress(&self, cx: &Context<Self>) -> Div {
        let player = self.player.read(cx);
        let playback = &player.playback;
        let position = player.position();
        let duration = playback
            .duration()
            .filter(|duration| duration.is_finite() && *duration > 0.);
        let generation = playback.generation();
        let enabled = duration.is_some()
            && player.transport_available(SharedRoomUserAction::Seek(Duration::ZERO));
        let time_width = |label: &str| px((label.len() as f32 * 7.).max(32.));
        let duration_label = duration.map_or_else(|| "—".to_owned(), time_label);
        let position_label = time_label(position);
        let width = time_width(&duration_label).max(time_width(&position_label));
        div()
            .flex()
            .items_center()
            .gap(px(tokens::space::XS))
            .text_size(px(tokens::text::CAPTION))
            .child(
                div()
                    .w(width)
                    .flex_none()
                    .text_right()
                    .child(position_label),
            )
            .child(div().flex_1().min_w_0().child(slider_in_window(
                "mini-player-progress",
                crate::tr!("player.position"),
                4,
                Slider {
                    value: position,
                    min: 0.,
                    max: duration.unwrap_or(0.),
                    step: 5.,
                    enabled,
                },
                move |view: &mut Self, seconds, _, cx| {
                    view.player.update(cx, |player, cx| {
                        if player.playback.generation() == generation {
                            player.seek(seconds, cx);
                        }
                    });
                },
                cx,
            )))
            .child(div().w(width).flex_none().child(duration_label))
    }

    fn client_titlebar(&self, caption: &str, cx: &Context<Self>) -> Div {
        div()
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .id("mini-player-drag")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(tokens::space::MD))
                    .text_size(px(tokens::text::CAPTION))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(div().truncate().child(caption.to_owned())),
            )
            .child(
                ControlKind::Tool
                    .editorial_style(
                        compact_control(
                            "mini-player-close",
                            crate::tr!("player.close-mini-player"),
                            IconName::X,
                            5,
                            true,
                            false,
                        ),
                        true,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.checkpoint(window, true, cx);
                        window.remove_window();
                    })),
            )
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let track = player.current().map(|entry| &entry.track);
        let title = track
            .map_or(crate::tr!("player.nothing-playing"), |track| {
                track.title.as_str()
            })
            .to_owned();
        let artist = track
            .map_or(crate::tr!("player.pick-track"), |track| {
                track.artist.as_str()
            })
            .to_owned();
        let material = controls::material(cx);
        let panel = material.kind(Kind::SmokedGlass).style(Interaction::Rest);
        let (canvas, primary, secondary) = if material.contrast() {
            (
                tokens::contrast::CANVAS,
                tokens::contrast::PRIMARY,
                tokens::contrast::SECONDARY,
            )
        } else {
            (tokens::CANVAS, tokens::PRIMARY, tokens::SECONDARY)
        };
        let decorations = window.window_decorations();
        let client_titlebar = matches!(decorations, Decorations::Client { .. });
        let client_resize = matches!(decorations, Decorations::Client { tiling } if !tiling.bottom && !tiling.right)
            && !window.is_fullscreen()
            && !window.is_maximized();
        let viewport = window.viewport_size();
        let mode = self.mode;
        let room = (f32::from(viewport.height) - if client_titlebar { 30. } else { 0. }).max(0.);
        let dense = room < 112.;
        let pad = if dense { 3. } else { tokens::space::MD };
        let margin = if dense { 3. } else { tokens::space::SM };
        let edge = (f32::from(viewport.width) * if dense { 0.18 } else { 0.27 })
            .min((room - 2. * (pad + margin) - 2.).max(0.))
            .min(if dense { 52. } else { 148. });
        let caption = if dense && mode == MiniPlayerMode::Wide {
            title.as_str()
        } else {
            crate::tr!("window.mini-title")
        };
        let cover = fluid_cover(
            track.and_then(|track| track.artwork.as_deref()),
            track.and_then(Seed::track),
            edge,
            tokens::radius::INPUT,
        );
        let metadata = || {
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id("mini-player-track-title")
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(if dense {
                            tokens::text::BODY
                        } else {
                            tokens::text::TRACK_TITLE
                        }))
                        .tooltip(guise::tooltip(title.clone()))
                        .child(title.clone()),
                )
                .when(!dense, |metadata| {
                    metadata.child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(tokens::space::XS))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(tokens::text::METADATA))
                                    .text_color(rgb(secondary))
                                    .child(artist.clone()),
                            )
                            .when(player.playback.is_uncensored(), |row| {
                                row.child(sound_details::uncensored_badge(
                                    "mini-player-uncensored",
                                    cx,
                                ))
                            }),
                    )
                })
        };
        let command = |transport| {
            self.transport_button(transport, cx).when(dense, |button| {
                let dimension = match transport {
                    Transport::PlayPause => 31.,
                    _ => 26.,
                };
                button.pixel_size(px(dimension))
            })
        };
        let transport = div()
            .id("mini-player-transport")
            .role(Role::Toolbar)
            .aria_label(crate::tr!("player.playback-controls"))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(if dense {
                tokens::space::XS
            } else {
                tokens::space::SM
            }))
            .child(command(Transport::Previous))
            .child(command(Transport::PlayPause))
            .child(command(Transport::Next));
        let controls = if dense {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(2.))
                .when(
                    mode == MiniPlayerMode::Wide && !client_titlebar,
                    |controls| controls.child(metadata()),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .child(transport.flex_1().min_w_0())
                        .child(self.mode_control(cx))
                        .child(self.pin_control(cx)),
                )
        } else {
            let header = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(tokens::space::XS))
                .child(if mode == MiniPlayerMode::Wide {
                    metadata()
                } else {
                    div().flex_1()
                })
                .child(self.mode_control(cx))
                .child(self.pin_control(cx));
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(tokens::space::XS))
                .child(header)
                .child(transport)
        };
        let controls = controls.when(mode != MiniPlayerMode::Compact, |controls| {
            controls.child(self.progress(cx).text_color(rgb(secondary)))
        });
        div()
            .id("mini-player")
            .on_action(|_: &Tab, window, cx| window.focus_next(cx))
            .on_action(|_: &ShiftTab, window, cx| window.focus_prev(cx))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(canvas))
            .text_color(rgb(primary))
            .font_family(tokens::FONT)
            .when(client_titlebar, |root| {
                root.child(self.client_titlebar(caption, cx))
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .items_center()
                    .m(px(margin))
                    .gap(px(if dense {
                        tokens::space::XS
                    } else {
                        tokens::space::MD
                    }))
                    .p(px(pad))
                    .rounded(px(tokens::radius::POPOVER))
                    .border_1()
                    .border_color(panel.edge.unwrap_or_else(gpui::transparent_black))
                    .bg(panel.face)
                    .when(mode != MiniPlayerMode::Minimal && edge >= 24., |card| {
                        card.child(cover)
                    })
                    .child(controls.flex_1()),
            )
            .when(client_resize, |root| {
                root.child(
                    div()
                        .id("mini-player-resize")
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(px(16.))
                        .cursor(CursorStyle::ResizeUpLeftDownRight)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.start_window_resize(ResizeEdge::BottomRight)
                        })
                        .child(
                            guise::Icon::new(IconName::Grip)
                                .pixel_size(px(11.))
                                .color(gpui::Hsla::from(rgb(secondary))),
                        ),
                )
            })
    }
}

#[derive(Clone, Copy)]
enum Transport {
    Previous,
    PlayPause,
    Next,
}

impl Transport {
    fn presentation(
        self,
        player: &PlayerBar,
    ) -> (&'static str, &'static str, IconName, isize, ControlKind) {
        match self {
            Self::Previous => (
                "mini-player-previous",
                crate::tr!("player.label-previous"),
                IconName::SkipBack,
                1,
                ControlKind::Transport,
            ),
            Self::PlayPause => {
                let (label, icon) = match player.playback.status() {
                    Status::Playing => (crate::tr!("action.pause"), IconName::Pause),
                    Status::Loading => (crate::tr!("player.loading-audio"), IconName::LoaderCircle),
                    _ => (crate::tr!("action.play"), IconName::Play),
                };
                ("mini-player-play", label, icon, 2, ControlKind::Primary)
            }
            Self::Next => (
                "mini-player-next",
                crate::tr!("player.label-next"),
                IconName::SkipForward,
                3,
                ControlKind::Transport,
            ),
        }
    }

    fn action(self) -> SharedRoomUserAction {
        match self {
            Self::Previous => SharedRoomUserAction::Previous,
            Self::PlayPause => SharedRoomUserAction::Toggle,
            Self::Next => SharedRoomUserAction::Next,
        }
    }

    fn run(self, player: &mut PlayerBar, cx: &mut Context<PlayerBar>) {
        player.transport(self.action(), cx);
    }
}

fn allows_position(window: &Window) -> bool {
    !HasWindowHandle::window_handle(window)
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)))
}

fn window_geometry(window: &Window, cx: &App) -> Option<MiniPlayerGeometry> {
    let WindowBounds::Windowed(bounds) = window.window_bounds() else {
        return None;
    };
    if native::minimized(window) || window.is_maximized() {
        return None;
    }
    let content_size = if cfg!(target_os = "macos") {
        window.viewport_size()
    } else {
        bounds.size
    };
    let origin = allows_position(window).then(|| (bounds.origin.x.into(), bounds.origin.y.into()));
    let display = origin
        .and_then(|_| window.display(cx))
        .and_then(|display| display.uuid().ok())
        .map(|uuid| *uuid.as_bytes());
    let geometry = MiniPlayerGeometry {
        width: content_size.width.into(),
        height: content_size.height.into(),
        origin,
        display,
        mode: MiniPlayerMode::default(),
        pinned: false,
    };
    geometry.validate().ok().map(|()| geometry)
}

fn mini_player_options(
    saved: Option<MiniPlayerGeometry>,
    parent: &Window,
    cx: &App,
) -> WindowOptions {
    let saved_origin = saved
        .and_then(|saved| saved.origin)
        .filter(|_| allows_position(parent))
        .map(|(x, y)| point(px(x), px(y)));
    let positioned_display = saved_origin.and_then(|origin| {
        let saved_display = saved.and_then(|saved| saved.display);
        cx.displays()
            .into_iter()
            .find(|display| match saved_display {
                Some(id) => display.uuid().is_ok_and(|uuid| *uuid.as_bytes() == id),
                None => display.bounds().contains(&origin),
            })
    });
    let display = positioned_display
        .clone()
        .or_else(|| parent.display(cx))
        .or_else(|| cx.primary_display());
    let origin = saved_origin.filter(|_| positioned_display.is_some());
    let area = display.as_ref().map(|display| {
        let visible = display.visible_bounds();
        #[cfg(windows)]
        let visible = workspace_bounds(display.bounds(), visible);
        visible
    });
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(fitted_bounds(saved, origin, area))),
        restore_position: origin.is_some(),
        focus: !saved.is_some_and(|saved| saved.pinned),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::tr!("window.mini-title").into()),
            ..Default::default()
        }),
        window_decorations: Some(WindowDecorations::Server),
        display_id: display.map(|display| display.id()),
        app_id: Some("mediadeka".into()),
        ..Default::default()
    }
}

#[cfg(windows)]
fn workspace_bounds(monitor: Bounds<Pixels>, visible: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(monitor.origin, visible.size)
}

fn fitted_bounds(
    saved: Option<MiniPlayerGeometry>,
    origin: Option<gpui::Point<Pixels>>,
    area: Option<Bounds<Pixels>>,
) -> Bounds<Pixels> {
    let (width, height) = saved.map_or(MiniPlayerMode::Wide.size(), |saved| {
        (saved.width, saved.height)
    });
    let requested = size(px(width.max(MIN_SIZE.0)), px(height.max(MIN_SIZE.1)));
    let Some(area) = area else {
        return Bounds::new(point(px(0.), px(0.)), requested);
    };
    let fitted = requested.min(&area.size);
    origin.map_or_else(
        || Bounds::centered_at(area.center(), fitted),
        |origin| {
            Bounds::new(
                point(
                    origin.x.clamp(area.left(), area.right() - fitted.width),
                    origin.y.clamp(area.top(), area.bottom() - fitted.height),
                ),
                fitted,
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_player_bounds_fit_the_work_area_and_keep_size_when_display_is_gone() {
        let area = Bounds::new(point(px(-1000.), px(24.)), size(px(1000.), px(760.)));
        let saved = MiniPlayerGeometry {
            width: 420.,
            height: 184.,
            origin: Some((-200., -10.)),
            display: None,
            mode: MiniPlayerMode::Compact,
            pinned: true,
        };
        let fitted = fitted_bounds(Some(saved), Some(point(px(-200.), px(-10.))), Some(area));
        assert_eq!(fitted.origin, point(px(-420.), px(24.)));
        assert_eq!(fitted.size, size(px(420.), px(184.)));

        let fallback = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        let recentered = fitted_bounds(Some(saved), None, Some(fallback));
        assert_eq!(recentered.origin, point(px(190.), px(208.)));
        assert_eq!(recentered.size, fitted.size);

        let oversized = MiniPlayerGeometry {
            width: 1200.,
            height: 1100.,
            ..saved
        };
        assert_eq!(
            fitted_bounds(Some(oversized), None, Some(fallback)),
            fallback
        );
    }

    #[test]
    fn mini_player_modes_cycle_through_three_distinct_sizes() {
        let mut mode = MiniPlayerMode::Wide;
        let mut sizes = Vec::new();
        for _ in 0..3 {
            assert!(!sizes.contains(&mode.size()));
            sizes.push(mode.size());
            mode = mode.next();
        }
        assert_eq!(mode, MiniPlayerMode::Wide);
        assert!(MiniPlayerMode::Minimal.size().1 < MiniPlayerMode::Compact.size().1);
        assert!(MiniPlayerMode::Compact.size().1 < MiniPlayerMode::Wide.size().1);
    }

    #[cfg(feature = "capture")]
    #[test]
    fn mini_player_mode_resize_keeps_the_window_origin() {
        let context = gpui::TestAppContext::single();
        context.update(|cx| {
            let origin = point(px(300.), px(200.));
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            origin,
                            size(px(420.), px(200.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| gpui::Empty),
                )
                .unwrap();
            window
                .update(cx, |_, window, _| {
                    window.resize(size(px(320.), px(128.)));
                    let bounds = window.window_bounds().get_bounds();
                    assert_eq!(bounds.origin, origin);
                    assert_eq!(bounds.size, size(px(320.), px(128.)));
                })
                .unwrap();
        });
    }

    #[cfg(feature = "capture")]
    #[test]
    fn mini_player_requests_explicit_position_only_for_saved_origin_on_available_display() {
        let context = gpui::TestAppContext::single();
        context.update(|cx| {
            let display = cx.primary_display().unwrap();
            let display_uuid = *display.uuid().unwrap().as_bytes();
            let mut unavailable_uuid = display_uuid;
            unavailable_uuid[0] ^= 1;
            let saved = MiniPlayerGeometry {
                width: 583.,
                height: 284.,
                origin: Some((500., 411.)),
                display: Some(display_uuid),
                mode: MiniPlayerMode::Minimal,
                pinned: false,
            };
            let parent = cx
                .open_window(WindowOptions::default(), |_, cx| cx.new(|_| gpui::Empty))
                .unwrap();
            parent
                .update(cx, |_, parent, cx| {
                    let restored = mini_player_options(Some(saved), parent, cx);
                    assert!(restored.restore_position);
                    assert!(restored.focus);

                    let pinned = mini_player_options(
                        Some(MiniPlayerGeometry {
                            pinned: true,
                            ..saved
                        }),
                        parent,
                        cx,
                    );
                    assert!(!pinned.focus);
                    assert_eq!(restored.display_id, Some(display.id()));
                    assert_eq!(
                        restored.window_bounds.unwrap().get_bounds(),
                        Bounds::new(point(px(500.), px(411.)), size(px(583.), px(284.)))
                    );

                    let missing = MiniPlayerGeometry {
                        display: Some(unavailable_uuid),
                        ..saved
                    };
                    let fallback = mini_player_options(Some(missing), parent, cx);
                    assert!(!fallback.restore_position);
                    let bounds = fallback.window_bounds.unwrap().get_bounds();
                    assert_eq!(bounds.center(), display.visible_bounds().center());
                    assert_eq!(bounds.size, size(px(583.), px(284.)));

                    let size_only = MiniPlayerGeometry {
                        origin: None,
                        display: None,
                        ..saved
                    };
                    assert!(!mini_player_options(Some(size_only), parent, cx).restore_position);
                    assert!(!mini_player_options(None, parent, cx).restore_position);
                })
                .unwrap();
        });
    }

    #[cfg(windows)]
    #[test]
    fn mini_player_restores_windows_bounds_with_a_top_or_left_taskbar() {
        let monitor = Bounds::new(point(px(-1600.), px(-900.)), size(px(1600.), px(900.)));
        let top_taskbar = Bounds::new(point(px(-1600.), px(-852.)), size(px(1600.), px(852.)));
        let left_taskbar = Bounds::new(point(px(-1536.), px(-900.)), size(px(1536.), px(900.)));
        let saved = MiniPlayerGeometry {
            width: 420.,
            height: 184.,
            origin: Some((-1588., -888.)),
            display: None,
            mode: MiniPlayerMode::Wide,
            pinned: false,
        };
        let origin = saved.origin.map(|(x, y)| point(px(x), px(y)));
        let expected = Bounds::new(origin.unwrap(), size(px(saved.width), px(saved.height)));

        for visible in [top_taskbar, left_taskbar] {
            let area = workspace_bounds(monitor, visible);
            let restored = fitted_bounds(Some(saved), origin, Some(area));

            assert_eq!(area.size, visible.size);
            assert_eq!(restored, expected);
            assert!(monitor.contains(&restored.center()));
        }
    }

    #[cfg(feature = "capture")]
    #[test]
    fn mini_player_transport_uses_the_same_silent_player_as_the_main_window() {
        let context = gpui::TestAppContext::single();
        context.update(|cx| {
            crate::ui::theme::install(cx);
            crate::ui::appearance::install(cx, crate::appearance::Appearance::default());
            crate::ui::design_system::icons::install(cx);
            let player = PlayerBar::new(true, cx);
            player.update(cx, |player, cx| player.set_silent_capture(true, cx));
            let handle = cx
                .open_window(WindowOptions::default(), |window, cx| {
                    cx.new(|cx| {
                        MiniPlayer::new(
                            player.clone(),
                            None,
                            MiniPlayerMode::Wide,
                            false,
                            window,
                            cx,
                        )
                    })
                })
                .unwrap();

            handle
                .update(cx, |mini, _, cx| {
                    assert_eq!(
                        mini.player.read(cx).current().unwrap().track.title,
                        "Track 1"
                    );
                    assert_eq!(mini.player.read(cx).position(), 120.);
                    mini.player
                        .update(cx, |player, cx| Transport::PlayPause.run(player, cx));
                })
                .unwrap();
            assert_eq!(player.read(cx).playback.silent_pause_attempts(), 1);
            handle
                .update(cx, |_, window, _| window.remove_window())
                .unwrap();
            assert!(player.read(cx).is_playing());
            assert_eq!(player.read(cx).playback.silent_pause_attempts(), 1);
        });
    }
}
