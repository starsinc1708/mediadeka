use std::{cell::Cell, ops::Range};

use gpui::{
    AnyElement, App, AvailableSpace, IntoElement, Pixels, canvas, div, point, prelude::*, px, size,
};

pub(super) const LARGE_SECTION: usize = 32;

fn visible_rows(top: Pixels, bottom: Pixels, stride: Pixels, count: usize) -> Range<usize> {
    let first = ((f32::from(top) / f32::from(stride)).floor() as usize).saturating_sub(1);
    let last = ((f32::from(bottom) / f32::from(stride)).ceil() as usize).saturating_add(1);
    first.min(count)..last.min(count)
}

pub(super) fn virtual_rows(
    id: impl Into<gpui::ElementId>,
    count: usize,
    stride: Pixels,
    gap: Pixels,
    restore: Option<usize>,
    mut render: impl FnMut(usize, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    let height = (stride * count - gap).max(Pixels::ZERO);
    div()
        .id(id)
        .w_full()
        .flex_none()
        .child(
            canvas(
                move |bounds, window, cx| {
                    let viewport = window.content_mask().bounds;
                    let visible = visible_rows(
                        viewport.top() - bounds.top(),
                        viewport.bottom() - bounds.top(),
                        stride,
                        count,
                    );
                    let state = window
                        .use_keyed_state("visible-row-focus", cx, |_, _| Cell::new(None::<usize>));
                    let focused = state.read(cx).take();
                    let mut indices = visible.collect::<Vec<_>>();
                    indices.extend(
                        [
                            Some(0),
                            count.checked_sub(1),
                            focused.and_then(|i| i.checked_sub(1)),
                            focused,
                            focused.and_then(|i| i.checked_add(1)),
                            restore,
                        ]
                        .into_iter()
                        .flatten()
                        .filter(|&i| i < count),
                    );
                    indices.sort_unstable();
                    indices.dedup();
                    let mut rows = Vec::with_capacity(indices.len());
                    for index in indices {
                        let mut row = div()
                            .id(("virtual-row", index))
                            .w_full()
                            .child(render(index, cx))
                            .into_any_element();
                        let focus = row.prepaint_as_root(
                            bounds.origin + point(px(0.), stride * index),
                            size(
                                AvailableSpace::Definite(bounds.size.width),
                                AvailableSpace::MinContent,
                            ),
                            window,
                            cx,
                        );
                        if focus.is_some() {
                            state.read(cx).set(Some(index));
                        }
                        rows.push(row);
                    }
                    rows
                },
                |_, rows, window, cx| {
                    for mut row in rows {
                        row.paint(window, cx);
                    }
                },
            )
            .w_full()
            .h(height),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_sections_only_layout_the_viewport_and_its_neighbors() {
        assert_eq!(
            visible_rows(px(250_000.), px(250_600.), px(50.), 10_000),
            4999..5013
        );
        assert_eq!(
            visible_rows(px(502_000.), px(503_000.), px(50.), 10_000),
            10000..10000
        );
        assert_eq!(visible_rows(px(-500.), px(-20.), px(50.), 10_000), 0..1);
    }
}
