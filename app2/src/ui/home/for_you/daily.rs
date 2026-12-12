use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::{
    music::recommendations::daily::Category,
    tr, trf,
    ui::{
        MainView,
        components::content_state::{NoticeTone, inline_notice, refresh_indicator},
        components::music::fluid_cover,
        design_system::controls::ControlVariant,
        fluid_glass::{
            artwork::Seed,
            tokens::{space, text},
        },
        home::mix::feedback::explanation,
        labels::{play_count, readable_date},
        theme::{primary, secondary},
    },
};

use super::Layout;

const PREVIEW_COUNT: usize = 3;

struct ShelfLabels {
    prefix: &'static str,
    title: &'static str,
    subtitle: &'static str,
    play: &'static str,
    preview: &'static str,
    refresh: &'static str,
    refresh_accessible: &'static str,
    loading: &'static str,
    empty: &'static str,
    stale: &'static str,
    icon: Option<IconName>,
    order: isize,
}

impl ShelfLabels {
    fn for_category(category: Category) -> Self {
        match category {
            Category::Daily => Self {
                prefix: "home-daily-mix",
                title: tr!("home.daily-mix-title"),
                subtitle: tr!("home.daily-mix-local"),
                play: tr!("home.daily-mix-play"),
                preview: tr!("home.daily-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.daily-mix-refresh-accessible"),
                loading: tr!("home.daily-mix-loading"),
                empty: tr!("home.daily-mix-empty"),
                stale: tr!("home.daily-mix-stale"),
                icon: None,
                order: 36,
            },
            Category::RecentlyAdded => Self {
                prefix: "home-recent-mix",
                title: tr!("home.recent-mix-title"),
                subtitle: tr!("home.recent-mix-local"),
                play: tr!("home.recent-mix-play"),
                preview: tr!("home.recent-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.recent-mix-refresh-accessible"),
                loading: tr!("home.recent-mix-loading"),
                empty: tr!("home.recent-mix-empty"),
                stale: tr!("home.recent-mix-stale"),
                icon: Some(IconName::Clock),
                order: 38,
            },
            Category::OnRepeat => Self {
                prefix: "home-repeat-mix",
                title: tr!("home.repeat-mix-title"),
                subtitle: tr!("home.repeat-mix-local"),
                play: tr!("home.repeat-mix-play"),
                preview: tr!("home.repeat-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.repeat-mix-refresh-accessible"),
                loading: tr!("home.repeat-mix-loading"),
                empty: tr!("home.repeat-mix-empty"),
                stale: tr!("home.repeat-mix-stale"),
                icon: Some(IconName::Repeat),
                order: 40,
            },
            Category::ForgottenFavorites => Self {
                prefix: "home-forgotten-mix",
                title: tr!("home.forgotten-mix-title"),
                subtitle: tr!("home.forgotten-mix-local"),
                play: tr!("home.forgotten-mix-play"),
                preview: tr!("home.forgotten-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.forgotten-mix-refresh-accessible"),
                loading: tr!("home.forgotten-mix-loading"),
                empty: tr!("home.forgotten-mix-empty"),
                stale: tr!("home.forgotten-mix-stale"),
                icon: Some(IconName::Heart),
                order: 42,
            },
            Category::FavoriteArtists => Self {
                prefix: "home-artists-mix",
                title: tr!("home.artists-mix-title"),
                subtitle: tr!("home.artists-mix-local"),
                play: tr!("home.artists-mix-play"),
                preview: tr!("home.artists-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.artists-mix-refresh-accessible"),
                loading: tr!("home.artists-mix-loading"),
                empty: tr!("home.artists-mix-empty"),
                stale: tr!("home.artists-mix-stale"),
                icon: Some(IconName::UserRound),
                order: 44,
            },
            Category::WeeklyDiscoveries => Self {
                prefix: "home-weekly-mix",
                title: tr!("home.weekly-mix-title"),
                subtitle: tr!("home.weekly-mix-local"),
                play: tr!("home.weekly-mix-play"),
                preview: tr!("home.weekly-mix-preview"),
                refresh: tr!("home.daily-mix-refresh"),
                refresh_accessible: tr!("home.weekly-mix-refresh-accessible"),
                loading: tr!("home.weekly-mix-loading"),
                empty: tr!("home.weekly-mix-empty"),
                stale: tr!("home.weekly-mix-stale"),
                icon: Some(IconName::Sparkles),
                order: 46,
            },
        }
    }

    fn id(&self, suffix: &str) -> String {
        format!("{}-{suffix}", self.prefix)
    }
}

impl MainView {
    pub(in crate::ui::home) fn home_personal_mix_section(
        &self,
        category: Category,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !(self.home.space.is_all() || self.home.space.is_local())
            || !self
                .playlist
                .local
                .iter()
                .any(|playlist| playlist.has_files)
        {
            return None;
        }
        let labels = ShelfLabels::for_category(category);
        let mix = self
            .home_personal_mix(category, cx)
            .filter(|mix| !mix.tracks.is_empty());
        let version = mix.map(|mix| (mix.day, mix.generated_at));
        let scope = self.home.space.clone();
        let refresh_scope = scope.clone();
        let loading = self.home_personal_mix_loading(category, cx);
        let notice = self.home_personal_mix_notice(category, cx);
        let stale = self.home_personal_mix_stale(category, cx);
        let retained = mix.is_some();
        let count = mix.map(|mix| crate::localization::active().integer(mix.tracks.len() as u64));
        let metadata = match (category, count) {
            (Category::Daily, Some(count)) => trf!("home.daily-mix-track-count", count),
            (Category::RecentlyAdded, Some(count)) => trf!("home.recent-mix-track-count", count),
            (Category::OnRepeat, Some(count)) => trf!("home.repeat-mix-track-count", count),
            (Category::ForgottenFavorites, Some(count)) => {
                trf!("home.forgotten-mix-track-count", count)
            }
            (Category::FavoriteArtists, Some(count)) => trf!("home.artists-mix-track-count", count),
            (Category::WeeklyDiscoveries, Some(count)) => {
                trf!("home.weekly-mix-track-count", count)
            }
            (_, None) => labels.subtitle.to_owned(),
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
                            Button::new(labels.id("play"), tr!("action.listen"))
                                .variant(Variant::Default)
                                .accessible_name(labels.play)
                                .size(Size::Xs)
                                .tab_order(labels.order),
                            layout.glass,
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.home.space == scope
                                && view
                                    .home_personal_mix(category, cx)
                                    .map(|mix| (mix.day, mix.generated_at))
                                    == version
                            {
                                view.play_home_personal_mix(category, window, cx);
                            }
                        })),
                )
            })
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new(labels.id("refresh"), labels.refresh)
                            .accessible_name(labels.refresh_accessible)
                            .size(Size::Xs)
                            .tab_order(labels.order + 1)
                            .disabled(loading),
                        layout.glass,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.home.space == refresh_scope {
                            view.refresh_home_personal_mix(category, cx);
                        }
                    })),
            );
        let status = if loading && retained {
            Some(refresh_indicator(labels.id("refreshing"), labels.loading, cx).into_any_element())
        } else if loading {
            Some(
                inline_notice(
                    labels.id("loading"),
                    labels.loading,
                    NoticeTone::Neutral,
                    cx,
                )
                .into_any_element(),
            )
        } else if let Some(notice) = notice {
            let tone = if notice == labels.empty {
                NoticeTone::Neutral
            } else {
                NoticeTone::Warning
            };
            Some(inline_notice(labels.id("notice"), notice, tone, cx).into_any_element())
        } else if stale && mix.is_some() {
            Some(
                inline_notice(labels.id("retained"), labels.stale, NoticeTone::Neutral, cx)
                    .into_any_element(),
            )
        } else {
            None
        };
        let preview = mix.map(|mix| {
            div()
                .id(labels.id("preview"))
                .accessibility_id(labels.id("preview"))
                .role(Role::List)
                .aria_label(labels.preview)
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .children(
                    mix.tracks
                        .iter()
                        .take(if layout.editorial { 2 } else { PREVIEW_COUNT })
                        .enumerate()
                        .map(|(index, track)| {
                            let entry = &track.entry.track;
                            let reason = match category {
                                Category::Daily => explanation(&track.reasons),
                                Category::RecentlyAdded => entry
                                    .added
                                    .as_deref()
                                    .map(readable_date)
                                    .map(|date| trf!("home.recent-mix-added-on", date)),
                                Category::OnRepeat => {
                                    track.repeat_plays.filter(|&count| count > 0).map(|count| {
                                        let plays = play_count(u64::from(count));
                                        trf!("home.repeat-mix-row-count", plays)
                                    })
                                }
                                Category::ForgottenFavorites => track
                                    .last_played
                                    .as_deref()
                                    .map(readable_date)
                                    .map(|date| trf!("home.forgotten-mix-last-listened", date)),
                                Category::FavoriteArtists => track
                                    .favorite_artist
                                    .as_deref()
                                    .filter(|artist| !artist.trim().is_empty())
                                    .map(|artist| trf!("home.artists-mix-credit", artist)),
                                Category::WeeklyDiscoveries => {
                                    Some(tr!("home.weekly-mix-source").to_owned())
                                }
                            };
                            let artist =
                                if category == Category::FavoriteArtists && reason.is_some() {
                                    ""
                                } else {
                                    entry.artist.as_str()
                                };
                            preview_track(
                                labels.id(&format!("preview-track-{index}")),
                                entry.localized_title(),
                                artist,
                                reason,
                                layout
                                    .editorial
                                    .then(|| (entry.artwork.as_deref(), Seed::track(entry))),
                            )
                        }),
                )
        });
        Some(
            div()
                .id(labels.prefix)
                .accessibility_id(labels.prefix)
                .role(Role::Group)
                .aria_label(labels.title)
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
                                        .flex()
                                        .items_center()
                                        .gap(px(space::XS))
                                        .children(
                                            labels
                                                .icon
                                                .filter(|_| !layout.editorial)
                                                .map(|name| Icon::new(name).pixel_size(px(14.))),
                                        )
                                        .text_size(px(text::BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(labels.title),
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

fn preview_track(
    id: String,
    title: &str,
    artist: &str,
    reason: Option<String>,
    artwork: Option<(Option<&str>, Option<Seed>)>,
) -> Stateful<Div> {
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
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::ListItem)
        .aria_label(label)
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::SM))
        .children(artwork.map(|(url, seed)| fluid_cover(url, seed, 32., 5.)))
        .child(
            div()
                .flex_1()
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
                }),
        )
}
