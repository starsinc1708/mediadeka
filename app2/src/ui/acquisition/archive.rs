use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Div, Task, div, prelude::*};

use crate::{
    acquisition::{self, ArchiveTorrentHit},
    runtime,
    ui::{MainView, components::content_state::refresh_indicator},
};

use super::{
    PAGE,
    presentation::{self, Tone},
    view::action,
};

enum State {
    Pending,
    Cancelled,
    Failed,
    Ready(Vec<ArchiveTorrentHit>),
}

#[derive(Default)]
pub(super) struct ArchiveUi {
    generation: u64,
    task: Option<Task<()>>,
    stop: Option<Arc<AtomicBool>>,
    state: Option<State>,
    page: usize,
}

impl ArchiveUi {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.task = None;
        self.state = None;
        self.page = 0;
    }
}

impl Drop for ArchiveUi {
    fn drop(&mut self) {
        self.reset();
    }
}

impl MainView {
    fn start_archive_search(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.on_settings() {
            return;
        }
        let pane = &mut self.acquisition;
        let Some(query) = pane.request.as_ref().map(|request| request.query()) else {
            return;
        };
        let archive = &mut pane.archive;
        if archive.task.is_some() {
            return;
        }
        archive.reset();
        let generation = archive.generation;
        let stop = Arc::new(AtomicBool::new(false));
        archive.stop = Some(stop.clone());
        archive.state = Some(State::Pending);
        archive.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || acquisition::search_archive_torrents(&query, &stop))
                .await;
            let _ = view.update(cx, |view, cx| {
                let archive = &mut view.acquisition.archive;
                if archive.generation != generation {
                    return;
                }
                archive.task = None;
                archive.stop = None;
                archive.state = Some(match result {
                    Ok(hits) => State::Ready(hits),
                    Err(_) => State::Failed,
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn cancel_archive_search(&mut self, cx: &mut Context<Self>) {
        let archive = &mut self.acquisition.archive;
        if archive.task.is_some() {
            archive.reset();
            archive.state = Some(State::Cancelled);
            cx.notify();
        }
    }

    fn change_archive_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let archive = &mut self.acquisition.archive;
        if let Some(State::Ready(hits)) = archive.state.as_ref() {
            let pages = hits.len().div_ceil(PAGE);
            archive.page = if next {
                (archive.page + 1).min(pages.saturating_sub(1))
            } else {
                archive.page.saturating_sub(1)
            };
            cx.notify();
        }
    }

    pub(super) fn acquisition_archive(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let archive = &self.acquisition.archive;
        let glass = self.glass_controls(cx);
        let busy = archive.task.is_some();
        let content = presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.archive-title"),
                crate::tr!("acq.archive-hint"),
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        action(
                            glass,
                            "acq-archive-search".into(),
                            crate::tr!("acq.archive-search"),
                            1_360,
                            interactive && !busy,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.start_archive_search(cx))),
                    )
                    .when(busy, |row| {
                        row.child(
                            action(
                                glass,
                                "acq-archive-cancel".into(),
                                crate::tr!("acq.cancel"),
                                1_361,
                                interactive,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.cancel_archive_search(cx))),
                        )
                    }),
            );
        match archive.state.as_ref() {
            None => content,
            Some(State::Pending) => {
                let label = crate::tr!("acq.archive-pending");
                content.child(
                    presentation::actions()
                        .child(refresh_indicator("acq-archive-pending", label, cx))
                        .child(presentation::note(label, cx)),
                )
            }
            Some(State::Cancelled) => content.child(presentation::state(
                "acq-archive-cancelled",
                crate::tr!("acq.archive-cancelled"),
                Tone::Neutral,
                cx,
            )),
            Some(State::Failed) => content.child(presentation::state(
                "acq-archive-failed",
                crate::tr!("acq.archive-failed"),
                Tone::Error,
                cx,
            )),
            Some(State::Ready(hits)) if hits.is_empty() => content.child(presentation::state(
                "acq-archive-empty",
                crate::tr!("acq.archive-empty"),
                Tone::Neutral,
                cx,
            )),
            Some(State::Ready(hits)) => {
                let page = archive.page;
                let pages = hits.len().div_ceil(PAGE);
                content
                    .children(hits.iter().skip(page * PAGE).take(PAGE).enumerate().map(
                        |(index, hit)| {
                            let url = hit.item_url.clone();
                            presentation::subgroup(cx)
                                .child(div().child(hit.title.clone()))
                                .when(!hit.artist.is_empty(), |row| {
                                    row.child(presentation::note(hit.artist.clone(), cx))
                                })
                                .child(presentation::note(
                                    crate::trf!("acq.archive-license", license = hit.license_name),
                                    cx,
                                ))
                                .child(
                                    action(
                                        glass,
                                        format!("acq-archive-open-{}", hit.identifier),
                                        crate::tr!("acq.archive-open"),
                                        1_362 + index as isize,
                                        interactive,
                                    )
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                                )
                        },
                    ))
                    .when(pages > 1, |group| {
                        group.child(presentation::actions().children([false, true].map(|next| {
                            let enabled = if next { page + 1 < pages } else { page > 0 };
                            action(
                                glass,
                                format!("acq-archive-page-{next}"),
                                if next {
                                    crate::tr!("acq.next")
                                } else {
                                    crate::tr!("acq.prev")
                                },
                                1_371 + isize::from(next),
                                interactive && enabled,
                            )
                            .on_click(
                                cx.listener(move |view, _, _, cx| {
                                    view.change_archive_page(next, cx)
                                }),
                            )
                        })))
                    })
            }
        }
    }
}
