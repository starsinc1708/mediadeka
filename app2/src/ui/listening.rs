mod fluid;
pub(super) mod reveal;

use std::cell::Cell;

use crate::tr;

use gpui::{
    AccessibleAction, ClickEvent, Context, Div, FocusHandle, FontWeight, Role, Stateful,
    Subscription, Task, Window, WindowControlArea, div, point, prelude::*, px, rgb,
};
#[cfg(windows)]
use gpui::{Pixels, Size};
use guise::{Icon, IconName};

#[cfg(windows)]
use super::workspace::{LibraryLocation, Route, SpaceView};

use super::{
    MainView,
    components::{Activate, button, glass_control::Tone},
    design_system::{
        controls::{ControlVariant, selection_surface},
        materials::Material,
        motion::{MOTION, Slide},
    },
    fluid_glass::{
        tokens::{radius, size, space, text},
        transition_motion_configured,
    },
    music::detail::hero_motion::{HeroMotion, IMMERSIVE_ARTWORK_SPAN, PLAYER_ARTWORK_SPAN},
    window_controls,
};

pub(super) const WIDE_TEXT: f32 = 1100.;
const COVER_TAB_ORDER: isize = 9;
const LYRICS_TAB_ORDER: isize = 10;
const LISTENING_TAB_WIDTH: f32 = 76.;

fn listening_header_height(compact: bool, short: bool) -> f32 {
    if short {
        38.
    } else if compact {
        50.
    } else {
        72.
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ListeningMode {
    Cover,
    Lyrics,
}

impl ListeningMode {
    fn tab_slot(self) -> f32 {
        match self {
            Self::Cover => 0.,
            Self::Lyrics => 1.,
        }
    }
}

pub(super) struct Listening {
    focus: FocusHandle,
    cover_tab: FocusHandle,
    lyrics_tab: FocusHandle,
    session: Option<Session>,
    tab_slide: Option<Slide>,
    artwork_motion: Option<HeroMotion>,
    reveal_frames: Option<Task<()>>,
    native_bounds: Option<Subscription>,
    transition: u64,
    #[cfg(windows)]
    library_restore: Option<Subscription>,
    #[cfg(feature = "capture")]
    artwork_sample: Option<std::time::Duration>,
    #[cfg(feature = "capture")]
    native_fullscreen_for_capture: bool,
}

struct Session {
    mode: ListeningMode,
    previous_focus: Option<FocusHandle>,
    previous_panel: Option<crate::storage::PanelTab>,
    fullscreen_entered: bool,
    native_seen: Cell<bool>,
    lyrics_requested: bool,
    #[cfg(windows)]
    library: Option<WindowedLibrary>,
}

#[cfg(windows)]
struct WindowedLibrary {
    selection: (u64, std::time::Instant),
    location: LibraryLocation,
    viewport: Size<Pixels>,
}

impl Listening {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            focus: cx.focus_handle(),
            cover_tab: cx.focus_handle().tab_index(COVER_TAB_ORDER).tab_stop(true),
            lyrics_tab: cx.focus_handle().tab_index(LYRICS_TAB_ORDER).tab_stop(true),
            session: None,
            tab_slide: None,
            artwork_motion: None,
            reveal_frames: None,
            native_bounds: None,
            transition: 0,
            #[cfg(windows)]
            library_restore: None,
            #[cfg(feature = "capture")]
            artwork_sample: None,
            #[cfg(feature = "capture")]
            native_fullscreen_for_capture: false,
        }
    }

    fn tab_focus(&self, mode: ListeningMode) -> &FocusHandle {
        match mode {
            ListeningMode::Cover => &self.cover_tab,
            ListeningMode::Lyrics => &self.lyrics_tab,
        }
    }

    pub(super) fn mode(&self) -> Option<ListeningMode> {
        self.session.as_ref().map(|session| session.mode)
    }

    pub(super) fn lyrics_requested(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.lyrics_requested)
    }
}

impl MainView {
    pub(super) fn toggle_listening(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening.mode().is_some() {
            self.set_listening_mode(None, window, cx);
        } else if self.state.home_view().is_some()
            && !self.is_settings_login()
            && !self.soloist.is_open()
            && self.like_menu_focus().is_none()
        {
            self.set_listening_mode(Some(ListeningMode::Cover), window, cx);
        }
    }

    pub(super) fn set_listening_mode(
        &mut self,
        mode: Option<ListeningMode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_listening_mode(mode, false, window, cx);
    }

    fn listening_tabs_animate(&self, cx: &Context<Self>) -> bool {
        transition_motion_configured()
            && !self.reduced_motion
            && !cx.reduce_motion()
            && !self.fluid_high_contrast(cx)
    }

    fn change_listening_mode(
        &mut self,
        mode: Option<ListeningMode>,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.listening.mode();
        if previous == mode {
            return;
        }
        self.listening.transition = self.listening.transition.wrapping_add(1);
        let mut returning = None;
        self.listening.tab_slide = previous
            .zip(mode)
            .filter(|_| pointer && self.listening_tabs_animate(cx))
            .map(|(previous, next)| {
                let now = self.presentation_time();
                let from = self
                    .listening
                    .tab_slide
                    .map_or_else(|| previous.tab_slot(), |slide| slide.position(now));
                Slide::new(from, next.tab_slot(), now, MOTION.fast())
            });
        let entering = previous.is_none() && mode.is_some();
        let source = if previous.is_some() {
            IMMERSIVE_ARTWORK_SPAN
        } else {
            PLAYER_ARTWORK_SPAN
        };
        let target = if mode.is_some() {
            IMMERSIVE_ARTWORK_SPAN
        } else {
            PLAYER_ARTWORK_SPAN
        };
        #[cfg(feature = "capture")]
        let phase = self.listening.artwork_sample;
        #[cfg(not(feature = "capture"))]
        let phase: Option<std::time::Duration> = None;
        let artwork_motion = (transition_motion_configured()
            && !self.reduced_motion
            && !cx.reduce_motion()
            && !self.fluid_high_contrast(cx)
            && (phase.is_some()
                || (self.capture_time.is_none()
                    && window.viewport_size().height >= px(450.)
                    && window.is_window_active()
                    && window.is_visible()))
            && self.player.read(cx).current().is_some())
        .then(|| window.rendered_span(source))
        .flatten()
        .map(|origin| HeroMotion::with_duration(origin, target, MOTION.immersive()));
        #[cfg(feature = "capture")]
        let artwork_motion = artwork_motion.map(|mut motion| {
            if let Some(phase) = phase {
                motion.sample(phase);
            }
            motion
        });
        self.listening.artwork_motion = artwork_motion;
        if entering || mode.is_none() {
            self.listening.reveal_frames.take();
        }
        if mode.is_some()
            && entering
            && artwork_motion.is_some_and(|motion| motion.active() && !motion.sampled())
        {
            // One progress source for live and capture: both the cover and
            // the staged groups read this HeroMotion. The task only asks for
            // frames while the live motion is running.
            let timer = cx.background_executor().clone();
            self.listening.reveal_frames = Some(cx.spawn(async move |view, cx| {
                loop {
                    timer.timer(std::time::Duration::from_millis(16)).await;
                    let active = view.update(cx, |view, cx| {
                        let active = view
                            .listening
                            .artwork_motion
                            .is_some_and(|motion| motion.active() && !motion.sampled())
                            && !view.reduced_motion
                            && !cx.reduce_motion();
                        if active {
                            cx.notify();
                        }
                        active
                    });
                    if !active.unwrap_or(false) {
                        break;
                    }
                }
            }));
        }
        let lyrics = mode == Some(ListeningMode::Lyrics);
        let allow_fullscreen = self.capture_time.is_none();
        #[cfg(feature = "capture")]
        let allow_fullscreen = allow_fullscreen || self.listening.native_fullscreen_for_capture;
        let focus = match (mode, self.listening.session.as_mut()) {
            (Some(mode), Some(session)) => {
                session.mode = mode;
                session.lyrics_requested |= lyrics;
                Some(self.listening.tab_focus(mode).clone())
            }
            (Some(mode), None) => {
                #[cfg(windows)]
                self.listening.library_restore.take();
                let fullscreen_entered = allow_fullscreen && !window.is_fullscreen();
                #[cfg(windows)]
                let library = (fullscreen_entered
                    && matches!(
                        self.workspace.routes.current(),
                        Route::Library(_) | Route::SmartPlaylist(_)
                    ))
                .then(|| WindowedLibrary {
                    selection: self.workspace.routes.selection(),
                    location: self.library_location(cx),
                    viewport: window.viewport_size(),
                });
                self.listening.session = Some(Session {
                    mode,
                    previous_focus: window.focused(cx),
                    previous_panel: self
                        .panel_contains_focus(window, cx)
                        .then_some(self.panel.tab),
                    fullscreen_entered,
                    native_seen: Cell::new(false),
                    lyrics_requested: lyrics,
                    #[cfg(windows)]
                    library,
                });
                if fullscreen_entered {
                    self.watch_listening_window(window, cx);
                    window.toggle_fullscreen();
                }
                Some(self.listening.focus.clone())
            }
            (None, _) => {
                self.listening.native_bounds.take();
                if let Some(session) = self.listening.session.take() {
                    let still_native = session.fullscreen_entered && window.is_fullscreen();
                    #[cfg(windows)]
                    if let Some(library) = session.library {
                        if still_native && library.viewport != window.viewport_size() {
                            self.restore_library_after_fullscreen(library, window, cx);
                        } else if session.native_seen.get()
                            && !window.is_fullscreen()
                            && window.viewport_size() == library.viewport
                            && self.workspace.routes.selection() == library.selection
                        {
                            self.apply_windowed_library(&library, cx);
                        }
                    }
                    if still_native {
                        window.toggle_fullscreen();
                    }
                    returning = Some((session.previous_focus, session.previous_panel));
                    Some(self.focus.clone())
                } else {
                    None
                }
            }
        };
        self.lyrics.update(cx, |view, cx| {
            if lyrics {
                view.set_inspection(None, cx);
            }
            view.set_immersive(lyrics, cx);
        });
        self.player.update(cx, |bar, cx| {
            bar.set_listening_artwork_motion(artwork_motion.filter(|_| mode.is_none()), cx);
            if entering {
                bar.set_listening_reveal(artwork_motion, cx);
            } else if mode.is_none() {
                bar.set_listening_reveal(None, cx);
            }
            bar.set_listening_presentation(mode.is_some(), cx);
        });
        self.sync_panel_buttons(cx);
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        if let Some((Some(focus), panel)) = returning {
            let transition = self.listening.transition;
            cx.on_next_frame(window, move |_, window, cx| {
                cx.on_next_frame(window, move |view, window, cx| {
                    let focus_unchanged = window
                        .focused(cx)
                        .is_none_or(|current| current == view.focus);
                    let panel_available = panel.is_none_or(|tab| {
                        view.panel.open
                            && view.panel.tab == tab
                            && (super::panel::inline(window) || view.panel_replaces_page(window))
                    });
                    if view.listening.transition == transition
                        && view.listening.mode().is_none()
                        && view.shutdown_window.is_none()
                        && focus_unchanged
                        && panel_available
                    {
                        window.focus(&focus, cx);
                    }
                });
            });
        }
        cx.notify();
    }

    fn watch_listening_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.listening.native_bounds =
            Some(cx.observe_window_bounds(window, |view, window, cx| {
                let Some(session) = view.listening.session.as_ref() else {
                    return;
                };
                if window.is_fullscreen() {
                    session.native_seen.set(true);
                } else if session.fullscreen_entered && session.native_seen.get() {
                    view.set_listening_mode(None, window, cx);
                }
            }));
    }

    #[cfg(windows)]
    fn restore_library_after_fullscreen(
        &mut self,
        library: WindowedLibrary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        self.listening.library_restore =
            Some(cx.observe_window_bounds(window, move |view, window, cx| {
                if std::time::Instant::now() > deadline
                    || view.workspace.routes.selection() != library.selection
                {
                    view.listening.library_restore.take();
                    return;
                }
                if window.is_fullscreen() || window.viewport_size() != library.viewport {
                    return;
                }
                view.listening.library_restore.take();
                view.apply_windowed_library(&library, cx);
            }));
    }

    #[cfg(windows)]
    fn apply_windowed_library(&mut self, library: &WindowedLibrary, cx: &mut Context<Self>) {
        let current = self.library_location(cx);
        if current.sources == library.location.sources
            && SpaceView::from_location(&current) == SpaceView::from_location(&library.location)
        {
            self.restore_library_scroll_on_layout(library.location.scroll.clone());
            cx.notify();
        }
    }

    #[cfg(feature = "capture")]
    pub fn allow_native_listening_fullscreen_for_capture(&mut self) {
        self.listening.native_fullscreen_for_capture = true;
    }

    #[cfg(feature = "capture")]
    pub fn sample_listening_artwork_for_capture(
        &mut self,
        phase: Option<std::time::Duration>,
        cx: &mut Context<Self>,
    ) {
        self.listening.artwork_sample = phase;
        if let Some(phase) = phase {
            if let Some(motion) = self.listening.artwork_motion.as_mut() {
                motion.sample(phase);
            }
        } else {
            self.listening.artwork_motion = None;
        }
        let mode = self.listening.mode();
        if mode.is_none() {
            let motion = self.listening.artwork_motion;
            self.player.update(cx, |bar, cx| {
                bar.set_listening_artwork_motion(motion, cx);
                bar.set_listening_reveal(None, cx);
            });
        } else {
            let motion = self.listening.artwork_motion;
            self.player.update(cx, |bar, cx| {
                bar.set_listening_reveal(motion, cx);
            });
        }
        cx.notify();
    }

    #[cfg(feature = "capture")]
    pub fn listening_artwork_bounds_for_capture(
        &self,
        window: &Window,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        window.rendered_span(if self.listening.mode().is_some() {
            IMMERSIVE_ARTWORK_SPAN
        } else {
            PLAYER_ARTWORK_SPAN
        })
    }

    /// Opacity and paint-only offset of the three staged groups at the sampled
    /// phase. Native acceptance reads the same values the frame was drawn with.
    #[cfg(feature = "capture")]
    pub fn listening_reveal_for_capture(&self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        let motion = self.listening.artwork_motion;
        let pair = |(opacity, offset)| [opacity, offset];
        (
            pair(reveal::metadata(motion)),
            pair(reveal::progress(motion)),
            pair(reveal::transport(motion)),
        )
    }

    pub(super) fn listening_view(
        &self,
        mode: ListeningMode,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.fluid_listening_view(mode, window, cx)
    }

    fn listening_container(&self, mode: ListeningMode) -> Stateful<Div> {
        let lyrics = mode == ListeningMode::Lyrics;
        div()
            .id(if lyrics {
                "lyrics-fullscreen"
            } else {
                "listening-fullscreen"
            })
            .accessibility_id(if lyrics {
                "lyrics-fullscreen"
            } else {
                "listening-fullscreen"
            })
            .role(Role::Group)
            .aria_label(if lyrics {
                tr!("listening.fullscreen-lyrics")
            } else {
                tr!("listening.fullscreen")
            })
            .track_focus(&self.listening.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
    }

    fn listening_header(
        &self,
        mode: ListeningMode,
        compact: bool,
        short: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        let icons_only = window.viewport_size().width < px(680.);
        let tab_width = if icons_only { 62. } else { LISTENING_TAB_WIDTH };
        div()
            .relative()
            .w_full()
            .h(px(listening_header_height(compact, short)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if icons_only {
                4.
            } else if compact {
                10.
            } else {
                24.
            }))
            .px(px(if icons_only {
                8.
            } else if compact {
                18.
            } else {
                31.
            }))
            .child(
                header_wing()
                    .child(
                        glass
                            .paint(
                                button("listening-back", tr!("listening.back-label"), 8)
                                    .h(px(if short { 30. } else { 36. }))
                                    .px(px(8.))
                                    .gap(px(8.))
                                    .rounded(px(6.)),
                                Tone::Quiet,
                            )
                            .child(Icon::new(IconName::ChevronLeft).pixel_size(px(18.)))
                            .when(icons_only, |back| {
                                back.tooltip(guise::tooltip(tr!("listening.back-label")))
                            })
                            .when(!icons_only, |back| back.child(tr!("listening.back")))
                            .on_activate(cx.listener(|view, _, window, cx| {
                                view.set_listening_mode(None, window, cx);
                            })),
                    )
                    .child(header_drag_area()),
            )
            .child(
                div()
                    .id("listening-tabs")
                    .accessibility_id("listening-tabs")
                    .role(Role::TabList)
                    .aria_label(tr!("listening.view"))
                    .flex()
                    .flex_none()
                    .gap(px(space::XS))
                    .relative()
                    .child(self.listening_tab_marker(mode, glass, tab_width, window, cx))
                    .child(self.listening_tab(mode, ListeningMode::Cover, tab_width, cx))
                    .child(self.listening_tab(mode, ListeningMode::Lyrics, tab_width, cx)),
            )
            .child(
                header_wing()
                    .child(header_drag_area())
                    .when(!window.is_fullscreen(), |wing| {
                        wing.when(icons_only, |wing| wing.flex_none())
                            .child(window_controls(window, cx))
                    }),
            )
    }

    fn listening_tab_marker(
        &self,
        mode: ListeningMode,
        glass: Material,
        tab_width: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let now = self.presentation_time();
        let slide = self
            .listening
            .tab_slide
            .filter(|slide| slide.active(now) && self.listening_tabs_animate(cx));
        if slide.is_some()
            && self.capture_time.is_none()
            && window.is_visible()
            && window.is_window_active()
        {
            window.request_animation_frame();
        }
        let slot = slide.map_or_else(|| mode.tab_slot(), |slide| slide.position(now));
        selection_surface(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(tab_width))
                .h(px(size::SM))
                .rounded(px(radius::CONTROL)),
            glass.contrast(),
        )
        .layer_translate(point(px(slot * (tab_width + space::XS)), px(0.)))
    }

    fn listening_tab(
        &self,
        mode: ListeningMode,
        tab: ListeningMode,
        tab_width: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (id, label, order) = match tab {
            ListeningMode::Cover => (
                "listening-cover",
                tr!("listening.artwork-tab"),
                COVER_TAB_ORDER,
            ),
            ListeningMode::Lyrics => (
                "listening-text",
                tr!("listening.lyrics-tab"),
                LYRICS_TAB_ORDER,
            ),
        };
        let selected = mode == tab;
        let control = button(id, label, order)
            .track_focus(self.listening.tab_focus(tab))
            .role(Role::Tab)
            .aria_selected(selected);
        let control = ControlVariant::Tab
            .paint(control, self.glass_controls(cx), Default::default())
            .when(selected, |tab| {
                tab.text_color(self.glass_controls(cx).focus())
            })
            .w(px(tab_width))
            .h(px(size::SM))
            .justify_center()
            .text_size(px(text::BODY))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            });
        let activate = cx.listener(move |view, _: &(), window, cx| {
            view.set_listening_mode(Some(tab), window, cx);
        });
        control
            .child(div().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                let pointer = !matches!(event, ClickEvent::Keyboard(_));
                view.change_listening_mode(Some(tab), pointer, window, cx);
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                activate(&(), window, cx)
            })
    }
}

fn header_wing() -> Div {
    div().h_full().flex_1().min_w_0().flex().items_center()
}

fn header_drag_area() -> Div {
    div()
        .h_full()
        .flex_1()
        .window_control_area(WindowControlArea::Drag)
}

fn track_heading(
    title: &str,
    artist: Option<&str>,
    size: f32,
    line: f32,
    lines: usize,
    secondary: u32,
) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(12.))
        .child(
            div()
                .id("listening-track")
                .accessibility_id("listening-track")
                .role(Role::Heading)
                .aria_label(title.to_owned())
                .font_weight(FontWeight(680.))
                .text_size(px(size))
                .line_height(px(line))
                .when(lines == 1, |label| label.truncate())
                .when(lines > 1, |label| label.line_clamp(lines).text_ellipsis())
                .tooltip(guise::tooltip(title.to_owned()))
                .child(title.to_owned()),
        )
        .children(artist.map(|name| {
            div()
                .text_size(px(if size > 42. { 21. } else { 15. }))
                .text_color(rgb(secondary))
                .truncate()
                .child(name.to_owned())
        }))
}
