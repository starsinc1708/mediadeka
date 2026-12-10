use gpui::{Context, Div, canvas, div, prelude::*};

use crate::ui::{MainView, components::scrollbar::set_handle_offset};

use super::super::search::SearchState;
use super::{
    PAGE, action,
    presentation::{self, Tone},
};

impl MainView {
    pub(super) fn acquisition_selection_anchor(&self, cx: &Context<Self>) -> Div {
        let scroll = self.scroll.clone();
        let wake = self.acquisition.selection_jump.then(|| cx.weak_entity());
        div().relative().when_some(wake, |anchor, view| {
            anchor.child(
                canvas(
                    move |bounds, window, cx| {
                        let desired = bounds.top() - scroll.bounds().top() - scroll.offset().y;
                        window.defer(cx, move |_, cx| {
                            let _ = view.update(cx, |view, cx| {
                                if view.workspace.on_settings() && view.acquisition.selection_jump {
                                    view.acquisition.selection_jump = false;
                                    view.stop_workspace_scrolling();
                                    set_handle_offset(&view.scroll, desired);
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

    pub(super) fn acquisition_search_results(&self, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let mut section = presentation::stack().child(presentation::intro(
            crate::tr!("acq.search-title"),
            crate::tr!("acq.search-scope"),
            cx,
        ));
        section = match &pane.search {
            None | Some(SearchState::Pending) => section.child(presentation::state(
                "acq-search-pending",
                crate::tr!("acq.search-pending"),
                Tone::Neutral,
                cx,
            )),
            Some(SearchState::Failed(error)) => section.child(presentation::state(
                "acq-search-error",
                crate::trf!("acq.search-error", error),
                Tone::Error,
                cx,
            )),
            Some(SearchState::Results(hits)) if hits.is_empty() => {
                section.child(presentation::state(
                    "acq-search-empty",
                    crate::tr!("acq.search-empty"),
                    Tone::Neutral,
                    cx,
                ))
            }
            Some(SearchState::Results(hits)) => {
                let page = pane.search_page;
                let pages = hits.len().div_ceil(PAGE);
                section
                    .child(presentation::note(
                        crate::trf!("acq.search-count", count = hits.len()),
                        cx,
                    ))
                    .children(hits.iter().enumerate().skip(page * PAGE).take(PAGE).map(
                        |(index, hit)| {
                            let selection = hit.clone();
                            let selected = pane.selected_hit.as_ref().is_some_and(|active| {
                                active.catalog_pin == hit.catalog_pin
                                    && active.source_id == hit.source_id
                                    && active.file_indices == hit.file_indices
                            });
                            let label = if hit.artist.is_empty() {
                                hit.title.clone()
                            } else {
                                crate::trf!(
                                    "acq.search-result",
                                    title = &hit.title,
                                    artist = &hit.artist
                                )
                            };
                            let mut details = Vec::new();
                            if let Some(edition) = hit.edition.as_ref() {
                                details.push(edition.clone());
                            }
                            if let Some(year) = hit.year {
                                details.push(year.to_string());
                            }
                            if hit.declared_formats.iter().any(Option::is_some) {
                                let formats = hit
                                    .declared_formats
                                    .iter()
                                    .map(|format| {
                                        format.as_ref().map_or_else(
                                            || crate::tr!("acq.search-format-unreported"),
                                            |format| format.label(),
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                details.push(crate::trf!("acq.search-format-declared", formats));
                            }
                            if hit.size_bytes != 0 {
                                details.push(crate::trf!(
                                    "acq.search-result-size",
                                    bytes = crate::localization::active().integer(hit.size_bytes)
                                ));
                            }
                            if !hit.authority.is_empty() {
                                details.push(crate::trf!("acq.rights", authority = &hit.authority));
                            }
                            presentation::stack()
                                .child(presentation::note(label, cx))
                                .when(!details.is_empty(), |row| {
                                    row.child(presentation::note(details.join(" · "), cx))
                                })
                                .child(presentation::note(
                                    crate::trf!(
                                        "acq.search-file-count",
                                        count = hit.file_indices.len()
                                    ),
                                    cx,
                                ))
                                .child(
                                    action(
                                        glass,
                                        format!("acq-search-hit-{index}"),
                                        if selected {
                                            crate::tr!("acq.search-selected")
                                        } else {
                                            crate::tr!("acq.search-choose")
                                        },
                                        701 + (index % PAGE) as isize,
                                        editable && !selected,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.choose_search_result(selection.clone(), cx);
                                        },
                                    )),
                                )
                        },
                    ))
                    .when(pages > 1, |list| {
                        list.child(presentation::actions().children([false, true].map(|next| {
                            let enabled = if next { page + 1 < pages } else { page > 0 };
                            action(
                                glass,
                                format!("acq-search-page-{next}"),
                                if next {
                                    crate::tr!("acq.next")
                                } else {
                                    crate::tr!("acq.prev")
                                },
                                709,
                                editable && enabled,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.original_search_page(next, cx);
                                },
                            ))
                        })))
                    })
            }
        };
        let editable = editable
            && !matches!(
                pane.network.state,
                Some(super::super::network::NetworkState::Pending)
            );
        section
            .when(pane.pending_hit, |section| {
                section.child(presentation::state(
                    "acq-search-verifying",
                    crate::tr!("acq.search-verifying"),
                    Tone::Neutral,
                    cx,
                ))
            })
            .when(
                !matches!(pane.search, Some(SearchState::Pending)),
                |section| {
                    section.child(
                        action(
                            glass,
                            "acq-search-retry".into(),
                            crate::tr!("acq.search-retry"),
                            709,
                            editable,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.start_original_search(cx);
                            view.start_network_catalog_search(cx);
                        })),
                    )
                },
            )
    }
}
