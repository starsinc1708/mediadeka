use chrono::{Datelike, Days, Local, NaiveDate};
use gpui::{
    AccessibleAction, Context, Div, FontWeight, Hsla, IntoElement, KeyDownEvent, Role, Task,
    Window, accesskit::ActionData, div, prelude::*, px, relative, rgb,
};

use crate::{
    providers::ProviderId,
    storage::{ListeningStatsPeriod as Period, ListeningStatsReport, Store},
    ui::{
        components::{
            content_state::{error_state, loading_state},
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::{ScrollChrome, ScrollSurface, scrollbar_element},
            section_tab,
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            materials,
        },
        fluid_glass::{ShellGeometry, tokens},
        labels::{count_form, month_name, readable_date},
    },
};

use super::{Activate, MainView, Page, button, fluid::ink_secondary};

const PERIODS: [(Period, &str, &str); 3] = [
    (Period::Four, "history-stats-4-weeks", "4 недели"),
    (Period::Twelve, "history-stats-12-weeks", "12 недель"),
    (Period::FiftyTwo, "history-stats-52-weeks", "52 недели"),
];

#[derive(Default)]
enum Report {
    #[default]
    Loading,
    Ready(ListeningStatsReport),
    Failed,
}

#[derive(Default)]
pub(super) struct StatisticsUi {
    open: bool,
    period: Period,
    generation: u64,
    accounts: Vec<(ProviderId, String)>,
    report: Report,
    task: Option<Task<()>>,
}

impl StatisticsUi {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    fn advance_generation(&mut self) -> u64 {
        self.task.take();
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn clear(&mut self) {
        self.advance_generation();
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
        self.listening_stats_accounts().eq(self
            .history
            .statistics
            .accounts
            .iter()
            .map(|(provider, profile)| (*provider, profile.as_str())))
    }

    pub(in crate::ui) fn refresh_listening_stats(&mut self, cx: &mut Context<Self>) {
        if self.music_page() != Page::History || !self.history.statistics.open {
            return;
        }
        if !self.listening_stats_scope_matches() {
            self.history.statistics.report = Report::Loading;
            self.history.statistics.accounts = self
                .listening_stats_accounts()
                .map(|(provider, profile)| (provider, profile.to_owned()))
                .collect();
        }
        let stats = &mut self.history.statistics;
        let generation = stats.advance_generation();
        let period = stats.period;
        let today = Local::now().date_naive();
        stats.task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || Store::open_default()?.listening_stats(period, today))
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
                stats.report = match result {
                    Ok(report) => Report::Ready(report),
                    Err(error) => {
                        eprintln!("Не удалось прочитать статистику прослушивания: {error}");
                        Report::Failed
                    }
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn invalidate_listening_stats(&mut self, cx: &mut Context<Self>) {
        self.history.statistics.clear();
        self.refresh_listening_stats(cx);
        cx.notify();
    }

    pub(super) fn history_sections(&self, margin: f32, cx: &Context<Self>) -> impl IntoElement {
        let stats_open = self.history.statistics.open;
        let glass = self.glass_controls(cx);
        div()
            .id("history-sections")
            .accessibility_id("history-sections")
            .role(Role::TabList)
            .aria_label("Разделы истории")
            .flex()
            .flex_none()
            .gap(px(5.))
            .pt(px(6.))
            .px(px(margin))
            .children(
                [
                    ("history-journal-tab", "Журнал", false),
                    ("history-stats-tab", "Статистика", true),
                ]
                .map(|(id, label, open)| {
                    section_tab(id, label, stats_open == open, 44, glass).on_activate(cx.listener(
                        move |view, _, _, cx| {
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
                                cx.notify();
                            }
                        },
                    ))
                }),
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
        let body = match if self.listening_stats_scope_matches() {
            &stats.report
        } else {
            &Report::Loading
        } {
            Report::Loading => {
                loading_state("history-stats-loading", "Загружается статистика…", cx)
                    .into_any_element()
            }
            Report::Failed => error_state(
                "history-stats-error",
                "Не удалось загрузить статистику",
                None,
                cx,
            )
            .child(
                ControlVariant::SecondaryButton
                    .paint(
                        button("history-stats-retry", "Повторить", 46)
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(tokens::radius::CONTROL))
                            .child("Повторить"),
                        glass,
                        ControlState::default(),
                    )
                    .on_activate(cx.listener(|view, _, _, cx| {
                        view.history.statistics.report = Report::Loading;
                        view.refresh_listening_stats(cx);
                    })),
            )
            .into_any_element(),
            Report::Ready(report) => StatisticsInk::new(self.fluid_high_contrast(cx), cx)
                .report(report, width >= 620.)
                .into_any_element(),
        };
        let scroll = surface.clone();
        let set_value = surface.clone();
        div()
            .id("history-stats")
            .accessibility_id("history-stats")
            .role(Role::Group)
            .aria_label("Статистика прослушивания")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("history-stats-period")
                    .accessibility_id("history-stats-period")
                    .role(Role::TabList)
                    .aria_label("Период статистики")
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .gap(px(5.))
                    .px(px(margin))
                    .py(px(6.))
                    .children(PERIODS.map(|(period, id, label)| {
                        section_tab(id, label, stats.period == period, 45, glass).on_activate(
                            cx.listener(move |view, _, _, cx| {
                                let stats = &mut view.history.statistics;
                                if stats.period != period {
                                    stats.period = period;
                                    stats.report = Report::Loading;
                                    reset_scroll(view);
                                    view.refresh_listening_stats(cx);
                                }
                            }),
                        )
                    })),
            )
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
                                    .max_w(px(1140.))
                                    .px(px(margin))
                                    .pt(px(8.))
                                    .pb(px(shell.scroll_content_padding()))
                                    .child(body),
                            ),
                        surface.clone(),
                        true,
                        Density::Content,
                    ))
                    .child(
                        scrollbar_element(
                            "history-stats-scrollbar",
                            "Прокрутка статистики",
                            &surface,
                            chrome,
                        )
                        .tab_index(47)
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
}

fn reset_scroll(view: &MainView) {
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

    fn report(&self, report: &ListeningStatsReport, wide: bool) -> Div {
        let weeks = self.weeks(report);
        let rankings = (!report.tracks.is_empty() || !report.artists.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(18.))
                .child(self.ranking(
                    "history-stats-tracks",
                    "Популярные треки",
                    report.tracks.iter().map(|track| {
                        (
                            track.title.as_str(),
                            Some(track.artist.as_str()).filter(|artist| !artist.trim().is_empty()),
                            track.plays,
                            track.listened_ms,
                        )
                    }),
                ))
                .child(self.ranking(
                    "history-stats-artists",
                    "Популярные исполнители",
                    report.artists.iter().map(|artist| {
                        (artist.name.as_str(), None, artist.plays, artist.listened_ms)
                    }),
                ))
        });
        let coverage = match (report.coverage_start, report.weeks.first()) {
            (None, _) => Some("Пока нет замеров времени прослушивания.".to_owned()),
            (Some(start), Some(week)) if start > week.start => Some(format!(
                "Время измеряется с {}",
                readable_date(&start.to_string())
            )),
            _ if rankings.is_none() => Some("За этот период нет прослушиваний.".to_owned()),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(coverage.map(|label| {
                div()
                    .id("history-stats-coverage")
                    .accessibility_id("history-stats-coverage")
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .text_color(self.secondary)
                    .text_size(px(tokens::text::BODY))
                    .child(label)
            }))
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
            .child(heading("history-stats-weeks", "Время по неделям"))
            .children(report.weeks.iter().rev().map(|week| {
                let end = week
                    .start
                    .checked_add_days(Days::new(6))
                    .map_or(report.today, |end| end.min(report.today));
                let dates = if week.start == end {
                    day_month(end)
                } else {
                    format!("{} – {}", day_month(week.start), day_month(end))
                };
                let time = week_time(week.listened_ms, end, report.coverage_start);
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
                    .aria_label(format!("{dates} {}, {time}", end.year()))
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
        rows: impl ExactSizeIterator<Item = (&'a str, Option<&'a str>, u64, u64)>,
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
                        .child("Нет данных за этот период"),
                )
            })
            .children(rows.enumerate().map(|(index, (name, artist, plays, ms))| {
                let position = index + 1;
                let item = format!("{id}-{position}");
                let count = count_form(plays, ["прослушивание", "прослушивания", "прослушиваний"]);
                let time = format_duration(ms);
                let accessible = match artist {
                    Some(artist) => {
                        format!("{position}. {name}, {artist}, {plays} {count}, {time}")
                    }
                    None => format!("{position}. {name}, {plays} {count}, {time}"),
                };
                let tooltip = accessible.clone();
                div()
                    .id(item.clone())
                    .accessibility_id(item)
                    .role(Role::Group)
                    .aria_label(accessible)
                    .tooltip(guise::tooltip(tooltip))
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
                            .child(div().truncate().child(name.to_owned()))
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
                            .child(format!("{plays} просл."))
                            .child(
                                div()
                                    .text_size(px(tokens::text::CAPTION))
                                    .text_color(self.secondary)
                                    .child(time),
                            ),
                    )
            }))
    }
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

fn day_month(date: NaiveDate) -> String {
    format!(
        "{} {}",
        date.day(),
        month_name(date.month()).unwrap_or_default()
    )
}

fn week_time(ms: u64, end: NaiveDate, coverage_start: Option<NaiveDate>) -> String {
    if coverage_start.is_none_or(|start| end < start) {
        "Нет замеров".to_owned()
    } else {
        format_duration(ms)
    }
}

fn format_duration(ms: u64) -> String {
    match (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1_000) % 60) {
        (hours, minutes, _) if hours > 0 => format!("{hours} ч {minutes} мин"),
        (_, minutes, _) if minutes > 0 => format!("{minutes} мин"),
        (_, _, 0) if ms > 0 => "< 1 с".to_owned(),
        (_, _, seconds) => format!("{seconds} с"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_zero_and_unmeasured_weeks_have_distinct_labels() {
        let monday = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let sunday = monday + Days::new(6);
        assert_eq!(week_time(0, sunday, None), "Нет замеров");
        assert_eq!(
            week_time(0, sunday, Some(sunday + Days::new(1))),
            "Нет замеров"
        );
        assert_eq!(week_time(0, sunday, Some(monday)), "0 с");
        assert_eq!(week_time(375, sunday, Some(sunday)), "< 1 с");
        assert_eq!(week_time(7_500_000, sunday, Some(sunday)), "2 ч 5 мин");
    }
}
