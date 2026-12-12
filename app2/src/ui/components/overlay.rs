//! Shared menu geometry, layering and controls for context menus and selectors.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, Div, Element, ElementId,
    FocusHandle, FontWeight, Global, GlobalElementId, HitboxBehavior, Hsla, InspectorElementId,
    IntoElement, KeyDownEvent, LayerFilter, LayoutId, MouseDownEvent, Pixels, Point, Role,
    ScrollHandle, SharedString, Size, SpanId, Stateful, Window, anchored, canvas, deferred, div,
    fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, size,
};
use guise::{Icon, IconName};

use crate::ui::{
    Escape, ShiftTab, Tab,
    design_system::{
        controls::{ControlState, ControlVariant},
        icons::{Glyph, animated_glyph},
        materials::Material,
        motion::{MOTION, Slide, out_cubic},
    },
    fluid_glass::tokens::{self, contrast, popover, size as targets, space, text},
};

use super::{Activate, button};

const WINDOW_INSET: f32 = space::XS;
const MENU_ICON_GAP: f32 = space::MD;
const MENU_MOTION: Duration = MOTION.fast();

#[derive(Clone, Copy)]
pub(in crate::ui) struct MenuMotion {
    enabled: bool,
    #[cfg(feature = "capture")]
    sample: Option<Duration>,
}

impl From<bool> for MenuMotion {
    fn from(enabled: bool) -> Self {
        Self {
            enabled,
            #[cfg(feature = "capture")]
            sample: None,
        }
    }
}

impl MenuMotion {
    #[cfg(feature = "capture")]
    pub(in crate::ui) fn sampled(mut self, sample: Option<Duration>) -> Self {
        self.sample = sample;
        self
    }

    fn animate(self, panel: Stateful<Div>, offset: Point<Pixels>) -> AnyElement {
        let id = Element::id(&panel).map(popover_span);
        if !self.enabled {
            #[cfg(feature = "capture")]
            return GlassPopover {
                child: Some(panel.into_any_element()),
                id,
                travel: None,
            }
            .into_any_element();
            #[cfg(not(feature = "capture"))]
            return panel.into_any_element();
        }
        #[cfg(feature = "capture")]
        if let Some(time) = self.sample {
            let progress = time.as_secs_f32() / MENU_MOTION.as_secs_f32();
            return menu_frame(panel, progress, offset).into_any_element();
        }
        let child = panel
            .with_animation(
                "editorial-menu-enter",
                Animation::new(MENU_MOTION),
                move |panel, progress| menu_frame(panel, progress, offset),
            )
            .into_any_element();
        GlassPopover {
            child: Some(child),
            id,
            travel: Some(offset),
        }
        .into_any_element()
    }
}

fn popover_span(id: ElementId) -> SpanId {
    let mut hasher = DefaultHasher::new();
    ("glass-popover", id).hash(&mut hasher);
    hasher.finish()
}

#[cfg(feature = "capture")]
impl crate::ui::MainView {
    pub fn glass_menu_bounds_for_capture(
        &self,
        id: &str,
        window: &Window,
    ) -> Option<Bounds<Pixels>> {
        window.rendered_span(popover_span(ElementId::Name(id.to_string().into())))
    }
}

fn menu_frame(panel: Stateful<Div>, progress: f32, offset: Point<Pixels>) -> Stateful<Div> {
    let settle = out_cubic(progress);
    panel.when(settle < 1., |panel| {
        panel
            .opacity(settle)
            .layer_translate(offset * (1. - settle))
    })
}

#[derive(Default)]
struct RegisteredPopovers(BTreeMap<(u64, SpanId), Point<Pixels>>);

impl Global for RegisteredPopovers {}

#[derive(Clone, Default)]
struct ClosingPopovers(Rc<RefCell<BTreeMap<SpanId, PopoverExit>>>);

struct PopoverExit {
    started: Instant,
    alpha: f32,
    travel: Point<Pixels>,
}

struct GlassPopover {
    child: Option<AnyElement>,
    id: Option<SpanId>,
    travel: Option<Point<Pixels>>,
}

impl IntoElement for GlassPopover {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for GlassPopover {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let mut child = self.child.take().unwrap();
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(id) = self.id {
            if let Some(travel) = self.travel.filter(|_| !cx.reduce_motion()) {
                let owner = window.window_handle().window_id().as_u64();
                cx.default_global::<RegisteredPopovers>()
                    .0
                    .insert((owner, id), travel);
            }
            window.with_paint_span(id, bounds, |window| child.paint(window, cx));
        } else {
            child.paint(window, cx);
        }
    }
}

pub(in crate::ui) fn closing_popovers(
    animate: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let closing = window
        .use_keyed_state("closing-glass-popovers", cx, |_, _| {
            ClosingPopovers::default()
        })
        .read(cx)
        .clone();
    deferred(
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let mut closing = closing.0.borrow_mut();
                let animate = animate
                    && !cx.reduce_motion()
                    && window.is_window_active()
                    && window.is_visible();
                if !animate {
                    closing.clear();
                }
                let now = Instant::now();
                let window_id = window.window_handle().window_id().as_u64();
                cx.default_global::<RegisteredPopovers>()
                    .0
                    .retain(|&(owner, id), travel| {
                        if owner != window_id {
                            return true;
                        }
                        if window.span_painted(id) {
                            closing.remove(&id);
                            return animate;
                        }
                        if animate && window.rendered_span(id).is_some() {
                            closing.insert(
                                id,
                                PopoverExit {
                                    started: now,
                                    alpha: 1.,
                                    travel: *travel,
                                },
                            );
                        }
                        false
                    });
                closing.retain(|&id, exit| {
                    let progress =
                        now.duration_since(exit.started).as_secs_f32() / MENU_MOTION.as_secs_f32();
                    let alpha = (1. - progress).max(0.);
                    if alpha <= 0. {
                        return false;
                    }
                    let Some(bounds) = window.rendered_span(id) else {
                        return false;
                    };
                    let filter = LayerFilter {
                        translate: Some(exit.travel * progress),
                        ..Default::default()
                    };
                    let replayed = window.with_filter(bounds, filter, Pixels::ZERO, |window| {
                        window.replay_span(id, alpha / exit.alpha)
                    });
                    exit.alpha = alpha;
                    replayed
                });
                if !closing.is_empty() {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .inset_0(),
    )
    .priority(3)
}

/// The wrapper records the actual hit target, including keyboard-only triggers.
#[derive(Clone, Default)]
pub(in crate::ui) struct TriggerBounds(Rc<Cell<Bounds<Pixels>>>);

impl TriggerBounds {
    pub(in crate::ui) fn get(&self) -> Bounds<Pixels> {
        self.0.get()
    }

    pub(in crate::ui) fn set(&self, bounds: Bounds<Pixels>) {
        self.0.set(bounds);
    }

    pub(in crate::ui) fn capture(&self, trigger: impl IntoElement) -> Div {
        let bounds = self.clone();
        div()
            .flex_none()
            .child(trigger)
            .on_children_prepainted(move |children, _, _| {
                if let Some(&child) = children.first() {
                    bounds.0.set(child);
                }
            })
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct MenuLayout {
    pub item_height: f32,
    viewport: Size<Pixels>,
    padding: f32,
    width: f32,
    max_height: Option<Pixels>,
    scroll: bool,
}

impl MenuLayout {
    pub(in crate::ui) fn new(window: &Window, width: f32) -> Self {
        let viewport = window.viewport_size();
        Self {
            item_height: if viewport.height < px(500.) {
                targets::SM
            } else {
                popover::ITEM
            },
            padding: popover::INSET,
            width: width.min(f32::from(viewport.width - px(2. * WINDOW_INSET)).max(1.)),
            viewport,
            max_height: None,
            scroll: true,
        }
    }

    pub(in crate::ui) fn with_viewport_budget(mut self, fraction: f32, maximum: Pixels) -> Self {
        let minimum = px(self.item_height + 2. * self.padding);
        let budget = px(f32::from(self.viewport.height) * fraction.clamp(0., 1.))
            .max(minimum)
            .min(maximum);
        self.max_height = Some(self.max_height.map_or(budget, |height| height.min(budget)));
        self
    }

    pub(in crate::ui) fn pinned(mut self) -> Self {
        self.scroll = false;
        self
    }

    pub(in crate::ui) fn frame(
        self,
        id: &'static str,
        label: &'static str,
        material: Material,
    ) -> Stateful<Div> {
        self.frame_from(div(), id, label, material)
    }

    fn frame_from(
        self,
        panel: Div,
        id: &'static str,
        label: &'static str,
        material: Material,
    ) -> Stateful<Div> {
        let panel = panel
            .id(id)
            .accessibility_id(id)
            .role(Role::Menu)
            .aria_label(label)
            .w(px(self.width))
            .max_h(self.capped_height())
            .occlude()
            .p(px(self.padding))
            .border_1()
            .rounded(px(popover::RADIUS))
            .shadow_lg()
            .flex()
            .flex_col()
            .when(self.scroll, |panel| panel.overflow_y_scroll());
        menu_surface(panel, material)
    }

    pub(in crate::ui) fn rule(self, color: Hsla) -> Div {
        div()
            .flex_none()
            .h(px(1.))
            .my(px((popover::DIVIDER - 1.) * 0.5))
            .bg(color)
    }

    pub(in crate::ui) fn geometry(
        self,
        anchor: Bounds<Pixels>,
        align_end: bool,
        (items, rules): (usize, usize),
    ) -> Bounds<Pixels> {
        let inset = px(WINDOW_INSET);
        let gap = px(popover::ANCHOR_GAP);
        let height = self.height(items, rules);
        let below = anchor.bottom() + gap;
        let top = if below + height <= self.viewport.height - inset {
            below
        } else {
            anchor.top() - gap - height
        }
        .clamp(inset, (self.viewport.height - inset - height).max(inset));
        let left = if align_end {
            anchor.right() - px(self.width)
        } else {
            anchor.left()
        }
        .clamp(
            inset,
            (self.viewport.width - inset - px(self.width)).max(inset),
        );
        Bounds::new(point(left, top), size(px(self.width), height))
    }

    fn height(self, items: usize, rules: usize) -> Pixels {
        px(self.item_height * items.max(1) as f32
            + popover::DIVIDER * rules as f32
            + 2. * (self.padding + tokens::control::DIVIDER_WIDTH))
        .min(self.capped_height())
    }

    fn capped_height(self) -> Pixels {
        let available = (self.viewport.height - px(2. * WINDOW_INSET)).max(Pixels::ZERO);
        self.max_height
            .map_or(available, |cap| cap.clamp(Pixels::ZERO, available))
    }

    pub(in crate::ui) fn beside(
        self,
        parent: Bounds<Pixels>,
        row_top: Pixels,
        (items, rules): (usize, usize),
    ) -> Option<Bounds<Pixels>> {
        let gap = px(popover::ANCHOR_GAP);
        let inset = px(WINDOW_INSET);
        let width = px(self.width);
        let right = parent.right() + gap;
        let left = parent.left() - gap - width;
        let x = if right + width <= self.viewport.width - inset {
            right
        } else if left >= inset {
            left
        } else {
            return None;
        };
        let height = self.height(items, rules);
        let y = row_top.clamp(inset, self.viewport.height - inset - height);
        Some(Bounds::new(point(x, y), size(width, height)))
    }

    pub(in crate::ui) fn row_top(
        self,
        parent: Bounds<Pixels>,
        index: usize,
        rules: usize,
    ) -> Pixels {
        parent.top()
            + px(self.padding
                + tokens::control::DIVIDER_WIDTH
                + self.item_height * index as f32
                + popover::DIVIDER * rules as f32)
    }

    pub(in crate::ui) fn place(
        self,
        anchor: Bounds<Pixels>,
        align_end: bool,
        (items, rules): (usize, usize),
        panel: Stateful<Div>,
        motion: impl Into<MenuMotion>,
        dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let bounds = self.geometry(anchor, align_end, (items, rules));
        self.overlay(anchor, bounds, panel, None, motion, dismiss)
    }

    pub(in crate::ui) fn overlay(
        self,
        anchor: Bounds<Pixels>,
        bounds: Bounds<Pixels>,
        panel: Stateful<Div>,
        child: Option<(Bounds<Pixels>, Stateful<Div>)>,
        motion: impl Into<MenuMotion>,
        dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let motion = motion.into();
        let direction = if bounds.top() >= anchor.bottom() {
            -1.
        } else {
            1.
        };
        let layer = |bounds: Bounds<Pixels>, child: AnyElement| {
            div()
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .child(child)
        };
        let side = child.map(|(side, panel)| {
            let direction = if side.left() > bounds.left() { -1. } else { 1. };
            layer(
                side,
                motion.animate(panel, point(px(direction * popover::TRAVEL), Pixels::ZERO)),
            )
        });
        let panel = motion.animate(panel, point(Pixels::ZERO, px(direction * popover::TRAVEL)));
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .w(self.viewport.width)
                    .h(self.viewport.height)
                    .relative()
                    .child(
                        div()
                            .id("editorial-menu-backdrop")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_any_mouse_down(dismiss),
                    )
                    .child(layer(bounds, panel))
                    .children(side),
            ),
        )
        .priority(2)
    }
}

pub(in crate::ui) fn menu_colors(material: Material) -> (Hsla, Hsla, Hsla) {
    if material.contrast() {
        return (
            rgb(contrast::ELEVATED).into(),
            rgb(contrast::RULE).into(),
            rgb(contrast::PRIMARY).into(),
        );
    }
    (
        Hsla::from(rgb(tokens::SURFACE)).alpha(popover::OPACITY),
        Hsla::from(rgb(tokens::PRIMARY)).alpha(0.16),
        rgb(tokens::PRIMARY).into(),
    )
}

pub(in crate::ui) fn menu_surface(panel: Stateful<Div>, material: Material) -> Stateful<Div> {
    let (background, edge, ink) = menu_colors(material);
    panel
        .bg(background)
        .border_color(edge)
        .text_color(ink)
        .rounded(px(popover::RADIUS))
        .when(!material.contrast(), |panel| {
            let light = Hsla::from(rgb(tokens::HOVER)).alpha(popover::GLOSS);
            panel.backdrop_blur(px(popover::BLUR)).bg(linear_gradient(
                180.,
                linear_color_stop(light, 0.),
                linear_color_stop(background, 0.30),
            ))
        })
}

pub(in crate::ui) fn active_descendant(
    row: Stateful<Div>,
    active: bool,
    menu: &FocusHandle,
    window: &Window,
) -> Stateful<Div> {
    row.when(active && menu.is_focused(window), |row| {
        row.aria_active_descendant()
    })
}

pub(in crate::ui) fn menu_item(
    row: Stateful<Div>,
    layout: MenuLayout,
    material: Material,
    pointed: bool,
) -> Stateful<Div> {
    let variant = ControlVariant::MenuItem;
    let state = ControlState {
        active: pointed,
        ..ControlState::default()
    };
    let row = if material.contrast() {
        variant.paint(row, material, state)
    } else {
        let rest = variant.resolve(material, state);
        let hover = variant.resolve(
            material,
            ControlState {
                hovered: true,
                ..state
            },
        );
        let pressed = variant.resolve(
            material,
            ControlState {
                pressed: true,
                ..state
            },
        );
        let focus = variant.resolve(
            material,
            ControlState {
                focused: true,
                ..state
            },
        );
        row.relative()
            .rounded(px(rest.radius))
            .bg(rest.bg)
            .text_color(rest.fg)
            .border_color(rest.border)
            .hover(|style| style)
            .active(move |style| style.bg(pressed.bg))
            .focus_visible(move |style| style.border_color(focus.border))
            .child(menu_hover(hover.bg, rest.radius))
    };
    row.w_full()
        .h(px(layout.item_height))
        .flex_none()
        .px(px(space::SM))
        .gap(px(MENU_ICON_GAP))
        .text_size(px(text::METADATA))
        .font_weight(FontWeight::MEDIUM)
}

fn menu_hover(color: Hsla, radius: f32) -> impl IntoElement {
    canvas(
        |bounds, window, cx| {
            let state = window
                .use_keyed_state("menu-row-hover", cx, |_, _| {
                    Rc::new(Cell::new((
                        Instant::now(),
                        Slide::new(0., 0., Duration::ZERO, Duration::ZERO),
                    )))
                })
                .read(cx)
                .clone();
            (window.insert_hitbox(bounds, HitboxBehavior::Normal), state)
        },
        move |bounds, (hitbox, state), window, cx| {
            let target = f32::from(u8::from(hitbox.is_hovered(window)));
            let (origin, mut slide) = state.get();
            let now = origin.elapsed();
            let duration =
                if cx.reduce_motion() || !window.is_window_active() || !window.is_visible() {
                    Duration::ZERO
                } else {
                    MOTION.instant()
                };
            slide.retarget(target, now, duration);
            state.set((origin, slide));
            let alpha = slide.position(now);
            if alpha > 0. {
                window.paint_quad(
                    fill(bounds, color.alpha(alpha * color.a)).corner_radii(px(radius)),
                );
            }
            if slide.active(now) {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Applies the Fluid Glass style to an unavailable menu row.
pub(in crate::ui) fn menu_item_disabled(
    row: Stateful<Div>,
    layout: MenuLayout,
    material: Material,
) -> Stateful<Div> {
    ControlVariant::MenuItem
        .paint(
            row,
            material,
            ControlState {
                disabled: true,
                ..ControlState::default()
            },
        )
        .w_full()
        .h(px(layout.item_height))
        .flex_none()
        .px(px(space::SM))
        .gap(px(MENU_ICON_GAP))
        .text_size(px(text::METADATA))
        .font_weight(FontWeight::MEDIUM)
        .cursor_default()
}

pub(in crate::ui) fn menu_icon(glyph: IconName) -> Icon {
    Icon::new(glyph).pixel_size(px(popover::ICON))
}

pub(in crate::ui) fn menu_value(
    row: Stateful<Div>,
    title: SharedString,
    checked: bool,
) -> Stateful<Div> {
    row.child(div().flex_1().min_w_0().truncate().child(title))
        .when(checked, |row| row.child(menu_icon(IconName::Check)))
}

pub(in crate::ui) fn select_trigger(
    id: &'static str,
    name: impl Into<SharedString>,
    value: impl Into<SharedString>,
    order: isize,
    expanded: bool,
    material: Material,
    cx: &App,
) -> Stateful<Div> {
    let value = value.into();
    select_trigger_with_display(id, name, value, order, expanded, material, cx)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn select_trigger_with_display(
    id: &'static str,
    name: impl Into<SharedString>,
    display: impl Into<SharedString>,
    order: isize,
    expanded: bool,
    material: Material,
    cx: &App,
) -> Stateful<Div> {
    dropdown_trigger(
        button(id, name, order).child(div().flex_1().min_w_0().truncate().child(display.into())),
        id,
        expanded,
        material,
        cx,
    )
}

pub(in crate::ui) fn dropdown_trigger(
    trigger: Stateful<Div>,
    id: &'static str,
    expanded: bool,
    material: Material,
    cx: &App,
) -> Stateful<Div> {
    let state = ControlState {
        expanded,
        ..ControlState::default()
    };
    let trigger = trigger
        .aria_expanded(expanded)
        .flex_none()
        .h(px(32.))
        .px(px(10.))
        .gap(px(6.))
        .text_size(px(13.));
    let ink = ControlVariant::SelectTrigger.resolve(material, state).fg;
    ControlVariant::SelectTrigger
        .paint(trigger, material, state)
        .child(animated_glyph(
            id,
            Glyph::ChevronDown,
            expanded,
            14.,
            ink,
            cx,
        ))
}

pub(in crate::ui) struct SelectChoice {
    pub id: SharedString,
    pub label: SharedString,
    pub checked: bool,
    pub enabled: bool,
    pub separator_before: bool,
    pub description: Option<SharedString>,
    leading: Option<AnyElement>,
}

fn select_choice_icon(icon: Option<AnyElement>) -> Div {
    div()
        .size(px(popover::ICON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .children(icon)
}

impl SelectChoice {
    pub(in crate::ui) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        checked: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            enabled: true,
            separator_before: false,
            description: None,
            leading: None,
        }
    }

    pub(in crate::ui) fn with_icon(mut self, icon: impl IntoElement) -> Self {
        self.leading = Some(icon.into_any_element());
        self
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn separated(mut self) -> Self {
        self.separator_before = true;
        self
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.enabled = false;
        self.description = Some(reason.into());
        self
    }
}

pub(in crate::ui) struct SelectLabel {
    pub trigger: &'static str,
    pub menu: &'static str,
    pub label: &'static str,
    pub value: SharedString,
    pub display: Option<SharedString>,
    pub enabled: bool,
}

#[derive(Default)]
struct SidebarSelectScroll {
    preferred: Cell<Option<f32>>,
    handle: ScrollHandle,
    revealed: Cell<Option<(usize, Bounds<Pixels>)>>,
}

pub(in crate::ui) struct Select {
    bounds: TriggerBounds,
    trigger: FocusHandle,
    menu: FocusHandle,
    order: isize,
    menu_width: f32,
    trigger_width: Option<f32>,
    sidebar_scroll: Option<Rc<SidebarSelectScroll>>,
    cursor: Option<usize>,
    return_focus: Option<FocusHandle>,
    #[cfg(feature = "capture")]
    capture: std::cell::RefCell<Option<SelectCapture>>,
    #[cfg(feature = "capture")]
    motion_sample: Option<Duration>,
}

#[cfg(feature = "capture")]
#[derive(Clone)]
pub(in crate::ui) struct SelectCapture {
    pub menu: Bounds<Pixels>,
    pub rows: Vec<(usize, Bounds<Pixels>)>,
}

impl Select {
    pub(in crate::ui) fn new(order: isize, cx: &App) -> Self {
        Self {
            bounds: TriggerBounds::default(),
            trigger: cx.focus_handle().tab_index(order).tab_stop(true),
            menu: cx.focus_handle(),
            order,
            menu_width: 240.,
            trigger_width: None,
            sidebar_scroll: None,
            cursor: None,
            return_focus: None,
            #[cfg(feature = "capture")]
            capture: std::cell::RefCell::new(None),
            #[cfg(feature = "capture")]
            motion_sample: None,
        }
    }

    pub(in crate::ui) fn with_menu_width(mut self, width: f32) -> Self {
        self.menu_width = width;
        self
    }

    /// Reserve a stable trigger width for a selector whose value changes the
    /// label, so neighbouring commands do not shift.
    pub(in crate::ui) fn with_trigger_width(mut self, width: f32) -> Self {
        self.trigger_width = Some(width);
        self
    }

    pub(in crate::ui) fn set_rail_width(&self, width: Option<f32>) {
        if let Some(sidebar) = &self.sidebar_scroll {
            sidebar.preferred.set(width);
        }
    }

    pub(in crate::ui) fn in_sidebar(mut self) -> Self {
        self.sidebar_scroll = Some(Rc::default());
        self
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn trigger_bounds_for_capture(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn menu_bounds_for_capture(&self) -> Option<Bounds<Pixels>> {
        self.capture.borrow().as_ref().map(|capture| capture.menu)
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn sample_menu_for_capture(&mut self, sample: Option<Duration>) {
        self.motion_sample = sample;
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn row_bounds_for_capture(&self, choice: usize) -> Option<Bounds<Pixels>> {
        self.capture
            .borrow()
            .as_ref()?
            .rows
            .iter()
            .find(|(index, _)| *index == choice)
            .map(|(_, bounds)| *bounds)
    }

    pub(in crate::ui) fn reset(&mut self) {
        self.cursor = None;
        self.return_focus = None;
    }

    pub(in crate::ui) fn open_from(
        &mut self,
        cursor: usize,
        origin: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(scroll) = &mut self.sidebar_scroll {
            *scroll = Rc::default();
        }
        self.cursor = Some(cursor);
        self.return_focus = origin;
        window.focus(&self.menu, cx);
    }

    pub(in crate::ui) fn focus_trigger(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.trigger, cx);
    }

    #[cfg(test)]
    pub(in crate::ui) fn is_open(&self) -> bool {
        self.cursor.is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn cursor_for_test(&self) -> Option<usize> {
        self.cursor
    }

    #[cfg(test)]
    pub(in crate::ui) fn menu_focus_for_test(&self) -> &FocusHandle {
        &self.menu
    }

    pub(in crate::ui) fn close(&mut self, window: &mut Window, cx: &mut App) -> bool {
        if self.cursor.take().is_some() {
            if let Some(origin) = self.return_focus.take() {
                window.focus(&origin, cx);
            } else {
                self.focus_trigger(window, cx);
            }
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn view<V: 'static>(
        &self,
        label: SelectLabel,
        choices: Vec<SelectChoice>,
        state: fn(&mut V) -> &mut Self,
        choose: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + 'static,
        material: Material,
        motion: bool,
        window: &Window,
        cx: &Context<V>,
    ) -> Div {
        #[cfg(feature = "capture")]
        self.capture.replace(None);
        let opened = label.enabled && self.cursor.is_some() && !choices.is_empty();
        let initial = choices
            .iter()
            .position(|choice| choice.checked && choice.enabled)
            .or_else(|| choices.iter().position(|choice| choice.enabled))
            .unwrap_or(0);
        let count = choices.len();
        let display = label.display.unwrap_or_else(|| label.value.clone());
        let name = format!("{} · {}", label.label, label.value);
        let geometry = crate::ui::fluid_glass::Geometry::for_window(window).with_rail(
            window.viewport_size().width.into(),
            self.sidebar_scroll
                .as_ref()
                .and_then(|state| state.preferred.get()),
        );
        let rail = geometry.rail();
        let sidebar = self.sidebar_scroll.is_some();
        let compact = sidebar && geometry.compact();
        let trigger = if compact {
            ControlVariant::SelectTrigger.paint(
                button(label.trigger, name.clone(), self.order)
                    .aria_expanded(opened)
                    .h(px(tokens::size::SM))
                    .w_full()
                    .justify_center()
                    .tooltip(guise::tooltip(name))
                    .child(Icon::new(IconName::Layers).pixel_size(px(18.))),
                material,
                ControlState {
                    expanded: opened,
                    ..Default::default()
                },
            )
        } else {
            select_trigger_with_display(
                label.trigger,
                name,
                display,
                self.order,
                opened,
                material,
                cx,
            )
        };
        let trigger = if sidebar && !compact {
            let width = (rail - 2. * space::LG).max(tokens::size::SM);
            trigger.w(px(width)).min_w_0()
        } else if !compact && let Some(width) = self.trigger_width {
            trigger.w(px(width)).min_w(px(width)).justify_start()
        } else {
            trigger
        };
        let trigger = trigger
            .debug_selector(|| label.trigger.into())
            .when(label.enabled, |trigger| {
                trigger.track_focus(&self.trigger).on_toggle(
                    opened,
                    cx.listener(move |view, _, window, cx| {
                        let picker = state(view);
                        if !picker.close(window, cx) && count > 0 {
                            picker.open_from(initial, None, window, cx);
                        }
                        cx.notify();
                    }),
                )
            })
            .when(label.enabled, |trigger| {
                trigger.on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key != "down" {
                        return;
                    }
                    let picker = state(view);
                    if picker.cursor.is_none() && count > 0 {
                        picker.open_from(initial, None, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
            })
            .when(!label.enabled, |trigger| {
                super::super::design_system::controls::control_availability(
                    trigger,
                    ControlState {
                        disabled: true,
                        ..ControlState::default()
                    },
                )
            });
        self.bounds
            .capture(trigger)
            .when_some(self.cursor.filter(|_| opened), |select, cursor| {
                let labels = choices
                    .iter()
                    .map(|choice| choice.label.to_string())
                    .collect::<Vec<_>>();
                let enabled = choices
                    .iter()
                    .map(|choice| choice.enabled)
                    .collect::<Vec<_>>();
                let rules = choices
                    .iter()
                    .filter(|choice| choice.separator_before)
                    .count();
                let choose = Rc::new(choose);
                let key_choose = choose.clone();
                let layout = MenuLayout::new(window, self.menu_width);
                let anchor = self.bounds.get();
                let align_end = anchor.center().x > window.viewport_size().width / 2.;
                #[cfg(feature = "capture")]
                {
                    let menu = layout.geometry(anchor, align_end, (count, rules));
                    let inset = px(layout.padding + tokens::control::DIVIDER_WIDTH);
                    let width = menu.size.width
                        - px(2. * (layout.padding + tokens::control::DIVIDER_WIDTH));
                    let mut rows = Vec::with_capacity(count);
                    let mut top = menu.origin.y + inset;
                    for (index, choice) in choices.iter().enumerate() {
                        if choice.separator_before {
                            top += px(popover::DIVIDER);
                        }
                        rows.push((
                            index,
                            Bounds::new(
                                point(menu.origin.x + inset, top),
                                size(width, px(layout.item_height)),
                            ),
                        ));
                        top += px(layout.item_height);
                    }
                    self.capture.replace(Some(SelectCapture { menu, rows }));
                }
                let rule = menu_colors(material).1;
                let show_icons = choices.iter().any(|choice| choice.leading.is_some());
                let motion = motion && window.is_window_active() && window.is_visible();
                #[cfg(feature = "capture")]
                let menu_motion = MenuMotion::from(motion).sampled(self.motion_sample);
                #[cfg(not(feature = "capture"))]
                let menu_motion = MenuMotion::from(motion);
                let panel = div().when_some(self.sidebar_scroll.clone(), |panel, scroll| {
                    let cursor = cursor.min(count - 1);
                    let child = cursor
                        + choices[..=cursor]
                            .iter()
                            .filter(|choice| choice.separator_before)
                            .count();
                    let bounds = layout.geometry(anchor, align_end, (count, rules));
                    panel.on_children_prepainted(move |_, window, _| {
                        let target = Some((child, bounds));
                        if scroll.revealed.replace(target) != target {
                            scroll.handle.scroll_to_item(child);
                            window.request_animation_frame();
                        }
                    })
                });
                let panel = layout
                    .frame_from(panel, label.menu, label.label, material)
                    .track_focus(&self.menu)
                    .when_some(self.sidebar_scroll.as_ref(), |panel, scroll| {
                        panel.track_scroll(&scroll.handle)
                    })
                    .on_action(cx.listener(move |view, _: &Escape, window, cx| {
                        state(view).close(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_action(cx.listener(move |view, _: &Tab, window, cx| {
                        state(view).close(window, cx);
                        cx.notify();
                    }))
                    .on_action(cx.listener(move |view, _: &ShiftTab, window, cx| {
                        state(view).close(window, cx);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let picker = state(view);
                        let Some(cursor) = picker.cursor.map(|cursor| cursor.min(count - 1)) else {
                            return;
                        };
                        if event.keystroke.key == "tab" {
                            // Leave normal focus traversal to GPUI, but do not
                            // leave an orphaned panel behind.
                            picker.close(window, cx);
                            cx.notify();
                            return;
                        }
                        match event.keystroke.key.as_str() {
                            "up" => {
                                if let Some(next) = next_enabled(&enabled, cursor, false) {
                                    picker.cursor = Some(next);
                                }
                            }
                            "down" => {
                                if let Some(next) = next_enabled(&enabled, cursor, true) {
                                    picker.cursor = Some(next);
                                }
                            }
                            "home" => {
                                if let Some(next) = enabled.iter().position(|enabled| *enabled) {
                                    picker.cursor = Some(next);
                                }
                            }
                            "end" => {
                                if let Some(next) = enabled.iter().rposition(|enabled| *enabled) {
                                    picker.cursor = Some(next);
                                }
                            }
                            "enter" | "space"
                                if picker.menu.is_focused(window)
                                    && enabled.get(cursor) == Some(&true) =>
                            {
                                picker.close(window, cx);
                                key_choose(view, cursor, window, cx);
                            }
                            key if key.chars().count() == 1
                                && !event.keystroke.modifiers.modified() =>
                            {
                                let typed = key.to_lowercase();
                                if let Some(next) =
                                    typeahead_enabled(&labels, &enabled, cursor, &typed)
                                {
                                    picker.cursor = Some(next);
                                }
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .children(choices.into_iter().enumerate().flat_map(|(index, option)| {
                        let SelectChoice {
                            id,
                            label,
                            checked,
                            enabled,
                            separator_before,
                            description,
                            leading,
                        } = option;
                        let leading = show_icons.then(|| select_choice_icon(leading));
                        let pointed =
                            cursor.min(count - 1) == index && self.menu.is_focused(window);
                        let separator =
                            separator_before.then(|| layout.rule(rule).into_any_element());
                        let item = if enabled {
                            let row = active_descendant(
                                button(id, label.clone(), self.order + 1 + index as isize)
                                    .tab_stop(false)
                                    .role(Role::MenuItem)
                                    .aria_selected(checked),
                                pointed,
                                &self.menu,
                                window,
                            );
                            let row = menu_item(row, layout, material, pointed);
                            let choose = choose.clone();
                            menu_value(row.children(leading), label, checked)
                                .on_activate(cx.listener(move |view, _, window, cx| {
                                    state(view).close(window, cx);
                                    choose(view, index, window, cx);
                                    cx.notify();
                                }))
                                .into_any_element()
                        } else {
                            // Keep the row and its explanation in the tree
                            // with a disabled state and no activation action.
                            let reason = description
                                .unwrap_or_else(|| crate::tr!("status.unavailable").into());
                            let row = button(id, label.clone(), self.order + 1 + index as isize)
                                .tab_stop(false)
                                .role(Role::MenuItem)
                                .aria_label(format!("{label} · {reason}"))
                                .aria_selected(checked)
                                .aria_description(reason)
                                .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                                .on_any_mouse_down(|_, window, _| {
                                    // Keep the menu's keyboard cursor and focus
                                    // where they are; the row has no command.
                                    window.prevent_default();
                                });
                            let row = menu_item_disabled(row, layout, material);
                            menu_value(row.children(leading), label, checked).into_any_element()
                        };
                        [separator, Some(item)].into_iter().flatten()
                    }));
                select.child(layout.place(
                    anchor,
                    align_end,
                    (count, rules),
                    panel,
                    menu_motion,
                    cx.listener(move |view, _, window, cx| {
                        state(view).close(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ))
            })
    }
}

fn typeahead_enabled(
    labels: &[String],
    enabled: &[bool],
    current: usize,
    typed: &str,
) -> Option<usize> {
    let count = labels.len();
    if count == 0 || typed.is_empty() {
        return None;
    }
    let start = current.min(count - 1);
    for step in 1..=count {
        let index = (start + step) % count;
        if enabled[index]
            && labels[index]
                .to_lowercase()
                .split(" · ")
                .any(|segment| segment.trim_start().starts_with(typed))
        {
            return Some(index);
        }
    }
    None
}

fn next_enabled(enabled: &[bool], current: usize, forward: bool) -> Option<usize> {
    let count = enabled.len();
    if count == 0 || !enabled.iter().any(|enabled| *enabled) {
        return None;
    }
    let mut index = current.min(count - 1);
    for _ in 0..count {
        index = if forward {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        };
        if enabled[index] {
            return Some(index);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn menu_typeahead_skips_disabled_rows_and_wraps() {
        let labels = ["All", "Spotify", "Yandex", "Local"]
            .map(str::to_owned)
            .to_vec();
        let enabled = [true, true, false, true];
        assert_eq!(typeahead_enabled(&labels, &enabled, 0, "s"), Some(1));
        assert_eq!(typeahead_enabled(&labels, &enabled, 1, "y"), None);
        assert_eq!(typeahead_enabled(&labels, &enabled, 1, "l"), Some(3));
        assert_eq!(typeahead_enabled(&labels, &enabled, 3, "a"), Some(0));
    }

    #[test]
    fn menu_typeahead_matches_a_profile_segment() {
        let labels = [
            "Spotify · main · 10",
            "Spotify · work · 4",
            "Yandex Music · day · 8",
            "Local · 2",
        ]
        .map(str::to_owned)
        .to_vec();
        let enabled = [true, true, true, true];
        assert_eq!(typeahead_enabled(&labels, &enabled, 3, "m"), Some(0));
        assert_eq!(typeahead_enabled(&labels, &enabled, 0, "w"), Some(1));
        assert_eq!(typeahead_enabled(&labels, &enabled, 1, "d"), Some(2));
        assert_eq!(typeahead_enabled(&labels, &enabled, 2, "l"), Some(3));
    }

    #[test]
    fn menu_cursor_skips_disabled_rows_in_both_directions() {
        let enabled = [true, false, true, false];
        assert_eq!(next_enabled(&enabled, 0, true), Some(2));
        assert_eq!(next_enabled(&enabled, 2, true), Some(0));
        assert_eq!(next_enabled(&enabled, 0, false), Some(2));
        assert_eq!(next_enabled(&enabled, 2, false), Some(0));
        assert_eq!(next_enabled(&[false, false], 0, true), None);
        assert_eq!(next_enabled(&[], 0, true), None);
    }

    #[test]
    fn menu_geometry_stays_inside_the_viewport_and_anchors_to_the_trigger() {
        let layout = MenuLayout {
            item_height: 36.,
            viewport: size(px(800.), px(400.)),
            padding: popover::INSET,
            width: 235.,
            max_height: None,
            scroll: true,
        };
        let high_trigger = Bounds::new(point(px(560.), px(330.)), size(px(168.), px(32.)));
        let above = layout.geometry(high_trigger, true, (4, 0));
        assert_eq!(above.right(), high_trigger.right());
        assert_eq!(above.bottom(), high_trigger.top() - px(popover::ANCHOR_GAP));
        let low_trigger = Bounds::new(point(px(560.), px(10.)), size(px(168.), px(32.)));
        let below = layout.geometry(low_trigger, true, (4, 0));
        assert_eq!(below.top(), low_trigger.bottom() + px(popover::ANCHOR_GAP));
        assert!(below.bottom() <= px(400.));
        assert!(below.right() <= px(800.));

        let left = layout.beside(below, px(360.), (4, 0)).unwrap();
        assert_eq!(left.right(), below.left() - px(popover::ANCHOR_GAP));
        assert_eq!(left.bottom(), px(400. - WINDOW_INSET));
        let parent = Bounds::new(point(px(30.), px(100.)), size(px(235.), px(150.)));
        let right = layout.beside(parent, px(135.), (3, 0)).unwrap();
        assert_eq!(right.left(), parent.right() + px(popover::ANCHOR_GAP));
        assert_eq!(right.top(), px(135.));
        let narrow = MenuLayout {
            viewport: size(px(400.), px(400.)),
            ..layout
        };
        assert!(narrow.beside(parent, px(135.), (3, 0)).is_none());
    }
}
