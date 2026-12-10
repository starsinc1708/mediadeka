use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    tr, trf,
    ui::{
        MainView,
        components::content_state::{NoticeTone, inline_notice, refresh_indicator},
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
        home::mix::feedback::explanation,
        theme::{primary, secondary},
    },
};

use super::Layout;

const PREVIEW_COUNT: usize = 3;

impl MainView {
    pub(super) fn home_daily_mix_section(
        &self,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !(self.home.space.is_all() || self.home.space.is_local())
            || !self.playlist.local.iter().any(|playlist| playlist.has_files)
        {
            return None;
        }
        let mix = self.home_daily_mix(cx);
        let version = mix.map(|mix| mix.generated_at);
        let scope = self.home.space.clone();
        let loading = self.home_daily_mix_loading(cx);
        let notice = self.home_daily_mix_notice(cx);
        let stale = self.home_daily_mix_stale(cx);
        let title = tr!("home.daily-mix-title");
        let metadata = if let Some(mix) = mix {
            trf!(
                "home.daily-mix-track-count",
                count = crate::localization::active().integer(mix.tracks.len() as u64)
            )
        } else {
            tr!("home.daily-mix-local").to_owned()
        };
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::XS))
            .when(mix.is_some(), |row| {
                row.child(
                    ControlVariant::SecondaryButton
                        .text_button(
                            Button::new("home-daily-mix-play", tr!("action.listen"))
                                .variant(Variant::Default)
                                .accessible_name(tr!("home.daily-mix-play"))
                                .size(Size::Xs)
                                .tab_order(36),
                            layout.glass,
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.home.space == scope
                                && view.home_daily_mix(cx).map(|mix| mix.generated_at) == version
                            {
                                view.play_home_daily_mix(window, cx);
                            }
                        })),
                )
            })
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new("home-daily-mix-refresh", tr!("home.daily-mix-refresh"))
                            .accessible_name(tr!("home.daily-mix-refresh-accessible"))
                            .size(Size::Xs)
                            .tab_order(37)
                            .disabled(loading),
                        layout.glass,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.refresh_home_daily_mix(cx);
                    })),
            );
        let status = if loading && mix.is_some() {
            Some(
                refresh_indicator(
                    "home-daily-mix-refreshing",
                    tr!("home.daily-mix-loading"),
                    cx,
                )
                .into_any_element(),
            )
        } else if loading {
            Some(
                inline_notice(
                    "home-daily-mix-loading",
                    tr!("home.daily-mix-loading"),
                    NoticeTone::Neutral,
                    cx,
                )
                .into_any_element(),
            )
        } else if let Some(notice) = notice {
            let tone = if notice == tr!("home.daily-mix-empty") {
                NoticeTone::Neutral
            } else {
                NoticeTone::Warning
            };
            Some(inline_notice("home-daily-mix-notice", notice, tone, cx).into_any_element())
        } else if stale && mix.is_some() {
            Some(
                inline_notice(
                    "home-daily-mix-retained",
                    tr!("home.daily-mix-stale"),
                    NoticeTone::Neutral,
                    cx,
                )
                .into_any_element(),
            )
        } else {
            None
        };
        let preview = mix.map(|mix| {
            div()
                .id("home-daily-mix-preview")
                .accessibility_id("home-daily-mix-preview")
                .role(Role::List)
                .aria_label(tr!("home.daily-mix-preview"))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .children(mix.tracks.iter().take(PREVIEW_COUNT).map(|track| {
                    let entry = &track.entry.track;
                    preview_track(entry.localized_title(), &entry.artist, explanation(&track.reasons))
                }))
        });
        Some(
            div()
                .id("home-daily-mix")
                .accessibility_id("home-daily-mix")
                .role(Role::Group)
                .aria_label(title)
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::SM))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::SM))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(text::BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(text::CAPTION))
                                        .text_color(secondary())
                                        .child(metadata),
                                ),
                        )
                        .child(actions),
                )
                .children(status)
                .children(preview),
        )
    }
}

fn preview_track(title: &str, artist: &str, reason: Option<String>) -> Div {
    let details = [(!artist.is_empty()).then_some(artist), reason.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let label = if details.is_empty() {
        title.to_owned()
    } else {
        format!("{title} · {details}")
    };
    div()
        .role(Role::ListItem)
        .aria_label(label)
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(text::BODY))
                .text_color(primary())
                .child(title.to_owned()),
        )
        .when(!details.is_empty(), |row| {
            row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(text::CAPTION))
                    .text_color(secondary())
                    .child(details),
            )
        })
}
