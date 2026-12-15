use gpui::{Context, Div, FontWeight, Role, canvas, div, prelude::*, px};
use guise::Button;

use crate::ui::{MainView, components::scrollbar::set_handle_offset, fluid_glass::tokens::text};

use super::super::OriginalRequest;
use super::{PAGE, action, presentation};

impl MainView {
    pub(in crate::ui) fn acquisition_entrypoint(
        &self,
        request: OriginalRequest,
        cx: &Context<Self>,
    ) -> Button {
        self.acquisition_entrypoint_at(request, "acq-track-entrypoint".into(), 40, cx)
    }

    pub(in crate::ui) fn acquisition_entrypoint_at(
        &self,
        request: OriginalRequest,
        id: String,
        order: isize,
        cx: &Context<Self>,
    ) -> Button {
        action(self.glass_controls(cx), id, request.label(), order, true).on_click(cx.listener(
            move |view, _, window, cx| {
                view.open_original_acquisition(request.clone(), window, cx);
            },
        ))
    }

    pub(super) fn acquisition_heading(&self, cx: &Context<Self>) -> impl IntoElement {
        self.acquisition_anchor(false, cx)
            .text_size(px(text::SECTION_TITLE))
            .font_weight(FontWeight::SEMIBOLD)
            .child(crate::tr!("acq.title"))
    }

    pub(super) fn acquisition_anchor(
        &self,
        queue: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (id, title, focus, pending) = if queue {
            (
                "acq-download-heading",
                crate::tr!("acq.download-title"),
                &self.acquisition.queue_focus,
                self.acquisition.queue_jump,
            )
        } else {
            (
                "acq-heading",
                crate::tr!("acq.title"),
                &self.acquisition.focus,
                self.acquisition.jump,
            )
        };
        let scroll = self.scroll.clone();
        let jump = pending.then(|| cx.weak_entity());
        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Heading)
            .aria_label(title)
            .relative()
            .track_focus(focus)
            .when_some(jump, |heading, view| {
                heading.child(
                    canvas(
                        move |bounds, window, cx| {
                            let desired = bounds.top() - scroll.bounds().top() - scroll.offset().y;
                            window.defer(cx, move |window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    let pane = &mut view.acquisition;
                                    let (pending, focus) = if queue {
                                        (&mut pane.queue_jump, pane.queue_focus.clone())
                                    } else {
                                        (&mut pane.jump, pane.focus.clone())
                                    };
                                    if view.workspace.on_settings() && std::mem::take(pending) {
                                        view.stop_workspace_scrolling();
                                        set_handle_offset(&view.scroll, desired);
                                        window.focus(&focus, cx);
                                        cx.notify();
                                    }
                                });
                            });
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0(),
                )
            })
    }

    pub(super) fn acquisition_catalogs(
        &self,
        editable: bool,
        advanced: bool,
        cx: &Context<Self>,
    ) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.catalogs"),
                crate::tr!("acq.catalogs-description"),
                cx,
            ))
            .when(pane.catalogs.is_empty(), |list| {
                list.child(presentation::note(
                    if pane.catalogs_loaded {
                        crate::tr!("acq.no-catalogs")
                    } else {
                        crate::tr!("settings.storage.pending")
                    },
                    cx,
                ))
            })
            .children(
                pane.catalogs
                    .iter()
                    .skip(pane.catalog_page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(index, catalog)| {
                        let pin = catalog.pin.clone();
                        let revoke_pin = pin.clone();
                        let confirming = pane.revoke_pending.as_deref() == Some(pin.as_str());
                        let active = pane.preview_pin.as_deref() == Some(pin.as_str());
                        let label = if advanced
                            || confirming
                            || pane
                                .catalogs
                                .iter()
                                .any(|other| other.pin != pin && other.label == catalog.label)
                        {
                            crate::trf!(
                                "acq.catalog-label",
                                label = &catalog.label,
                                pin = pin.chars().take(12).collect::<String>()
                            )
                        } else {
                            catalog.label.clone()
                        };
                        presentation::actions()
                            .child(presentation::note(label, cx))
                            .child(
                                action(
                                    glass,
                                    format!("acq-catalog-open-{index}"),
                                    crate::tr!("acq.catalog-open"),
                                    713,
                                    editable && !active,
                                )
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.use_acquisition_catalog(pin.clone(), false, cx);
                                    },
                                )),
                            )
                            .child(
                                action(
                                    glass,
                                    format!("acq-catalog-revoke-{index}"),
                                    if confirming {
                                        crate::tr!("acq.catalog-revoke-confirm")
                                    } else {
                                        crate::tr!("acq.catalog-revoke")
                                    },
                                    714,
                                    editable,
                                )
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        if confirming {
                                            view.use_acquisition_catalog(
                                                revoke_pin.clone(),
                                                true,
                                                cx,
                                            );
                                        } else {
                                            view.acquisition.revoke_pending =
                                                Some(revoke_pin.clone());
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .when(confirming, |row| {
                                row.child(
                                    action(
                                        glass,
                                        format!("acq-catalog-revoke-cancel-{index}"),
                                        crate::tr!("acq.stop-revoke"),
                                        715,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.acquisition.revoke_pending = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(presentation::note(
                                    crate::tr!("acq.catalog-revoke-effect"),
                                    cx,
                                ))
                            })
                    }),
            )
            .when(pane.catalogs.len() > PAGE, |list| {
                list.child(presentation::actions().children([false, true].map(|next| {
                    let page = pane.catalog_page;
                    let pages = pane.catalogs.len().div_ceil(PAGE);
                    let active = if next { page + 1 < pages } else { page > 0 };
                    action(
                        glass,
                        format!("acq-catalog-page-{next}"),
                        if next {
                            crate::tr!("acq.next")
                        } else {
                            crate::tr!("acq.prev")
                        },
                        715,
                        editable && active,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.acquisition.revoke_pending = None;
                        view.acquisition.catalog_page = if next {
                            (page + 1).min(pages - 1)
                        } else {
                            page.saturating_sub(1)
                        };
                        cx.notify();
                    }))
                })))
            })
    }
}
