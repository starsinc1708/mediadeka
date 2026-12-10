use std::sync::atomic::AtomicBool;

use gpui::{Context, Div, div, prelude::*};

use crate::{
    acquisition::{self, PublicIndexHit, TorrentSearchQuery},
    runtime,
    ui::MainView,
};

use super::super::{
    PAGE,
    presentation::{self, Tone},
    view::action,
};
use super::{State, pager, pending_status};

#[derive(Clone, Copy)]
pub(super) enum PublicSource {
    Knaben,
    TorrentsCsv,
}

impl PublicSource {
    const ALL: [Self; 2] = [Self::Knaben, Self::TorrentsCsv];

    fn key(self) -> &'static str {
        match self {
            Self::Knaben => "knaben",
            Self::TorrentsCsv => "torrents-csv",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Knaben => "Knaben",
            Self::TorrentsCsv => "TorrentsCSV",
        }
    }

    fn button_label(self) -> &'static str {
        match self {
            Self::Knaben => crate::tr!("acq.public-search-knaben"),
            Self::TorrentsCsv => crate::tr!("acq.public-search-csv"),
        }
    }

    fn search(
        self,
        query: &TorrentSearchQuery,
        stop: &AtomicBool,
    ) -> Result<Vec<PublicIndexHit>, String> {
        match self {
            Self::Knaben => acquisition::search_knaben_index(query, stop),
            Self::TorrentsCsv => acquisition::search_torrents_csv(query, stop),
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Knaben => crate::tr!("acq.public-results-knaben"),
            Self::TorrentsCsv => crate::tr!("acq.public-results-csv"),
        }
    }
}

impl MainView {
    fn start_public_index_search(&mut self, source: PublicSource, cx: &mut Context<Self>) {
        if !self.workspace.on_settings() {
            return;
        }
        let pane = &mut self.acquisition;
        let Some(query) = pane.request.as_ref().map(|request| request.query()) else {
            return;
        };
        let discovery = &mut pane.discovery;
        if discovery.public.task.is_some() {
            return;
        }
        discovery.source = Some(source);
        let (generation, stop) = discovery.public.begin();
        discovery.public.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || source.search(&query, &stop))
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.acquisition.discovery.public.finish(generation, result) {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_public_indexes(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let discovery = &self.acquisition.discovery;
        let search = &discovery.public;
        let glass = self.glass_controls(cx);
        let busy = search.task.is_some();
        let actions = presentation::actions()
            .children(
                PublicSource::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, source)| {
                        action(
                            glass,
                            format!("acq-public-search-{}", source.key()),
                            source.button_label(),
                            1_342 + index as isize,
                            interactive && !busy,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.start_public_index_search(source, cx)
                        }))
                    }),
            )
            .when(busy, |row| {
                row.child(
                    action(
                        glass,
                        "acq-public-cancel".into(),
                        crate::tr!("acq.cancel"),
                        1_344,
                        interactive,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.acquisition.discovery.public.cancel() {
                            cx.notify();
                        }
                    })),
                )
            });
        let content = presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.public-title"),
                crate::tr!("acq.public-hint"),
                cx,
            ))
            .child(actions);
        let Some(source) = discovery.source else {
            return content;
        };
        let content = content.child(presentation::note(source.heading(), cx));
        match search.state.as_ref() {
            None => content,
            Some(State::Pending) => content.child(pending_status(
                "acq-public-pending",
                crate::trf!("acq.public-pending", source = source.name()),
                cx,
            )),
            Some(State::Cancelled) => content.child(presentation::state(
                "acq-public-cancelled",
                crate::tr!("acq.public-cancelled"),
                Tone::Neutral,
                cx,
            )),
            Some(State::Failed) => content.child(presentation::state(
                "acq-public-failed",
                crate::trf!("acq.public-failed", source = source.name()),
                Tone::Error,
                cx,
            )),
            Some(State::Ready(hits)) if hits.is_empty() => content.child(presentation::state(
                "acq-public-empty",
                crate::trf!("acq.public-empty", source = source.name()),
                Tone::Neutral,
                cx,
            )),
            Some(State::Ready(hits)) => {
                let page = search.page;
                let pages = hits.len().div_ceil(PAGE);
                content
                    .children(hits.iter().skip(page * PAGE).take(PAGE).map(|hit| {
                        let origin = hit.origin.as_ref().map_or_else(
                            || source.name().to_owned(),
                            |origin| format!("{} · {origin}", source.name()),
                        );
                        let availability = hit.seeders.map_or_else(
                            || crate::tr!("acq.public-seeders-unknown").to_owned(),
                            |count| {
                                crate::trf!(
                                    "acq.public-seeders",
                                    count = crate::localization::active().integer(u64::from(count))
                                )
                            },
                        );
                        presentation::subgroup(cx)
                            .child(div().child(hit.title.clone()))
                            .child(presentation::note(
                                crate::trf!("acq.public-origin", source = origin),
                                cx,
                            ))
                            .child(presentation::note(availability, cx))
                            .when(hit.exact_title_match, |row| {
                                row.child(presentation::note(
                                    crate::tr!("acq.public-title-match"),
                                    cx,
                                ))
                            })
                            .child(presentation::note(
                                crate::tr!("acq.public-rights-unverified"),
                                cx,
                            ))
                    }))
                    .when(pages > 1, |group| {
                        group.child(pager(
                            "acq-public",
                            1_345,
                            glass,
                            page,
                            pages,
                            interactive,
                            |next, button| {
                                button.on_click(cx.listener(move |view, _, _, cx| {
                                    if view.acquisition.discovery.public.change_page(next) {
                                        cx.notify();
                                    }
                                }))
                            },
                        ))
                    })
            }
        }
    }
}
