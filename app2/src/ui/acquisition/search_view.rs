use gpui::{Context, Div, canvas, div, prelude::*};

use crate::{
    acquisition::{TorrentSearchHit, preferences::QualityPreference},
    ui::{MainView, components::scrollbar::set_handle_offset},
};

use super::super::{network::NetworkState, search::SearchState};
use super::{
    PAGE, action,
    presentation::{self, Tone},
    quality_view,
};

fn declared_quality_order(hit: &TorrentSearchHit) -> u8 {
    let formats = &hit.declared_formats;
    if formats
        .iter()
        .flatten()
        .any(|format| !format.lossless_container())
    {
        2
    } else if formats.is_empty() || formats.iter().any(Option::is_none) {
        1
    } else {
        0
    }
}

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
            crate::tr!("acq.music-options"),
            crate::tr!("acq.music-options-note"),
            cx,
        ));
        if let Some(request) = &pane.request {
            section = section
                .child(presentation::note(request.caption(), cx))
                .child(presentation::note(crate::tr!("acq.music-intro"), cx));
        }
        section = match &pane.search {
            None | Some(SearchState::Pending) => section.child(presentation::state(
                "acq-search-pending",
                crate::tr!("acq.music-searching"),
                Tone::Neutral,
                cx,
            )),
            Some(SearchState::Failed(error)) => section.child(presentation::state(
                "acq-search-error",
                if pane.technical_details {
                    crate::trf!("acq.search-error", error)
                } else {
                    crate::tr!("acq.music-search-failed").to_owned()
                },
                Tone::Error,
                cx,
            )),
            Some(SearchState::Results(hits)) if hits.is_empty() => {
                section.child(presentation::state(
                    "acq-search-empty",
                    crate::tr!("acq.music-options-empty"),
                    Tone::Neutral,
                    cx,
                ))
            }
            Some(SearchState::Results(hits)) => {
                let page = pane.search_page;
                let pages = hits.len().div_ceil(PAGE);
                let mut ordered: Vec<_> = hits.iter().collect();
                match pane.quality_preference.quality() {
                    QualityPreference::Ask => {}
                    QualityPreference::SpaceSaver => {
                        ordered.sort_by_key(|hit| (hit.size_bytes == 0, hit.size_bytes))
                    }
                    QualityPreference::Maximum | QualityPreference::Lossless => {
                        ordered.sort_by_key(|hit| declared_quality_order(hit));
                    }
                }
                section
                    .child(presentation::note(
                        crate::trf!("acq.search-count", count = hits.len()),
                        cx,
                    ))
                    .children(
                        ordered
                            .into_iter()
                            .enumerate()
                            .skip(page * PAGE)
                            .take(PAGE)
                            .map(|(index, hit)| {
                                let selection = hit.clone();
                                let selected = same_selection(pane.selected_hit.as_deref(), hit);
                                option_summary(hit, cx).child(
                                    action(
                                        glass,
                                        format!("acq-search-hit-{index}"),
                                        if selected {
                                            crate::tr!("acq.music-viewing-option")
                                        } else {
                                            crate::tr!("acq.music-choose-option")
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
                            }),
                    )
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
        let editable = editable && !matches!(pane.network.state, Some(NetworkState::Pending));
        section
            .when(pane.pending_hit, |section| {
                section.child(presentation::state(
                    "acq-search-verifying",
                    crate::tr!("acq.music-checking-option"),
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
                        })),
                    )
                },
            )
    }

    pub(super) fn acquisition_connected_catalog_options(
        &self,
        editable: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let pane = &self.acquisition;
        if pane.technical_details {
            return None;
        }
        let Some(NetworkState::Ready(results, _)) = pane.network.state.as_ref() else {
            return None;
        };
        if results.hits.is_empty() {
            return None;
        }
        let generation = self.network_generation();
        let glass = self.glass_controls(cx);
        let page = pane.network.page;
        let pages = results.hits.len().div_ceil(PAGE);
        Some(
            presentation::stack()
                .child(presentation::note(
                    crate::tr!("acq.music-connected-title"),
                    cx,
                ))
                .children(
                    results
                        .hits
                        .iter()
                        .enumerate()
                        .skip(page * PAGE)
                        .take(PAGE)
                        .map(|(index, hit)| {
                            let detail = hit
                                .declared_formats
                                .iter()
                                .flatten()
                                .map(|format| format.label())
                                .collect::<std::collections::BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>()
                                .join(", ");
                            presentation::subgroup(cx)
                                .child(presentation::note(
                                    format!("{} · {}", hit.title, hit.artist),
                                    cx,
                                ))
                                .child(presentation::note(quality_view::size(hit.size_bytes), cx))
                                .when(!detail.is_empty(), |row| {
                                    row.child(presentation::note(
                                        crate::trf!("acq.music-format-declared", format = detail),
                                        cx,
                                    ))
                                })
                                .child(
                                    action(
                                        glass,
                                        format!("acq-catalog-option-{index}"),
                                        crate::tr!("acq.music-connected-review"),
                                        875 + (index % PAGE) as isize,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.stage_network_claim(generation, index, cx);
                                        },
                                    )),
                                )
                        }),
                )
                .when(pages > 1, |list| {
                    list.child(presentation::actions().children([false, true].map(|next| {
                        let enabled = if next { page + 1 < pages } else { page > 0 };
                        action(
                            glass,
                            format!("acq-connected-catalog-page-{next}"),
                            if next {
                                crate::tr!("acq.next")
                            } else {
                                crate::tr!("acq.prev")
                            },
                            885 + isize::from(next),
                            editable && enabled,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change_network_results_page(next, cx)
                        }))
                    })))
                }),
        )
    }

    pub(super) fn acquisition_index_options(
        &self,
        editable: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let pane = &self.acquisition;
        let Some(NetworkState::Ready(_, indexed)) = pane.network.state.as_ref() else {
            return None;
        };
        let local = match pane.search.as_ref() {
            Some(SearchState::Results(hits)) => hits.as_slice(),
            _ => &[],
        };
        let mut options = indexed
            .hits
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                !local
                    .iter()
                    .any(|hit| same_selection(Some(hit), &row.authorized))
            })
            .peekable();
        options.peek()?;
        let generation = self.network_generation();
        let glass = self.glass_controls(cx);
        let page = pane.network.index_page;
        let total = options.clone().count();
        let pages = total.div_ceil(PAGE);
        let page = page.min(pages.saturating_sub(1));
        Some(
            presentation::stack()
                .child(presentation::note(crate::tr!("acq.music-more-options"), cx))
                .children(options.skip(page * PAGE).take(PAGE).enumerate().map(
                    |(row, (index, hit))| {
                        let selection = &hit.authorized;
                        let selected = same_selection(pane.selected_hit.as_deref(), selection);
                        option_summary(selection, cx).child(
                            action(
                                glass,
                                format!("acq-connected-option-{index}"),
                                if selected {
                                    crate::tr!("acq.music-viewing-option")
                                } else {
                                    crate::tr!("acq.music-choose-option")
                                },
                                840 + row as isize,
                                editable && !selected,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.choose_index_result(generation, index, cx);
                                },
                            )),
                        )
                    },
                ))
                .when(pages > 1, |list| {
                    list.child(presentation::actions().children([false, true].map(|next| {
                        action(
                            glass,
                            format!("acq-connected-page-{next}"),
                            if next {
                                crate::tr!("acq.next")
                            } else {
                                crate::tr!("acq.prev")
                            },
                            849 + isize::from(next),
                            editable && if next { page + 1 < pages } else { page > 0 },
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change_index_results_page(next, cx)
                        }))
                    })))
                }),
        )
    }
}

fn same_selection(active: Option<&TorrentSearchHit>, hit: &TorrentSearchHit) -> bool {
    active.is_some_and(|active| {
        active.catalog_pin == hit.catalog_pin
            && active.source_id == hit.source_id
            && active.file_indices == hit.file_indices
    })
}

fn option_summary(hit: &TorrentSearchHit, cx: &Context<MainView>) -> Div {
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
    if let Some(album) = &hit.album
        && album != &hit.title
    {
        details.push(album.clone());
    }
    details.extend(hit.edition.iter().cloned());
    details.extend(hit.year.map(|year| year.to_string()));
    let mut formats = hit
        .declared_formats
        .iter()
        .filter_map(|format| format.map(|format| format.label()))
        .collect::<Vec<_>>();
    formats.sort_unstable();
    formats.dedup();
    if formats.is_empty() {
        details.push(crate::tr!("acq.music-format-unknown").to_owned());
    } else {
        if hit.declared_formats.iter().any(Option::is_none) {
            formats.push(crate::tr!("acq.search-format-unreported"));
        }
        details.push(crate::trf!(
            "acq.music-format-declared",
            format = formats.join(", ")
        ));
    }
    details.push(if hit.size_bytes == 0 {
        crate::tr!("acq.music-size-unknown").to_owned()
    } else {
        quality_view::size(hit.size_bytes)
    });
    details.push(crate::trf!(
        "acq.music-file-count",
        count = hit.file_indices.len()
    ));
    presentation::subgroup(cx)
        .child(div().child(label))
        .child(presentation::note(details.join(" · "), cx))
}
