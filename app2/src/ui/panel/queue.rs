//! The virtualized queue tab, with GPUI drag and keyboard reordering.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, Context, Div, DragMoveEvent, FocusHandle, FontWeight, KeyDownEvent, ListOffset,
    ListState, Pixels, Role, Stateful, Window, div, list, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use super::{
    panel_icon_action,
    queue_motion::{Drag, HEADING_HEIGHT, QueueMotion, Row, queue_span, row_bounds, target_at},
    shared_listening::room_error,
};

use crate::{
    playback::QueueEntry,
    playlist::Media,
    ui::{
        MainView,
        assets::provider_mark,
        components::{
            Activate, button,
            content_state::empty_state,
            music::fluid_cover,
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::ScrollSurface,
            track_row,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::{artwork::Seed, tokens as fluid},
        music::detail::hero_motion::painted_fragment,
        player::PlayerBar,
        playlist::{
            artwork::track_cover,
            popup::{MenuKind, track_context_menu},
        },
        theme::{
            ACCENT, ELEVATED, PLAYER_PANEL_CURRENT, PLAYER_PANEL_HOVER, playlist,
            playlist::metrics, secondary,
        },
        workspace::Page,
    },
};

const QUEUE_ROW_HEIGHT: f32 = 31.;
pub(super) const FLUID_QUEUE_ROW_HEIGHT: f32 = 48.;
const FLUID_QUEUE_COVER: f32 = 32.;
const DRAG_GRAB_Y: f32 = 14.;

impl MainView {
    #[cfg(feature = "capture")]
    pub fn queue_item_bounds_for_capture(
        &self,
        index: usize,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.panel.queue_list.bounds_for_item(index)
    }

    #[cfg(feature = "capture")]
    pub fn queue_order_for_capture(&self, cx: &gpui::App) -> Vec<(usize, String)> {
        let bar = self.player.read(cx);
        (0..bar.queue_len())
            .filter_map(|index| bar.queued(index))
            .map(|(id, entry)| (id, entry.track.title.clone()))
            .collect()
    }

    #[cfg(feature = "capture")]
    pub fn sample_queue_motion_for_capture(&self, ms: u64, cx: &mut Context<Self>) {
        self.panel
            .queue_motion
            .borrow_mut()
            .sample(std::time::Duration::from_millis(ms));
        cx.notify();
    }

    #[cfg(feature = "capture")]
    pub fn queue_drag_for_capture(&self) -> Option<(usize, Option<usize>)> {
        self.panel
            .queue_motion
            .borrow()
            .drag
            .map(|drag| (drag.row.id, drag.target))
    }

    #[cfg(feature = "capture")]
    pub fn queue_appearance_for_capture(&self, id: usize) -> f32 {
        let motion = self.panel.queue_motion.borrow();
        motion.appearance(id, motion.now(), self.reduced_motion)
    }

    #[cfg(feature = "capture")]
    pub fn queue_removal_for_capture(&self, id: usize, window: &Window) -> (f32, Option<f32>) {
        (
            self.panel
                .queue_motion
                .borrow()
                .exits
                .painted_alpha(queue_span(id)),
            window
                .rendered_span(queue_span(id))
                .map(|bounds| bounds.top().into()),
        )
    }

    #[cfg(feature = "capture")]
    pub fn queue_last_item_bottom_for_capture(&self) -> Option<gpui::Pixels> {
        let last = self.panel.queue_list.item_count().checked_sub(1)?;
        self.queue_item_bounds_for_capture(last)
            .map(|bounds| bounds.bottom())
    }

    #[cfg(feature = "capture")]
    pub fn queue_viewport_for_capture(&self) -> gpui::Bounds<gpui::Pixels> {
        self.panel.queue_list.viewport_bounds()
    }

    #[cfg(feature = "capture")]
    pub fn press_queue_jump_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.queue_jump_to_current(window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn queue_jump_state_for_capture(&self, cx: &gpui::App) -> serde_json::Value {
        let bar = self.player.read(cx);
        let index = bar.current_index();
        let viewport = self.panel.queue_list.viewport_bounds();
        let offset = self.panel.queue_list.logical_scroll_top();
        let row = index.and_then(|index| self.panel.queue_list.bounds_for_item(index));
        serde_json::json!({
            "index": index,
            "position": bar.position(),
            "first_item": offset.item_ix,
            "queue_len": bar.queue_len(),
            "row_visible": row.is_some_and(|row|
                row.top() >= viewport.top() && row.bottom() <= viewport.bottom()
            ),
            "row_top_dip": row.map(|row| f32::from(row.top() - viewport.top())),
        })
    }

    pub(super) fn queue_section(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let room = self.shared_room_panel_state();
        if self.panel.room.open {
            return self.shared_room_section(room, window, cx);
        }
        let entry = self.shared_room_entry(room.status, cx);
        if let Some(queue) = self.shared_room_queue() {
            return self.shared_room_queue_section(queue, entry, room.error, cx);
        }
        let player = self.player.read(cx);
        let entries = player.queue_len();
        let clear = player.has_queued_next().then(|| {
            let revision = player.queue_revision();
            let label = crate::tr!("queue.clear-upcoming");
            let id = "queue-clear-upcoming";
            let action = panel_icon_action(
                id,
                label,
                IconName::ListX,
                610,
                self.glass_controls(cx),
                true,
            );
            action
                .aria_description(crate::tr!("queue.clear-description"))
                .tooltip(guise::tooltip(label))
                .on_activate(cx.listener(move |view, _, window, cx| {
                    if !cx.has_active_drag()
                        && view
                            .player
                            .update(cx, |player, cx| player.clear_upcoming(revision, cx))
                    {
                        view.focus_panel(window, cx);
                    }
                }))
        });
        let on_playlist = self.music_page() == Page::Playlist;
        let jump = player.current_index().is_some().then(|| {
            panel_icon_action(
                "queue-jump-current",
                crate::tr!("queue.jump-to-current"),
                IconName::LocateFixed,
                611,
                self.glass_controls(cx),
                true,
            )
            .tooltip(guise::tooltip(crate::tr!("queue.jump-to-current")))
            .on_activate(cx.listener(|view, _, window, cx| view.queue_jump_to_current(window, cx)))
        });
        let short = window.viewport_size().height < px(500.);
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(fluid::space::XS))
            .child(div().flex_1().min_w_0().child(self.autoplay_control(cx)))
            .children(jump)
            .children(clear);
        let one_row =
            short && self.panel_replaces_page(window) && window.viewport_size().width >= px(660.);
        let toolbar = if one_row {
            div()
                .flex()
                .items_center()
                .gap(px(fluid::space::SM))
                .child(entry.max_w(px(248.)).min_w_0().flex_none())
                .child(toolbar.flex_1().min_w_0())
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(fluid::space::XS))
                .child(entry)
                .child(toolbar)
        };
        let mut body = div()
            .id("right-panel-queue-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(fluid::space::MD))
            .pb(px(fluid::space::SM))
            .pt(px(if short {
                fluid::space::XS
            } else {
                fluid::space::SM
            }))
            .child(toolbar.flex_none())
            .children(room.error.map(room_error))
            .children(self.queue_recommendation_controls(cx));
        let leaving = !self.reduced_motion
            && !cx.reduce_motion()
            && !self.panel.queue_motion.borrow().exits.is_empty();
        if entries == 0 && !leaving {
            body = body.child(empty_state(
                "right-panel-queue-empty",
                crate::tr!("queue.empty"),
                Some(crate::tr!("queue.add-instruction")),
                IconName::ListMusic,
                cx,
            ));
        } else {
            body = body.child(self.queue_rows(entries, on_playlist, cx));
        }
        body.into_any_element()
    }

    pub(super) fn queue_jump_to_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.player.read(cx).current_index() else {
            return;
        };
        let Some(id) = self.player.read(cx).queued(index).map(|(id, _)| id) else {
            return;
        };
        self.panel.queue_list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
        let mut motion = self.panel.queue_motion.borrow_mut();
        let now = motion.now();
        motion.flash(id, now);
        drop(motion);
        if let Some(focus) = self.panel.queue_focus.get(index).cloned() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn queue_rows(&self, count: usize, on_playlist: bool, cx: &Context<Self>) -> Stateful<Div> {
        let bar = self.player.downgrade();
        let view = cx.entity().downgrade();
        let player = self.player.read(cx);
        let current_index = player.current_index();
        let revision = player.queue_revision();
        let reduced = self.reduced_motion || cx.reduce_motion();
        let motion = self.panel.queue_motion.clone();
        let now = motion.borrow().now();
        let list_state = self.panel.queue_list.clone();
        let panel_focus = self.panel.focus.clone();
        let row_focuses = self.panel.queue_focus.handles();
        let style = track_row::Style::new(cx, self.fluid_high_contrast(cx));
        let controls = self.glass_controls(cx);
        motion
            .borrow_mut()
            .prepare(now, cx.has_active_drag(), revision, current_index);
        motion.borrow_mut().observe_entries(
            player.queue_replacement_revision(),
            player.next_queue_entry_id(),
            now,
        );
        let line = motion.borrow().drag.and_then(|drag| {
            let target = drag.target?;
            let bounds = row_bounds(&list_state, target, current_index)?;
            let viewport = list_state.viewport_bounds();
            let y = if target > drag.row.index {
                bounds.bottom() - drag.height
            } else {
                bounds.top()
            };
            (viewport.top() <= y && y < viewport.bottom()).then_some(y - viewport.top())
        });
        let outro = {
            let motion = motion.borrow();
            (!motion.exits.is_empty()).then(|| {
                motion
                    .exits
                    .layer_at(!reduced, motion.sample_time())
                    .into_any_element()
            })
        };
        div()
            .id("player-queue-list")
            .accessibility_id("player-queue-list")
            .role(Role::ListBox)
            .aria_label(crate::tr!("queue.tracks"))
            .aria_size_of_set(count)
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .overflow_hidden()
            .on_drag_move({
                let motion = motion.clone();
                let list = list_state.clone();
                move |event: &DragMoveEvent<Row>, window, cx| {
                    let row = *event.drag(cx);
                    let mut motion = motion.borrow_mut();
                    if let Some(drag) = motion.drag.as_mut().filter(|drag| drag.row.id == row.id) {
                        drag.target = target_at(&list, row, event.event.position);
                        window.refresh();
                    }
                }
            })
            .on_drop({
                let motion = motion.clone();
                let list = list_state.clone();
                let bar = bar.clone();
                move |row: &Row, window, cx| {
                    let Some(drag) = motion.borrow_mut().drag.take() else {
                        return;
                    };
                    let pointer = window.mouse_position();
                    let Some(target) = target_at(&list, *row, pointer) else {
                        return;
                    };
                    if bar
                        .update(cx, |bar, cx| {
                            bar.move_upcoming(row.revision, row.id, row.index, target, cx)
                        })
                        .unwrap_or(false)
                    {
                        let mut motion = motion.borrow_mut();
                        let now = motion.now();
                        motion.commit(drag, target, &list, pointer.y, now);
                    }
                }
            })
            .child(FluidScrollViewport::new(
                list(list_state.clone(), move |index, window, cx| {
                    bar.update(cx, |bar, cx| {
                        let Some((id, entry)) = bar.queued(index) else {
                            return div().into_any_element();
                        };
                        let phase = QueuePhase::at(index, current_index);
                        let current = phase == QueuePhase::Current;
                        let playable = entry.is_playable();
                        let data = Row {
                            id,
                            index,
                            revision,
                            current: current_index,
                        };
                        let (offset, moving) = motion.borrow_mut().offset(data, now, reduced);
                        let appearance = motion.borrow().appearance(id, now, reduced);
                        let flash = motion.borrow().flash_strength(id, now, reduced);
                        if (moving || appearance < 1. || flash > 0.)
                            && window.is_visible()
                            && window.is_window_active()
                        {
                            window.request_animation_frame();
                        }
                        let lifted = motion.borrow().drag.is_some_and(|drag| drag.row.id == id);
                        let row = render_queue_row(
                            entry,
                            (id, index),
                            count,
                            phase,
                            on_playlist,
                            Some(style),
                            Some(cx),
                        )
                        .when(playable, |row| {
                            row.on_activate(cx.listener(move |bar, _, _, cx| {
                                bar.command(cx, |playback| playback.play_queued(index))
                            }))
                        })
                        .when(flash > 0., move |row| {
                            let base = if current { style.fill().a } else { 0. };
                            row.bg(style.fill().alpha(base + (0.45 - base) * flash))
                        })
                        .relative()
                        .top(offset - px(8. * (1. - appearance)))
                        .opacity(0.30 + 0.70 * appearance)
                        .when(lifted, |row| row.opacity(0.));
                        let row = row.when_some(row_focuses.get(&id), |row, focus| {
                            row.track_focus(&focus.clone().tab_index(620 + index as isize))
                        });
                        let like = view
                            .update(cx, |view, cx| {
                                view.like_control(
                                    ("queue-like", id),
                                    620 + index as isize,
                                    &entry.playlist,
                                    &entry.track,
                                    cx,
                                )
                            })
                            .ok();
                        let row = row.children(like);
                        let row = row.when(data.can_move(), |row| {
                            let deletion = DeleteUpcoming {
                                motion: motion.clone(),
                                list: list_state.clone(),
                                panel_focus: panel_focus.clone(),
                                row_focuses: row_focuses.clone(),
                                animated: !reduced,
                            };
                            let motion = motion.clone();
                            let list = list_state.clone();
                            let preview = DragPreview {
                                title: entry.track.title.clone(),
                                artist: entry.track.artist.clone(),
                                artwork: entry.track.artwork.clone(),
                                seed: Seed::queue_track(&entry.playlist, &entry.track),
                                width: Pixels::ZERO,
                                height: px(FLUID_QUEUE_ROW_HEIGHT),
                                shift: Pixels::ZERO,
                                style,
                                reduced,
                            };
                            let label = crate::tr!("queue.remove-upcoming");
                            let remove = ControlVariant::GhostIcon
                                .paint(
                                    button(
                                        ("queue-remove-upcoming", id),
                                        label,
                                        620 + index as isize,
                                    )
                                    .size(px(24.))
                                    .flex_none()
                                    .justify_center()
                                    .child(Icon::new(IconName::Trash).pixel_size(px(13.))),
                                    controls,
                                    ControlState::default(),
                                )
                                .tooltip(guise::tooltip(label))
                                .on_activate(cx.listener({
                                    let deletion = deletion.clone();
                                    move |bar, _, window, cx| {
                                        cx.stop_propagation();
                                        deletion.apply(bar, data, window, cx);
                                    }
                                }));
                            row.child(remove)
                                .on_drag(data, move |row, offset, window, cx| {
                                    let Some(bounds) = row_bounds(&list, row.index, row.current)
                                    else {
                                        return cx.new(|_| preview.clone());
                                    };
                                    motion.borrow_mut().drag = Some(Drag {
                                        row: *row,
                                        height: bounds.size.height,
                                        cursor_offset: px(DRAG_GRAB_Y),
                                        target: target_at(&list, *row, window.mouse_position()),
                                    });
                                    cx.new(|_| DragPreview {
                                        width: bounds.size.width,
                                        height: bounds.size.height,
                                        shift: offset.y - px(DRAG_GRAB_Y),
                                        ..preview.clone()
                                    })
                                })
                                .on_key_down(cx.listener(
                                    move |bar, event: &KeyDownEvent, window, cx| {
                                        let key = &event.keystroke;
                                        if key.key == "delete"
                                            && !key.modifiers.modified()
                                            && !event.is_held
                                        {
                                            deletion.apply(bar, data, window, cx);
                                            return;
                                        }
                                        if !key.modifiers.alt {
                                            return;
                                        }
                                        let target = match key.key.as_str() {
                                            "up" => index.checked_sub(1),
                                            "down" => Some(index + 1),
                                            _ => None,
                                        };
                                        if let Some(target) = target
                                            && bar.move_upcoming(revision, id, index, target, cx)
                                        {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                        });
                        let context_list = list_state.clone();
                        let row = track_context_menu(
                            row,
                            MenuKind::QueueTrack {
                                index,
                                id,
                                revision,
                                removable: data.can_move() && !bar.in_shared_room(),
                            },
                            view.clone(),
                            move || row_bounds(&context_list, index, current_index),
                        )
                        .when(data.can_move(), |row| {
                            row.aria_keyshortcuts("Shift+F10 Alt+ArrowUp Alt+ArrowDown Delete")
                        });
                        let row = if !reduced && data.can_move() {
                            painted_fragment(row, queue_span(id), None)
                        } else {
                            row.into_any_element()
                        };
                        let heading = if current {
                            Some(("queue-now-playing", crate::tr!("player.now-playing")))
                        } else if current_index.is_some_and(|current| index == current + 1) {
                            Some(("queue-up-next", crate::tr!("queue.up-next")))
                        } else {
                            None
                        };
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .children(heading.map(|(id, label)| {
                                div()
                                    .id(id)
                                    .accessibility_id(id)
                                    .role(Role::Heading)
                                    .aria_label(label)
                                    .px(px(9.))
                                    .h(px(HEADING_HEIGHT))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .text_size(px(fluid::text::CAPTION))
                                    .text_color(track_row::Style::secondary(style))
                                    .child(label)
                            }))
                            .child(row)
                            .into_any_element()
                    })
                    .unwrap_or_else(|_| div().into_any_element())
                })
                .size_full(),
                ScrollSurface::VirtualList(self.panel.queue_list.clone()),
                true,
                Density::Panel,
            ))
            .children(outro)
            .when_some(line, |list, top| {
                list.child(
                    div()
                        .absolute()
                        .top(top)
                        .left(px(8.))
                        .right(px(8.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(style.title(true)),
                )
            })
    }
}

impl MainView {
    pub(in crate::ui) fn remove_queue_menu_entry(
        &mut self,
        index: usize,
        id: usize,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let deletion = DeleteUpcoming {
            motion: self.panel.queue_motion.clone(),
            list: self.panel.queue_list.clone(),
            panel_focus: self.panel.focus.clone(),
            row_focuses: self.panel.queue_focus.handles(),
            animated: !self.reduced_motion && !cx.reduce_motion(),
        };
        self.player.update(cx, |bar, cx| {
            let row = Row {
                index,
                id,
                revision,
                current: bar.current_index(),
            };
            deletion.apply(bar, row, window, cx);
        });
    }
}

#[derive(Clone)]
struct DeleteUpcoming {
    motion: Rc<RefCell<QueueMotion>>,
    list: ListState,
    panel_focus: FocusHandle,
    row_focuses: Rc<HashMap<usize, FocusHandle>>,
    animated: bool,
}

impl DeleteUpcoming {
    fn apply(
        &self,
        bar: &mut PlayerBar,
        row: Row,
        window: &mut Window,
        cx: &mut Context<PlayerBar>,
    ) {
        if cx.has_active_drag() {
            return;
        }
        let viewport = self.list.viewport_bounds();
        let visible = |index| {
            row_bounds(&self.list, index, row.current)
                .is_some_and(|bounds| bounds.intersects(&viewport))
        };
        let neighbor_focus = [Some(row.index + 1), row.index.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter(|&index| visible(index))
            .filter_map(|index| bar.queued(index))
            .find_map(|(id, _)| self.row_focuses.get(&id).cloned());
        let outgoing = row_bounds(&self.list, row.index, row.current)
            .filter(|_| self.animated && window.rendered_span(queue_span(row.id)).is_some());
        let neighbors = if outgoing.is_some() {
            (row.index + 1..self.list.item_count())
                .take_while(|&index| visible(index))
                .filter_map(|index| bar.queued(index).map(|(id, _)| (index, id)))
                .collect()
        } else {
            Vec::new()
        };
        if !bar.remove_upcoming(row.revision, row.id, row.index, cx) {
            return;
        }
        if let Some(bounds) = outgoing {
            let mut motion = self.motion.borrow_mut();
            let now = motion.now();
            motion.remove(row.id, bounds.size.height, neighbors, now);
        }
        window.focus(neighbor_focus.as_ref().unwrap_or(&self.panel_focus), cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}

#[derive(Clone)]
struct DragPreview {
    title: String,
    artist: String,
    artwork: Option<String>,
    seed: Seed,
    width: Pixels,
    height: Pixels,
    shift: Pixels,
    style: track_row::Style,
    reduced: bool,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let scale = if self.reduced { 1. } else { 1.02 };
        let tile = div()
            .w(self.width * scale)
            .h(self.height * scale)
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(9.))
            .rounded(px(track_row::RADIUS))
            .relative()
            .top(self.shift)
            .border_1()
            .border_color(self.style.title(true).alpha(0.65))
            .bg(rgb(ELEVATED))
            .shadow_sm()
            .child(fluid_cover(
                self.artwork.as_deref(),
                Some(self.seed),
                FLUID_QUEUE_COVER,
                4.,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(fluid::text::BODY))
                            .text_color(self.style.title(false))
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(fluid::text::CAPTION))
                            .text_color(self.style.secondary())
                            .child(self.artist.clone()),
                    ),
            );
        div().child(tile)
    }
}

#[cfg(feature = "capture")]
pub(in crate::ui) fn queue_row(
    entry: &QueueEntry,
    index: usize,
    count: usize,
    current: bool,
    on_playlist: bool,
    fluid: Option<track_row::Style>,
) -> Stateful<Div> {
    render_queue_row(
        entry,
        (index, index),
        count,
        if current {
            QueuePhase::Current
        } else {
            QueuePhase::Upcoming
        },
        on_playlist,
        fluid,
        None,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueuePhase {
    Past,
    Current,
    Upcoming,
}

impl QueuePhase {
    fn at(index: usize, current: Option<usize>) -> Self {
        match current {
            Some(current) if index < current => Self::Past,
            Some(current) if index == current => Self::Current,
            _ => Self::Upcoming,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Past => crate::tr!("queue.played"),
            Self::Current => crate::tr!("player.current-track"),
            Self::Upcoming => crate::tr!("queue.up-next"),
        }
    }
}

fn render_queue_row(
    entry: &QueueEntry,
    (id, index): (usize, usize),
    count: usize,
    phase: QueuePhase,
    on_playlist: bool,
    fluid: Option<track_row::Style>,
    cx: Option<&Context<PlayerBar>>,
) -> Stateful<Div> {
    use crate::ui::{components::entity_link, playlist::navigation};
    let current = phase == QueuePhase::Current;
    let playable = entry.is_playable();
    let title = &entry.track.title;
    let provider = match &entry.track.media {
        Some(Media::Provider { provider, .. }) => Some(*provider),
        Some(Media::File(_)) => None,
        _ => entry.playlist.provider(),
    };
    let source = provider
        .map(|provider| provider.display_name())
        .or_else(|| {
            matches!(&entry.track.media, Some(Media::File(_)))
                .then(|| crate::tr!("library.on-computer"))
        });
    let artist = ((fluid.is_some() || on_playlist) && !entry.track.artist.trim().is_empty())
        .then_some(entry.track.artist.as_str());
    let origins: Vec<_> = entry
        .recommendations
        .iter()
        .map(|origin| format!("{} · {}", origin.provider.display_name(), origin.playlist))
        .collect();
    let mut label = format!("{}. {title}", index + 1);
    if !origins.is_empty() {
        label.push_str(" · ");
        label.push_str(crate::tr!("queue.from-collections"));
        label.push_str(" · ");
        label.push_str(&origins.join(" / "));
    }
    let (selected, hover, meta) = if on_playlist {
        (
            playlist::PLAYING,
            playlist::HOVER,
            rgb(playlist::INK_SECONDARY).into(),
        )
    } else {
        (PLAYER_PANEL_CURRENT, PLAYER_PANEL_HOVER, secondary())
    };
    let description = [
        Some(phase.label()),
        artist,
        source,
        (!playable).then(|| crate::tr!("queue.unavailable-item")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let tint = if on_playlist {
        playlist::SIGNAL
    } else {
        ACCENT
    };
    let marker = |ink| {
        let icon = if !playable {
            IconName::CircleAlert
        } else {
            match phase {
                QueuePhase::Current => IconName::AudioLines,
                QueuePhase::Past => IconName::History,
                QueuePhase::Upcoming => IconName::Grip,
            }
        };
        let hint = match phase {
            QueuePhase::Upcoming if playable => crate::tr!("queue.reorder-hint"),
            _ if !playable => crate::tr!("queue.unavailable-item"),
            _ => phase.label(),
        };
        div()
            .id(("queue-phase-marker", id))
            .size(px(metrics::GLYPH))
            .flex_none()
            .tooltip(guise::tooltip(hint))
            .child(Icon::new(icon).pixel_size(px(metrics::GLYPH)).color(ink))
    };
    let row = button(("player-queue-entry", id), label, 620 + index as isize)
        .role(Role::ListBoxOption)
        .aria_selected(current)
        .aria_position_in_set(index)
        .aria_size_of_set(count)
        .w_full()
        .aria_description(description);
    let row = if let Some(style) = fluid {
        let cover = fluid_cover(
            entry.track.artwork.as_deref(),
            Some(Seed::queue_track(&entry.playlist, &entry.track)),
            FLUID_QUEUE_COVER,
            4.,
        );
        let play = cx.filter(|_| playable).map(|cx| {
            style
                .cover_play_button(
                    format!("queue-cover-play-{id}"),
                    crate::trf!("queue.play-title", title),
                    620 + index as isize,
                    FLUID_QUEUE_COVER,
                )
                .on_activate(cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.command(cx, |playback| playback.play_queued(index));
                }))
        });
        style
            .surface(style.interaction(row), current)
            .relative()
            .min_h(px(FLUID_QUEUE_ROW_HEIGHT))
            .px(px(9.))
            .gap(px(9.))
            .when(play.is_some(), |row| row.group(track_row::HOVER_GROUP))
            .child(cover.children(play))
    } else {
        row.min_h(px(QUEUE_ROW_HEIGHT))
            .px(px(6.))
            .gap(px(7.))
            .rounded(px(playlist::RADIUS))
            .border_2()
            .when(current, |row| row.bg(rgb(selected)))
            .hover(move |row| row.bg(rgb(hover)))
            .when(on_playlist, |row| {
                row.min_h(px(metrics::LIST_ROW))
                    .px(px(metrics::PAD))
                    .gap(px(metrics::PAD))
                    .child(
                        track_cover(entry.track.artwork.as_deref(), metrics::THUMB)
                            .bg(rgb(playlist::PAPER)),
                    )
            })
            .when(!on_playlist, |row| row.child(marker(rgb(tint).into())))
    };
    let meta = fluid.map_or(meta, track_row::Style::secondary);
    let title_node = div()
        .truncate()
        .text_size(px(12.))
        .when_some(fluid, |title, style| {
            title
                .text_size(px(fluid::text::BODY))
                .text_color(if phase == QueuePhase::Past || !playable {
                    style.secondary()
                } else {
                    style.title(current)
                })
                .font_weight(if current {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
        });
    let order = 620 + index as isize;
    let title_node = if let Some(cx) = cx {
        entity_link::text_with(
            title_node,
            &format!("queue-track-{id}"),
            title,
            navigation::track_destination(&entry.playlist, &entry.track),
            order,
            PlayerBar::navigation_handler(cx),
        )
    } else {
        title_node.child(title.clone()).into_any_element()
    };
    let artist_node = artist.map(|artist| {
        let node = div().text_size(px(11.)).text_color(meta);
        if let Some(cx) = cx {
            let open = PlayerBar::navigation_handler(cx);
            entity_link::artist_list(
                node,
                &format!("queue-artist-{id}"),
                order,
                navigation::artists(&entry.playlist, &entry.track),
                |node, id, name, destination, order| {
                    entity_link::text_with(node, id, name, Some(destination), order, open.clone())
                },
            )
        } else {
            node.truncate().child(artist.to_owned())
        }
    });
    let origin_detail = (!origins.is_empty()).then(|| origins.join("  ·  "));
    row.when(origin_detail.is_some(), |row| row.py(px(4.)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(title_node)
                .children(artist_node)
                .children(origin_detail.map(|detail| {
                    div()
                        .id(("queue-origin-detail", id))
                        .truncate()
                        .tooltip(guise::tooltip(detail.clone()))
                        .text_size(px(fluid::text::CAPTION))
                        .text_color(meta)
                        .child(detail)
                })),
        )
        .when_some(fluid, |row, style| {
            row.children(provider.map(|provider| {
                div()
                    .id(("queue-provider-mark", id))
                    .flex_none()
                    .tooltip(guise::tooltip(provider.display_name()))
                    .child(provider_mark(provider, 13.))
            }))
            .child(marker(if current && playable {
                style.title(true)
            } else {
                meta
            }))
        })
        .when(fluid.is_none() && on_playlist && current, |row| {
            row.child(marker(rgb(tint).into()))
        })
}
