use super::{WatchEntry, WatchRelease};
use crate::{
    music::library::native_watch::Availability,
    ui::{
        MainView,
        fluid_glass::tokens::{space, text},
        music::{heading, status},
        workspace::Route,
    },
};
use gpui::{Context, Div, Role, div, prelude::*, px};

const PAGE_SIZE: usize = 6;
const STATES: [Availability; 6] = [
    Availability::Available,
    Availability::Partial,
    Availability::Missing,
    Availability::Offline,
    Availability::Unverified,
    Availability::Ambiguous,
];

fn availability(status: Availability) -> &'static str {
    match status {
        Availability::Available => crate::tr!("watch.available"),
        Availability::Partial => crate::tr!("watch.partial"),
        Availability::Missing => crate::tr!("watch.missing"),
        Availability::Offline => crate::tr!("watch.offline"),
        Availability::Unverified => crate::tr!("watch.unverified"),
        Availability::Ambiguous => crate::tr!("watch.ambiguous"),
    }
}

pub(super) fn progress(r: &WatchRelease) -> String {
    let mut parts = vec![availability(r.availability).to_owned()];
    if let Some(total) = r.total {
        parts.push(crate::trf!("watch.progress", present = r.present, total));
    }
    if !r.quality.is_empty() {
        parts.push(r.quality.clone());
        parts.push(crate::trf!(
            "watch.quality-matches",
            count = r.quality_matches
        ));
    }
    parts.join(" · ")
}

fn offset(count: usize, requested: usize) -> usize {
    requested.min(count.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE)
}

impl MainView {
    fn native_release_row(&self, r: &WatchRelease, cx: &Context<Self>) -> Option<Div> {
        let link = r.kind.link(&r.mbid)?;
        let caption = progress(r);
        Some(
            div()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::XS))
                .child(
                    self.watch_button(
                        gpui::ElementId::Name(
                            format!("native-release-{}-{}", r.kind.tag(), r.mbid).into(),
                        ),
                        r.title.clone(),
                        cx,
                    )
                    .accessible_description(caption.clone())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.navigate(Route::PublicMusic { link: link.clone() }, window, cx)
                    })),
                )
                .child(
                    div().min_w_0().text_size(px(text::CAPTION)).child(
                        r.date
                            .as_ref()
                            .map_or_else(|| caption.clone(), |date| format!("{date} · {caption}")),
                    ),
                ),
        )
    }

    pub(in crate::ui) fn native_home_releases(&self, cx: &Context<Self>) -> Option<Div> {
        let snapshot = self.native_library.snapshot.as_ref()?;
        let mut rows = snapshot.releases.iter().filter(|r| r.is_new).peekable();
        rows.peek()?;
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(space::XS))
                .child(
                    heading("native-watch-home", crate::tr!("watch.new-releases"))
                        .text_size(px(text::SECTION_TITLE)),
                )
                .children(
                    rows.take(PAGE_SIZE)
                        .filter_map(|r| self.native_release_row(r, cx)),
                ),
        )
    }

    pub(in crate::ui) fn native_library_releases(&self, cx: &Context<Self>) -> Option<Div> {
        let state = &self.native_library;
        let snapshot = state.snapshot.as_ref()?;
        if snapshot.watches.is_empty() {
            return None;
        }
        let label = crate::trf!("watch.subscriptions", count = snapshot.watches.len());
        let header = self
            .watch_button("native-watch-collection", label, cx)
            .on_click(cx.listener(|view, _, _, cx| {
                view.native_library.expanded = !view.native_library.expanded;
                cx.notify();
            }));
        let panel = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(div().child(header));
        if !state.expanded {
            return Some(panel);
        }
        let mut items = snapshot
            .releases
            .iter()
            .filter(|r| state.filter.is_none_or(|f| f == r.availability))
            .peekable();
        let count = items.clone().count();
        let start = offset(count, state.offset);
        let move_page = |i: usize, label: &'static str, skip: usize, disabled: bool| {
            self.watch_button(("native-watch-page", i), label, cx)
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.native_library.offset = skip;
                    cx.notify();
                }))
        };
        Some(
            panel
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::XS))
                        .child(crate::tr!("watch.availability"))
                        .children(
                            std::iter::once(None)
                                .chain(STATES.into_iter().map(Some))
                                .enumerate()
                                .map(|(i, f)| {
                                    let label =
                                        f.map_or_else(|| crate::tr!("watch.all"), availability);
                                    self.watch_button(("native-watch-filter", i), label, cx)
                                        .disabled(state.filter == f)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.native_library.filter = f;
                                            view.native_library.offset = 0;
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
                .child(self.quality_controls(cx))
                .when(items.peek().is_none(), |p| {
                    p.child(
                        status("native-watch-no-matches", crate::tr!("watch.no-matches"))
                            .text_size(px(text::CAPTION)),
                    )
                })
                .children(
                    items
                        .skip(start)
                        .take(PAGE_SIZE)
                        .filter_map(|r| self.native_release_row(r, cx)),
                )
                .when(count > PAGE_SIZE, |p| {
                    p.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::XS))
                            .child(move_page(
                                0,
                                crate::tr!("watch.prev"),
                                start.saturating_sub(PAGE_SIZE),
                                start == 0,
                            ))
                            .child(move_page(
                                1,
                                crate::tr!("watch.next"),
                                start.saturating_add(PAGE_SIZE),
                                start + PAGE_SIZE >= count,
                            )),
                    )
                })
                .child(self.native_targets(&snapshot.watches, cx))
                .children(state.error.as_ref().map(|e| {
                    div()
                        .id("native-watch-collection-error")
                        .role(Role::Alert)
                        .child(e.clone())
                })),
        )
    }
    fn native_targets(&self, targets: &[WatchEntry], cx: &Context<Self>) -> Div {
        let state = &self.native_library;
        let start = offset(targets.len(), state.targets_offset);
        let toggle = self
            .watch_button("native-watch-manage", crate::tr!("watch.manage"), cx)
            .on_click(cx.listener(|v, _, _, cx| {
                v.native_library.targets_open = !v.native_library.targets_open;
                cx.notify();
            }));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(div().child(toggle))
            .when(state.targets_open, |p| {
                p.children(
                    targets
                        .iter()
                        .skip(start)
                        .take(PAGE_SIZE)
                        .enumerate()
                        .filter_map(|(i, w)| {
                            let kind = w.kind;
                            let link = kind.link(&w.mbid)?;
                            let id = w.mbid.clone();
                            let title = w.title.clone();
                            Some(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(space::XS))
                                    .child(
                                        self.watch_button(
                                            ("native-watch-target", i),
                                            title.clone(),
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _, window, cx| {
                                                v.navigate(
                                                    Route::PublicMusic { link: link.clone() },
                                                    window,
                                                    cx,
                                                )
                                            }),
                                        ),
                                    )
                                    .child(
                                        self.watch_button(
                                            ("native-watch-stop", i),
                                            crate::tr!("watch.unfollow-release"),
                                            cx,
                                        )
                                        .accessible_name(crate::trf!("watch.stop-name", title))
                                        .disabled(state.write.is_some() || state.read.is_some())
                                        .on_click(
                                            cx.listener(move |v, _, _, cx| {
                                                let id = id.clone();
                                                let title = title.clone();
                                                v.change_native_library(
                                                    move |db| {
                                                        db.set_native_watch(
                                                            kind, &id, &title, false,
                                                        )
                                                    },
                                                    false,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            )
                        }),
                )
                .when(targets.len() > PAGE_SIZE, |p| {
                    p.child(
                        div().flex().flex_wrap().gap(px(space::XS)).children(
                            [
                                (
                                    crate::tr!("watch.prev"),
                                    start.saturating_sub(PAGE_SIZE),
                                    start == 0,
                                ),
                                (
                                    crate::tr!("watch.next"),
                                    start + PAGE_SIZE,
                                    start + PAGE_SIZE >= targets.len(),
                                ),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (label, num, disabled))| {
                                self.watch_button(("native-watch-target-page", i), label, cx)
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.native_library.targets_offset = num;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                })
            })
    }
}
