use super::{
    super::presentation::{self, Tone as StateTone},
    Command, Direction, Kind, MainView, Preview, Report, Section,
};
use crate::{
    providers::ProviderId,
    tr, transfer, trf,
    ui::{
        Escape,
        assets::provider_mark,
        components::{
            Activate, button,
            glass_control::Tone,
            paint_section_tab,
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::ScrollSurface,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{self, radius, size, space, text},
        workspace::Page,
    },
};
use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, IntoElement, Role, SharedString, Stateful,
    Toggled, Window, div, list, prelude::*, px, relative, rgb,
};
use guise::{Icon, IconName, theme};

#[derive(Clone)]
enum Action {
    RetrySave,
    Open,
    Tab(Section),
    Connections,
    Swap,
    Likes,
    Playlists,
    SelectAll(bool),
    Playlist(String),
    Preview,
    Resume,
    Confirm,
    Apply,
    Back,
    Cancel,
    Reload,
    SyncDraft(Option<Direction>),
    SaveSync,
    RunSync,
    Retry(usize),
    New,
}

impl MainView {
    pub(in crate::ui) fn open_transfer_settings(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_music_page(Page::Transfer, window, cx);
    }
    pub(in crate::ui) fn transfer_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.transfer_button(
            "transfer-open",
            tr!("transfer.title"),
            716,
            interactive,
            Action::Open,
            cx,
        )
        .child(Icon::new(IconName::ChevronRight).pixel_size(px(text::BODY)))
    }

    pub(in crate::ui) fn transfer_workspace(
        &self,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = &self.transfer;
        let short = window.viewport_size().height < px(540.);
        let narrow = self.adaptive_content(window).width < 760.;
        let compact = short || narrow;
        let enabled = t.working.is_none();
        let preview = t.preview.as_ref().filter(|_| t.section == Section::New);
        let stage = if t.outcome.is_some() {
            3
        } else if t
            .working
            .as_ref()
            .is_some_and(|job| job.kind == Kind::Apply)
            || preview.is_some_and(|p| p.confirming)
        {
            2
        } else if preview.is_some()
            || t.working
                .as_ref()
                .is_some_and(|job| job.kind == Kind::Preview)
        {
            1
        } else {
            0
        };
        let steps = [
            tr!("transfer.stage-source"),
            tr!("transfer.stage-match"),
            tr!("transfer.stage-copy"),
            tr!("transfer.stage-result"),
        ];
        let title = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(space::LG))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(if narrow {
                        text::SECTION_TITLE
                    } else {
                        text::PAGE_TITLE_COMPACT
                    }))
                    .child(tr!("transfer.title")),
            )
            .child(div().flex_1())
            .when(
                matches!(t.section, Section::New | Section::Jobs) && !narrow,
                |line| {
                    line.children(steps.into_iter().enumerate().map(|(i, name)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::XS))
                            .text_size(px(text::METADATA))
                            .text_color(if i == stage {
                                rgb(tokens::ACCENT).into()
                            } else {
                                theme(cx).dimmed().hsla()
                            })
                            .child(format!("{}  {}", i + 1, name))
                    }))
                },
            );
        let tabs = div()
            .flex()
            .items_center()
            .w_full()
            .flex_none()
            .gap(px(space::XS))
            .children(
                [
                    (
                        Section::New,
                        "transfer-tab-new",
                        if compact {
                            tr!("transfer.short-new")
                        } else {
                            tr!("transfer.new")
                        },
                    ),
                    (
                        Section::Jobs,
                        "transfer-tab-jobs",
                        if compact {
                            tr!("transfer.short-jobs")
                        } else {
                            tr!("transfer.jobs")
                        },
                    ),
                    (
                        Section::Sync,
                        "transfer-tab-sync",
                        if compact {
                            tr!("transfer.short-sync")
                        } else {
                            tr!("transfer.sync-tab")
                        },
                    ),
                    (
                        Section::History,
                        "transfer-tab-history",
                        tr!("transfer.history"),
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (section, id, label))| {
                    let selected = section == t.section;
                    paint_section_tab(
                        button(id, label, 20 + i as isize)
                            .role(Role::Tab)
                            .aria_selected(selected)
                            .px(px(if compact { space::SM } else { space::MD }))
                            .h(px(size::SM))
                            .gap(px(space::XS))
                            .when(
                                section == Section::Jobs
                                    && (t.working.is_some()
                                        || t.pending.is_some()
                                        || t.retry.is_some()),
                                |tab| {
                                    tab.child(
                                        div().size(px(6.)).rounded_full().bg(rgb(tokens::ACCENT)),
                                    )
                                },
                            )
                            .child(div().truncate().min_w_0().child(label)),
                        self.glass_controls(cx),
                        selected,
                    )
                    .text_size(px(if compact { text::METADATA } else { text::BODY }))
                    .on_activate(cx.listener(move |v, _, w, cx| {
                        v.transfer_action(Action::Tab(section), w, cx)
                    }))
                }),
            )
            .child(div().flex_1())
            .when_some(preview.filter(|p| !p.confirming), |tabs, p| {
                tabs.child(self.transfer_button(
                    "transfer-review-back",
                    tr!("transfer.back"),
                    110,
                    enabled,
                    Action::Back,
                    cx,
                ))
                .child(self.transfer_button(
                    "transfer-confirm-step",
                    if compact {
                        tr!("transfer.next")
                    } else {
                        tr!("transfer.review-copy")
                    },
                    111,
                    enabled && p.can_confirm() && t.choices_saved(),
                    Action::Confirm,
                    cx,
                ))
            });
        let mut root = div()
            .id("transfer-wizard")
            .accessibility_id("transfer-wizard")
            .role(Role::Group)
            .aria_label(tr!("transfer.title"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .px(px(margin))
            .pb(px(if short { space::XS } else { space::MD }))
            .gap(px(if short { space::XS } else { space::MD }))
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                view.transfer_action(Action::Back, window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .id("transfer-step")
                    .accessibility_id("transfer-step")
                    .role(Role::Group)
                    .aria_label(tr!("transfer.title"))
                    .track_focus(&t.step)
                    .tab_stop(false)
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(space::SM))
                    .when(!short, |header| header.child(title))
                    .child(tabs),
            );
        if t.accounts.is_none() {
            return root
                .child(presentation::intro(
                    tr!("transfer.setup-title"),
                    tr!("transfer.connect-both"),
                    cx,
                ))
                .child(
                    presentation::actions().children(
                        [ProviderId::Spotify, ProviderId::YandexMusic]
                            .into_iter()
                            .filter(|&p| self.connected_provider_profile(p).is_none())
                            .enumerate()
                            .map(|(i, p)| {
                                self.provider_recovery_action(
                                    if i == 0 {
                                        "transfer-connect-first"
                                    } else {
                                        "transfer-connect-second"
                                    },
                                    p,
                                    30 + i as isize,
                                    cx,
                                )
                            }),
                    ),
                );
        }
        if let Some(error) = t.save_error.as_ref().or(t.failure.as_ref()) {
            root = root.child(presentation::state(
                "transfer-error",
                error.clone(),
                StateTone::Error,
                cx,
            ));
        }
        if t.save_error.is_some() {
            root = root.child(self.transfer_button(
                "transfer-retry-save",
                tr!("transfer.retry-save"),
                33,
                true,
                Action::RetrySave,
                cx,
            ));
        }
        if !t.sync_loaded && enabled {
            root = root.child(self.transfer_button(
                "transfer-reload",
                tr!("transfer.reload-status"),
                34,
                true,
                Action::Reload,
                cx,
            ));
        }
        if let Some(p) = preview
            && !p.confirming
        {
            return root.child(self.transfer_review(p, enabled, window, cx));
        }
        if t.section == Section::History && !t.history.is_empty() {
            return root.child(self.transfer_virtual_list(true, cx));
        }
        if t.section == Section::New
            && preview.is_none()
            && !t.setup.playlists.as_ref().is_none_or(Vec::is_empty)
            && enabled
        {
            return root
                .child(self.transfer_setup(true, true, cx))
                .child(self.transfer_virtual_list(false, cx));
        }
        let scroll = div()
            .id(("transfer-page", t.section as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut body = presentation::stack()
            .gap(px(if short { space::SM } else { space::LG }))
            .pb(px(space::MD));
        if matches!(t.section, Section::Jobs | Section::New | Section::Sync) {
            body = body.children(self.transfer_work_state(true, cx));
        }
        body = match t.section {
            Section::New => {
                if let Some(p) = preview {
                    body.child(self.transfer_confirmation(p, enabled, cx))
                } else if t
                    .working
                    .as_ref()
                    .is_some_and(|w| matches!(w.kind, Kind::Preview | Kind::Apply))
                {
                    body.child(presentation::note(tr!("transfer.background"), cx))
                } else {
                    body.child(self.transfer_setup(enabled, compact, cx))
                }
            }
            Section::Jobs => {
                body = body.when(t.paused, |b| {
                    b.child(presentation::state(
                        "transfer-paused",
                        tr!("transfer.paused"),
                        StateTone::Caution,
                        cx,
                    ))
                });
                if let Some(report) = &t.outcome {
                    body.child(self.transfer_report(report, enabled, cx))
                } else if let Some(p) = &t.preview {
                    body.child(presentation::note(p.plan.accounts.clone(), cx))
                        .child(self.transfer_button(
                            "transfer-to-review",
                            tr!("transfer.to-review"),
                            36,
                            true,
                            Action::Tab(Section::New),
                            cx,
                        ))
                } else if t.working.is_some() {
                    body.child(presentation::note(tr!("transfer.background"), cx))
                } else if let Some(request) = t.retry.as_ref().or(t.pending.as_ref()) {
                    body.child(presentation::note(direction_label(request.direction), cx))
                        .children(self.transfer_resume_action(true, cx))
                } else {
                    body.child(self.transfer_empty(tr!("transfer.no-jobs"), cx))
                }
            }
            Section::Sync => body.child(self.transfer_sync_settings(enabled, cx)),
            Section::History => {
                if enabled {
                    body.child(self.transfer_empty(tr!("transfer.no-history"), cx))
                } else {
                    body.children(self.transfer_work_state(true, cx))
                }
            }
        };
        root.child(scroll.child(body))
    }

    fn transfer_empty(&self, message: &'static str, cx: &Context<Self>) -> Div {
        presentation::stack()
            .items_center()
            .py(px(space::SECTION))
            .child(
                Icon::new(IconName::ArrowRightLeft)
                    .pixel_size(px(size::SM))
                    .color(gpui::Hsla::from(rgb(tokens::SECONDARY))),
            )
            .child(presentation::note(message, cx))
            .child(self.transfer_button(
                "transfer-empty-new",
                tr!("transfer.new"),
                41,
                true,
                Action::Tab(Section::New),
                cx,
            ))
    }
    fn transfer_setup(&self, enabled: bool, compact: bool, cx: &Context<Self>) -> Div {
        let setup = &self.transfer.setup;
        let (source, target) = endpoints(setup.direction);
        let account = |provider, role: &'static str| {
            let name = self
                .state
                .home_view()
                .and_then(|(home, _)| home.accounts.iter().find(|a| a.provider == provider))
                .map(|a| a.profile.name.clone())
                .unwrap_or_else(|| {
                    if provider == ProviderId::Spotify {
                        "Demo A".into()
                    } else {
                        "Demo B".into()
                    }
                });
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::MD))
                .rounded(px(radius::POPOVER))
                .bg(gpui::Hsla::from(rgb(tokens::SURFACE)).alpha(0.72))
                .border_1()
                .border_color(theme(cx).border())
                .p(px(if compact { space::SM } else { space::LG }))
                .child(provider_mark(
                    provider,
                    if compact { size::XS } else { size::LG },
                ))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::XS))
                        .when(!compact, |c| {
                            c.child(
                                div()
                                    .text_size(px(text::CAPTION))
                                    .text_color(theme(cx).dimmed())
                                    .child(role),
                            )
                        })
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(text::CARD_TITLE))
                                .child(provider.display_name()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(text::METADATA))
                                .text_color(theme(cx).dimmed())
                                .child(name),
                        ),
                )
        };
        let has_lists = setup.playlists.as_ref().is_some_and(|p| !p.is_empty());
        let swap = self
            .glass_controls(cx)
            .paint_enabled(
                button("transfer-swap", tr!("transfer.swap"), 31)
                    .size(px(size::MD))
                    .flex_none()
                    .justify_center()
                    .rounded_full()
                    .tab_stop(enabled)
                    .tooltip(guise::tooltip(tr!("transfer.swap")))
                    .child(Icon::new(IconName::ArrowRightLeft).pixel_size(px(18.))),
                Tone::Outlined,
                enabled,
            )
            .when(enabled, |b| {
                b.on_activate(cx.listener(|v, _, w, cx| v.transfer_action(Action::Swap, w, cx)))
            });
        presentation::stack()
            .flex_none()
            .gap(px(if compact { space::SM } else { space::LG }))
            .when(!compact, |s| {
                s.child(
                    presentation::actions()
                        .child(
                            div()
                                .text_size(px(text::SECTION_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr!("transfer.stage-source")),
                        )
                        .child(div().flex_1())
                        .child(self.transfer_button(
                            "transfer-connections",
                            tr!("transfer.account-settings"),
                            29,
                            enabled,
                            Action::Connections,
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(space::MD))
                    .child(account(source, tr!("transfer.source")))
                    .child(swap)
                    .child(account(target, tr!("transfer.destination"))),
            )
            .child(
                presentation::actions()
                    .child(self.transfer_choice(
                        "transfer-likes",
                        tr!("transfer.likes"),
                        32,
                        Role::CheckBox,
                        setup.likes,
                        enabled,
                        Action::Likes,
                        cx,
                    ))
                    .when(setup.playlists.is_none(), |a| {
                        a.child(self.transfer_button(
                            "transfer-load-playlists",
                            tr!("transfer.choose-playlists"),
                            33,
                            enabled,
                            Action::Playlists,
                            cx,
                        ))
                    })
                    .when(has_lists, |a| {
                        let all = setup
                            .playlists
                            .as_ref()
                            .is_some_and(|p| p.len() == setup.selected.len());
                        a.child(self.transfer_button(
                            "transfer-select-all",
                            if all {
                                tr!("transfer.clear-playlists")
                            } else {
                                tr!("transfer.select-all")
                            },
                            33,
                            enabled,
                            Action::SelectAll(!all),
                            cx,
                        ))
                        .child(presentation::note(
                            trf!(
                                "transfer.playlist-count",
                                count = number(setup.selected.len())
                            ),
                            cx,
                        ))
                    })
                    .child(div().flex_1())
                    .child(self.transfer_button(
                        "transfer-preview",
                        tr!("transfer.preview-action"),
                        35,
                        enabled && (setup.likes || !setup.selected.is_empty()),
                        Action::Preview,
                        cx,
                    )),
            )
            .when(setup.playlists.as_ref().is_some_and(Vec::is_empty), |s| {
                s.child(presentation::note(tr!("transfer.no-playlists"), cx))
            })
            .when(!has_lists, |s| {
                s.child(presentation::note(tr!("transfer.setup-help"), cx))
                    .when(compact, |s| {
                        s.child(self.transfer_button(
                            "transfer-connections",
                            tr!("transfer.account-settings"),
                            36,
                            enabled,
                            Action::Connections,
                            cx,
                        ))
                    })
            })
    }

    fn transfer_virtual_list(&self, history: bool, cx: &Context<Self>) -> Div {
        let state = if history {
            &self.transfer.history_list
        } else {
            &self.transfer.list
        };
        let entity = cx.weak_entity();
        div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(FluidScrollViewport::new(
                list(state.clone(), move |index, _, cx| {
                    entity
                        .update(cx, |v, cx| v.transfer_list_item(history, index, cx))
                        .unwrap_or_else(|_| div().into_any_element())
                })
                .size_full(),
                ScrollSurface::VirtualList(state.clone()),
                true,
                Density::Panel,
            ))
    }
    fn transfer_list_item(&self, history: bool, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = &self.transfer;
        if history {
            let Some(entry) = t.history.get(index) else {
                return div().into_any_element();
            };
            let date = chrono::DateTime::from_timestamp(entry.timestamp, 0)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%d.%m.%Y  %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mode = if entry.automatic {
                tr!("transfer.short-sync")
            } else {
                tr!("transfer.stage-copy")
            };
            let (source, target) = endpoints(entry.request.direction);
            return div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::MD))
                .border_b_1()
                .border_color(theme(cx).border())
                .py(px(space::MD))
                .child(provider_mark(source, size::XS))
                .child(provider_mark(target, size::XS))
                .child(
                    presentation::stack()
                        .flex_1()
                        .gap(px(space::XS))
                        .child(
                            div()
                                .text_size(px(text::BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!(
                                    "{mode}  ·  {}  ·  {date}",
                                    direction_label(entry.request.direction)
                                )),
                        )
                        .child(presentation::note(report_label(&entry.report), cx))
                        .children(
                            entry
                                .report
                                .errors
                                .iter()
                                .map(|message| presentation::note(message.clone(), cx)),
                        ),
                )
                .child(self.transfer_button(
                    SharedString::from(format!("transfer-history-retry-{index}")),
                    if entry.report.errors.is_empty() {
                        tr!("transfer.recheck")
                    } else {
                        tr!("transfer.retry")
                    },
                    40 + index as isize,
                    t.working.is_none() && t.preview.is_none(),
                    Action::Retry(index),
                    cx,
                ))
                .into_any_element();
        }
        let Some(p) = t.setup.playlists.as_ref().and_then(|p| p.get(index)) else {
            return div().into_any_element();
        };
        self.transfer_choice(
            ("transfer-playlist", index),
            p.title.clone(),
            40 + index as isize,
            Role::CheckBox,
            t.setup.selected.contains(&p.id),
            t.working.is_none(),
            Action::Playlist(p.id.clone()),
            cx,
        )
        .w_full()
        .justify_between()
        .into_any_element()
    }

    fn transfer_report(&self, report: &Report, enabled: bool, cx: &Context<Self>) -> Div {
        let (id, tone) = if self.transfer.paused || !report.errors.is_empty() {
            ("transfer-report-partial", StateTone::Caution)
        } else {
            ("transfer-report-complete", StateTone::Good)
        };
        presentation::stack()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(text::SECTION_TITLE))
                    .child(tr!("transfer.result-title")),
            )
            .child(presentation::state(id, report_label(report), tone, cx))
            .child(
                presentation::actions()
                    .children(self.transfer_resume_action(enabled, cx))
                    .child(self.transfer_button(
                        "transfer-start-new",
                        tr!("transfer.new"),
                        37,
                        enabled,
                        Action::New,
                        cx,
                    )),
            )
            .children(report.errors.iter().enumerate().map(|(index, error)| {
                presentation::state(
                    format!("transfer-item-error-{index}"),
                    error.clone(),
                    StateTone::Error,
                    cx,
                )
            }))
    }
    fn transfer_work_state(&self, interactive: bool, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let job = self.transfer.working.as_ref()?;
        let stopping = job.cancel.load(std::sync::atomic::Ordering::Relaxed);
        let label = if stopping {
            tr!("transfer.stopping")
        } else {
            match job.kind {
                Kind::Load => tr!("transfer.loading"),
                Kind::Playlists => tr!("transfer.loading-playlists"),
                Kind::Preview => tr!("transfer.matching"),
                Kind::Apply => tr!("transfer.copying"),
                Kind::SetSync => tr!("transfer.saving-sync"),
                Kind::Sync => tr!("transfer.syncing"),
            }
        };
        let (done, total) = job.count;
        let label = if total > 0 {
            trf!(
                "transfer.progress",
                label,
                done = number(done),
                total = number(total)
            )
        } else {
            label.to_owned()
        };
        let label = if let Some(seconds) = job.cooldown.filter(|_| !stopping) {
            trf!("transfer.spotify-cooldown", seconds)
        } else {
            label
        };
        Some(
            div()
                .id("transfer-working")
                .flex()
                .flex_wrap()
                .gap(px(space::SM))
                .items_center()
                .child(presentation::state(
                    "transfer-progress",
                    label,
                    StateTone::Caution,
                    cx,
                ))
                .when(total > 0, |r| {
                    r.child(
                        div()
                            .flex_1()
                            .min_w(px(size::LG))
                            .h(px(space::XS))
                            .rounded_full()
                            .bg(rgb(tokens::RULE))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(tokens::ACCENT))
                                    .w(relative((done as f32 / total as f32).min(1.))),
                            ),
                    )
                })
                .when(done > 0, |r| {
                    r.child(presentation::note(
                        trf!(
                            "transfer.speed",
                            count = number(
                                (done as f64 * 60. / job.started.elapsed().as_secs_f64().max(1.))
                                    as usize
                            )
                        ),
                        cx,
                    ))
                })
                .when(job.kind.cancellable(), |row| {
                    row.child(self.transfer_button(
                        "transfer-cancel",
                        tr!("transfer.cancel"),
                        3,
                        !stopping && interactive,
                        Action::Cancel,
                        cx,
                    ))
                }),
        )
    }

    fn transfer_confirmation(&self, preview: &Preview, enabled: bool, cx: &Context<Self>) -> Div {
        presentation::stack()
            .child(presentation::note(
                direction_label(preview.plan.request.direction),
                cx,
            ))
            .child(presentation::note(preview.plan.accounts.clone(), cx))
            .child(presentation::note(
                trf!(
                    "transfer.confirm-scope",
                    playlists = number(preview.plan.request.playlists.len()),
                    tracks = number(preview.additions),
                    likes = if preview.plan.request.likes {
                        tr!("transfer.included")
                    } else {
                        tr!("transfer.excluded")
                    },
                ),
                cx,
            ))
            .child(presentation::note(tr!("transfer.confirm-help"), cx))
            .child(
                presentation::actions()
                    .child(self.transfer_button(
                        "transfer-confirm-back",
                        tr!("transfer.back"),
                        4,
                        enabled,
                        Action::Back,
                        cx,
                    ))
                    .child(self.transfer_button(
                        "transfer-apply",
                        tr!("transfer.copy-action"),
                        5,
                        enabled && self.transfer.choices_saved() && preview.can_confirm(),
                        Action::Apply,
                        cx,
                    )),
            )
            .when(!preview.plan.playlist_names.is_empty(), |section| {
                section.child(presentation::note(
                    trf!(
                        "transfer.confirm-playlists",
                        names = preview.plan.playlist_names.join(" \u{b7} ")
                    ),
                    cx,
                ))
            })
    }

    fn transfer_resume_action(&self, enabled: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let transfer = &self.transfer;
        if transfer.preview.is_some()
            || transfer.working.is_some()
            || (transfer.pending.is_none() && transfer.retry.is_none())
        {
            return None;
        }
        let label = if transfer.paused || transfer.pending.is_some() && transfer.outcome.is_none() {
            tr!("transfer.resume")
        } else {
            tr!("transfer.retry")
        };
        Some(
            self.transfer_button("transfer-resume", label, 5, enabled, Action::Resume, cx)
                .into_any_element(),
        )
    }

    fn transfer_sync_accounts(&self) -> Option<String> {
        let (home, _) = self.state.home_view()?;
        let name = |provider| {
            home.accounts
                .iter()
                .find(|account| account.provider == provider)
                .map(|account| account.profile.name.as_str())
        };
        Some(trf!(
            "transfer.sync-accounts",
            spotify = name(ProviderId::Spotify)?,
            yandex = name(ProviderId::YandexMusic)?,
        ))
    }

    fn transfer_sync_settings(&self, enabled: bool, cx: &Context<Self>) -> Stateful<Div> {
        let transfer = &self.transfer;
        let enabled = enabled && transfer.sync_loaded;
        let selection = transfer.sync_draft.unwrap_or(transfer.sync);
        presentation::subgroup(cx)
            .id("transfer-sync")
            .accessibility_id("transfer-sync")
            .role(Role::Group)
            .aria_label(tr!("transfer.sync-title"))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("transfer.sync-title")),
            )
            .child(presentation::note(tr!("transfer.sync-help"), cx))
            .when_some(self.transfer_sync_accounts(), |section, names| {
                section.child(presentation::note(names, cx))
            })
            .child(
                presentation::actions().children(
                    [
                        None,
                        Some(Direction::SpotifyToYandex),
                        Some(Direction::YandexToSpotify),
                        Some(Direction::Both),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, direction)| {
                        self.transfer_choice(
                            ("transfer-sync-direction", index),
                            direction.map_or_else(|| tr!("transfer.sync-off"), direction_label),
                            40 + index as isize,
                            Role::RadioButton,
                            selection == direction,
                            enabled,
                            Action::SyncDraft(direction),
                            cx,
                        )
                    }),
                ),
            )
            .child(
                presentation::actions()
                    .when(transfer.sync_draft.is_some(), |row| {
                        row.child(self.transfer_button(
                            "transfer-save-sync",
                            if selection.is_none() {
                                tr!("transfer.disable-sync")
                            } else {
                                tr!("transfer.enable-sync")
                            },
                            44,
                            enabled,
                            Action::SaveSync,
                            cx,
                        ))
                    })
                    .when(
                        transfer.sync.is_some() && transfer.sync_draft.is_none(),
                        |row| {
                            row.child(self.transfer_button(
                                "transfer-run-sync",
                                tr!("transfer.run-sync"),
                                45,
                                enabled,
                                Action::RunSync,
                                cx,
                            ))
                        },
                    ),
            )
            .when_some(
                transfer.sync_result.as_ref(),
                |section, result| match result {
                    Ok(report) => {
                        let tone = if report.errors.is_empty() {
                            StateTone::Neutral
                        } else {
                            StateTone::Caution
                        };
                        section
                            .child(presentation::state(
                                "transfer-sync-report",
                                report_label(report),
                                tone,
                                cx,
                            ))
                            .children(report.errors.first().map(|error| {
                                presentation::state(
                                    "transfer-sync-error",
                                    error.clone(),
                                    StateTone::Error,
                                    cx,
                                )
                            }))
                    }
                    Err(error) => section.child(presentation::state(
                        "transfer-sync-error",
                        error.clone(),
                        StateTone::Error,
                        cx,
                    )),
                },
            )
    }

    fn transfer_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        order: isize,
        enabled: bool,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let control = transfer_control(id, label.into(), order, enabled);
        let style = self.glass_controls(cx);
        let control = if matches!(
            action,
            Action::Confirm | Action::Preview | Action::Apply | Action::SaveSync | Action::Resume
        ) {
            ControlVariant::PrimaryButton.paint(
                control,
                style,
                ControlState {
                    disabled: !enabled,
                    ..Default::default()
                },
            )
        } else {
            style.paint_enabled(control, Tone::Outlined, enabled)
        };
        control.when(enabled, |control| {
            control.on_activate(cx.listener(move |view, _, window, cx| {
                view.transfer_action(action.clone(), window, cx);
            }))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer_choice(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        order: isize,
        role: Role,
        checked: bool,
        enabled: bool,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let control = transfer_control(id, label.into(), order, enabled)
            .role(role)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            });
        let tone = if checked { Tone::Selected } else { Tone::Quiet };
        self.glass_controls(cx)
            .paint_enabled(control, tone, enabled)
            .child(
                Icon::new(if checked {
                    IconName::Check
                } else {
                    IconName::Circle
                })
                .pixel_size(px(text::CAPTION)),
            )
            .when(enabled, |control| {
                control.on_activate(cx.listener(move |view, _, window, cx| {
                    view.transfer_action(action.clone(), window, cx);
                }))
            })
    }

    fn transfer_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_settings_login() || self.soloist.is_open() {
            return;
        }
        if matches!(action, Action::Open) {
            self.open_transfer_settings(window, cx);
            return;
        }
        if self.music_page() != Page::Transfer {
            return;
        }
        if let Action::Tab(section) = action {
            self.transfer.section = section;
            if section == Section::History {
                self.transfer.lookup_done = false;
                self.continue_transfer(cx);
            }
            self.focus_transfer_step(window, cx);
            return;
        }
        if matches!(action, Action::Back)
            && (self.transfer.working.is_some()
                || self.transfer.section != Section::New
                || self.transfer.preview.is_none())
        {
            self.step_workspace_route(false, window, cx);
            return;
        }
        let transfer = &mut self.transfer;
        if matches!(action, Action::Cancel) {
            if transfer
                .working
                .as_ref()
                .is_some_and(|job| job.kind.cancellable())
            {
                transfer.cancel();
                self.focus_transfer_step(window, cx);
            }
            return;
        }
        if transfer.working.is_some() || transfer.accounts.is_none() {
            return;
        }
        if !transfer.choices_saved()
            && matches!(
                action,
                Action::Apply
                    | Action::Confirm
                    | Action::Resume
                    | Action::Preview
                    | Action::Retry(_)
            )
        {
            return;
        }
        match action {
            Action::RetrySave => {
                transfer.save_error = None;
                self.persist_transfer_choice(cx);
            }
            Action::Tab(_) | Action::Open | Action::Cancel => {}
            Action::Connections => self.show_connections_settings(window, cx),
            Action::New => {
                transfer.section = Section::New;
                transfer.outcome = None;
                transfer.paused = false;
                transfer.failure = None;
                transfer.retry = None;
            }
            Action::Retry(i) => {
                if let Some(entry) = transfer.history.get(i)
                    && transfer.preview.is_none()
                {
                    let request = entry.request.clone();
                    self.begin_transfer_preview(request, window, cx);
                }
            }
            Action::Swap => {
                transfer.setup.direction = if transfer.setup.direction == Direction::SpotifyToYandex
                {
                    Direction::YandexToSpotify
                } else {
                    Direction::SpotifyToYandex
                };
                transfer.setup.playlists = None;
                transfer.setup.selected.clear();
                transfer.list.reset(0);
            }
            Action::Likes => transfer.setup.likes = !transfer.setup.likes,
            Action::Playlists => {
                let direction = transfer.setup.direction;
                transfer.paused = false;
                self.dispatch_transfer(Command::Playlists(direction), cx);
                self.focus_transfer_step(window, cx);
            }
            Action::SelectAll(select) => {
                transfer.setup.selected.clear();
                if select {
                    transfer.setup.selected.extend(
                        transfer
                            .setup
                            .playlists
                            .iter()
                            .flatten()
                            .map(|playlist| playlist.id.clone()),
                    );
                }
            }
            Action::Playlist(id) => {
                if !transfer.setup.selected.remove(&id) {
                    transfer.setup.selected.insert(id);
                }
            }
            Action::Preview => {
                if let Some(request) = transfer.setup.request() {
                    self.begin_transfer_preview(request, window, cx);
                }
            }
            Action::Resume => {
                if let Some(request) = transfer
                    .retry
                    .as_ref()
                    .or(transfer.pending.as_ref())
                    .cloned()
                {
                    self.begin_transfer_preview(request, window, cx);
                }
            }
            Action::Confirm => {
                if let Some(preview) = &mut transfer.preview
                    && preview.can_confirm()
                {
                    preview.confirming = true;
                    self.focus_transfer_step(window, cx);
                }
            }
            Action::Apply => {
                if transfer
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.confirming && preview.can_confirm())
                    && let Some(preview) = transfer.preview.take()
                {
                    transfer.retry = Some(preview.plan.request.clone());
                    self.dispatch_transfer(Command::Apply(preview.plan), cx);
                    self.focus_transfer_step(window, cx);
                }
            }
            Action::Back => {
                if let Some(preview) = &mut transfer.preview
                    && preview.confirming
                {
                    preview.confirming = false;
                    self.focus_transfer_step(window, cx);
                } else if transfer.preview.take().is_some() {
                    transfer.retry = None;
                    self.focus_transfer_step(window, cx);
                }
            }
            Action::Reload => self.dispatch_transfer(Command::Load, cx),
            Action::SyncDraft(setting) => {
                transfer.sync_draft = (setting != transfer.sync).then_some(setting);
            }
            Action::SaveSync => {
                if let Some(setting) = transfer.sync_draft {
                    self.dispatch_transfer(Command::SetSync(setting), cx);
                    self.focus_transfer_step(window, cx);
                }
            }
            Action::RunSync => self.schedule_transfer_sync(cx),
        }
        cx.notify();
    }

    fn begin_transfer_preview(
        &mut self,
        request: transfer::Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.transfer.preview = None;
        self.transfer.outcome = None;
        self.transfer.section = Section::New;
        self.transfer.paused = false;
        self.transfer.retry = Some(request.clone());
        self.dispatch_transfer(Command::Preview(request), cx);
        self.focus_transfer_step(window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn open_transfer_fixture_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Transfer, window, cx);
        self.transfer.expanded = true;

        self.transfer.fixture = true;
        self.transfer.accounts = Some(("fixture-spotify".to_owned(), "fixture-yandex".to_owned()));
        self.transfer.lookup_done = true;
        self.transfer.sync_loaded = true;
        self.transfer.preview = Some(Preview::new(super::large_fixture()));
        self.transfer
            .review
            .set_preview(self.transfer.preview.as_ref(), cx);
        cx.notify();
    }
}

fn transfer_control(
    id: impl Into<ElementId>,
    label: SharedString,
    order: isize,
    enabled: bool,
) -> Stateful<Div> {
    button(id, label.clone(), order)
        .tab_stop(enabled)
        .min_h(px(size::SM))
        .min_w_0()
        .max_w_full()
        .px(px(space::SM))
        .py(px(space::XS))
        .gap(px(space::SM))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::METADATA))
        .child(div().min_w_0().truncate().child(label))
}

fn direction_label(direction: Direction) -> &'static str {
    match direction {
        Direction::SpotifyToYandex => tr!("transfer.spotify-to-yandex"),
        Direction::YandexToSpotify => tr!("transfer.yandex-to-spotify"),
        Direction::Both => tr!("transfer.both"),
    }
}

fn endpoints(direction: Direction) -> (ProviderId, ProviderId) {
    match direction {
        Direction::SpotifyToYandex | Direction::Both => {
            (ProviderId::Spotify, ProviderId::YandexMusic)
        }
        Direction::YandexToSpotify => (ProviderId::YandexMusic, ProviderId::Spotify),
    }
}

fn report_label(report: &Report) -> String {
    trf!(
        "transfer.report",
        added = number(report.added),
        skipped = number(report.skipped),
        errors = number(report.errors.len()),
    )
}

fn number(count: usize) -> String {
    crate::localization::active().integer(count as u64)
}
