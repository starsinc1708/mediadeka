use std::cell::Cell;
#[cfg(all(test, windows, feature = "capture"))]
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, IntoElement, Pixels, ScrollHandle, Window, div,
    prelude::*, px,
};
#[cfg(all(test, windows, feature = "capture"))]
use gpui::{Bounds, point, size};

use crate::ui::components::scrollbar::{scroll_offset, set_handle_offset};

const FOCUS_MARGIN: f32 = 6.;

#[cfg(all(test, windows, feature = "capture"))]
pub(in crate::ui) type FocusBounds = (Bounds<Pixels>, Bounds<Pixels>);

#[cfg(all(test, windows, feature = "capture"))]
pub(in crate::ui) type CaptureBounds = Rc<Cell<Option<FocusBounds>>>;

#[derive(IntoElement)]
pub(in crate::ui) struct RevealFocusedItem {
    pub id: ElementId,
    pub item: AnyElement,
    pub scroll: ScrollHandle,
    pub top_clearance: Pixels,
    #[cfg(all(test, windows, feature = "capture"))]
    pub capture: Option<CaptureBounds>,
}

struct ItemFocus {
    scope: FocusHandle,
    entered: Cell<bool>,
}

#[derive(IntoElement)]
struct KeyboardFocusReveal(RevealFocusedItem);

impl RenderOnce for KeyboardFocusReveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.render_for_input(window, cx, true)
    }
}

impl RenderOnce for RevealFocusedItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.render_for_input(window, cx, false)
    }
}

impl RevealFocusedItem {
    pub(in crate::ui) fn keyboard_only(self) -> impl IntoElement {
        KeyboardFocusReveal(self)
    }

    fn render_for_input(
        self,
        window: &mut Window,
        cx: &mut App,
        keyboard_only: bool,
    ) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| ItemFocus {
            scope: cx.focus_handle(),
            entered: Cell::new(false),
        });
        let scope = state.read(cx).scope.clone();
        let scroll = self.scroll;
        let reveal = scope.clone();
        div()
            .child(self.item)
            .on_children_prepainted(move |children, window, cx| {
                let focused = reveal.contains_focused(window, cx);
                let was_focused = state.read(cx).entered.replace(focused);
                let Some(bounds) = children.first().filter(|_| focused) else {
                    return;
                };
                let viewport = scroll.bounds();
                let top = viewport.top() + self.top_clearance + px(FOCUS_MARGIN);
                let bottom = viewport.bottom() - px(FOCUS_MARGIN);
                #[cfg(all(test, windows, feature = "capture"))]
                if let Some(capture) = &self.capture {
                    let visible = Bounds::new(
                        point(viewport.left(), top),
                        size(viewport.size.width, (bottom - top).max(px(0.))),
                    );
                    capture.set(Some((*bounds, visible)));
                }
                if was_focused || (keyboard_only && !window.last_input_was_keyboard()) {
                    return;
                }
                let distance = if bounds.top() < top {
                    bounds.top() - top
                } else if bounds.bottom() > bottom {
                    bounds.bottom() - bottom
                } else {
                    return;
                };
                let offset = scroll_offset(&scroll);
                let scroll = scroll.clone();
                let reveal = reveal.clone();
                window.defer(cx, move |window, cx| {
                    if (!keyboard_only || window.last_input_was_keyboard())
                        && reveal.contains_focused(window, cx)
                        && scroll_offset(&scroll) == offset
                        && set_handle_offset(&scroll, offset + distance)
                    {
                        window.refresh();
                    }
                });
            })
            .id(self.id)
            .track_focus(&scope)
    }
}
