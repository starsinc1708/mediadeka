use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, IntoElement, Role, SharedString, Stateful,
    Toggled, Window, canvas, div, prelude::*, px,
};
use guise::{Icon, IconName};

use crate::{
    providers::ProviderId,
    tr,
    transfer::{self, Row, Track},
    trf,
    ui::{
        Escape,
        components::{
            Activate, button,
            focus_reveal::RevealFocusedItem,
            glass_control::Tone,
            music::{cover, time_label},
            scrollbar::set_handle_offset,
        },
        fluid_glass::tokens::{radius, size, space, text},
        workspace::Page,
    },
};

use super::{
    super::presentation::{self, Tone as StateTone},
    Command, Direction, Kind, MainView, PAGE_SIZE, Preview, Report, Status,
};

const STATUSES: [Status; 4] = [
    Status::Exact,
    Status::Ambiguous,
    Status::Missing,
    Status::Present,
];
const DIRECTIONS: [Direction; 2] = [Direction::SpotifyToYandex, Direction::YandexToSpotify];

#[derive(Clone, Copy)]
enum List {
    Playlists,
    Preview,
    Errors,
}

#[derive(Clone)]
enum Action {
    Toggle,
    Direction(Direction),
    Likes,
    Playlists,
    SelectAll(bool),
    Playlist(String),
    Preview,
    Resume,
    Filter(Option<Status>),
    Page(List, usize),
    Candidate(usize, Option<usize>),
    Confirm,
    Apply,
    Back,
    Cancel,
    Reload,
    SyncDraft(Option<Direction>),
    SaveSync,
    RunSync,
}

impl MainView {
    pub(in crate::ui) fn open_transfer_settings(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_music_page(Page::Settings, window, cx);
        if self.workspace.on_settings() && !self.is_settings_login() {
            self.transfer.expanded = true;
            self.transfer.jump = true;
            self.refresh_transfer_accounts(cx);
            self.continue_transfer(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn transfer_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let transfer = &self.transfer;
        let scroll = self.scroll.clone();
        let jump = (transfer.jump || transfer.step_jump).then(|| cx.weak_entity());
        let opener = self
            .transfer_button(
                "transfer-open",
                tr!("transfer.title"),
                0,
                interactive,
                Action::Toggle,
                cx,
            )
            .aria_expanded(transfer.expanded)
            .track_focus(&transfer.opener)
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                Icon::new(if transfer.expanded {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                .pixel_size(px(text::CAPTION)),
            );
        presentation::subgroup(cx)
            .id("library-transfer")
            .accessibility_id("library-transfer")
            .role(Role::Group)
            .aria_label(tr!("transfer.title"))
            .tab_index(716)
            .tab_group()
            .tab_stop(false)
            .relative()
            .items_start()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if let Some(view) = jump {
                            let offset = bounds.top() - scroll.bounds().top() - scroll.offset().y;
                            window.defer(cx, move |window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    let opener = std::mem::take(&mut view.transfer.jump);
                                    let step = std::mem::take(&mut view.transfer.step_jump);
                                    if view.workspace.on_settings() && (opener || step) {
                                        view.stop_workspace_scrolling();
                                        set_handle_offset(&view.scroll, offset);
                                        if opener {
                                            view.transfer.opener.focus(window, cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0(),
            )
            .child(opener)
            .when(transfer.expanded, |section| {
                section.child(self.transfer_body(interactive, cx))
            })
    }

    fn transfer_body(&self, interactive: bool, cx: &Context<Self>) -> Stateful<Div> {
        let transfer = &self.transfer;
        let step = match &transfer.preview {
            Some(preview) if preview.confirming => tr!("transfer.confirm-title"),
            Some(_) => tr!("transfer.preview-title"),
            None if transfer
                .working
                .as_ref()
                .is_some_and(|job| job.kind == Kind::Apply) =>
            {
                tr!("transfer.result-copying")
            }
            None if transfer.outcome.is_some() => tr!("transfer.result-title"),
            None => tr!("transfer.setup-title"),
        };
        let body = presentation::stack()
            .id("transfer-wizard")
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                view.transfer_action(Action::Back, window, cx);
                cx.stop_propagation();
            }))
            .child(
                self.reveal_transfer_control(
                    "transfer-step-reveal",
                    div()
                        .id("transfer-step")
                        .accessibility_id("transfer-step")
                        .role(Role::Heading)
                        .aria_label(step)
                        .track_focus(&transfer.step)
                        .tab_index(1)
                        .tab_stop(false)
                        .border_1()
                        .border_color(crate::ui::theme::transparent())
                        .focus_visible(|style| style.border_color(crate::ui::theme::focus_ring()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(step),
                ),
            );
        if transfer.accounts.is_none() {
            let missing = [ProviderId::Spotify, ProviderId::YandexMusic]
                .into_iter()
                .filter(|&provider| self.connected_provider_profile(provider).is_none());
            return body
                .child(presentation::note(tr!("transfer.connect-both"), cx))
                .child(
                    presentation::actions().children(
                        missing
                            .filter(|_| interactive)
                            .enumerate()
                            .map(|(index, provider)| {
                                self.provider_recovery_action(
                                    if index == 0 {
                                        "transfer-connect-first"
                                    } else {
                                        "transfer-connect-second"
                                    },
                                    provider,
                                    2 + index as isize,
                                    cx,
                                )
                            }),
                    ),
                );
        }
        let enabled = interactive && transfer.working.is_none();
        body.children(self.transfer_work_state(interactive, cx))
            .when_some(transfer.failure.as_deref(), |wizard, error| {
                wizard.child(presentation::state(
                    "transfer-error",
                    error.to_owned(),
                    StateTone::Error,
                    cx,
                ))
            })
            .when(transfer.paused, |wizard| {
                wizard.child(presentation::state(
                    "transfer-paused",
                    tr!("transfer.paused"),
                    StateTone::Caution,
                    cx,
                ))
            })
            .when(transfer.outcome.is_none(), |wizard| {
                wizard.children(self.transfer_resume_action(enabled, cx))
            })
            .when_some(transfer.outcome.as_ref(), |wizard, report| {
                wizard.child(self.transfer_report(report, enabled, cx))
            })
            .child(match &transfer.preview {
                Some(preview) if preview.confirming => {
                    self.transfer_confirmation(preview, enabled, cx)
                }
                Some(preview) => self.transfer_preview(preview, enabled, cx),
                None => self.transfer_setup(enabled, cx),
            })
            .child(self.transfer_sync_settings(enabled, cx))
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

    fn transfer_setup(&self, enabled: bool, cx: &Context<Self>) -> Div {
        let transfer = &self.transfer;
        let setup = &transfer.setup;
        let can_preview = setup.likes || !setup.selected.is_empty();
        let mut section = presentation::stack()
            .child(presentation::note(tr!("transfer.setup-help"), cx))
            .child(
                presentation::actions().children(DIRECTIONS.into_iter().enumerate().map(
                    |(index, direction)| {
                        self.transfer_choice(
                            ("transfer-direction", index),
                            direction_label(direction),
                            6 + index as isize,
                            Role::RadioButton,
                            setup.direction == direction,
                            enabled,
                            Action::Direction(direction),
                            cx,
                        )
                    },
                )),
            )
            .child(
                presentation::actions()
                    .child(self.transfer_choice(
                        "transfer-likes",
                        tr!("transfer.likes"),
                        8,
                        Role::CheckBox,
                        setup.likes,
                        enabled,
                        Action::Likes,
                        cx,
                    ))
                    .when(setup.playlists.is_none(), |row| {
                        row.child(self.transfer_button(
                            "transfer-load-playlists",
                            tr!("transfer.choose-playlists"),
                            9,
                            enabled,
                            Action::Playlists,
                            cx,
                        ))
                    }),
            );
        if let Some(playlists) = &setup.playlists {
            if playlists.is_empty() {
                section = section.child(presentation::state(
                    "transfer-no-playlists",
                    tr!("transfer.no-playlists"),
                    StateTone::Neutral,
                    cx,
                ));
            } else {
                let start = setup.page * PAGE_SIZE;
                section = section
                    .child(
                        presentation::actions()
                            .child(self.transfer_button(
                                "transfer-select-all",
                                tr!("transfer.select-all"),
                                10,
                                enabled && setup.selected.len() < playlists.len(),
                                Action::SelectAll(true),
                                cx,
                            ))
                            .child(self.transfer_button(
                                "transfer-clear-playlists",
                                tr!("transfer.clear-playlists"),
                                11,
                                enabled && !setup.selected.is_empty(),
                                Action::SelectAll(false),
                                cx,
                            ))
                            .child(presentation::note(
                                trf!(
                                    "transfer.playlist-count",
                                    count = number(setup.selected.len())
                                ),
                                cx,
                            )),
                    )
                    .children(self.transfer_pager(
                        List::Playlists,
                        setup.page,
                        playlists.len(),
                        enabled,
                        cx,
                    ))
                    .children(
                        playlists
                            .iter()
                            .skip(start)
                            .take(PAGE_SIZE)
                            .enumerate()
                            .map(|(index, playlist)| {
                                self.transfer_choice(
                                    ("transfer-playlist", start + index),
                                    playlist.title.clone(),
                                    20 + index as isize,
                                    Role::CheckBox,
                                    setup.selected.contains(&playlist.id),
                                    enabled,
                                    Action::Playlist(playlist.id.clone()),
                                    cx,
                                )
                                .max_w_full()
                            }),
                    );
            }
        }
        section.child(
            self.reveal_transfer_control(
                "transfer-setup-actions-reveal",
                presentation::actions()
                    .child(self.transfer_button(
                        "transfer-preview",
                        tr!("transfer.preview-action"),
                        32,
                        enabled && can_preview,
                        Action::Preview,
                        cx,
                    ))
                    .when(!transfer.sync_loaded, |row| {
                        row.child(self.transfer_button(
                            "transfer-reload",
                            tr!("transfer.reload-status"),
                            34,
                            enabled,
                            Action::Reload,
                            cx,
                        ))
                    }),
            ),
        )
    }

    fn transfer_preview(&self, preview: &Preview, enabled: bool, cx: &Context<Self>) -> Div {
        let first = preview.page * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(preview.row_count());
        let controls = presentation::actions()
            .child(self.transfer_button(
                "transfer-back",
                tr!("transfer.back"),
                4,
                enabled,
                Action::Back,
                cx,
            ))
            .child(
                self.transfer_button(
                    "transfer-confirm-step",
                    tr!("transfer.review-copy"),
                    5,
                    enabled && preview.can_confirm(),
                    Action::Confirm,
                    cx,
                )
                .when(!preview.unresolved.is_empty(), |control| {
                    control.aria_description(tr!("transfer.resolve-first"))
                }),
            );
        let filters = presentation::actions().children(
            std::iter::once(None)
                .chain(STATUSES.into_iter().map(Some))
                .enumerate()
                .map(|(index, filter)| {
                    let count = filter.map_or(preview.plan.rows.len(), |status| {
                        preview.rows[super::status_index(status)].len()
                    });
                    let label = trf!(
                        "transfer.filter-count",
                        label = filter.map_or_else(|| tr!("transfer.all-matches"), status_label),
                        count = number(count),
                    );
                    self.transfer_choice(
                        ("transfer-filter", index),
                        label,
                        8 + index as isize,
                        Role::RadioButton,
                        preview.filter == filter,
                        enabled,
                        Action::Filter(filter),
                        cx,
                    )
                }),
        );
        presentation::stack()
            .child(presentation::note(
                direction_label(preview.plan.request.direction),
                cx,
            ))
            .child(presentation::note(preview.plan.accounts.clone(), cx))
            .child(self.reveal_transfer_control("transfer-preview-actions-reveal", controls))
            .when(!preview.unresolved.is_empty(), |section| {
                section.child(presentation::state(
                    "transfer-unresolved",
                    trf!(
                        "transfer.unresolved",
                        count = number(preview.unresolved.len())
                    ),
                    StateTone::Caution,
                    cx,
                ))
            })
            .child(self.reveal_transfer_control("transfer-match-filters-reveal", filters))
            .children(self.transfer_pager(
                List::Preview,
                preview.page,
                preview.row_count(),
                enabled,
                cx,
            ))
            .when(first == last, |section| {
                section.child(presentation::state(
                    "transfer-empty",
                    tr!("transfer.no-matches"),
                    StateTone::Neutral,
                    cx,
                ))
            })
            .children((first..last).map(|offset| {
                let index = preview.row_index(offset);
                self.transfer_row(
                    &preview.plan.rows[index],
                    index,
                    preview.unresolved.contains(&index),
                    preview.plan.request.direction,
                    enabled,
                    cx,
                )
            }))
    }

    fn transfer_row(
        &self,
        row: &Row,
        index: usize,
        unresolved: bool,
        direction: Direction,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (source, destination) = endpoints(direction);
        let id = format!("transfer-match-{index}");
        let tone = match row.status {
            Status::Exact | Status::Present => StateTone::Good,
            Status::Ambiguous | Status::Missing => StateTone::Caution,
        };
        let group = presentation::subgroup(cx)
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(trf!(
                "transfer.match-group",
                title = row.source.title,
                status = status_label(row.status)
            ))
            .child(track_detail(&row.source, source, cx))
            .child(presentation::note(row.collection.clone(), cx))
            .child(presentation::state(
                format!("transfer-match-status-{index}"),
                status_label(row.status),
                tone,
                cx,
            ));
        if row.status != Status::Ambiguous {
            return group.when_some(
                row.selected
                    .and_then(|selected| row.candidates.get(selected)),
                |group, track| group.child(track_detail(track, destination, cx)),
            );
        }
        group
            .child(presentation::note(tr!("transfer.pick-version"), cx))
            .children(row.candidates.iter().enumerate().map(|(choice, track)| {
                let label = trf!(
                    "transfer.candidate",
                    title = track.title,
                    info = track_metadata(track, destination),
                );
                self.reveal_transfer_control(
                    format!("transfer-candidate-reveal-{index}-{choice}"),
                    self.transfer_choice(
                        format!("transfer-candidate-{index}-{choice}"),
                        label,
                        20,
                        Role::RadioButton,
                        row.selected == Some(choice),
                        enabled,
                        Action::Candidate(index, Some(choice)),
                        cx,
                    )
                    .child(
                        cover(track.cover.as_deref(), size::XS, radius::CONTROL, false).flex_none(),
                    ),
                )
            }))
            .child(self.reveal_transfer_control(
                format!("transfer-skip-reveal-{index}"),
                self.transfer_choice(
                    ("transfer-skip", index),
                    tr!("transfer.skip-match"),
                    20,
                    Role::RadioButton,
                    !unresolved && row.selected.is_none(),
                    enabled,
                    Action::Candidate(index, None),
                    cx,
                ),
            ))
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
                        enabled && preview.can_confirm(),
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
        Some(self.reveal_transfer_control(
            "transfer-resume-reveal",
            presentation::actions().child(self.transfer_button(
                "transfer-resume",
                label,
                5,
                enabled,
                Action::Resume,
                cx,
            )),
        ))
    }

    fn transfer_report(&self, report: &Report, enabled: bool, cx: &Context<Self>) -> Div {
        let errors = report.errors.len();
        let (id, tone) = if self.transfer.paused || errors > 0 {
            ("transfer-report-partial", StateTone::Caution)
        } else {
            ("transfer-report-complete", StateTone::Good)
        };
        let page = self.transfer.error_page;
        presentation::stack()
            .child(presentation::state(id, report_label(report), tone, cx))
            .children(self.transfer_resume_action(enabled, cx))
            .children(self.transfer_pager(List::Errors, page, errors, enabled, cx))
            .children(
                report
                    .errors
                    .iter()
                    .enumerate()
                    .skip(page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                    .map(|(index, error)| {
                        presentation::state(
                            format!("transfer-item-error-{index}"),
                            error.clone(),
                            StateTone::Error,
                            cx,
                        )
                    }),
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

    fn transfer_pager(
        &self,
        list: List,
        page: usize,
        count: usize,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let pages = count.div_ceil(PAGE_SIZE);
        if pages <= 1 {
            return None;
        }
        let id = match list {
            List::Playlists => "transfer-playlist-page",
            List::Preview => "transfer-match-page",
            List::Errors => "transfer-error-page",
        };
        Some(
            presentation::actions()
                .child(self.transfer_button(
                    format!("{id}-prev"),
                    tr!("transfer.previous-page"),
                    15,
                    enabled && page > 0,
                    Action::Page(list, page.saturating_sub(1)),
                    cx,
                ))
                .child(presentation::state(
                    id,
                    trf!(
                        "transfer.page-count",
                        page = number(page + 1),
                        total = number(pages)
                    ),
                    StateTone::Neutral,
                    cx,
                ))
                .child(self.transfer_button(
                    format!("{id}-next"),
                    tr!("transfer.next-page"),
                    16,
                    enabled && page + 1 < pages,
                    Action::Page(list, page + 1),
                    cx,
                )),
        )
    }

    fn reveal_transfer_control(
        &self,
        id: impl Into<ElementId>,
        control: impl IntoElement,
    ) -> AnyElement {
        RevealFocusedItem {
            id: id.into(),
            item: control.into_any_element(),
            scroll: self.scroll.clone(),
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .into_any_element()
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
        self.glass_controls(cx)
            .paint_enabled(
                transfer_control(id, label.into(), order, enabled),
                Tone::Outlined,
                enabled,
            )
            .when(enabled, |control| {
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
        if !self.workspace.on_settings() || self.is_settings_login() || self.soloist.is_open() {
            return;
        }
        if matches!(action, Action::Toggle) {
            self.transfer.expanded = !self.transfer.expanded;
            self.refresh_transfer_accounts(cx);
            self.continue_transfer(cx);
            if self.transfer.expanded {
                self.focus_transfer_step(window, cx);
            }
            cx.notify();
            return;
        }
        let transfer = &mut self.transfer;
        if matches!(action, Action::Cancel)
            || matches!(action, Action::Back) && transfer.working.is_some()
        {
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
            if matches!(action, Action::Back) {
                transfer.expanded = false;
                transfer.opener.focus(window, cx);
                cx.notify();
            }
            return;
        }
        match action {
            Action::Toggle | Action::Cancel => {}
            Action::Direction(direction) if transfer.setup.direction != direction => {
                transfer.setup.direction = direction;
                transfer.setup.playlists = None;
                transfer.setup.selected.clear();
                transfer.setup.page = 0;
            }
            Action::Direction(_) => {}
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
            Action::Filter(filter) => {
                if let Some(preview) = &mut transfer.preview {
                    preview.filter = filter;
                    preview.page = 0;
                }
            }
            Action::Page(list, page) => match list {
                List::Playlists => transfer.setup.page = page,
                List::Preview => {
                    if let Some(preview) = &mut transfer.preview {
                        preview.page = page;
                    }
                }
                List::Errors => transfer.error_page = page,
            },
            Action::Candidate(index, selected) => {
                if let Some(preview) = &mut transfer.preview {
                    preview.decide(index, selected);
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
                } else if transfer.sync_draft.take().is_none() {
                    transfer.expanded = false;
                    transfer.opener.focus(window, cx);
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
        self.transfer.error_page = 0;
        self.transfer.paused = false;
        self.transfer.retry = Some(request.clone());
        self.dispatch_transfer(Command::Preview(request), cx);
        self.focus_transfer_step(window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn open_transfer_fixture_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Settings, window, cx);
        self.transfer.expanded = true;
        self.transfer.jump = true;
        self.transfer.fixture = true;
        self.transfer.accounts = Some(("fixture-spotify".to_owned(), "fixture-yandex".to_owned()));
        self.transfer.lookup_done = true;
        self.transfer.sync_loaded = true;
        self.transfer.preview = Some(Preview::new(transfer::fixture()));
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
        .child(div().min_w_0().child(label))
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Exact => tr!("transfer.exact"),
        Status::Ambiguous => tr!("transfer.ambiguous"),
        Status::Missing => tr!("transfer.missing"),
        Status::Present => tr!("transfer.present"),
    }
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

fn track_detail(track: &Track, provider: ProviderId, cx: &Context<MainView>) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(space::SM))
        .child(cover(track.cover.as_deref(), size::XS, radius::CONTROL, false).flex_none())
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(track.title.clone()),
                )
                .child(presentation::note(track_metadata(track, provider), cx)),
        )
}

fn track_metadata(track: &Track, provider: ProviderId) -> String {
    let duration = if track.duration_ms > 0 {
        time_label(track.duration_ms as f64 / 1000.)
    } else {
        tr!("transfer.unknown-duration").to_owned()
    };
    let explicit = match track.explicit {
        Some(true) => tr!("transfer.explicit"),
        Some(false) => tr!("transfer.clean"),
        None => tr!("transfer.unknown-rating"),
    };
    trf!(
        "transfer.track-metadata",
        artist = track.artist,
        provider = provider.display_name(),
        duration,
        explicit
    )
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
