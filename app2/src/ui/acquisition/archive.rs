use gpui::{Context, Div, div, prelude::*};

use crate::{acquisition, runtime, ui::MainView};

use super::super::{
    PAGE,
    presentation::{self, Tone},
    view::action,
};
use super::{State, pager, pending_status};

impl MainView {
    fn start_archive_search(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.on_settings() {
            return;
        }
        let pane = &mut self.acquisition;
        let Some(query) = pane.request.as_ref().map(|request| request.query()) else {
            return;
        };
        let archive = &mut pane.discovery.archive;
        if archive.task.is_some() {
            return;
        }
        let (generation, stop) = archive.begin();
        archive.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || acquisition::search_archive_torrents(&query, &stop))
                .await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .acquisition
                    .discovery
                    .archive
                    .finish(generation, result)
                {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn cancel_archive_search(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.discovery.archive.cancel() {
            cx.notify();
        }
    }

    fn change_archive_page(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.acquisition.discovery.archive.change_page(next) {
            cx.notify();
        }
    }

    pub(super) fn acquisition_archive(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let archive = &self.acquisition.discovery.archive;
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
            Some(State::Pending) => content.child(pending_status(
                "acq-archive-pending",
                crate::tr!("acq.archive-pending"),
                cx,
            )),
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
                        group.child(pager(
                            "acq-archive",
                            1_371,
                            glass,
                            page,
                            pages,
                            interactive,
                            |next, button| {
                                button.on_click(cx.listener(move |view, _, _, cx| {
                                    view.change_archive_page(next, cx)
                                }))
                            },
                        ))
                    })
            }
        }
    }
}
