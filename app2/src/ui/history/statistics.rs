use crate::{tr, trf};

use chrono::{Datelike, Local, NaiveDate};
use gpui::{
    AccessibleAction, AnyElement, Context, Div, FocusHandle, FontWeight, Hsla, IntoElement,
    KeyDownEvent, Role, Task, Window, accesskit::ActionData, div, point, prelude::*, px, relative,
    rgb,
};

use crate::{
    localization,
    providers::ProviderId,
    storage::{
        AccountSummary, ListeningStatsDetail, ListeningStatsEntity, ListeningStatsPeriod as Period,
        ListeningStatsReport, ListeningStatsSourceFilter as SourceFilter, Store,
    },
    ui::{
        components::{
            content_state::{
                NoticeTone, error_state, inline_notice, loading_state, refresh_indicator,
            },
            overlay::{Select, SelectChoice, SelectLabel},
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::{ScrollChrome, ScrollSurface, scrollbar_element},
            section_tab,
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            materials,
        },
        fluid_glass::{ShellGeometry, tokens},
        labels::{day_month, play_count, readable_date},
        workspace::SpaceKey,
    },
};

use super::{Activate, MainView, Page, button, fluid::ink_secondary};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StatsFilters {
    Fixed,
    Scroll,
    Hidden,
}

impl StatsFilters {
    fn back_focuses_summary_tab(self) -> bool {
        self == Self::Scroll
    }
}

fn stats_filter_placement(compact: bool, viewport_height: f32, detailed: bool) -> StatsFilters {
    if !compact && viewport_height >= 560. {
        StatsFilters::Fixed
    } else if detailed {
        StatsFilters::Hidden
    } else {
        StatsFilters::Scroll
    }
}

const PERIODS: [(Period, &str, &str); 5] = [
    (
        Period::Four,
        "history-stats-4-weeks",
        "history.stats.four-weeks",
    ),
    (
        Period::Twelve,
        "history-stats-12-weeks",
        "history.stats.twelve-weeks",
    ),
    (
        Period::FiftyTwo,
        "history-stats-52-weeks",
        "history.stats.fifty-two-weeks",
    ),
    (
        Period::ThisMonth,
        "history-stats-this-month",
        "history.stats.this-month",
    ),
    (
        Period::ThisYear,
        "history-stats-this-year",
        "history.stats.this-year",
    ),
];

#[derive(Default)]
enum Report<T> {
    #[default]
    Loading,
    Ready(T),
    Failed,
    Retained(T),
}

impl<T> Report<T> {
    fn receive(&mut self, result: Result<T, ()>) {
        *self = match result {
            Ok(report) => Self::Ready(report),
            Err(()) => match std::mem::take(self) {
                Self::Ready(report) | Self::Retained(report) => Self::Retained(report),
                _ => Self::Failed,
            },
        };
    }
}

struct DetailData {
    today: NaiveDate,
    report: Report<ListeningStatsDetail>,
}

impl DetailData {
    fn align_to_report_date(&mut self, today: NaiveDate) {
        if self.today != today {
            self.today = today;
            self.report = Report::Loading;
        }
    }
}

#[derive(Default)]
pub(super) struct StatisticsUi {
    open: bool,
    period: Period,
    generation: u64,
    accounts: Vec<(ProviderId, String)>,
    scope: Option<SpaceKey>,
    source: SourceFilter,
    source_choices: Vec<SourceFilter>,
    source_picker: Option<Select>,
    summary_tab_focus: Option<FocusHandle>,
    report: Report<ListeningStatsReport>,
    task: Option<Task<()>>,
    detail: Option<DetailView>,
    detail_task: Option<Task<()>>,
    detail_generation: u64,
}

struct DetailView {
    entity: ListeningStatsEntity,
    label: String,
    data: DetailData,
    offset: gpui::Pixels,
    back_focus: FocusHandle,
}

impl StatisticsUi {
    pub(super) fn new(cx: &Context<MainView>) -> Self {
        Self {
            source_picker: Some(Select::new(75, cx).with_trigger_width(216.)),
            summary_tab_focus: Some(cx.focus_handle().tab_index(44).tab_stop(true)),
            ..Self::default()
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    fn advance_generation(&mut self) -> u64 {
        self.task.take();
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn cancel_detail_load(&mut self) {
        self.detail_generation = self.detail_generation.wrapping_add(1);
        self.detail_task.take();
    }

    pub(super) fn clear_detail(&mut self) {
        self.cancel_detail_load();
        self.detail.take();
    }

    fn refresh_detail_for(&mut self, today: NaiveDate) -> bool {
        let Some(detail) = &mut self.detail else {
            return false;
        };
        detail.data.align_to_report_date(today);
        self.cancel_detail_load();
        true
    }

    pub(super) fn reset_source_picker(&mut self) {
        if let Some(picker) = &mut self.source_picker {
            picker.reset();
        }
    }

    fn clear(&mut self) {
        self.advance_generation();
        self.clear_detail();
        self.reset_source_picker();
        self.source = SourceFilter::All;
        self.source_choices.clear();
        self.report = Report::Loading;
    }
}

impl MainView {
    fn listening_stats_accounts(&self) -> impl Iterator<Item = (ProviderId, &str)> {
        self.state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts)
            .map(|account| (account.provider, account.profile.id.as_str()))
    }

    fn listening_stats_scope_matches(&self) -> bool {
        let stats = &self.history.statistics;
        stats.scope.as_ref() == Some(&self.history.space_key())
            && self.listening_stats_accounts().eq(stats
                .accounts
                .iter()
                .map(|(provider, profile)| (*provider, profile.as_str())))
    }

    pub(in crate::ui) fn refresh_listening_stats(&mut self, cx: &mut Context<Self>) {
        if self.music_page() != Page::History || !self.history.statistics.open {
            return;
        }
        let scope = self.history.space_key();
        if !self.listening_stats_scope_matches() {
            self.history.statistics.clear();
            self.history.statistics.scope = Some(scope.clone());
            self.history.statistics.accounts = self
                .listening_stats_accounts()
                .map(|(provider, profile)| (provider, profile.to_owned()))
                .collect();
        }
        let stats = &mut self.history.statistics;
        let generation = stats.advance_generation();
        let period = stats.period;
        let source = stats.source.clone();
        let today = Local::now().date_naive();
        stats.task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    Store::open_default()?.listening_stats_in(
                        period,
                        today,
                        (scope.kind, &scope.provider, &scope.profile_id),
                        &source,
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let scope_matches = view.listening_stats_scope_matches();
                let stats = &mut view.history.statistics;
                if stats.generation != generation {
                    return;
                }
                stats.task.take();
                if !scope_matches {
                    stats.report = Report::Loading;
                    cx.notify();
                    return;
                }
                let refresh_detail = match result {
                    Ok(report) => {
                        if stats.source != SourceFilter::All
                            && !report.source_choices.contains(&stats.source)
                        {
                            stats.source = SourceFilter::All;
                            stats.source_choices = report.source_choices;
                            stats.clear_detail();
                            stats.reset_source_picker();
                            stats.report = Report::Loading;
                            view.refresh_listening_stats(cx);
                            return;
                        }
                        stats.source_choices.clone_from(&report.source_choices);
                        let today = report.today;
                        stats.report.receive(Ok(report));
                        stats.refresh_detail_for(today)
                    }
                    Err(error) => {
                        eprintln!("Не удалось прочитать статистику прослушивания: {error}");
                        stats.report.receive(Err(()));
                        false
                    }
                };
                if refresh_detail {
                    view.load_listening_stats_detail(cx);
                } else {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn open_listening_stats_detail(
        &mut self,
        entity: ListeningStatsEntity,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.music_page() != Page::History || !self.listening_stats_scope_matches() {
            return;
        }
        let stats = &mut self.history.statistics;
        let report = match &stats.report {
            Report::Ready(report) | Report::Retained(report)
                if stats.open && stats.detail.is_none() =>
            {
                report
            }
            _ => return,
        };
        let visible = match &entity {
            ListeningStatsEntity::Recording(key) => {
                report.tracks.iter().any(|row| row.recording == *key)
            }
            ListeningStatsEntity::Artist(key) => {
                report.artists.iter().any(|row| row.credit == *key)
            }
        };
        if !visible {
            return;
        }
        let offset = ScrollSurface::Area(self.scroll.clone()).offset();
        let back_focus = cx.focus_handle().tab_index(80).tab_stop(true);
        window.focus(&back_focus, cx);
        stats.detail = Some(DetailView {
            entity,
            label,
            data: DetailData {
                today: report.today,
                report: Report::Loading,
            },
            offset,
            back_focus,
        });
        reset_scroll(self);
        self.load_listening_stats_detail(cx);
    }

    fn load_listening_stats_detail(&mut self, cx: &mut Context<Self>) {
        if self.music_page() != Page::History || !self.listening_stats_scope_matches() {
            return;
        }
        let scope = self.history.space_key();
        let stats = &mut self.history.statistics;
        let Some(detail) = stats.detail.as_mut() else {
            return;
        };
        if stats.detail_task.is_some() {
            return;
        }
        if matches!(detail.data.report, Report::Failed) {
            detail.data.report = Report::Loading;
        }
        let today = detail.data.today;
        let entity = detail.entity.clone();
        let generation = stats.detail_generation;
        let period = stats.period;
        let source = stats.source.clone();
        stats.detail_task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    Store::open_default()?.listening_stats_detail(
                        period,
                        today,
                        (scope.kind, &scope.provider, &scope.profile_id),
                        &source,
                        &entity,
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let matches =
                    view.music_page() == Page::History && view.listening_stats_scope_matches();
                let stats = &mut view.history.statistics;
                if stats.detail_generation != generation {
                    return;
                }
                stats.detail_task.take();
                if matches
                    && stats.open
                    && stats.period == period
                    && let Some(detail) = &mut stats.detail
                    && detail.data.today == today
                {
                    detail.data.report.receive(result.map_err(|_| ()));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn close_listening_stats_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self
            .history
            .statistics
            .detail
            .as_ref()
            .map(|detail| detail.offset);
        self.history.statistics.clear_detail();
        if let Some(offset) = offset {
            self.scroll
                .set_offset(point(self.scroll.offset().x, -offset));
        }
        let placement = self.stats_filter_placement(window, false);
        if let Some(focus) = self
            .history
            .statistics
            .summary_tab_focus
            .as_ref()
            .filter(|_| placement.back_focuses_summary_tab())
        {
            window.focus(focus, cx);
            cx.notify();
        } else {
            self.focus_history_space_filter(window, cx);
        }
    }

    pub(in crate::ui) fn invalidate_listening_stats(&mut self, cx: &mut Context<Self>) {
        self.history.statistics.clear();
        self.refresh_listening_stats(cx);
        cx.notify();
    }

    pub(super) fn history_sections(&self, margin: f32, cx: &Context<Self>) -> impl IntoElement {
        let stats = &self.history.statistics;
        let stats_open = stats.open;
        let glass = self.glass_controls(cx);
        div()
            .id("history-sections")
            .accessibility_id("history-sections")
            .role(Role::TabList)
            .aria_label(tr!("history.tabs"))
            .flex()
            .flex_none()
            .gap(px(5.))
            .pt(px(6.))
            .px(px(margin))
            .children(
                [
                    ("history-journal-tab", tr!("history.journal"), false),
                    ("history-stats-tab", tr!("history.statistics"), true),
                ]
                .map(|(id, label, open)| {
                    section_tab(id, label, stats_open == open, 44, glass)
                        .when_some(
                            stats.summary_tab_focus.as_ref().filter(|_| open),
                            |tab, focus| tab.track_focus(focus),
                        )
                        .on_activate(cx.listener(move |view, _, _, cx| {
                            if view.history.statistics.open == open {
                                return;
                            }
                            view.stop_workspace_scrolling();
                            view.history.statistics.open = open;
                            if open {
                                reset_scroll(view);
                                view.refresh_listening_stats(cx);
                            } else {
                                view.history.statistics.advance_generation();
                                view.history.statistics.clear_detail();
                                view.history.statistics.reset_source_picker();
                                cx.notify();
                            }
                        }))
                }),
            )
    }

    fn stats_filter_placement(&self, window: &Window, detailed: bool) -> StatsFilters {
        stats_filter_placement(
            self.adaptive_content(window).compact(),
            f32::from(window.viewport_size().height),
            detailed,
        )
    }

    pub(super) fn listening_stats_view(
        &self,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let stats = &self.history.statistics;
        let glass = self.glass_controls(cx);
        let shell = ShellGeometry::for_workspace(window, self.docked_panel_width(window));
        let width = self.adaptive_content(window).width;
        let surface = ScrollSurface::Area(self.scroll.clone());
        let chrome = ScrollChrome::new(window);
        let retry = || {
            ControlVariant::SecondaryButton
                .paint(
                    button("history-stats-retry", tr!("history.stats.retry"), 80)
                        .flex_none()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(tokens::radius::CONTROL))
                        .child(tr!("history.stats.retry")),
                    glass,
                    ControlState::default(),
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    let stats = &mut view.history.statistics;
                    if stats.task.is_some() {
                        return;
                    }
                    if matches!(stats.report, Report::Failed) {
                        stats.report = Report::Loading;
                    }
                    view.refresh_listening_stats(cx);
                }))
        };
        let accounts = self
            .state
            .home_view()
            .map_or(&[][..], |(home, _)| home.accounts.as_slice());
        let report = |report| {
            StatisticsInk::new(self.fluid_high_contrast(cx), cx).report(
                report,
                width >= 620.,
                accounts,
                cx,
            )
        };
        let refresh =
            || refresh_indicator("history-stats-refresh", tr!("history.stats.loading"), cx);
        let detail = stats
            .detail
            .as_ref()
            .filter(|_| self.listening_stats_scope_matches());
        let (fixed_filters, scrolling_filters) =
            match self.stats_filter_placement(window, detail.is_some()) {
                StatsFilters::Fixed => (
                    Some(self.listening_stats_filters(margin, accounts, window, cx)),
                    None,
                ),
                StatsFilters::Scroll => (
                    None,
                    Some(self.listening_stats_filters(margin, accounts, window, cx)),
                ),
                StatsFilters::Hidden => (None, None),
            };
        let body = if let Some(detail) = detail {
            self.listening_stats_detail_view(detail, cx)
                .into_any_element()
        } else {
            match if self.listening_stats_scope_matches() {
                &stats.report
            } else {
                &Report::Loading
            } {
                Report::Loading => {
                    loading_state("history-stats-loading", tr!("history.stats.loading"), cx)
                        .into_any_element()
                }
                Report::Failed => error_state(
                    "history-stats-error",
                    tr!("history.stats.loading-error"),
                    None,
                    cx,
                )
                .child(retry())
                .into_any_element(),
                Report::Ready(value) => div()
                    .children(stats.task.is_some().then(&refresh))
                    .child(report(value))
                    .into_any_element(),
                Report::Retained(value) => {
                    let notice = if stats.task.is_some() {
                        refresh().into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(tokens::space::SM))
                            .child(inline_notice(
                                "history-stats-refresh-error",
                                tr!("history.stats.retained"),
                                NoticeTone::Warning,
                                cx,
                            ))
                            .child(retry())
                            .into_any_element()
                    };
                    div().child(notice).child(report(value)).into_any_element()
                }
            }
        };
        let scroll = surface.clone();
        let set_value = surface.clone();
        div()
            .id("history-stats")
            .accessibility_id("history-stats")
            .role(Role::Group)
            .aria_label(tr!("history.stats.group"))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .children(fixed_filters.into_iter().flatten().flatten())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(FluidScrollViewport::new(
                        div()
                            .id("history-stats-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .w_full()
                                    .children(scrolling_filters.into_iter().flatten().flatten())
                                    .child(
                                        div()
                                            .w_full()
                                            .max_w(px(1140.))
                                            .px(px(margin))
                                            .pt(px(8.))
                                            .pb(px(shell.scroll_content_padding()))
                                            .child(body),
                                    ),
                            ),
                        surface.clone(),
                        true,
                        Density::Content,
                    ))
                    .child(
                        scrollbar_element(
                            "history-stats-scrollbar",
                            tr!("history.stats.scroll"),
                            &surface,
                            chrome,
                        )
                        .tab_index(81)
                        .on_key_down(move |event: &KeyDownEvent, _, cx| {
                            if let Some(target) =
                                scroll.offset_for_key(&event.keystroke.key, px(32.))
                            {
                                scroll.set_offset(target);
                                cx.refresh_windows();
                                cx.stop_propagation();
                            }
                        })
                        .on_a11y_action(
                            AccessibleAction::SetValue,
                            move |data, _, cx| {
                                if let Some(ActionData::NumericValue(value)) = data
                                    && value.is_finite()
                                    && set_value.set_offset(px(*value as f32))
                                {
                                    cx.refresh_windows();
                                }
                            },
                        ),
                    )
                    .child(self.scrollbar_guide(surface, chrome, cx)),
            )
    }

    fn listening_stats_filters(
        &self,
        margin: f32,
        accounts: &[AccountSummary],
        window: &Window,
        cx: &Context<Self>,
    ) -> [Option<AnyElement>; 3] {
        let stats = &self.history.statistics;
        let glass = self.glass_controls(cx);
        [
            Some(
                div()
                    .id("history-stats-period")
                    .accessibility_id("history-stats-period")
                    .role(Role::TabList)
                    .aria_label(tr!("history.stats.period"))
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .gap(px(5.))
                    .px(px(margin))
                    .py(px(6.))
                    .children(PERIODS.map(|(period, id, label)| {
                        section_tab(
                            id,
                            localization::text(label),
                            stats.period == period,
                            45,
                            glass,
                        )
                        .on_activate(cx.listener(move |view, _, _, cx| {
                            let stats = &mut view.history.statistics;
                            if stats.period != period {
                                stats.period = period;
                                stats.clear_detail();
                                stats.report = Report::Loading;
                                reset_scroll(view);
                                view.refresh_listening_stats(cx);
                            }
                        }))
                    }))
                    .into_any_element(),
            ),
            Some(
                div()
                    .flex_none()
                    .px(px(margin))
                    .py(px(4.))
                    .child(self.history_space_filter(
                        tr!("history.stats.scope"),
                        tr!("history.stats.scope-unbound"),
                        cx,
                    ))
                    .into_any_element(),
            ),
            self.listening_stats_source_picker(margin, accounts, window, cx)
                .map(IntoElement::into_any_element),
        ]
    }

    fn listening_stats_source_picker(
        &self,
        margin: f32,
        accounts: &[AccountSummary],
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let stats = &self.history.statistics;
        let picker = stats.source_picker.as_ref()?;
        let current = self.listening_stats_scope_matches();
        let source = if current {
            &stats.source
        } else {
            &SourceFilter::All
        };
        let choices = std::iter::once(SourceFilter::All)
            .chain(stats.source_choices.iter().filter(|_| current).cloned())
            .collect::<Vec<_>>();
        let label = tr!("history.stats.audio-source-filter");
        let value = source_filter_label(source, accounts);
        let options = choices
            .iter()
            .enumerate()
            .map(|(index, choice)| {
                SelectChoice::new(
                    format!("history-stats-audio-source-{index}"),
                    source_filter_label(choice, accounts),
                    source == choice,
                )
            })
            .collect();
        Some(
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(tokens::space::SM))
                .px(px(margin))
                .pb(px(4.))
                .child(
                    div()
                        .text_size(px(tokens::text::CAPTION))
                        .text_color(ink_secondary(self.fluid_high_contrast(cx)))
                        .child(label),
                )
                .child(picker.view(
                    SelectLabel {
                        trigger: "history-stats-audio-source",
                        menu: "history-stats-audio-source-options",
                        label,
                        value: value.into(),
                        display: None,
                        enabled: choices.len() > 1,
                    },
                    options,
                    |view| {
                        view.history
                            .statistics
                            .source_picker
                            .as_mut()
                            .expect("rendered statistics audio source picker")
                    },
                    move |view, index, _, cx| {
                        let Some(choice) = choices.get(index) else {
                            return;
                        };
                        view.select_listening_stats_source(choice, cx);
                    },
                    self.glass_controls(cx),
                    !self.reduced_motion && !self.fluid_high_contrast(cx),
                    window,
                    cx,
                )),
        )
    }

    fn select_listening_stats_source(&mut self, choice: &SourceFilter, cx: &mut Context<Self>) {
        if self.music_page() != Page::History || !self.listening_stats_scope_matches() {
            return;
        }
        let stats = &mut self.history.statistics;
        if !stats.open
            || stats.source == *choice
            || (*choice != SourceFilter::All && !stats.source_choices.contains(choice))
        {
            return;
        }
        stats.clear_detail();
        stats.source = choice.clone();
        stats.report = Report::Loading;
        reset_scroll(self);
        self.refresh_listening_stats(cx);
    }

    fn listening_stats_detail_view(&self, detail: &DetailView, cx: &Context<Self>) -> Div {
        let glass = self.glass_controls(cx);
        let control = |id, label| {
            ControlVariant::SecondaryButton.paint(
                button(id, label, 80)
                    .h(px(tokens::size::SM))
                    .px(px(tokens::space::SM))
                    .child(label),
                glass,
                ControlState::default(),
            )
        };
        let ink = StatisticsInk::new(self.fluid_high_contrast(cx), cx);
        let block = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(tokens::space::SM))
            .child(
                div().child(
                    control(
                        "history-stats-detail-back",
                        tr!("history.stats.back-to-summary"),
                    )
                    .track_focus(&detail.back_focus)
                    .on_activate(cx.listener(|view, _, window, cx| {
                        view.close_listening_stats_detail(window, cx)
                    })),
                ),
            )
            .child(
                div()
                    .id("history-stats-detail-title")
                    .role(Role::Heading)
                    .text_size(px(tokens::text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(detail.label.clone()),
            );
        let retry = || {
            control("history-stats-detail-retry", tr!("history.stats.retry"))
                .on_activate(cx.listener(|view, _, _, cx| view.load_listening_stats_detail(cx)))
        };
        let details = match &detail.data.report {
            Report::Loading => {
                return block.child(loading_state(
                    "history-stats-detail-loading",
                    tr!("history.stats.loading"),
                    cx,
                ));
            }
            Report::Failed => {
                return block.child(
                    error_state(
                        "history-stats-detail-error",
                        tr!("history.stats.loading-error"),
                        None,
                        cx,
                    )
                    .child(retry()),
                );
            }
            Report::Ready(details) | Report::Retained(details) => details,
        };
        let block = block.when(matches!(detail.data.report, Report::Retained(_)), |block| {
            if self.history.statistics.detail_task.is_some() {
                block.child(refresh_indicator(
                    "history-stats-detail-refresh",
                    tr!("history.stats.loading"),
                    cx,
                ))
            } else {
                block.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(tokens::space::SM))
                        .child(inline_notice(
                            "history-stats-detail-refresh-error",
                            tr!("history.stats.retained"),
                            NoticeTone::Warning,
                            cx,
                        ))
                        .child(retry()),
                )
            }
        });
        if details.days.is_empty() {
            return block.child(
                div()
                    .text_color(ink.secondary)
                    .child(tr!("history.stats.no-period-data")),
            );
        }
        block
            .child(
                div()
                    .id("history-stats-detail-totals")
                    .role(Role::Status)
                    .child(stats_totals(details.listened_ms, details.plays)),
            )
            .child(
                div()
                    .text_size(px(tokens::text::CAPTION))
                    .text_color(ink.secondary)
                    .child(tr!("history.stats.detail-days-note")),
            )
            .children(details.days.iter().map(|day| {
                let date = readable_date(&day.date.to_string());
                let value = stats_totals(day.listened_ms, day.plays);
                div()
                    .id(format!("history-stats-detail-{}", day.date))
                    .role(Role::Group)
                    .aria_label(format!("{date}. {value}"))
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(tokens::space::SM))
                    .py(px(tokens::space::XS))
                    .border_b_1()
                    .border_color(ink.rule)
                    .child(date)
                    .child(div().text_color(ink.secondary).child(value))
            }))
    }
}

pub(super) fn reset_scroll(view: &MainView) {
    ScrollSurface::Area(view.scroll.clone()).set_offset(px(0.));
}

struct StatisticsInk {
    secondary: Hsla,
    rule: Hsla,
    accent: Hsla,
}

impl StatisticsInk {
    fn new(high_contrast: bool, cx: &gpui::App) -> Self {
        Self {
            secondary: ink_secondary(high_contrast),
            rule: if high_contrast {
                rgb(tokens::contrast::RULE).into()
            } else {
                Hsla::from(rgb(tokens::RULE)).alpha(0.48)
            },
            accent: if high_contrast {
                rgb(tokens::contrast::ACCENT).into()
            } else {
                materials::accent(cx)
            },
        }
    }

    fn report(
        &self,
        report: &ListeningStatsReport,
        wide: bool,
        accounts: &[AccountSummary],
        cx: &Context<MainView>,
    ) -> Div {
        let weeks = self.weeks(report);
        let rankings = (!report.tracks.is_empty() || !report.artists.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(18.))
                .child(self.ranking(
                    "history-stats-tracks",
                    tr!("history.stats.top-tracks"),
                    report.tracks.iter().map(|track| {
                        (
                            track.title.clone(),
                            Some(track.artist.as_str()).filter(|artist| !artist.trim().is_empty()),
                            track.plays,
                            track.listened_ms,
                            Some(ListeningStatsEntity::Recording(track.recording.clone())),
                        )
                    }),
                    cx,
                ))
                .child(self.ranking(
                    "history-stats-artists",
                    tr!("history.stats.top-artists"),
                    report.artists.iter().map(|artist| {
                        (
                            artist.name.clone(),
                            None,
                            artist.plays,
                            artist.listened_ms,
                            Some(ListeningStatsEntity::Artist(artist.credit.clone())),
                        )
                    }),
                    cx,
                ))
        });
        let measured = report.plays > 0;
        let coverage = match report.coverage_start {
            None => tr!("history.stats.no-measurements").to_owned(),
            Some(_) if !measured => tr!("history.stats.no-plays").to_owned(),
            Some(start) => trf!(
                "history.stats.coverage-from",
                date = readable_date(&start.to_string())
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .id("history-stats-coverage")
                    .accessibility_id("history-stats-coverage")
                    .role(Role::Status)
                    .aria_label(coverage.clone())
                    .text_color(self.secondary)
                    .text_size(px(tokens::text::BODY))
                    .child(coverage),
            )
            .child(
                div()
                    .text_color(self.secondary)
                    .text_size(px(tokens::text::CAPTION))
                    .child(tr!("history.stats.measured-only")),
            )
            .child(self.period_comparison(report))
            .when(measured, |body| {
                body.child(self.ranking(
                    "history-stats-sources",
                    tr!("history.stats.actual-sources"),
                    report.sources.iter().map(|source| {
                        (
                            source_label(&source.provider, &source.profile_id, accounts),
                            None,
                            source.plays,
                            source.listened_ms,
                            None,
                        )
                    }),
                    cx,
                ))
            })
            .child(match (wide, rankings) {
                (true, Some(rankings)) => div()
                    .flex()
                    .items_start()
                    .gap(px(24.))
                    .child(div().flex_1().min_w_0().child(weeks))
                    .child(div().flex_1().min_w_0().child(rankings)),
                (false, Some(rankings)) => div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(rankings)
                    .child(weeks),
                (_, None) => weeks.max_w(px(560.)),
            })
    }

    fn period_comparison(&self, report: &ListeningStatsReport) -> Div {
        let current = report.weeks.first().map(|week| MeasurementSpan {
            start: week.start,
            end: report.today,
            plays: report.plays,
            listened_ms: report.listened_ms,
        });
        let previous = report.comparison.as_ref().map(|span| MeasurementSpan {
            start: span.start,
            end: span.end,
            plays: span.plays,
            listened_ms: span.listened_ms,
        });
        let change = current
            .as_ref()
            .zip(previous.as_ref())
            .and_then(|(current, previous)| {
                measurement_change(current, previous, report.coverage_start)
            });
        let summary = |id, label: &'static str, span: MeasurementSpan| {
            let start = readable_date(&span.start.to_string());
            let end = readable_date(&span.end.to_string());
            let dates = if span.start == span.end {
                start
            } else {
                trf!("history.stats.week-range", first = start, last = end)
            };
            let coverage = span.coverage(report.coverage_start);
            let value = match coverage {
                MeasurementCoverage::Unmeasured => tr!("history.stats.unmeasured").to_owned(),
                _ => stats_totals(span.listened_ms, span.plays),
            };
            div()
                .id(id)
                .role(Role::Group)
                .aria_label(label)
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(tokens::space::XS))
                .child(
                    div()
                        .text_size(px(tokens::text::BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(tokens::text::CAPTION))
                        .text_color(self.secondary)
                        .child(dates),
                )
                .child(div().text_size(px(tokens::text::BODY)).child(value))
                .when(matches!(coverage, MeasurementCoverage::Partial(_)), |row| {
                    row.child(
                        div()
                            .text_size(px(tokens::text::CAPTION))
                            .text_color(self.secondary)
                            .child(tr!("history.stats.period-partial")),
                    )
                })
        };
        let heading_label = if previous.is_some() {
            tr!("history.stats.comparison")
        } else {
            tr!("history.stats.selected-period")
        };
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(tokens::space::XS))
            .child(heading("history-stats-comparison", heading_label))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(tokens::space::MD))
                    .children(current.map(|span| {
                        summary(
                            "history-stats-totals",
                            tr!("history.stats.selected-period"),
                            span,
                        )
                    }))
                    .children(previous.map(|span| {
                        summary(
                            "history-stats-previous",
                            tr!("history.stats.previous-period"),
                            span,
                        )
                    })),
            )
            .children(change.map(|label| {
                div()
                    .id("history-stats-period-change")
                    .accessibility_id("history-stats-period-change")
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .text_size(px(tokens::text::CAPTION))
                    .text_color(self.secondary)
                    .child(label)
            }))
    }

    fn weeks(&self, report: &ListeningStatsReport) -> Div {
        let max = report
            .weeks
            .iter()
            .map(|week| week.listened_ms)
            .max()
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(heading(
                "history-stats-weeks",
                tr!("history.stats.time-by-week"),
            ))
            .children(report.weeks.iter().rev().map(|week| {
                let end = week.end.min(report.today);
                let dates = if week.start == end {
                    day_month(end.day(), end.month())
                } else {
                    trf!(
                        "history.stats.week-range",
                        first = day_month(week.start.day(), week.start.month()),
                        last = day_month(end.day(), end.month())
                    )
                };
                let time = week_time(week.listened_ms, week.start, end, report.coverage_start);
                let id = format!("history-stats-week-{}", week.start);
                let fraction = if max == 0 {
                    0.
                } else {
                    (week.listened_ms as f64 / max as f64) as f32
                };
                div()
                    .id(id.clone())
                    .accessibility_id(id)
                    .role(Role::Group)
                    .aria_label(trf!(
                        "history.stats.week-description",
                        dates,
                        year = end.year(),
                        time
                    ))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(self.rule)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_between()
                            .gap_x(px(8.))
                            .text_size(px(tokens::text::BODY))
                            .child(dates)
                            .child(div().text_color(self.secondary).child(time)),
                    )
                    .when(fraction > 0., |row| {
                        row.child(
                            div().h(px(3.)).w_full().bg(self.rule).rounded_full().child(
                                div()
                                    .h_full()
                                    .w(relative(fraction))
                                    .min_w(px(1.))
                                    .rounded_full()
                                    .bg(self.accent),
                            ),
                        )
                    })
            }))
    }

    fn ranking<'a>(
        &self,
        id: &'static str,
        label: &'static str,
        rows: impl ExactSizeIterator<
            Item = (
                String,
                Option<&'a str>,
                u64,
                u64,
                Option<ListeningStatsEntity>,
            ),
        >,
        cx: &Context<MainView>,
    ) -> Div {
        let empty = rows.len() == 0;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(heading(id, label))
            .when(empty, |rank| {
                rank.child(
                    div()
                        .text_size(px(tokens::text::BODY))
                        .text_color(self.secondary)
                        .py(px(6.))
                        .child(tr!("history.stats.no-period-data")),
                )
            })
            .children(
                rows.enumerate()
                    .map(|(index, (name, artist, plays, ms, entity))| {
                        let position = index + 1;
                        let item = format!("{id}-{position}");
                        let count = play_count(plays);
                        let number = localization::active().integer(plays);
                        let time = format_duration(ms);
                        let accessible = match artist {
                            Some(artist) => trf!(
                                "history.stats.ranked-track",
                                position,
                                name,
                                artist,
                                count,
                                time
                            ),
                            None => {
                                trf!("history.stats.ranked-artist", position, name, count, time)
                            }
                        };
                        let tooltip = accessible.clone();
                        let opens_detail = entity.is_some();
                        let row = if let Some(entity) = entity {
                            let name = name.clone();
                            button(
                                item,
                                accessible,
                                82 + index as isize
                                    + if id == "history-stats-artists" { 10 } else { 0 },
                            )
                            .on_activate(cx.listener(
                                move |view, _, window, cx| {
                                    view.open_listening_stats_detail(
                                        entity.clone(),
                                        name.clone(),
                                        window,
                                        cx,
                                    );
                                },
                            ))
                        } else {
                            div()
                                .id(item.clone())
                                .accessibility_id(item)
                                .role(Role::Group)
                                .aria_label(accessible)
                        };
                        row.tooltip(guise::tooltip(tooltip))
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(self.rule)
                            .text_size(px(tokens::text::BODY))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(20.))
                                    .text_color(self.secondary)
                                    .child(position.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(name))
                                    .children(artist.map(|artist| {
                                        div()
                                            .truncate()
                                            .text_size(px(tokens::text::CAPTION))
                                            .text_color(self.secondary)
                                            .child(artist.to_owned())
                                    })),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_right()
                                    .child(trf!("history.stats.plays-short", count = number))
                                    .child(
                                        div()
                                            .text_size(px(tokens::text::CAPTION))
                                            .text_color(self.secondary)
                                            .child(time),
                                    ),
                            )
                            .when(opens_detail, |row| {
                                row.child(
                                    guise::Icon::new(guise::IconName::ChevronRight)
                                        .pixel_size(px(14.)),
                                )
                            })
                    }),
            )
    }
}

struct MeasurementSpan {
    start: NaiveDate,
    end: NaiveDate,
    plays: u64,
    listened_ms: u64,
}

impl MeasurementSpan {
    fn coverage(&self, first: Option<NaiveDate>) -> MeasurementCoverage {
        MeasurementCoverage::in_span(self.start, self.end, first)
    }
}

fn source_filter_label(filter: &SourceFilter, accounts: &[AccountSummary]) -> String {
    match filter {
        SourceFilter::All => tr!("history.stats.all-audio-sources").to_owned(),
        SourceFilter::Unbound => tr!("history.stats.source-unbound").to_owned(),
        SourceFilter::Profile {
            provider,
            profile_id,
        } => source_label(provider.as_str(), profile_id, accounts),
    }
}

fn source_label(provider: &str, profile: &str, accounts: &[AccountSummary]) -> String {
    let Some(provider) = ProviderId::ALL
        .into_iter()
        .find(|id| id.as_str() == provider)
    else {
        return tr!("history.stats.source-unbound").to_owned();
    };
    accounts
        .iter()
        .find(|account| account.provider == provider && account.profile.id == profile)
        .map_or_else(
            || provider.display_name().to_owned(),
            |account| {
                let name = account.profile.name.trim();
                if name.is_empty() {
                    provider.display_name().to_owned()
                } else {
                    format!("{} · {name}", provider.display_name())
                }
            },
        )
}

fn heading(id: &'static str, text: &'static str) -> impl IntoElement {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Heading)
        .aria_label(text)
        .mb(px(5.))
        .text_size(px(17.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

enum MeasurementCoverage {
    Unmeasured,
    Partial(NaiveDate),
    Covered,
}

impl MeasurementCoverage {
    fn in_span(start: NaiveDate, end: NaiveDate, first: Option<NaiveDate>) -> Self {
        match first {
            Some(first) if first <= start => Self::Covered,
            Some(first) if first <= end => Self::Partial(first),
            _ => Self::Unmeasured,
        }
    }
}

fn measurement_change(
    current: &MeasurementSpan,
    previous: &MeasurementSpan,
    first: Option<NaiveDate>,
) -> Option<String> {
    if !matches!(current.coverage(first), MeasurementCoverage::Covered)
        || !matches!(previous.coverage(first), MeasurementCoverage::Covered)
    {
        return None;
    }
    let time = signed_change(current.listened_ms, previous.listened_ms, format_duration);
    let count = signed_change(current.plays, previous.plays, play_count);
    Some(trf!("history.stats.period-change", time, count))
}

fn signed_change(current: u64, previous: u64, format: impl FnOnce(u64) -> String) -> String {
    let sign = match current.cmp(&previous) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    };
    let magnitude = format(current.abs_diff(previous));
    format!("{sign}{magnitude}")
}

fn week_time(ms: u64, start: NaiveDate, end: NaiveDate, first: Option<NaiveDate>) -> String {
    match MeasurementCoverage::in_span(start, end, first) {
        MeasurementCoverage::Unmeasured => tr!("history.stats.unmeasured").to_owned(),
        MeasurementCoverage::Partial(first) => trf!(
            "history.stats.week-partial",
            time = format_duration(ms),
            date = readable_date(&first.to_string())
        ),
        MeasurementCoverage::Covered => format_duration(ms),
    }
}

fn stats_totals(ms: u64, plays: u64) -> String {
    trf!(
        "history.stats.totals",
        time = format_duration(ms),
        count = play_count(plays)
    )
}

fn format_duration(ms: u64) -> String {
    let locale = localization::active();
    match (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1_000) % 60) {
        (hours, minutes, _) if hours > 0 => trf!(
            "history.stats.hours-minutes",
            hours = locale.integer(hours),
            minutes = locale.integer(minutes)
        ),
        (_, minutes, _) if minutes > 0 => {
            trf!("history.stats.minutes", minutes = locale.integer(minutes))
        }
        (_, _, 0) if ms > 0 => tr!("history.stats.under-one-second").to_owned(),
        (_, _, seconds) => trf!("history.stats.seconds", seconds = locale.integer(seconds)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;

    #[test]
    fn short_or_compact_stats_keep_filters_out_of_the_fixed_chrome() {
        for (compact, height) in [
            (true, 400.),
            (true, 400. / 1.5),
            (false, 400.),
            (true, 900.),
        ] {
            assert_eq!(
                stats_filter_placement(compact, height, false),
                StatsFilters::Scroll
            );
            assert_eq!(
                stats_filter_placement(compact, height, true),
                StatsFilters::Hidden
            );
        }
        assert_eq!(
            stats_filter_placement(false, 560., false),
            StatsFilters::Fixed
        );
        assert_eq!(
            stats_filter_placement(false, 560., true),
            StatsFilters::Fixed
        );
    }

    #[test]
    fn stats_back_focus_stays_outside_compact_scroll_and_keeps_wide_filter_target() {
        for height in [400., 400. / 1.5] {
            let returned = stats_filter_placement(true, height, false);
            assert!(returned.back_focuses_summary_tab());
        }
        let wide = stats_filter_placement(false, 720., false);
        assert_eq!(wide, StatsFilters::Fixed);
        assert!(!wide.back_focuses_summary_tab());
    }

    #[test]
    fn detail_refresh_retains_same_day_results_but_never_the_previous_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let measured = |listened_ms| ListeningStatsDetail {
            plays: 1,
            listened_ms,
            days: Vec::new(),
        };
        let mut detail = DetailData {
            today,
            report: Report::Ready(measured(60_000)),
        };
        detail.align_to_report_date(today);
        assert!(matches!(&detail.report, Report::Ready(value) if value.listened_ms == 60_000));
        detail.report.receive(Err(()));
        assert!(matches!(&detail.report, Report::Retained(value) if value.listened_ms == 60_000));
        detail.report.receive(Ok(measured(120_000)));
        assert!(matches!(&detail.report, Report::Ready(value) if value.listened_ms == 120_000));

        let tomorrow = today.succ_opt().unwrap();
        detail.align_to_report_date(tomorrow);
        assert_eq!(detail.today, tomorrow);
        assert!(matches!(detail.report, Report::Loading));
        detail.report.receive(Err(()));
        assert!(matches!(detail.report, Report::Failed));
    }

    #[test]
    fn period_change_compares_covered_measured_time_and_plays_independently() {
        let first = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let span = |offset, listened_ms, plays| MeasurementSpan {
            start: first + Days::new(offset),
            end: first + Days::new(offset + 6),
            listened_ms,
            plays,
        };
        let previous = span(0, 60_000, 5);
        let selected = span(7, 180_000, 3);
        for start in [None, Some(first + Days::new(1)), Some(selected.start)] {
            assert_eq!(measurement_change(&selected, &previous, start), None);
        }
        assert_eq!(
            measurement_change(&selected, &previous, Some(first)).as_deref(),
            Some("К предыдущему периоду: +2 мин · −2 прослушивания")
        );
        localization::activate(localization::Locale::English);
        let zero = span(0, 0, 0);
        assert_eq!(
            measurement_change(&selected, &zero, Some(first)).as_deref(),
            Some("Change from previous period: +3 min · +3 plays")
        );
        assert_eq!(
            measurement_change(&span(7, 0, 0), &previous, Some(first)).as_deref(),
            Some("Change from previous period: −1 min · −5 plays")
        );
        assert_eq!(
            measurement_change(&span(7, 0, 0), &zero, Some(first)).as_deref(),
            Some("Change from previous period: 0 s · 0 plays")
        );
    }

    #[test]
    fn weekly_labels_distinguish_covered_zero_partial_measurement_and_missing_data() {
        let monday = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let sunday = monday + Days::new(6);
        assert_eq!(week_time(0, monday, sunday, None), "Нет замеров");
        assert_eq!(
            week_time(0, monday, sunday, Some(sunday + Days::new(1))),
            "Нет замеров"
        );
        assert_eq!(week_time(0, monday, sunday, Some(monday)), "0 с");
        assert_eq!(
            week_time(375, monday, sunday, Some(sunday)),
            format!("< 1 с · замеры с {}", readable_date(&sunday.to_string()))
        );
        assert_eq!(
            week_time(7_500_000, sunday, sunday, Some(sunday)),
            "2 ч 5 мин"
        );
        localization::activate(localization::Locale::English);
        assert_eq!(
            week_time(375, monday, sunday, Some(sunday)),
            format!(
                "< 1 s · measured since {}",
                readable_date(&sunday.to_string())
            )
        );
    }
}
