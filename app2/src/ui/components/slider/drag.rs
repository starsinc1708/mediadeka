use std::{cell::Cell, rc::Rc};

use gpui::{
    Bounds, Context, DispatchPhase, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Stateful, Window, canvas, prelude::*,
};

use super::{Slider, fraction_at};

#[derive(Clone, Default)]
pub(in crate::ui) struct SliderDrag(Rc<Drag>);

#[derive(Default)]
struct Drag {
    bounds: Cell<Bounds<Pixels>>,
    fraction: Cell<Option<f32>>,
}

impl SliderDrag {
    pub(super) fn record_bounds(&self, bounds: Bounds<Pixels>) {
        self.0.bounds.set(bounds);
    }

    #[cfg(feature = "capture")]
    pub(in crate::ui) fn bounds_for_capture(&self) -> Bounds<Pixels> {
        self.0.bounds.get()
    }

    pub(super) fn bind<T: 'static>(
        self,
        track: Stateful<Div>,
        settings: Slider,
        action: impl Fn(&mut T, f64, &mut Window, &mut Context<T>) + Copy + 'static,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        let entity = cx.weak_entity();
        let value =
            move |fraction: f32| settings.min + f64::from(fraction) * (settings.max - settings.min);
        let opening = self.clone();
        track
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if let Some(fraction) = fraction_at(opening.0.bounds.get(), event.position.x) {
                        opening.0.fraction.set(Some(fraction));
                        action(view, value(fraction), window, cx);
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let moved = self.clone();
                        let finished = self.clone();
                        let reset = self.clone();
                        let view = entity.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                // A new press outside the slider supersedes a drag whose
                                // release may have happened after the window lost input.
                                reset.0.fraction.set(None);
                            }
                        });
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture {
                                return;
                            }
                            let Some(previous) = moved.0.fraction.get() else {
                                return;
                            };
                            if event.pressed_button != Some(MouseButton::Left) {
                                moved.0.fraction.set(None);
                            } else if let Some(fraction) =
                                fraction_at(moved.0.bounds.get(), event.position.x)
                                && fraction != previous
                            {
                                moved.0.fraction.set(Some(fraction));
                                let _ = view.update(cx, |view, cx| {
                                    action(view, value(fraction), window, cx)
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture
                                && event.button == MouseButton::Left
                                && let Some(previous) = finished.0.fraction.take()
                                && let Some(fraction) =
                                    fraction_at(finished.0.bounds.get(), event.position.x)
                                && fraction != previous
                            {
                                let _ = entity.update(cx, |view, cx| {
                                    action(view, value(fraction), window, cx)
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
