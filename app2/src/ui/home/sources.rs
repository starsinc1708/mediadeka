//! The platform filters above the home feed.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Role, SharedString, Stateful, div,
    prelude::*, px, rgb,
};
use guise::{Button, Size, Variant};

use crate::{
    providers::ProviderId,
    state::{ActiveSession, HomeView},
    ui::{
        assets::provider_mark,
        components::{Activate, button, paint_section_tab, section_tab},
        design_system::{
            controls::{ControlState, ControlVariant},
            icons::{Glyph, animated_glyph},
        },
        fluid_glass::tokens::{SECONDARY, contrast, size, space, text},
    },
};

use super::{FeedSource, MainView, Page};

impl MainView {
    pub(super) fn source_row(
        &self,
        home: &HomeView,
        active: &FeedSource,
        sources: &[FeedSource],
        refreshing: bool,
        heading: Stateful<Div>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let open = self.home.sources_open;
        let scope = self
            .home
            .filter
            .map_or(crate::tr!("home.source-all"), ProviderId::display_name);
        let material = self.glass_controls(cx);
        let show_refresh = sources.iter().any(|source| {
            self.home
                .filter
                .is_none_or(|provider| source.provider == provider)
                && {
                    let feed = self.home.feeds.get(source, active, home, refreshing);
                    feed.refreshing && feed.snapshot().is_some()
                }
        });
        const TOGGLE: &str = "home-source-toggle";
        let toggle = button(
            TOGGLE,
            crate::trf!("home.platform-scope", scope = scope),
            20,
        )
        .self_start();
        let detail = rgb(if material.contrast() {
            contrast::SECONDARY
        } else {
            SECONDARY
        });
        let toggle = ControlVariant::SelectTrigger
            .paint(
                toggle,
                material,
                ControlState {
                    expanded: open,
                    ..ControlState::default()
                },
            )
            .h(px(size::SM))
            .px(px(space::SM))
            .gap(px(space::SM))
            .text_size(px(text::METADATA))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("home.platforms")),
            )
            .child(div().text_color(detail).child(scope))
            .child(animated_glyph(
                TOGGLE,
                Glyph::ChevronDown,
                open,
                14.,
                None,
                cx,
            ));
        let toggle = toggle.on_toggle(
            open,
            cx.listener(|view, _, _, cx| {
                view.home.sources_open = !view.home.sources_open;
                cx.notify();
            }),
        );
        div()
            .id("home-sources")
            .accessibility_id("home-sources")
            .role(Role::Group)
            .aria_label(crate::tr!("home.platforms"))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(heading)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(show_refresh, |row| {
                                row.child(crate::ui::components::content_state::refresh_indicator(
                                    "home-refreshing",
                                    crate::tr!("home.refreshing"),
                                    cx,
                                ))
                            })
                            .child(toggle.flex_none()),
                    ),
            )
            .when(open, |group| {
                group.child(self.source_options(home, active, sources, refreshing, cx))
            })
    }

    fn source_options(
        &self,
        home: &HomeView,
        active: &FeedSource,
        sources: &[FeedSource],
        refreshing: bool,
        cx: &Context<Self>,
    ) -> Div {
        let available = ProviderId::ALL
            .into_iter()
            .filter_map(|provider| sources.iter().find(|source| source.provider == provider));
        let first_connect = 22 + available.clone().count() as isize;
        let can_refresh = sources.iter().any(|source| {
            self.home
                .filter
                .is_none_or(|provider| source.provider == provider)
                && !self
                    .home
                    .feeds
                    .get(source, active, home, refreshing)
                    .refreshing
        });
        let glass = self.glass_controls(cx);
        let all_selected = self.home.filter.is_none();
        let all = section_tab(
            "home-source-all",
            crate::tr!("home.source-all"),
            all_selected,
            21,
            glass,
        )
        .text_size(px(text::METADATA))
        .on_activate(cx.listener(|view, _, _, cx| view.filter_home(None, cx)))
        .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .id("home-source-filters")
                    .accessibility_id("home-source-filters")
                    .role(Role::TabList)
                    .aria_label(crate::tr!("home.source-filter"))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(all)
                    .children(available.enumerate().map(|(index, source)| {
                        self.source_chip(home, active, source, refreshing, 22 + index as isize, cx)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(
                        ProviderId::ALL
                            .into_iter()
                            .filter(|provider| {
                                !sources.iter().any(|source| source.provider == *provider)
                            })
                            .enumerate()
                            .map(|(index, provider)| {
                                let id = SharedString::from(format!(
                                    "home-connect-{}",
                                    provider.as_str()
                                ));
                                let label = crate::trf!(
                                    "home.provider-sign-in",
                                    provider = provider.display_name()
                                );
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(id, label)
                                            .variant(Variant::Subtle)
                                            .left_section(
                                                provider_mark(provider, 16.).into_any_element(),
                                            )
                                            .size(Size::Xs)
                                            .tab_order(first_connect + index as isize),
                                        glass,
                                    )
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.open_provider_recovery(provider, window, cx);
                                    }))
                            }),
                    )
                    .child(
                        ControlVariant::TextAction
                            .text_button(
                                Button::new("refresh", crate::tr!("home.refresh"))
                                    .variant(Variant::Subtle)
                                    .size(Size::Xs)
                                    .tab_order(27)
                                    .disabled(!can_refresh),
                                glass,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.refresh_visible_home(cx))),
                    )
                    .child(
                        ControlVariant::TextAction
                            .text_button(
                                Button::new(
                                    "home-add-account",
                                    crate::tr!("navigation.connections"),
                                )
                                .variant(Variant::Subtle)
                                .size(Size::Xs)
                                .tab_order(28),
                                glass,
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.show_music_page(Page::Settings, window, cx);
                            })),
                    ),
            )
    }

    fn source_chip(
        &self,
        home: &HomeView,
        active: &FeedSource,
        source: &FeedSource,
        refreshing: bool,
        order: isize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let provider = source.provider;
        let status = if source.profile.is_none() {
            crate::tr!("home.guest-feed")
        } else if source == active
            && matches!(&home.session, ActiveSession::Account { capabilities, .. } if !capabilities.home)
        {
            crate::tr!("home.feed-unavailable")
        } else {
            self.home
                .feeds
                .get(source, active, home, refreshing)
                .status()
        };
        let profile_name = source.profile.as_ref().and_then(|profile| {
            home.accounts
                .iter()
                .find(|account| account.provider == provider && &account.profile.id == profile)
                .map(|account| account.profile.name.as_str())
        });
        let id = if source.profile.is_some() {
            format!("home-source-account-{}", provider.as_str())
        } else {
            "home-source-guest".to_owned()
        };
        let selected = self.home.filter == Some(provider);
        let label = format!("{} · {status}", provider.display_name());
        let name = profile_name.map_or(label.clone(), |name| format!("{label} · {name}"));
        paint_section_tab(
            button(id, name, order)
                .role(Role::Tab)
                .aria_selected(selected)
                .h(px(size::SM))
                .gap(px(space::XS))
                .px(px(space::SM))
                .text_size(px(text::METADATA)),
            self.glass_controls(cx),
            selected,
        )
        .child(provider_mark(provider, 16.))
        .child(label)
        .on_activate(cx.listener(move |view, _, _, cx| view.toggle_home_filter(provider, cx)))
        .into_any_element()
    }

    pub(super) fn toggle_home_filter(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        self.filter_home((self.home.filter != Some(provider)).then_some(provider), cx);
    }

    pub(super) fn filter_home(&mut self, provider: Option<ProviderId>, cx: &mut Context<Self>) {
        if self.home.filter != provider {
            self.home.filter = provider;
            self.home.shelf_turns.clear();
            self.home.mix.clear();
            self.stop_workspace_scrolling();
            self.reset_scroll();
            cx.notify();
        }
    }

    fn refresh_visible_home(&mut self, cx: &mut Context<Self>) {
        if let Some((home, _)) = self.state.home_view() {
            for source in FeedSource::available(home) {
                if self
                    .home
                    .filter
                    .is_none_or(|provider| source.provider == provider)
                {
                    self.refresh_home_source(source, cx);
                }
            }
        }
    }
}
