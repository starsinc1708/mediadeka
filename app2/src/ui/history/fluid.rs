//! Calendar headings and the compact layout for the existing virtual history.

use crate::tr;

use gpui::{AnyElement, Context, Div, FontWeight, Hsla, Role, Toggled, div, prelude::*, px, rgb};
use guise::{Icon, IconName};

use crate::{
    music::library::Scope,
    ui::{
        components::{
            content_state::{self, NoticeTone},
            glass_control::Tone,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens,
        labels::{calendar_date, play_count},
    },
};

use super::{Activate, HEADER_ITEMS, HistoryRow, MainView, Page, button};

pub(super) const SPACE_FILTER_ORDER: isize = 60;

#[derive(Clone, Copy)]
pub(super) struct RowStyle {
    pub current: bool,
    pub show_source: bool,
}

impl MainView {
    pub(super) fn fluid_history_item(
        &self,
        index: usize,
        margin: f32,
        compact: bool,
        width: f32,
        current: Option<i64>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let high_contrast = self.fluid_high_contrast(cx);
        let secondary = ink_secondary(high_contrast);
        let rule = if high_contrast {
            rgb(tokens::contrast::RULE).into()
        } else {
            Hsla::from(rgb(tokens::RULE)).alpha(0.48)
        };
        let entry = if index == 0 {
            self.fluid_history_header(compact, secondary, cx)
        } else {
            let row_index = index - HEADER_ITEMS;
            let row = &self.history.rows[row_index];
            let date = date_key(row);
            let starts_day = row_index == 0 || date_key(&self.history.rows[row_index - 1]) != date;
            let date_heading = starts_day.then(|| {
                let (year, month, day) = date;
                let label = calendar_date(year as i32, month, day);
                div()
                    .id(("history-day", row.id as usize))
                    .accessibility_id(format!("history-day-{year}-{month:02}-{day:02}"))
                    .role(Role::Heading)
                    .aria_label(label.clone())
                    .pl(px(9.))
                    .pt(px(if compact { 9. } else { 18. }))
                    .pb(px(7.))
                    .border_b_1()
                    .border_color(rule)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(tokens::text::CAPTION))
                    .text_color(secondary)
                    .child(label)
            });
            div().flex().flex_col().children(date_heading).child(
                div()
                    .border_b_1()
                    .border_color(rule)
                    .child(self.history_row(
                        row_index,
                        Some(RowStyle {
                            current: current == Some(row.id),
                            show_source: width >= 520.,
                        }),
                        cx,
                    )),
            )
        };
        div()
            .w_full()
            .px(px(margin))
            .child(div().max_w(px(1140.)).child(entry))
            .into_any_element()
    }

    fn fluid_history_header(&self, compact: bool, secondary: Hsla, cx: &Context<Self>) -> Div {
        let history = &self.history;
        let journal = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(!history.rows.is_empty(), |row| {
                row.child(
                    div()
                        .text_color(secondary)
                        .text_size(px(tokens::text::BODY))
                        .child(play_count(history.rows.len() as u64)),
                )
            })
            .child(div().flex_1())
            .child(self.history_space_filter(
                tr!("history.journal"),
                tr!("library.on-computer"),
                cx,
            ));
        let refresh_notice = match (
            history.rows.is_empty(),
            history.error.is_some(),
            history.loading,
        ) {
            (false, true, _) => Some(
                content_state::inline_notice(
                    "history-refresh-error",
                    tr!("history.refresh-error"),
                    NoticeTone::Warning,
                    cx,
                )
                .flex_1(),
            ),
            (false, false, true) => Some(content_state::refresh_indicator(
                "history-refresh",
                tr!("history.refreshing"),
                cx,
            )),
            _ => None,
        };
        let retry = || {
            ControlVariant::SecondaryButton
                .paint(
                    button("history-retry", tr!("action.retry"), 48)
                        .flex_none()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(tokens::radius::CONTROL))
                        .child(tr!("action.retry")),
                    self.glass_controls(cx),
                    ControlState::default(),
                )
                .on_activate(cx.listener(|view, _, _, cx| view.load_history(cx)))
        };
        div()
            .w_full()
            .pt(px(if compact { 8. } else { 26. }))
            .pb(px(if compact { 5. } else { 16. }))
            .flex()
            .flex_col()
            .gap(px(if compact { 5. } else { 10. }))
            .child(
                div()
                    .id("history-title")
                    .accessibility_id("history-title")
                    .role(Role::Heading)
                    .aria_label(tr!("history.title"))
                    .text_size(px(if compact {
                        tokens::text::PAGE_TITLE_COMPACT
                    } else {
                        tokens::text::PAGE_TITLE
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("history.title")),
            )
            .child(journal)
            .when_some(refresh_notice, |page, notice| {
                page.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(tokens::space::SM))
                        .child(notice)
                        .children(history.error.is_some().then(&retry)),
                )
            })
            .when(history.rows.is_empty(), |page| {
                if history.loading {
                    page.child(content_state::loading_state(
                        "history-loading",
                        tr!("history.loading"),
                        cx,
                    ))
                } else if history.error.is_some() {
                    page.child(
                        content_state::error_state(
                            "history-error",
                            tr!("history.load-error"),
                            None,
                            cx,
                        )
                        .child(retry()),
                    )
                } else {
                    let open = button("history-open-library", tr!("history.open-library"), 49)
                        .h(px(36.))
                        .px(px(10.))
                        .gap(px(7.))
                        .rounded(px(6.))
                        .child(Icon::new(IconName::Music).pixel_size(px(16.)))
                        .child(tr!("history.open-library"));
                    let open = ControlVariant::SecondaryButton.paint(
                        open,
                        self.glass_controls(cx),
                        ControlState::default(),
                    );
                    page.child(
                        content_state::empty_state(
                            "history-empty",
                            tr!("history.empty"),
                            Some(tr!("history.start-playing")),
                            IconName::History,
                            cx,
                        )
                        .child(open.on_activate(cx.listener(
                            |view, _, window, cx| {
                                view.show_music_page(Page::Tracks, window, cx);
                            },
                        ))),
                    )
                }
            })
    }
}

impl MainView {
    pub(super) fn history_space_filter(
        &self,
        label: &str,
        local_label: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selected = self.history.space().cloned();
        let accounts = self
            .state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts);
        let scopes = [
            (
                None,
                "history-space-all".to_owned(),
                tr!("action.all").to_owned(),
            ),
            (
                Some(Scope::Local),
                "history-space-local".to_owned(),
                local_label.to_owned(),
            ),
        ]
        .into_iter()
        .chain(accounts.map(|account| {
            let provider = account.provider;
            let profile = &account.profile;
            (
                Some(Scope::Provider {
                    provider,
                    profile: profile.id.clone(),
                }),
                format!("history-space-{}-{}", provider.as_str(), profile.id),
                format!("{} · {}", provider.display_name(), profile.name),
            )
        }));
        let controls = self.glass_controls(cx);
        let mut row = div()
            .id("history-space-filter")
            .accessibility_id("history-space-filter")
            .role(Role::Group)
            .aria_label(label.to_owned())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.));
        for (index, (scope, id, label)) in scopes.enumerate() {
            let active = selected == scope;
            let is_all = scope.is_none();
            let target = scope;
            let mut choice = button(id, label.clone(), SPACE_FILTER_ORDER + index as isize)
                .role(Role::CheckBox)
                .aria_toggled(Toggled::from(active))
                .h(px(24.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM);
            if is_all && let Some(focus) = &self.history.space_focus {
                choice = choice.track_focus(focus);
            }
            row = row.child(
                controls
                    .paint(choice, if active { Tone::Selected } else { Tone::Quiet })
                    .children(active.then_some("✓"))
                    .child(label)
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.change_history_space(target.clone(), cx);
                    })),
            );
        }
        row.into_any_element()
    }
}

fn date_key(row: &HistoryRow) -> (u32, u32, u32) {
    (row.time.year, row.time.month, row.time.day)
}

pub(super) fn ink_secondary(high_contrast: bool) -> Hsla {
    rgb(if high_contrast {
        tokens::contrast::SECONDARY
    } else {
        tokens::SECONDARY
    })
    .into()
}
