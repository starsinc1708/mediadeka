use gpui::{Context, Div, prelude::*};
use guise::{Chip, Size};

use crate::ui::MainView;

use super::super::network::NetworkState;
use super::{
    PAGE, action,
    presentation::{self, Tone},
};

impl MainView {
    pub(super) fn acquisition_network_catalogs(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let pane = &self.acquisition;
        let network = &pane.network;
        let glass = self.glass_controls(cx);
        let editable =
            interactive && pane.task.is_none() && !network.approving && !network.configuring;
        let searching = matches!(network.state, Some(NetworkState::Pending));
        let enrolled = network
            .endpoints
            .as_ref()
            .is_some_and(|list| !list.is_empty())
            || network
                .indexes
                .as_ref()
                .is_some_and(|list| !list.is_empty());
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.network-title"),
                crate::tr!("acq.network-scope"),
                cx,
            ))
            .child(network.input.clone())
            .child(
                action(
                    glass,
                    "acq-network-enroll".into(),
                    crate::tr!("acq.network-enroll"),
                    801,
                    editable,
                )
                .on_click(
                    cx.listener(|view, _, _, cx| view.configure_network_catalog(false, None, cx)),
                ),
            )
            .when_some(network.endpoints.as_ref(), |section, endpoints| {
                section.children(
                    endpoints
                        .iter()
                        .cloned()
                        .enumerate()
                        .map(|(index, endpoint)| {
                            presentation::actions()
                                .child(presentation::note(endpoint.as_str().to_owned(), cx))
                                .child(
                                    action(
                                        glass,
                                        format!("acq-network-remove-{index}"),
                                        crate::tr!("acq.network-remove"),
                                        802 + index as isize,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.configure_network_catalog(
                                                false,
                                                Some(endpoint.clone()),
                                                cx,
                                            );
                                        },
                                    )),
                                )
                        }),
                )
            })
            .child(presentation::intro(
                crate::tr!("acq.search-index-title"),
                crate::tr!("acq.search-index-scope"),
                cx,
            ))
            .child(network.index_input.clone())
            .child(
                action(
                    glass,
                    "acq-search-index-enroll".into(),
                    crate::tr!("acq.network-enroll"),
                    841,
                    editable,
                )
                .on_click(
                    cx.listener(|view, _, _, cx| view.configure_network_catalog(true, None, cx)),
                ),
            )
            .when_some(network.indexes.as_ref(), |section, indexes| {
                section.children(
                    indexes
                        .iter()
                        .cloned()
                        .enumerate()
                        .map(|(index, endpoint)| {
                            presentation::actions()
                                .child(presentation::note(endpoint.as_str().to_owned(), cx))
                                .child(
                                    action(
                                        glass,
                                        format!("acq-search-index-remove-{index}"),
                                        crate::tr!("acq.network-remove"),
                                        842 + index as isize,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.configure_network_catalog(
                                                true,
                                                Some(endpoint.clone()),
                                                cx,
                                            );
                                        },
                                    )),
                                )
                        }),
                )
            })
            .when(
                pane.request.is_some()
                    && !enrolled
                    && network.endpoints.is_some()
                    && network.indexes.is_some(),
                |section| {
                    section.child(presentation::note(
                        crate::tr!("acq.search-index-unconfigured"),
                        cx,
                    ))
                },
            )
            .when(pane.request.is_some() && enrolled, |section| {
                section.child(presentation::actions().child(if searching {
                    action(
                        glass,
                        "acq-network-cancel".into(),
                        crate::tr!("acq.cancel"),
                        815,
                        interactive,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.stop_network_catalog_search(cx)))
                } else {
                    action(
                        glass,
                        "acq-network-refresh".into(),
                        crate::tr!("acq.network-refresh"),
                        815,
                        editable,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.start_network_catalog_search(cx)))
                }))
            })
            .when(network.approving, |section| {
                section.child(presentation::state(
                    "acq-network-verifying",
                    crate::tr!("acq.network-verifying"),
                    Tone::Neutral,
                    cx,
                ))
            })
            .when_some(network.status.as_ref(), |section, (message, tone)| {
                section.child(presentation::state(
                    "acq-network-status",
                    message.clone(),
                    *tone,
                    cx,
                ))
            })
            .when_some(network.claim.as_ref(), |section, claim| {
                section.child(
                    presentation::subgroup(cx)
                        .child(self.acquisition_selection_anchor(cx))
                        .child(presentation::intro(
                            crate::tr!("acq.network-approve-title"),
                            crate::tr!("acq.network-approve-help"),
                            cx,
                        ))
                        .child(presentation::note(
                            format!("{} · {}", claim.title, claim.endpoint),
                            cx,
                        ))
                        .child(presentation::note(
                            crate::trf!("acq.rights", authority = &claim.authority),
                            cx,
                        ))
                        .child(presentation::note(
                            crate::trf!(
                                "acq.network-catalog-digest",
                                digest = &claim.snapshot_sha256
                            ),
                            cx,
                        ))
                        .child(network.peer.clone())
                        .child(
                            presentation::actions()
                                .child(
                                    Chip::new(
                                        "acq-network-consent",
                                        crate::tr!("acq.network-consent"),
                                    )
                                    .size(Size::Sm)
                                    .tab_order(830)
                                    .checked(network.confirmed)
                                    .when(editable, |chip| {
                                        chip.on_change(cx.listener(|view, _, _, cx| {
                                            let network = &mut view.acquisition.network;
                                            network.confirmed = !network.confirmed;
                                            cx.notify();
                                        }))
                                    }),
                                )
                                .child(
                                    action(
                                        glass,
                                        "acq-network-approve".into(),
                                        crate::tr!("acq.network-approve"),
                                        831,
                                        editable && network.confirmed,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.approve_network_claim(cx);
                                        },
                                    )),
                                ),
                        ),
                )
            })
            .when_some(network.state.as_ref(), |section, state| {
                section.child(self.network_catalog_results(state, editable, cx))
            })
    }

    fn network_catalog_results(
        &self,
        state: &NetworkState,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let (result, indexed) = match state {
            NetworkState::Pending => {
                return presentation::stack()
                    .child(presentation::note(crate::tr!("acq.network-pending"), cx));
            }
            NetworkState::Cancelled => {
                return presentation::stack()
                    .child(presentation::note(crate::tr!("acq.network-cancelled"), cx));
            }
            NetworkState::Failed(error) => {
                return presentation::stack().child(presentation::state(
                    "acq-network-search-failed",
                    error.clone(),
                    Tone::Error,
                    cx,
                ));
            }
            NetworkState::Ready(result, indexed) => (result, indexed),
        };
        let network = &self.acquisition.network;
        let generation = self.network_generation();
        let pages = result.hits.len().div_ceil(PAGE);
        let page = network.page;
        let index_page = network.index_page;
        let index_pages = indexed.hits.len().div_ceil(PAGE);
        let glass = self.glass_controls(cx);
        presentation::stack()
            .children(
                result
                    .failures
                    .iter()
                    .chain(&indexed.failures)
                    .map(|failure| {
                        presentation::note(
                            crate::trf!(
                                "acq.network-endpoint-failed",
                                endpoint = &failure.endpoint,
                                reason = &failure.reason
                            ),
                            cx,
                        )
                    }),
            )
            .when(result.hits.is_empty() && indexed.hits.is_empty(), |list| {
                list.child(presentation::note(crate::tr!("acq.network-empty"), cx))
            })
            .children(
                result
                    .hits
                    .iter()
                    .enumerate()
                    .skip(page * PAGE)
                    .take(PAGE)
                    .map(|(index, hit)| {
                        let mut summary = vec![hit.title.clone()];
                        if !hit.artist.is_empty() {
                            summary.push(hit.artist.clone());
                        }
                        summary.extend(hit.edition.iter().cloned());
                        summary.extend(hit.year.map(|year| year.to_string()));
                        summary.push(crate::trf!(
                            "acq.search-file-count",
                            count = hit.file_indices.len()
                        ));
                        if hit.size_bytes != 0 {
                            summary.push(crate::trf!(
                                "acq.search-result-size",
                                bytes = crate::localization::active().integer(hit.size_bytes)
                            ));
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
                            summary.push(crate::trf!("acq.search-format-declared", formats));
                        }
                        let label = summary.join(" · ");
                        presentation::subgroup(cx)
                            .child(presentation::note(label, cx))
                            .child(presentation::note(
                                crate::trf!("acq.network-provenance", endpoint = &hit.endpoint),
                                cx,
                            ))
                            .child(
                                action(
                                    glass,
                                    format!("acq-network-hit-{index}"),
                                    crate::tr!("acq.network-review"),
                                    816 + (index % PAGE) as isize,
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
            .when(!indexed.hits.is_empty(), |list| {
                list.child(presentation::note(
                    crate::tr!("acq.search-index-results"),
                    cx,
                ))
                .children(
                    indexed
                        .hits
                        .iter()
                        .enumerate()
                        .skip(index_page * PAGE)
                        .take(PAGE)
                        .map(|(index, hit)| {
                            let found = &hit.authorized;
                            let mut label = vec![found.title.clone()];
                            label.extend(
                                found
                                    .album
                                    .iter()
                                    .filter(|album| *album != &found.title)
                                    .cloned(),
                            );
                            label.extend(found.edition.iter().cloned());
                            label.extend(found.year.map(|year| year.to_string()));
                            presentation::subgroup(cx)
                                .child(presentation::note(label.join(" · "), cx))
                                .child(presentation::note(
                                    crate::trf!("acq.network-provenance", endpoint = &hit.endpoint),
                                    cx,
                                ))
                                .child(
                                    action(
                                        glass,
                                        format!("acq-search-index-result-{index}"),
                                        crate::tr!("acq.network-review"),
                                        850 + (index % PAGE) as isize,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.choose_index_result(generation, index, cx);
                                        },
                                    )),
                                )
                        }),
                )
                .when(index_pages > 1, |list| {
                    list.child(presentation::actions().children([false, true].map(|next| {
                        let enabled = if next {
                            index_page + 1 < index_pages
                        } else {
                            index_page > 0
                        };
                        action(
                            glass,
                            format!("acq-search-index-page-{next}"),
                            if next {
                                crate::tr!("acq.next")
                            } else {
                                crate::tr!("acq.prev")
                            },
                            866 + isize::from(next),
                            editable && enabled,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change_index_results_page(next, cx)
                        }))
                    })))
                })
            })
            .when(pages > 1, |list| {
                list.child(presentation::actions().children([false, true].map(|next| {
                    let enabled = if next { page + 1 < pages } else { page > 0 };
                    action(
                        glass,
                        format!("acq-network-page-{next}"),
                        if next {
                            crate::tr!("acq.next")
                        } else {
                            crate::tr!("acq.prev")
                        },
                        827,
                        editable && enabled,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.change_network_results_page(next, cx);
                    }))
                })))
            })
    }
}
