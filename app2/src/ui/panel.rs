//! The playback queue, track details and lyrics in the right panel.
//!
//! The panel is a separate surface of the workspace. It never changes the
//! route and keeps its state in the profile, not in the page history.

mod queue;
mod queue_motion;
mod resize;
mod shared_listening;
mod track;
#[cfg(feature = "capture")]
pub(super) use queue::queue_row;

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, FocusHandle, IntoElement, KeyDownEvent,
    ListAlignment, ListState, Role, ScrollHandle, Stateful, Task, Window, div, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    storage::{LocalChange, PanelChange, PanelTab, Store},
    ui::{
        MainView,
        components::{Activate, button, paint_section_tab},
        design_system::{
            controls::{ControlDensity, ControlState, ControlVariant},
            materials::Material,
            motion::{MOTION, out_quad},
        },
        fluid_glass::{
            Dock, DockSurface,
            tokens::{self, size, space},
        },
        workspace::Page,
    },
};

const WIDTH: f32 = 320.;
/// From this window width the panel takes its own column beside the page.
/// In narrower Fluid Glass windows the panel shares the workspace surface.
const INLINE_MIN_WIDTH: f32 = 1440.;
const DOCK_CONTENT_REVEAL_START: f32 = 0.30;
const DOCK_CONTENT_REVEAL_RANGE: f32 = 0.55;
const TAB_GROUP: isize = 590;
const ACTION_GLYPH_SIZE: f32 = 18.;
const TABS: [PanelTab; 3] = [PanelTab::Queue, PanelTab::Track, PanelTab::Lyrics];

fn tab_label(tab: PanelTab) -> &'static str {
    match tab {
        PanelTab::Queue => crate::tr!("panel.queue"),
        PanelTab::Track => crate::tr!("panel.track"),
        PanelTab::Lyrics => crate::tr!("panel.lyrics"),
    }
}

pub(super) fn inline(window: &Window) -> bool {
    f32::from(window.viewport_size().width) >= INLINE_MIN_WIDTH
}

fn panel_icon_action(
    id: &'static str,
    label: &'static str,
    glyph: IconName,
    order: isize,
    material: Material,
    enabled: bool,
) -> Stateful<Div> {
    let button = button(id, label, order)
        .size(px(size::SM))
        .flex_none()
        .justify_center()
        .child(Icon::new(glyph).pixel_size(px(ACTION_GLYPH_SIZE)));
    ControlVariant::GhostIcon
        .paint(
            button,
            material,
            ControlState {
                disabled: !enabled,
                ..ControlState::default()
            },
        )
        .when(!enabled, |button| {
            button
                .opacity(0.5)
                .aria_description(crate::tr!("status.unavailable"))
                .tab_stop(false)
                .cursor_default()
        })
}

impl MainView {
    /// The width an open docked panel takes from the page.
    pub(super) fn docked_panel_width(&self, window: &Window) -> f32 {
        self.docked_panel_surface(window).width
    }

    pub(super) fn docked_panel_surface(&self, window: &Window) -> DockSurface {
        if inline(window) {
            self.panel.dock.surface(self.right_panel_width(window))
        } else {
            DockSurface::default()
        }
    }

    pub(super) fn prepare_panel_geometry(&mut self, window: &Window, cx: &Context<Self>) {
        #[cfg(feature = "capture")]
        let sample = self.panel.dock_sample;
        #[cfg(not(feature = "capture"))]
        let sample: Option<Duration> = None;
        self.prepare_inspector_scroll(cx);
        let open = self.panel.open && inline(window);
        let animate = !self.reduced_motion
            && !cx.reduce_motion()
            && !self.fluid_high_contrast(cx)
            && inline(window)
            && (sample.is_some()
                || (self.capture_time.is_none()
                    && window.is_visible()
                    && window.is_window_active()));
        let now = sample.unwrap_or_else(|| self.panel.dock_clock.elapsed());
        let changing_dock = self.panel.dock.frame(open, now, animate);
        if changing_dock || self.reduced_motion || cx.reduce_motion() || self.fluid_high_contrast(cx) {
            self.panel.inspector = track::InspectorTransition::default();
        }
        if changing_dock && sample.is_none() {
            window.request_animation_frame();
        }
    }

    #[cfg(feature = "capture")]
    pub fn sample_fluid_glass_dock_for_capture(
        &mut self,
        wall: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.panel.dock_sample = wall;
        cx.notify();
    }

    fn right_panel_width(&self, window: &Window) -> f32 {
        if inline(window) {
            self.panel.resize.width(window, WIDTH)
        } else {
            WIDTH
        }
    }
}

pub(super) struct RightPanel {
    pub(super) open: bool,
    pub(super) tab: PanelTab,
    compact_suspended: bool,
    inspected_track: Option<crate::playback::QueueEntry>,
    follow_playing_track: bool,
    queue_list: ListState,
    queue_focus: super::components::focus_rows::FocusRows<usize>,
    queue_motion: std::rc::Rc<std::cell::RefCell<queue_motion::QueueMotion>>,
    room: shared_listening::RoomPanel,
    track_scroll: ScrollHandle,
    track_scroll_subject: Option<(crate::playlist::PlaylistKey, String)>,
    inspector: track::InspectorTransition,
    resize: resize::Resize,
    dock: Dock,
    dock_clock: Instant,
    #[cfg(feature = "capture")]
    dock_sample: Option<Duration>,
    focus: FocusHandle,
    tab_focus: [FocusHandle; 3],
    return_focus: Option<FocusHandle>,
    load: Option<Task<()>>,
    save: Option<Task<()>>,
    pending: Option<PanelChange>,
    failed: bool,
}

impl RightPanel {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        Self {
            open: false,
            tab: PanelTab::Queue,
            compact_suspended: false,
            inspected_track: None,
            follow_playing_track: false,
            queue_list: ListState::new(0, ListAlignment::Top, px(100.)),
            queue_focus: Default::default(),
            queue_motion: Default::default(),
            room: shared_listening::RoomPanel::new(window, cx),
            track_scroll: ScrollHandle::new(),
            track_scroll_subject: None,
            inspector: track::InspectorTransition::default(),
            resize: resize::Resize::new(cx),
            dock: Dock::default(),
            dock_clock: Instant::now(),
            #[cfg(feature = "capture")]
            dock_sample: None,
            focus: cx.focus_handle(),
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            return_focus: None,
            load: None,
            save: None,
            pending: None,
            failed: false,
        }
    }

    pub(super) fn update_queue_list(&mut self, player: &super::player::PlayerBar, cx: &gpui::App) {
        let ids = (0..player.queue_len())
            .filter_map(|index| player.queued(index).map(|(id, _)| id))
            .collect();
        self.queue_focus.sync(
            &self.queue_list,
            ids,
            0,
            0,
            px(queue::FLUID_QUEUE_ROW_HEIGHT),
            cx,
        );
        self.queue_list.remeasure();
    }

    pub(super) fn discard_return_focus(&mut self, removed: &FocusHandle) {
        if self.return_focus.as_ref() == Some(removed) {
            self.return_focus = None;
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.save.is_some() || (self.pending.is_some() && !self.failed)
    }

    pub(super) fn has_failed(&self) -> bool {
        self.failed
    }
}

impl MainView {
    /// Read the saved openness and tab once at startup.
    pub(super) fn load_saved_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel.load.is_some() {
            return;
        }
        let task = cx.spawn(async move |view, cx| {
            let state = crate::runtime::database()
                .spawn(move || Store::open_default().and_then(|store| store.panel_state()))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.panel.load = None;
                match state {
                    Ok(state) => {
                        let pending = view.panel.pending.unwrap_or_default();
                        view.panel.open = pending.open.unwrap_or(state.open);
                        view.panel.tab = pending.tab.unwrap_or(state.tab);
                        view.panel.resize.restore_width(state.width_dip);
                        view.autoplay
                            .restore(pending.autoplay.unwrap_or(state.autoplay));
                        view.autoplay_player_changed(cx);
                        view.sync_panel_buttons(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        eprintln!("Не удалось прочитать состояние панели Mediadeka: {error}");
                    }
                }
                view.start_panel_writer(cx);
                view.finish_shutdown(cx);
            });
        });
        self.panel.load = Some(task);
    }

    pub(super) fn panel_is_open_on_queue(&self) -> bool {
        self.panel.open && self.panel.tab == PanelTab::Queue
    }

    pub(super) fn panel_replaces_page(&self, window: &Window) -> bool {
        self.panel.open && !inline(window) && !self.panel.compact_suspended
    }

    pub(super) fn suspend_panel_for_entity(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.panel_replaces_page(window) {
            if self.panel.room.open {
                self.panel.room.dismiss(cx);
            }
            self.panel.compact_suspended = true;
            self.panel.return_focus = None;
            self.focus_workspace_page();
            cx.notify();
        }
    }

    pub(super) fn remember_inspector_subject(&mut self) {
        if self.panel.open
            && self.panel.tab == PanelTab::Track
            && !self.panel.follow_playing_track
            && let Some((key, revision, index, track)) = self.selected_playlist_track()
        {
            self.panel.inspected_track = Some(crate::playback::QueueEntry {
                playlist: key.clone(),
                playlist_revision: revision,
                index,
                track: track.clone(),
                recommendations: Vec::new(),
            });
        }
    }

    pub(super) fn clear_inspector_subject(&mut self) {
        self.panel.inspected_track = None;
    }

    pub(in crate::ui) fn panel_follows_playing_track(&self) -> bool {
        self.panel.follow_playing_track
    }

    fn panel_shows_playing_track(&self) -> bool {
        self.panel.open
            && self.panel.tab == PanelTab::Track
            && (self.panel.follow_playing_track
                || self.panel.inspected_track.is_none() && self.selected_playlist_track().is_none())
    }

    pub(super) fn leave_panel_page(&mut self, cx: &mut Context<Self>) {
        self.panel.return_focus = None;
        self.set_panel_open(false, cx);
        self.sync_panel_buttons(cx);
    }

    pub(super) fn panel_contains_focus(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.panel.open && self.panel.focus.contains_focused(window, cx)
    }

    pub(super) fn focus_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.panel.focus, cx);
    }

    pub(super) fn toggle_queue_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_queue_panel_with_return_focus(None, window, cx);
    }

    pub(super) fn toggle_queue_panel_from_home(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_queue_panel_with_return_focus(window.focused(cx), window, cx);
    }

    fn toggle_queue_panel_with_return_focus(
        &mut self,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let leaving_listening = self.listening.mode().is_some();
        if leaving_listening {
            self.set_listening_mode(None, window, cx);
        }
        if self.panel_is_open_on_queue()
            && (inline(window) || !self.panel.compact_suspended)
            && !leaving_listening
        {
            self.close_panel(window, cx);
        } else {
            self.dismiss_playlist_overlay(window, cx);
            self.open_panel(PanelTab::Queue, true, window, cx);
            self.panel.return_focus =
                Some(return_focus.unwrap_or_else(|| self.player.read(cx).queue_focus().clone()));
        }
    }

    pub(super) fn toggle_lyrics_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lyrics
            .update(cx, |lyrics, cx| lyrics.set_inspection(None, cx));
        if let Some(mode) = self.listening.mode() {
            use super::listening::ListeningMode::{Cover, Lyrics};
            self.set_listening_mode(
                Some(if mode == Lyrics { Cover } else { Lyrics }),
                window,
                cx,
            );
        } else if self.panel.open
            && self.panel.tab == PanelTab::Lyrics
            && (inline(window) || !self.panel.compact_suspended)
        {
            self.close_panel(window, cx);
        } else {
            self.open_panel(PanelTab::Lyrics, true, window, cx);
        }
    }

    pub(super) fn toggle_playing_track_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let leaving_listening = self.listening.mode().is_some();
        if leaving_listening {
            self.set_listening_mode(None, window, cx);
        }
        if !leaving_listening
            && self.panel_shows_playing_track()
            && (inline(window) || !self.panel.compact_suspended)
        {
            self.close_panel(window, cx);
        } else {
            self.dismiss_playlist_overlay(window, cx);
            self.panel.follow_playing_track = true;
            self.panel.inspector = track::InspectorTransition::default();
            self.open_panel(PanelTab::Track, true, window, cx);
        }
    }

    pub(in crate::ui) fn show_track_lyrics(
        &mut self,
        entry: crate::playback::QueueEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lyrics
            .update(cx, |lyrics, cx| lyrics.set_inspection(Some(entry), cx));
        self.open_panel(PanelTab::Lyrics, true, window, cx);
        self.panel.return_focus = Some(self.music.track_lyrics_focus.clone());
    }

    pub(in crate::ui) fn open_panel(
        &mut self,
        tab: PanelTab,
        move_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if move_focus && !self.panel_contains_focus(window, cx) {
            self.panel.return_focus = window.focused(cx);
        }
        self.set_panel_tab(tab, cx);
        self.set_panel_open(true, cx);
        if move_focus {
            self.focus_panel(window, cx);
        }
        self.sync_panel_buttons(cx);
        cx.notify();
    }

    pub(super) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.panel.open {
            return false;
        }
        let panel_had_focus = self.panel_contains_focus(window, cx);
        self.set_panel_open(false, cx);
        if let Some(focus) = self.panel.return_focus.take() {
            let focus = if focus == self.home.queue_focus
                && (self.music_page() != Page::Home || self.player.read(cx).queue_len() == 0)
            {
                self.player.read(cx).queue_focus().clone()
            } else {
                focus
            };
            window.focus(&focus, cx);
        } else if panel_had_focus {
            window.focus(&self.focus, cx);
        }
        self.sync_panel_buttons(cx);
        cx.notify();
        true
    }

    /// A selected playlist row appears in the track tab. A wide window also
    /// opens the panel; a narrow one leaves the page in place.
    pub(super) fn reveal_track_tab(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.panel.open && self.panel.tab == PanelTab::Lyrics {
            return;
        }
        self.set_panel_tab(PanelTab::Track, cx);
        if !self.panel.open && inline(window) {
            self.set_panel_open(true, cx);
        }
        self.sync_panel_buttons(cx);
        cx.notify();
    }

    fn set_panel_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        if self.panel.tab != tab {
            if self.panel.room.open {
                self.panel.room.dismiss(cx);
            }
            if tab != PanelTab::Track {
                self.panel.inspector = track::InspectorTransition::default();
            }
            self.panel.tab = tab;
            self.persist_panel(
                PanelChange {
                    tab: Some(tab),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn set_panel_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.panel.compact_suspended = false;
        if !open {
            if self.panel.room.open {
                self.panel.room.dismiss(cx);
            }
            self.clear_inspector_subject();
            self.panel.follow_playing_track = false;
            self.lyrics
                .update(cx, |lyrics, cx| lyrics.set_inspection(None, cx));
        }
        if self.panel.open != open {
            self.panel.open = open;
            if !open {
                self.finish_panel_drag(cx);
                self.panel.inspector = track::InspectorTransition::default();
            }
            self.persist_panel(
                PanelChange {
                    open: Some(open),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    pub(super) fn persist_panel(&mut self, change: PanelChange, cx: &mut Context<Self>) {
        self.settings_saved = false;
        self.panel.failed = false;
        self.panel
            .pending
            .get_or_insert_with(Default::default)
            .merge(change);
        self.start_panel_writer(cx);
    }

    pub(super) fn retry_panel_save(&mut self, cx: &mut Context<Self>) {
        if self.panel.save.is_some() || self.panel.pending.is_none() {
            return;
        }
        self.panel.failed = false;
        self.start_panel_writer(cx);
        cx.notify();
    }

    fn start_panel_writer(&mut self, cx: &mut Context<Self>) {
        if self.panel.pending.is_none()
            || self.panel.failed
            || self.panel.load.is_some()
            || self.panel.save.is_some()
        {
            return;
        }
        let task = cx.spawn(async move |view, cx| {
            loop {
                let change = match view.update(cx, |view, _| view.panel.pending.take()) {
                    Ok(Some(change)) => change,
                    _ => break,
                };
                let retry = change;
                let result = crate::runtime::database()
                    .spawn(move || {
                        Store::open_default()
                            .and_then(|store| store.write_local_change(LocalChange::Panel(change)))
                    })
                    .await;
                let Ok(more) = view.update(cx, |view, cx| {
                    let more = match result {
                        Ok(_) => {
                            view.settings_saved = true;
                            view.panel.pending.is_some()
                        }
                        Err(error) => {
                            eprintln!("Не удалось сохранить состояние панели Mediadeka: {error}");
                            view.panel.failed = true;
                            let pending = view.panel.pending.get_or_insert_with(Default::default);
                            pending.open = pending.open.or(retry.open);
                            pending.tab = pending.tab.or(retry.tab);
                            pending.autoplay = pending.autoplay.or(retry.autoplay);
                            pending.width_dip = pending.width_dip.or(retry.width_dip);
                            false
                        }
                    };
                    cx.notify();
                    more
                }) else {
                    break;
                };
                if !more {
                    break;
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.panel.save = None;
                view.finish_shutdown(cx);
            });
        });
        self.panel.save = Some(task);
    }

    pub(super) fn sync_panel_buttons(&mut self, cx: &mut Context<Self>) {
        let immersive = self.listening.mode();
        let queue = immersive.is_none() && self.panel_is_open_on_queue();
        let inspector = immersive.is_none() && self.panel_shows_playing_track();
        let panel_lyrics = self.panel.open && self.panel.tab == PanelTab::Lyrics;
        let lyrics_active = match immersive {
            Some(mode) => mode == super::listening::ListeningMode::Lyrics,
            None => panel_lyrics,
        };
        self.player.update(cx, |bar, cx| {
            bar.set_panel_activity(queue, lyrics_active, cx);
            bar.set_inspector_active(inspector, cx);
        });
        let lyrics_visible = self.listening.lyrics_requested() || panel_lyrics;
        self.lyrics.update(cx, |view, cx| {
            view.set_visibility(lyrics_visible, lyrics_active, cx)
        });
    }

    pub(super) fn right_panel(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let inline = inline(window);
        let dock = self.docked_panel_surface(window);
        let dock_width = dock.width;
        if !inline {
            self.reset_unavailable_panel_resize(window, cx);
        }
        let dock_wrapper = || {
            div()
                .relative()
                .h_full()
                .w(px(dock_width))
                .flex_none()
                .overflow_hidden()
        };
        if !self.panel.open || (!inline && self.panel.compact_suspended) {
            return (dock_width > 0.).then(|| dock_wrapper().into_any_element());
        }
        let page_panel = self.panel_replaces_page(window);
        let on_playlist = self.music_page() == Page::Playlist;
        let animate = !self.reduced_motion && !cx.reduce_motion() && !self.fluid_high_contrast(cx);
        let body = match self.panel.tab {
            PanelTab::Queue => self.queue_section(window, cx),
            PanelTab::Track => self.track_section(window, cx),
            PanelTab::Lyrics => self.lyrics.clone().into_any_element(),
        };
        let body_id = match self.panel.tab {
            PanelTab::Queue => "right-panel-queue",
            PanelTab::Track => "right-panel-track",
            PanelTab::Lyrics => "right-panel-lyrics",
        };
        let body_label = tab_label(self.panel.tab);
        let body = div()
            .id(body_id)
            .accessibility_id(body_id)
            .role(Role::Group)
            .aria_label(body_label)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(body);
        let panel = div()
            .id("right-panel")
            .accessibility_id("right-panel")
            .role(Role::Group)
            .aria_label(crate::tr!("panel.right"))
            .track_focus(&self.panel.focus)
            .tab_index(TAB_GROUP)
            .tab_group()
            .tab_stop(false)
            .flex_none()
            .when(page_panel, |panel| panel.w_full())
            .when(page_panel, |panel| panel.min_w_0().overflow_hidden())
            .when(!page_panel, |panel| {
                panel.w(px(self.right_panel_width(window)))
            })
            .h_full()
            .flex()
            .flex_col()
            .bg(gpui::transparent_black())
            .border_color(rgb(tokens::RULE))
            .when(!inline && !page_panel, |panel| {
                panel
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .occlude()
                    .shadow_lg()
            })
            .child(self.panel_header(
                page_panel.then_some(body_label), window.viewport_size().height < px(440.), cx,
            ))
            .child(body)
            .when(inline && dock.strength >= 1., |panel| {
                panel.relative().child(self.resize_handle(window, cx))
            });
        if inline {
            let content_alpha =
                out_quad((dock.strength - DOCK_CONTENT_REVEAL_START) / DOCK_CONTENT_REVEAL_RANGE);
            return Some(
                dock_wrapper()
                    .child(
                        panel
                            .absolute()
                            .top_0()
                            .right_0()
                            .opacity(content_alpha),
                    )
                    .into_any_element(),
            );
        }
        let panel = if !animate || on_playlist || page_panel {
            panel.into_any_element()
        } else {
            panel
                .with_animation(
                    "right-panel-entry",
                    Animation::new(MOTION.fast()),
                    |panel, value| panel.opacity(0.62 + 0.38 * value),
                )
                .into_any_element()
        };
        Some(panel)
    }

    fn panel_header(&self, title: Option<&'static str>, compact: bool, cx: &Context<Self>) -> Div {
        let divider = if self.fluid_high_contrast(cx) {
            gpui::Hsla::from(rgb(tokens::contrast::RULE))
        } else {
            gpui::Hsla::from(rgb(tokens::RULE)).alpha(0.55)
        };
        let glass = self.glass_controls(cx);
        let tabs = div()
            .id("right-panel-tabs")
            .accessibility_id("right-panel-tabs")
            .role(Role::TabList)
            .aria_label(crate::tr!("panel.modes"))
            .min_w_0()
            .flex()
            .flex_1()
            .gap(px(space::XS))
            .children(TABS.into_iter().enumerate().map(|(index, tab)| {
                let id = match tab {
                    PanelTab::Queue => "right-panel-tab-queue",
                    PanelTab::Track => "right-panel-tab-track",
                    PanelTab::Lyrics => "right-panel-tab-lyrics",
                };
                let selected = self.panel.tab == tab;
                let label = tab_label(tab);
                let focus = self.panel.tab_focus[index].clone();
                let control = button(id, label, TAB_GROUP + 1 + index as isize)
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
                    .track_focus(&focus)
                    .tab_stop(selected)
                    .min_w_0()
                    .flex_1()
                    .justify_center()
                    .relative();
                let control = ControlVariant::Tab.with_density(control, ControlDensity::Compact);
                paint_section_tab(control, glass, selected)
                    .text_size(px(tokens::text::CAPTION))
                    .child(div().min_w_0().truncate().child(label))
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.activate_panel_tab(index, window, cx);
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let target = match event.keystroke.key.as_str() {
                            "left" => (index + TABS.len() - 1) % TABS.len(),
                            "right" => (index + 1) % TABS.len(),
                            "home" => 0,
                            "end" => TABS.len() - 1,
                            _ => return,
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        view.activate_panel_tab(target, window, cx);
                    }))
            }));
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(if compact { size::SM + space::XS } else { size::LG + space::XS }))
            .px(px(space::SM))
            .gap(px(space::XS))
            .border_b_1()
            .border_color(divider)
            .when_some(title, |header, title| {
                header.child(
                    div()
                        .id("right-panel-title")
                        .accessibility_id("right-panel-title")
                        .role(Role::Heading)
                        .aria_label(title)
                        .min_w_0()
                        .max_w(px(112.))
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_size(px(tokens::text::CARD_TITLE))
                        .child(title),
                )
            })
            .child(tabs)
            .child(self.panel_close(cx))
    }

    fn activate_panel_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_panel_tab(TABS[index], cx);
        window.focus(&self.panel.tab_focus[index], cx);
        self.sync_panel_buttons(cx);
        cx.notify();
    }

    fn panel_close(&self, cx: &Context<Self>) -> AnyElement {
        let close = cx.listener(|view, _event: &(), window, cx| {
            view.close_panel(window, cx);
        });
        panel_icon_action(
            "right-panel-close",
            crate::tr!("panel.close"),
            IconName::X,
            594,
            self.glass_controls(cx),
            true,
        )
        .tooltip(guise::tooltip(crate::tr!("panel.close-shortcut")))
        .on_activate(close)
        .into_any_element()
    }
}

pub(in crate::ui) use track::playlist_track_artwork_span;

#[cfg(feature = "capture")]
impl MainView {
    pub fn show_panel_for_capture(
        &mut self,
        tab: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = match tab {
            "queue" => PanelTab::Queue,
            "track" => PanelTab::Track,
            "lyrics" => PanelTab::Lyrics,
            _ => return,
        };
        self.open_panel(tab, false, window, cx);
    }

    pub fn panel_load_pending_for_capture(&self) -> bool {
        self.panel.load.is_some()
    }

    pub fn panel_state_for_capture(&self) -> (bool, &'static str) {
        (
            self.panel.open,
            match self.panel.tab {
                PanelTab::Queue => "queue",
                PanelTab::Track => "track",
                PanelTab::Lyrics => "lyrics",
            },
        )
    }
}
