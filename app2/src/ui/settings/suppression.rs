use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{
    App, Context, Div, FocusHandle, FontWeight, Role, Stateful, Window, div, prelude::*, px,
};
use guise::{Button, Icon, IconName, Size, Variant, theme};

use crate::{
    providers::{
        ProviderId,
        yandex::suppression::{self, Item, Kind},
    },
    storage::{
        Account, AccountSummary, HIDDEN_RECOMMENDATIONS_PAGE_SIZE, HiddenRecommendation, Store,
    },
    ui::{
        MainView,
        components::{Activate, button, glass_control::Tone},
        connections::yandex,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{radius, size, space, text},
        workspace::Page,
    },
};

use super::presentation::{self, Tone as StateTone};

const REMOTE_PAGE_SIZE: usize = 12;

pub(in crate::ui) struct SuppressionSettings {
    open: Option<Open>,
    writing: bool,
    focus: FocusHandle,
}

impl SuppressionSettings {
    pub(in crate::ui) fn new(cx: &App) -> Self {
        Self {
            open: None,
            writing: false,
            focus: cx.focus_handle(),
        }
    }

    pub(in crate::ui) fn writing(&self) -> bool {
        self.writing
    }
}

struct Open {
    accounts: Vec<AccountSummary>,
    profile: Option<String>,
    generation: Arc<AtomicBool>,
    local: LocalPage,
    remote: [Option<Result<RemoteList, String>>; 2],
    notice: Option<UndoNotice>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.generation.store(true, Ordering::Relaxed);
    }
}

enum UndoNotice {
    Undone,
    AlreadyAbsent,
    Failed,
}

#[derive(Default)]
struct LocalPage {
    rows: Vec<HiddenRecommendation>,
    next: Option<i64>,
    loading: bool,
    loaded: bool,
    error: Option<String>,
}

struct RemoteList {
    binding: Account,
    rows: Vec<Item>,
    visible: usize,
}

#[derive(Clone)]
enum Action {
    UndoLocal(i64),
    UndoRemote(Kind, String),
    MoreLocal(Option<i64>),
    MoreRemote(Kind),
    RetryRemote(Kind),
}

fn group(
    id: &'static str,
    title: &'static str,
    order: isize,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(title)
        .tab_index(order)
        .tab_group()
        .tab_stop(false)
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .child(
            div()
                .text_size(px(text::METADATA))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme(cx).text())
                .child(title),
        )
}

fn kind_index(kind: Kind) -> usize {
    match kind {
        Kind::Track => 0,
        Kind::Artist => 1,
    }
}

impl MainView {
    pub(super) fn suppression_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let open = self.suppression_open();
        let expanded = open.is_some();
        let toggle = button(
            "settings-suppression-toggle",
            crate::tr!("settings.suppression.title"),
            0,
        )
        .track_focus(&self.suppression.focus)
        .aria_expanded(expanded)
        .tab_stop(interactive)
        .h(px(size::SM))
        .px(px(space::SM))
        .gap(px(space::SM))
        .rounded(px(radius::CONTROL))
        .text_size(px(text::CARD_TITLE))
        .font_weight(FontWeight::SEMIBOLD)
        .child(crate::tr!("settings.suppression.title"))
        .child(
            Icon::new(if expanded {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .pixel_size(px(text::CAPTION)),
        )
        .when(interactive, |toggle| {
            toggle.on_activate(cx.listener(|view, _, _, cx| view.toggle_suppression(cx)))
        });
        div().child(
            div()
                .id("settings-suppression")
                .tab_index(723)
                .tab_group()
                .tab_stop(false)
                .flex()
                .flex_col()
                .items_start()
                .gap(px(space::SM))
                .text_size(px(text::METADATA))
                .child(
                    self.glass_controls(cx)
                        .paint_enabled(toggle, Tone::Quiet, interactive),
                )
                .when_some(open, |section, open| {
                    let enabled = interactive && !self.suppression.writing;
                    section
                        .child(presentation::note(
                            crate::tr!("settings.suppression.explainer"),
                            cx,
                        ))
                        .when(self.suppression.writing, |section| {
                            section.child(presentation::state(
                                "settings-suppression-saving",
                                crate::tr!("settings.suppression.undoing"),
                                StateTone::Caution,
                                cx,
                            ))
                        })
                        .when_some(open.notice.as_ref(), |section, notice| match notice {
                            UndoNotice::Undone => section.child(presentation::state(
                                "settings-suppression-saved",
                                crate::tr!("settings.suppression.undone"),
                                StateTone::Good,
                                cx,
                            )),
                            UndoNotice::AlreadyAbsent => section.child(presentation::state(
                                "settings-suppression-already-undone",
                                crate::tr!("settings.suppression.already-undone"),
                                StateTone::Neutral,
                                cx,
                            )),
                            UndoNotice::Failed => section.child(presentation::state(
                                "settings-suppression-write-error",
                                crate::tr!("settings.suppression.undo-failed-brief"),
                                StateTone::Error,
                                cx,
                            )),
                        })
                        .child(self.local_suppression_list(&open.local, enabled, cx))
                        .child(self.remote_suppression_lists(open, enabled, cx))
                }),
        )
    }

    fn local_suppression_list(
        &self,
        local: &LocalPage,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let next = local.next;
        let action_order = local.rows.len() as isize;
        group(
            "settings-suppression-local",
            crate::tr!("settings.suppression.mediadeka"),
            1,
            cx,
        )
        .w_full()
        .children(local.rows.iter().enumerate().map(|(index, item)| {
            self.suppression_row(
                format!("settings-suppression-local-undo-{}", item.ordinal),
                &item.title,
                item.artist.as_deref(),
                index as isize,
                Action::UndoLocal(item.ordinal),
                enabled && !local.loading,
                cx,
            )
        }))
        .when(
            local.loading || (!local.loaded && local.error.is_none()),
            |body| {
                body.child(presentation::state(
                    "settings-suppression-local-loading",
                    crate::tr!("settings.suppression.loading"),
                    StateTone::Caution,
                    cx,
                ))
            },
        )
        .when(
            local.loaded && !local.loading && local.rows.is_empty() && local.error.is_none(),
            |body| {
                body.child(presentation::state(
                    "settings-suppression-local-empty",
                    crate::tr!("settings.suppression.no-tracks"),
                    StateTone::Neutral,
                    cx,
                ))
            },
        )
        .when(local.error.is_some(), |body| {
            body.child(presentation::state(
                "settings-suppression-local-error",
                crate::tr!("settings.suppression.read-local-failed"),
                StateTone::Error,
                cx,
            ))
            .child(self.suppression_action(
                "settings-suppression-local-retry".into(),
                crate::tr!("settings.suppression.retry"),
                crate::tr!("settings.suppression.retry-local").into(),
                action_order,
                Action::MoreLocal(next),
                enabled,
                cx,
            ))
        })
        .when(
            local.error.is_none() && next.is_some() && !local.loading,
            |body| {
                body.child(self.suppression_action(
                    "settings-suppression-local-more".into(),
                    crate::tr!("settings.suppression.more"),
                    crate::tr!("settings.suppression.more-local").into(),
                    action_order,
                    Action::MoreLocal(next),
                    enabled,
                    cx,
                ))
            },
        )
    }

    fn remote_suppression_lists(
        &self,
        open: &Open,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        group(
            "settings-suppression-yandex",
            crate::tr!("settings.suppression.yandex"),
            2,
            cx,
        )
        .w_full()
        .when(open.profile.is_none(), |body| {
            body.child(presentation::state(
                "settings-suppression-yandex-disconnected",
                crate::tr!("settings.suppression.connect-yandex"),
                StateTone::Neutral,
                cx,
            ))
            .child(
                presentation::actions().child(
                    ControlVariant::TextAction
                        .text_button(
                            Button::new(
                                "settings-suppression-connections",
                                crate::tr!("settings.connections"),
                            )
                            .variant(Variant::Subtle),
                            self.glass_controls(cx),
                        )
                        .size(Size::Xs)
                        .tab_order(0)
                        .disabled(!enabled)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.show_connections_settings(window, cx)
                        })),
                ),
            )
        })
        .when(open.profile.is_some(), |body| {
            body.children([Kind::Track, Kind::Artist].into_iter().map(|kind| {
                self.remote_suppression_list(kind, &open.remote[kind_index(kind)], enabled, cx)
            }))
        })
    }

    fn remote_suppression_list(
        &self,
        kind: Kind,
        list: &Option<Result<RemoteList, String>>,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (id, heading, prefix, loading, empty, empty_label, error, action_label) = match kind {
            Kind::Track => (
                "settings-suppression-yandex-tracks",
                crate::tr!("settings.suppression.tracks"),
                "settings-suppression-yandex-track",
                "settings-suppression-yandex-tracks-loading",
                "settings-suppression-yandex-tracks-empty",
                crate::tr!("settings.suppression.no-tracks"),
                "settings-suppression-yandex-tracks-error",
                crate::tr!("settings.suppression.yandex-tracks"),
            ),
            Kind::Artist => (
                "settings-suppression-yandex-artists",
                crate::tr!("settings.suppression.artists"),
                "settings-suppression-yandex-artist",
                "settings-suppression-yandex-artists-loading",
                "settings-suppression-yandex-artists-empty",
                crate::tr!("settings.suppression.no-artists"),
                "settings-suppression-yandex-artists-error",
                crate::tr!("settings.suppression.yandex-artists"),
            ),
        };
        let body = group(id, heading, kind_index(kind) as isize, cx).pt(px(space::XS));
        match list {
            None => body.child(presentation::state(
                loading,
                crate::tr!("settings.suppression.loading"),
                StateTone::Caution,
                cx,
            )),
            Some(Err(_)) => body
                .child(presentation::state(
                    error,
                    crate::tr!("settings.suppression.read-yandex-failed"),
                    StateTone::Error,
                    cx,
                ))
                .child(self.suppression_action(
                    format!("{prefix}-retry"),
                    crate::tr!("settings.suppression.retry"),
                    crate::trf!("settings.suppression.load-category", action_label),
                    0,
                    Action::RetryRemote(kind),
                    enabled,
                    cx,
                )),
            Some(Ok(list)) if list.rows.is_empty() => body.child(presentation::state(
                empty,
                empty_label,
                StateTone::Neutral,
                cx,
            )),
            Some(Ok(list)) => {
                body.children(list.rows.iter().take(list.visible).enumerate().map(
                    |(index, item)| {
                        let subtitle;
                        let (title, details) = if item.unavailable {
                            let title = match kind {
                                Kind::Track => crate::tr!("settings.suppression.unavailable-track"),
                                Kind::Artist => {
                                    crate::tr!("settings.suppression.unavailable-artist")
                                }
                            };
                            subtitle =
                                format!("{} · {}", ProviderId::YandexMusic.display_name(), item.id);
                            (title, Some(subtitle.as_str()))
                        } else {
                            (
                                item.title.as_str(),
                                (!item.subtitle.is_empty()).then_some(item.subtitle.as_str()),
                            )
                        };
                        self.suppression_row(
                            format!("{prefix}-undo-{}", item.id),
                            title,
                            details,
                            index as isize,
                            Action::UndoRemote(kind, item.id.clone()),
                            enabled,
                            cx,
                        )
                    },
                ))
                .when(list.visible < list.rows.len(), |body| {
                    body.child(self.suppression_action(
                        format!("{prefix}-more"),
                        crate::tr!("settings.suppression.more"),
                        crate::trf!("settings.suppression.more-category", action_label),
                        list.visible as isize,
                        Action::MoreRemote(kind),
                        enabled,
                        cx,
                    ))
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn suppression_row(
        &self,
        id: String,
        title: &str,
        subtitle: Option<&str>,
        order: isize,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        let palette = theme(cx);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::SM))
            .min_h(px(size::MD))
            .border_t_1()
            .border_color(palette.border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(text::BODY))
                    .child(div().truncate().child(title.to_owned()))
                    .when_some(subtitle, |row, subtitle| {
                        row.child(
                            div()
                                .text_size(px(text::CAPTION))
                                .text_color(palette.dimmed())
                                .truncate()
                                .child(subtitle.to_owned()),
                        )
                    }),
            )
            .child(self.suppression_action(
                id,
                crate::tr!("settings.suppression.undo"),
                crate::trf!("settings.suppression.undo-track", title),
                order,
                action,
                enabled,
                cx,
            ))
    }

    #[allow(clippy::too_many_arguments)]
    fn suppression_action(
        &self,
        id: String,
        label: &'static str,
        accessible: String,
        order: isize,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        ControlVariant::TextAction
            .text_button(
                Button::new(id, label).variant(Variant::Subtle),
                self.glass_controls(cx),
            )
            .size(Size::Xs)
            .tab_order(order)
            .accessible_name(accessible)
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.suppression_action_requested(action.clone(), window, cx);
            }))
    }

    pub(in crate::ui) fn close_suppression_settings(&mut self) {
        self.suppression.open = None;
    }

    fn suppression_open(&self) -> Option<&Open> {
        let open = self.suppression.open.as_ref()?;
        (self.music_page() == Page::Settings && self.state.home_view()?.0.accounts == open.accounts)
            .then_some(open)
    }

    fn toggle_suppression(&mut self, cx: &mut Context<Self>) {
        if self.suppression_open().is_some() {
            self.close_suppression_settings();
        } else {
            let Some((home, _)) = self.state.home_view() else {
                return;
            };
            self.suppression.open = Some(Open {
                accounts: home.accounts.clone(),
                profile: self
                    .connected_provider_profile(ProviderId::YandexMusic)
                    .map(str::to_owned),
                generation: Arc::new(AtomicBool::new(false)),
                local: LocalPage::default(),
                remote: [None, None],
                notice: None,
            });
            if !self.suppression.writing {
                self.load_suppression(cx);
            }
        }
        cx.notify();
    }

    fn load_suppression(&mut self, cx: &mut Context<Self>) {
        self.load_local_suppression(None, cx);
        for kind in [Kind::Track, Kind::Artist] {
            self.load_remote_suppression(kind, cx);
        }
    }

    fn load_local_suppression(&mut self, before: Option<i64>, cx: &mut Context<Self>) {
        let Some(open) = &mut self.suppression.open else {
            return;
        };
        if open.local.loading {
            return;
        }
        open.local.loading = true;
        open.local.error = None;
        let generation = open.generation.clone();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || Store::open_default()?.hidden_recommendations(before))
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(open) = view.suppression_result(&generation) else {
                    return;
                };
                open.local.loading = false;
                match result {
                    Ok(rows) => {
                        open.local.loaded = true;
                        open.local.next = (rows.len() == HIDDEN_RECOMMENDATIONS_PAGE_SIZE)
                            .then(|| rows.last().map(|item| item.ordinal))
                            .flatten();
                        open.local.rows.extend(rows);
                    }
                    Err(error) => open.local.error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_remote_suppression(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let Some(open) = &mut self.suppression.open else {
            return;
        };
        let Some(profile) = open.profile.clone() else {
            return;
        };
        open.remote[kind_index(kind)] = None;
        let generation = open.generation.clone();
        let cancelled = generation.clone();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let (binding, credentials) = yandex::access(&store, &profile, None)?;
                    let rows = suppression::read(&credentials, &binding.profile, kind, &cancelled)
                        .map_err(|error| error.to_string())?;
                    yandex::current(&store, &profile, Some(&binding))?;
                    Ok(RemoteList {
                        binding,
                        rows,
                        visible: REMOTE_PAGE_SIZE,
                    })
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if let Some(open) = view.suppression_result(&generation) {
                    open.remote[kind_index(kind)] = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn suppression_result(&mut self, generation: &Arc<AtomicBool>) -> Option<&mut Open> {
        if !self
            .suppression_open()
            .is_some_and(|open| Arc::ptr_eq(&open.generation, generation))
        {
            return None;
        }
        self.suppression.open.as_mut()
    }

    fn suppression_action_requested(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.suppression.writing || self.shutdown_window.is_some() || self.disconnecting() {
            return;
        }
        let Some(open) = self.suppression_open() else {
            return;
        };
        let target = match &action {
            Action::MoreLocal(before) if *before == open.local.next => {
                return self.load_local_suppression(*before, cx);
            }
            Action::RetryRemote(kind) if matches!(open.remote[kind_index(*kind)], Some(Err(_))) => {
                return self.load_remote_suppression(*kind, cx);
            }
            Action::MoreRemote(kind) => {
                if let Some(open) = &mut self.suppression.open
                    && let Some(Ok(list)) = &mut open.remote[kind_index(*kind)]
                {
                    list.visible = list.visible.saturating_add(REMOTE_PAGE_SIZE);
                    cx.notify();
                }
                return;
            }
            Action::UndoLocal(ordinal)
                if !open.local.loading
                    && open.local.rows.iter().any(|row| row.ordinal == *ordinal) =>
            {
                None
            }
            Action::UndoRemote(kind, id) => {
                let Some(Ok(list)) = &open.remote[kind_index(*kind)] else {
                    return;
                };
                if !list.rows.iter().take(list.visible).any(|row| &row.id == id) {
                    return;
                }
                Some(list.binding.clone())
            }
            _ => return,
        };
        let generation = open.generation.clone();
        window.focus(&self.suppression.focus, cx);
        self.suppression.writing = true;
        if let Some(open) = &mut self.suppression.open {
            open.notice = None;
        }
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = undo_suppression(&action, target).await;
            let _ = view.update(cx, |view, cx| {
                view.finish_suppression_undo(generation, action, result, cx);
            });
        })
        .detach();
    }

    fn finish_suppression_undo(
        &mut self,
        generation: Arc<AtomicBool>,
        action: Action,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        self.suppression.writing = false;
        if result.is_ok() && matches!(action, Action::UndoLocal(_)) {
            self.recommendation_player_changed(cx);
            self.autoplay_player_changed(cx);
        }
        if let Some(open) = self.suppression_result(&generation) {
            match result {
                Ok(true) => {
                    match action {
                        Action::UndoLocal(ordinal) => {
                            open.local.rows.retain(|row| row.ordinal != ordinal)
                        }
                        Action::UndoRemote(kind, id) => {
                            if let Some(Ok(list)) = &mut open.remote[kind_index(kind)] {
                                list.rows.retain(|row| row.id != id);
                            }
                        }
                        _ => {}
                    }
                    open.notice = Some(UndoNotice::Undone);
                }
                Ok(false) => {
                    if let Action::UndoLocal(ordinal) = action {
                        open.local.rows.retain(|row| row.ordinal != ordinal);
                        open.notice = Some(UndoNotice::AlreadyAbsent);
                    }
                }
                Err(_) => open.notice = Some(UndoNotice::Failed),
            }
        } else if self.suppression_open().is_some() {
            self.load_suppression(cx);
        }
        self.finish_shutdown(cx);
        cx.notify();
    }
}

async fn undo_suppression(action: &Action, binding: Option<Account>) -> Result<bool, String> {
    match action {
        Action::UndoLocal(ordinal) => {
            let ordinal = *ordinal;
            crate::runtime::database()
                .spawn(move || Store::open_default()?.remove_hidden_recommendation(ordinal))
                .await
                .map_err(|error| error.to_string())
        }
        Action::UndoRemote(kind, id) => {
            let binding = binding.ok_or(crate::tr!("settings.suppression.yandex-changed"))?;
            let kind = *kind;
            let id = id.clone();
            crate::runtime::network()
                .spawn(move || {
                    yandex::write(&binding, |account, credentials, cancelled| {
                        suppression::remove(credentials, &account.profile, kind, &id, cancelled)
                            .map(|()| true)
                            .map_err(|error| error.to_string())
                    })
                })
                .await
        }
        _ => Ok(false),
    }
}
