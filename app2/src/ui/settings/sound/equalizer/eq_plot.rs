use std::{cell::Cell, rc::Rc};

#[cfg(all(windows, feature = "capture"))]
use std::cell::RefCell;

use gpui::{
    AccessibleAction, Bounds, Context, DispatchPhase, Div, FocusHandle, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation, PathBuilder, Pixels,
    Point, Role, Stateful, WeakEntity, accesskit::ActionData, canvas, div, fill, point, prelude::*,
    px, relative, rgb,
};
#[cfg(all(windows, feature = "capture"))]
use serde_json::{Value, json};

use crate::{
    playback::{
        EqBand,
        eq_response::{PLOT_MAX_HZ, PLOT_MIN_HZ},
    },
    ui::{
        MainView,
        components::glass_control::{Kind, Material},
        design_system::materials::{self, Interaction},
        fluid_glass::tokens::radius,
        theme::{self, focus_ring, secondary},
    },
};

use crate::ui::EQ_PLOT_INSET;

const HEIGHT: f32 = 190.0;
const GAIN_LIMIT: f64 = 12.0;
const NODE: f32 = 24.0;
const INSET: f32 = EQ_PLOT_INSET;
const DOT: f32 = 12.0;
const RATIO: f64 = PLOT_MAX_HZ / PLOT_MIN_HZ;

#[cfg(all(windows, feature = "capture"))]
type Geometry = (Bounds<Pixels>, Bounds<Pixels>, Vec<(usize, Bounds<Pixels>)>);

#[cfg(all(windows, feature = "capture"))]
thread_local! {
    static GEOMETRY: RefCell<Option<Geometry>> = const { RefCell::new(None) };
}

#[cfg(all(windows, feature = "capture"))]
pub(super) fn geometry_for_capture() -> Value {
    let geometry = GEOMETRY.with(|slot| slot.borrow().clone());
    let Some((plot, axis, mut nodes)) = geometry else {
        return Value::Null;
    };
    nodes.sort_by_key(|(index, _)| *index);
    json!({
        "left": f32::from(plot.origin.x),
        "top": f32::from(plot.origin.y),
        "width": f32::from(plot.size.width),
        "height": f32::from(plot.size.height),
        "axis": {
            "left": f32::from(axis.origin.x),
            "top": f32::from(axis.origin.y),
            "width": f32::from(axis.size.width),
            "height": f32::from(axis.size.height),
        },
        "nodes": nodes.into_iter().map(|(index, bounds)| {
            let outer = bounds.inset(px(-1.));
            json!({
                "band": index,
                "left": f32::from(outer.origin.x),
                "top": f32::from(outer.origin.y),
                "width": f32::from(outer.size.width),
                "height": f32::from(outer.size.height),
            })
        }).collect::<Vec<_>>(),
    })
}

pub(super) type BandEdit = fn(&mut MainView, usize, EqBand, &mut Context<MainView>);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Editable,
    Locked,
    Bypassed,
    Unsupported,
}

impl Mode {
    pub(super) fn for_output(
        output_mode: crate::playback::OutputMode,
        local_output: bool,
        enabled: bool,
    ) -> Self {
        if !local_output {
            Self::Unsupported
        } else if output_mode.bypasses_dsp() {
            Self::Bypassed
        } else if enabled {
            Self::Editable
        } else {
            Self::Locked
        }
    }

    pub(super) fn editable(self) -> bool {
        self == Self::Editable
    }

    pub(super) fn notice(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Bypassed => Some(("eq-bypassed", crate::tr!("settings.eq-bypassed"))),
            Self::Unsupported => Some(("eq-unsupported", crate::tr!("settings.eq-unsupported"))),
            Self::Editable | Self::Locked => None,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct BandDrag(Rc<Drag>);

#[derive(Default)]
struct Drag {
    bounds: Cell<Bounds<Pixels>>,
    active: Cell<Option<Active>>,
}

#[derive(Clone, Copy)]
struct Active {
    band: usize,
    origin: Point<Pixels>,
    frequency_hz: f64,
    gain_db: f64,
    q: f64,
}

impl BandDrag {
    pub(super) fn begin(&self, band: usize, values: EqBand, origin: Point<Pixels>) {
        if self.0.bounds.get().size.width <= px(0.) {
            return;
        }
        self.0.active.set(Some(Active {
            band,
            origin,
            frequency_hz: values.frequency_hz,
            gain_db: values.gain_db,
            q: values.q,
        }));
    }

    pub(super) fn cancel(&self) {
        self.0.active.set(None);
    }

    fn bind(self, plot: Stateful<Div>, on_edit: BandEdit, cx: &Context<MainView>) -> Stateful<Div> {
        let view = cx.weak_entity();
        plot.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    self.0.bounds.set(bounds);
                    let reset = self.clone();
                    window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                        if phase == DispatchPhase::Capture {
                            reset.0.active.set(None);
                        }
                    });
                    let moved = self.clone();
                    let entity = view.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(active) = moved.0.active.get() else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left) {
                            moved.0.active.set(None);
                            return;
                        }
                        let bounds = moved.0.bounds.get();
                        let width = f64::from(bounds.size.width);
                        let height = f64::from(bounds.size.height);
                        if width <= 0. || height <= 0. {
                            return;
                        }
                        let dx = f64::from(event.position.x - active.origin.x) / width;
                        let dy = f64::from(event.position.y - active.origin.y) / height;
                        let band = EqBand {
                            frequency_hz: (active.frequency_hz * RATIO.powf(dx))
                                .clamp(PLOT_MIN_HZ, PLOT_MAX_HZ),
                            gain_db: (active.gain_db - dy * 2. * GAIN_LIMIT)
                                .clamp(-GAIN_LIMIT, GAIN_LIMIT),
                            q: active.q,
                        };
                        let _ = entity.update(cx, |view, cx| on_edit(view, active.band, band, cx));
                    });
                    let finished = self.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            finished.0.active.set(None);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

pub(super) fn plot(
    bands: &[EqBand],
    points: Rc<[f64]>,
    focus: &[FocusHandle],
    drag: &BandDrag,
    mode: Mode,
    on_edit: BandEdit,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    if !mode.editable() {
        drag.cancel();
    }
    let accent = materials::accent(cx);
    let grid = secondary().alpha(0.22);
    let face = Material::new(Kind::Recessed, accent)
        .style(Interaction::Rest)
        .flat;
    let nodes = bands.to_vec();
    let bounds = canvas(
        move |_bounds, _, _| {
            #[cfg(all(windows, feature = "capture"))]
            GEOMETRY.with(|slot| {
                let mut slot = slot.borrow_mut();
                match slot.as_mut() {
                    Some((plot, _, nodes)) => {
                        *plot = _bounds;
                        nodes.clear();
                    }
                    None => *slot = Some((_bounds, _bounds, Vec::new())),
                }
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0();
    let axis = div()
        .id("eq-axis")
        .absolute()
        .inset(px(INSET))
        .child(
            canvas(
                move |_bounds, _, _| {
                    #[cfg(all(windows, feature = "capture"))]
                    GEOMETRY.with(|slot| {
                        if let Some((_, axis, _)) = slot.borrow_mut().as_mut() {
                            *axis = _bounds;
                        }
                    });
                },
                move |bounds, (), window, _| {
                    for fraction in [0., 0.25, 0.5, 0.75, 1.] {
                        let mut line = bounds;
                        line.origin.y += (bounds.size.height - px(1.)) * fraction;
                        line.size.height = px(1.);
                        window.paint_quad(fill(line, grid));
                    }
                    for frequency in [100., 1_000., 10_000.] {
                        let mut line = bounds;
                        line.origin.x += bounds.size.width * frequency_fraction(frequency);
                        line.size.width = px(1.);
                        window.paint_quad(fill(line, grid));
                    }
                    let mut path = PathBuilder::stroke(px(1.5));
                    for (index, value) in points.iter().enumerate() {
                        let x = bounds.origin.x
                            + bounds.size.width * (index as f32 / (points.len() - 1) as f32);
                        let y = bounds.origin.y + bounds.size.height * gain_fraction(*value);
                        if index == 0 {
                            path.move_to(point(x, y));
                        } else {
                            path.line_to(point(x, y));
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, accent);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .children(nodes.into_iter().enumerate().map(|(index, band)| {
            node(
                index,
                band,
                focus.get(index),
                drag.clone(),
                mode,
                on_edit,
                cx,
            )
        }));
    let axis = axis.when(mode.editable(), |axis| drag.clone().bind(axis, on_edit, cx));
    div()
        .id("eq-plot")
        .role(Role::Group)
        .aria_label(crate::tr!("settings.eq-plot"))
        .when_some(mode.notice(), |plot, (_, message)| {
            plot.aria_description(message)
        })
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .rounded(px(radius::CONTROL))
        .border_1()
        .border_color(theme::surface_border())
        .bg(face)
        .overflow_hidden()
        .child(bounds)
        .child(axis)
}

fn node(
    index: usize,
    band: EqBand,
    focus: Option<&FocusHandle>,
    drag: BandDrag,
    mode: Mode,
    on_edit: BandEdit,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    let weak = cx.weak_entity();
    let dot = Material::new(Kind::Emissive, materials::accent(cx))
        .style(Interaction::Rest)
        .flat;
    let editable_node = focus.is_some() && mode.editable();
    let node = div()
        .id(("eq-node", index))
        .role(if editable_node {
            Role::Slider
        } else {
            Role::Group
        })
        .aria_label(node_label(index, band))
        .when(editable_node, |node| {
            node.aria_min_numeric_value(-GAIN_LIMIT)
                .aria_max_numeric_value(GAIN_LIMIT)
                .aria_numeric_value(band.gain_db)
                .aria_numeric_value_step(0.5)
                .aria_orientation(Orientation::Vertical)
        })
        .absolute()
        .left(relative(frequency_fraction(band.frequency_hz)))
        .top(relative(gain_fraction(band.gain_db)))
        .ml(px(-NODE * 0.5))
        .mt(px(-NODE * 0.5))
        .size(px(NODE))
        .rounded_full()
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(DOT))
                .rounded_full()
                .bg(dot)
                .border_1()
                .border_color(Hsla::from(rgb(theme::WINDOW))),
        );
    #[cfg(all(windows, feature = "capture"))]
    let node = node.child(
        canvas(
            move |bounds, _, _| {
                GEOMETRY.with(|slot| {
                    if let Some((_, _, nodes)) = slot.borrow_mut().as_mut() {
                        nodes.retain(|(slot, _)| *slot != index);
                        nodes.push((index, bounds));
                    }
                })
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0(),
    );
    let node = node.when_some(focus.filter(|_| mode.editable()), |node, handle| {
        node.track_focus(handle)
            .cursor_pointer()
            .focus_visible(|node| node.border_1().border_color(focus_ring()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, event: &MouseDownEvent, _, _| {
                    drag.begin(index, band, event.position);
                }),
            )
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                let step = if event.keystroke.modifiers.shift {
                    4.
                } else {
                    1.
                };
                let next = match event.keystroke.key.as_str() {
                    "left" => EqBand {
                        frequency_hz: band.frequency_hz / 1.1f64.powf(step),
                        ..band
                    },
                    "right" => EqBand {
                        frequency_hz: band.frequency_hz * 1.1f64.powf(step),
                        ..band
                    },
                    "up" => EqBand {
                        gain_db: (band.gain_db + 0.5 * step).min(GAIN_LIMIT),
                        ..band
                    },
                    "down" => EqBand {
                        gain_db: (band.gain_db - 0.5 * step).max(-GAIN_LIMIT),
                        ..band
                    },
                    _ => return,
                };
                on_edit(view, index, next, cx);
                cx.stop_propagation();
            }))
    });
    let increment = weak.clone();
    let decrement = weak.clone();
    let assign = weak;
    node.when(editable_node, |node| {
        node.on_a11y_action(AccessibleAction::Increment, move |_, _, cx| {
            gain_edit(&increment, cx, on_edit, index, band, band.gain_db + 0.5);
        })
        .on_a11y_action(AccessibleAction::Decrement, move |_, _, cx| {
            gain_edit(&decrement, cx, on_edit, index, band, band.gain_db - 0.5);
        })
        .on_a11y_action(AccessibleAction::SetValue, move |data, _, cx| {
            if let Some(ActionData::NumericValue(value)) = data
                && value.is_finite()
            {
                gain_edit(&assign, cx, on_edit, index, band, *value);
            }
        })
    })
}

fn gain_edit(
    view: &WeakEntity<MainView>,
    cx: &mut gpui::App,
    on_edit: BandEdit,
    index: usize,
    band: EqBand,
    gain_db: f64,
) {
    let _ = view.update(cx, |view, cx| {
        let band = EqBand {
            gain_db: gain_db.clamp(-GAIN_LIMIT, GAIN_LIMIT),
            ..band
        };
        on_edit(view, index, band, cx);
    });
}

fn node_label(index: usize, band: EqBand) -> String {
    let locale = crate::localization::active();
    crate::trf!(
        "settings.eq-node",
        band = index + 1,
        hz = locale.integer(band.frequency_hz.round() as u64),
        gain = locale.decimal(band.gain_db, 1)
    )
}

pub(super) fn frequency_fraction(frequency_hz: f64) -> f32 {
    let fraction =
        (frequency_hz.clamp(PLOT_MIN_HZ, PLOT_MAX_HZ).ln() - PLOT_MIN_HZ.ln()) / RATIO.ln();
    fraction.clamp(0., 1.) as f32
}

pub(super) fn gain_fraction(gain_db: f64) -> f32 {
    ((GAIN_LIMIT - gain_db.clamp(-GAIN_LIMIT, GAIN_LIMIT)) / (2. * GAIN_LIMIT)) as f32
}
