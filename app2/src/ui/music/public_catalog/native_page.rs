use crate::{
    model::PublicLink,
    music::{
        independent::{self, CatalogError, CatalogSource},
        library::native_watch::WatchKind,
    },
    storage::{Store, native_catalog::NativeCatalogSnapshot},
    ui::{
        MainView,
        fluid_glass::tokens::{space, text},
        music::{run_job, status},
    },
};
use gpui::{Context, Div, div, prelude::*, px};

#[derive(Default)]
pub(in crate::ui::music) struct NativePage {
    pub(super) shelves: [Option<crate::ui::music::Request>; 4],
    pub(super) more: bool,
    pub(super) incomplete: bool,
    pub(super) details_open: bool,
    saved_ms: Option<i64>,
    error: Option<CatalogError>,
}

impl NativePage {
    pub(super) fn info(s: &NativeCatalogSnapshot) -> (bool, bool, i64) {
        (
            s.next_offset.is_some(),
            s.refresh_incomplete,
            s.fetched_at_ms,
        )
    }

    pub(super) fn same_snapshot(&self, info: Option<(bool, bool, i64)>) -> bool {
        info.is_some_and(|(more, incomplete, time)| {
            self.more == more && self.incomplete == incomplete && self.saved_ms == Some(time)
        })
    }

    pub(super) fn from_info((more, incomplete, time): (bool, bool, i64)) -> Self {
        Self {
            more,
            incomplete,
            saved_ms: Some(time),
            ..Default::default()
        }
    }
    pub(super) fn cached(link: &PublicLink) -> Option<NativeCatalogSnapshot> {
        WatchKind::from_link(link)?;
        Store::open_default()
            .and_then(|store| store.native_catalog_snapshot(link))
            .ok()
            .flatten()
    }
}

impl MainView {
    fn next_native_page(&mut self, link: PublicLink, cx: &mut Context<Self>) {
        if self.music_request_pending()
            || CatalogSource::from_link(&link) != Some(CatalogSource::MusicBrainz)
        {
            return;
        }
        let selection = self.workspace.routes.selection().0;
        self.music.native_page.error = None;
        self.music.request = Some(run_job(
            cx,
            move |stop, tx| {
                let result = Store::open_default()
                    .map_err(|_| CatalogError::Unavailable)
                    .and_then(|store| independent::refresh_native_catalog(&store, &link, stop));
                let _ = tx.try_send(result);
                Ok(())
            },
            move |view, result, cx| {
                if view.workspace.routes.selection().0 != selection {
                    return;
                }
                match result {
                    Ok(mut snapshot) => {
                        let mut next = NativePage::from_info(NativePage::info(&snapshot));
                        next.details_open = view.music.native_page.details_open;
                        next.shelves = std::mem::take(&mut view.music.native_page.shelves);
                        next.shelves[independent::Shelf::Albums as usize] = None;
                        view.music.native_page = next;
                        if snapshot.detail.item.link.kind == crate::model::ObjectKind::Artist
                            && let Some(Ok(current)) = &view.music.public_detail
                            && current.item.link == snapshot.detail.item.link
                        {
                            snapshot.detail.item.discovery = current.item.discovery.clone();
                            if snapshot.detail.item.artwork.is_none() {
                                snapshot.detail.item.artwork = current.item.artwork.clone();
                            }
                            snapshot.detail.related.extend(
                                current
                                    .related
                                    .iter()
                                    .filter(|row| {
                                        matches!(
                                            row.link.kind,
                                            crate::model::ObjectKind::Artist
                                                | crate::model::ObjectKind::Track
                                        )
                                    })
                                    .cloned(),
                            );
                        }
                        view.music.public_detail = Some(Ok(snapshot.detail));
                        view.reload_native_library(cx);
                    }
                    Err(error) => view.music.native_page.error = Some(error),
                }
                cx.notify();
            },
            move |view, result, _| {
                if view.workspace.routes.selection().0 == selection && result.is_err() {
                    view.music.native_page.error = Some(CatalogError::Unavailable);
                }
            },
        ));
        cx.notify();
    }

    pub(super) fn native_page_actions(&self, link: &PublicLink, cx: &Context<Self>) -> Option<Div> {
        WatchKind::from_link(link)?;
        let state = &self.music.native_page;
        let label = if state.more {
            crate::tr!("watch.next-catalog")
        } else {
            crate::tr!("watch.refresh-card")
        };
        let link = link.clone();
        let pending = self.music_request_pending();
        let show_actions = state.details_open || state.more || pending || state.error.is_some();
        if !show_actions && !state.incomplete {
            return None;
        }
        let button = self
            .watch_button("native-catalog-page", label, cx)
            .disabled(pending)
            .on_click(cx.listener(move |v, _, _, cx| v.next_native_page(link.clone(), cx)));
        let date = state
            .saved_ms
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|t| t.date_naive().to_string());
        Some(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .when(show_actions, |panel| {
                    panel.child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::XS))
                            .child(button)
                            .when(pending, |bar| {
                                bar.child(
                                    self.watch_button(
                                        "native-catalog-cancel",
                                        crate::tr!("action.cancel"),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |v, _, _, cx| {
                                            v.music.request = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    )
                })
                .children(date.filter(|_| state.details_open).map(|date| {
                    status(
                        "native-catalog-saved",
                        crate::trf!("watch.saved-date", date),
                    )
                    .text_size(px(text::CAPTION))
                }))
                .when(state.incomplete, |row| {
                    row.child(
                        status("native-catalog-incomplete", crate::tr!("watch.incomplete"))
                            .text_size(px(text::CAPTION)),
                    )
                })
                .children(state.error.as_ref().map(|e| {
                    status("native-catalog-page-error", super::error_label(e))
                        .text_size(px(text::CAPTION))
                })),
        )
    }
}
