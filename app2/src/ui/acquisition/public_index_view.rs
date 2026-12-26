use std::sync::atomic::AtomicBool;

use gpui::{Context, Div, div, prelude::*};

use crate::{
    acquisition::{self, OpenDownload, OpenReleaseHit, PublicIndexHit, TorrentSearchQuery},
    runtime,
    ui::MainView,
};

use super::super::{
    PAGE,
    presentation::{self, Tone},
    view::action,
};
use super::{State, pager, pending_status};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PublicSource {
    Knaben,
    TorrentsCsv,
    Open,
}

impl PublicSource {
    const ALL: [Self; 3] = [Self::Knaben, Self::TorrentsCsv, Self::Open];

    fn key(self) -> &'static str {
        match self {
            Self::Knaben => "knaben",
            Self::TorrentsCsv => "torrents-csv",
            Self::Open => "open",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Knaben => "Knaben",
            Self::TorrentsCsv => "TorrentsCSV",
            Self::Open => "Open",
        }
    }

    fn button_label(self) -> &'static str {
        match self {
            Self::Knaben => crate::tr!("acq.public-search-knaben"),
            Self::TorrentsCsv => crate::tr!("acq.public-search-csv"),
            Self::Open => crate::tr!("acq.public-search-open"),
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
            Self::Open => {
                Err("Open source is searched in-process through the Open search action".into())
            }
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Knaben => crate::tr!("acq.public-results-knaben"),
            Self::TorrentsCsv => crate::tr!("acq.public-results-csv"),
            Self::Open => crate::tr!("acq.public-results-open"),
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
        if source == PublicSource::Open {
            if discovery.open.task.is_some() {
                return;
            }
            discovery.source = Some(source);
            discovery.open_message = None;
            let (generation, stop) = discovery.open.begin();
            discovery.open.task = Some(cx.spawn(async move |view, cx| {
                let result = runtime::network()
                    .spawn(move || acquisition::search_open_releases(&query, &stop))
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if view.acquisition.discovery.open.finish(generation, result) {
                        cx.notify();
                    }
                });
            }));
            cx.notify();
            return;
        }
        if discovery.public.task.is_some() {
            return;
        }
        discovery.source = Some(source);
        discovery.open_message = None;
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

    fn queue_open_magnet(&mut self, magnet: String, cx: &mut Context<Self>) {
        if magnet.is_empty() {
            return;
        }
        let _ = cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || {
                    acquisition::queue_open_magnet(&magnet)
                        .map_err(|error| error.message().to_owned())
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.acquisition.discovery.open_message = Some(match result {
                    Ok(download) => {
                        let name = if download.name.is_empty() {
                            download.id
                        } else {
                            download.name
                        };
                        crate::trf!("acq.public-download-queued", name = name)
                    }
                    Err(error) => format!("{} {error}", crate::tr!("acq.public-download-failed")),
                });
                cx.notify();
            });
        });
        cx.notify();
    }

    fn queue_open_request(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self
            .acquisition
            .request
            .as_ref()
            .map(|request| request.query())
        else {
            return;
        };
        let _ = cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || {
                    acquisition::queue_open_download(&query)
                        .map_err(|error| error.message().to_owned())
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.acquisition.discovery.open_message = Some(match result {
                    Ok(download) => {
                        let name = if download.name.is_empty() {
                            download.id
                        } else {
                            download.name
                        };
                        crate::trf!("acq.public-download-queued", name = name)
                    }
                    Err(error) => format!("{} {error}", crate::tr!("acq.public-download-failed")),
                });
                cx.notify();
            });
        });
        cx.notify();
    }

    fn refresh_open_downloads(&mut self, cx: &mut Context<Self>) {
        let discovery = &mut self.acquisition.discovery;
        if discovery.downloads.task.is_some() {
            return;
        }
        let (generation, _) = discovery.downloads.begin();
        discovery.downloads.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(acquisition::list_open_downloads)
                .await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .acquisition
                    .discovery
                    .downloads
                    .finish(generation, result)
                {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn remove_open_download(&mut self, id: String, cx: &mut Context<Self>) {
        let _ = cx.spawn(async move |view, cx| {
            let _ = runtime::network()
                .spawn(move || acquisition::remove_open_download(&id))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.refresh_open_downloads(cx);
                cx.notify();
            });
        });
    }

    pub(super) fn acquisition_public_indexes(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let discovery = &self.acquisition.discovery;
        let search = &discovery.public;
        let glass = self.glass_controls(cx);
        let busy = search.task.is_some() || discovery.open.task.is_some();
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
                        1_346,
                        interactive,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        let discovery = &mut view.acquisition.discovery;
                        let cancelled = discovery.public.cancel() | discovery.open.cancel();
                        if cancelled {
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
            .child(actions)
            .when(discovery.source == Some(PublicSource::Open), |content| {
                content
                    .child(
                        action(
                            glass,
                            "acq-open-request-download".into(),
                            crate::tr!("acq.public-request-download"),
                            1_347,
                            interactive,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.queue_open_request(cx))),
                    )
                    .child(
                        action(
                            glass,
                            "acq-open-downloads".into(),
                            crate::tr!("acq.public-downloads"),
                            1_348,
                            interactive,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_open_downloads(cx))),
                    )
                    .child(self.open_results_content(interactive, cx))
            });
        let Some(source) = discovery.source else {
            return content;
        };
        if source == PublicSource::Open {
            return content;
        }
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

    fn open_results_content(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let discovery = &self.acquisition.discovery;
        let glass = self.glass_controls(cx);
        let mut content = presentation::stack();
        match discovery.open.state.as_ref() {
            None => {}
            Some(State::Pending) => {
                content = content.child(pending_status(
                    "acq-open-pending",
                    crate::trf!("acq.public-pending", source = "Open"),
                    cx,
                ));
            }
            Some(State::Cancelled) => {
                content = content.child(presentation::state(
                    "acq-open-cancelled",
                    crate::tr!("acq.public-cancelled"),
                    Tone::Neutral,
                    cx,
                ));
            }
            Some(State::Failed) => {
                content = content.child(presentation::state(
                    "acq-open-failed",
                    crate::trf!("acq.public-failed", source = "Open"),
                    Tone::Error,
                    cx,
                ));
            }
            Some(State::Ready(hits)) if hits.is_empty() => {
                content = content.child(presentation::state(
                    "acq-open-empty",
                    crate::trf!("acq.public-empty", source = "Open"),
                    Tone::Neutral,
                    cx,
                ));
            }
            Some(State::Ready(hits)) => {
                let page = discovery.open.page;
                let pages = hits.len().div_ceil(PAGE);
                let rows =
                    hits.iter()
                        .skip(page * PAGE)
                        .take(PAGE)
                        .enumerate()
                        .map(|(index, hit)| {
                            open_hit_row(hit, page * PAGE + index, glass, interactive, cx)
                        });
                content = content.children(rows);
                if pages > 1 {
                    content = content.child(pager(
                        "acq-open",
                        1_360,
                        glass,
                        page,
                        pages,
                        interactive,
                        |next, button| {
                            button.on_click(cx.listener(move |view, _, _, cx| {
                                if view.acquisition.discovery.open.change_page(next) {
                                    cx.notify();
                                }
                            }))
                        },
                    ));
                }
            }
        }
        if let Some(message) = discovery.open_message.as_ref() {
            content = content.child(presentation::note(message.clone(), cx));
        }
        if let Some(State::Ready(downloads)) = discovery.downloads.state.as_ref() {
            if downloads.is_empty() {
                content = content.child(presentation::note(
                    crate::tr!("acq.public-downloads-empty"),
                    cx,
                ));
            } else {
                content = content.children(
                    downloads
                        .iter()
                        .enumerate()
                        .map(|(index, item)| download_row(item, index, glass, interactive, cx)),
                );
            }
        }
        content
    }
}

fn open_hit_row(
    hit: &OpenReleaseHit,
    index: usize,
    glass: crate::ui::components::glass_control::Material,
    interactive: bool,
    cx: &Context<MainView>,
) -> Div {
    let meta = format!(
        "{} · {} · {} · {} seeds",
        hit.source, hit.quality, hit.size, hit.seeds
    );
    let magnet = hit.magnet.clone();
    let enabled = !magnet.is_empty();
    presentation::subgroup(cx)
        .child(div().child(hit.title.clone()))
        .child(presentation::note(meta, cx))
        .child(
            action(
                glass,
                format!("acq-open-hit-{index}"),
                crate::tr!("acq.public-download"),
                1_370 + index as isize,
                interactive && enabled,
            )
            .on_click(
                cx.listener(move |view, _, _, cx| view.queue_open_magnet(magnet.clone(), cx)),
            ),
        )
}

fn download_row(
    item: &OpenDownload,
    index: usize,
    glass: crate::ui::components::glass_control::Material,
    interactive: bool,
    cx: &Context<MainView>,
) -> Div {
    let name = if item.name.is_empty() {
        item.id.clone()
    } else {
        item.name.clone()
    };
    let meta = format!(
        "{}% · {} · {} seeds · {}",
        item.progress.round() as u32,
        item.state,
        item.seeds,
        item.save_path
    );
    let id = item.id.clone();
    presentation::subgroup(cx)
        .child(div().child(name))
        .child(presentation::note(meta, cx))
        .child(
            action(
                glass,
                format!("acq-open-remove-{index}"),
                crate::tr!("acq.public-remove"),
                1_380 + index as isize,
                interactive,
            )
            .on_click(cx.listener(move |view, _, _, cx| view.remove_open_download(id.clone(), cx))),
        )
}
