use gpui::{AnyElement, Context, Div, IntoElement, Role, Stateful, Window, div, prelude::*, px};
use guise::{Icon, IconName};

use crate::{
    providers::ProviderId,
    state::HomeView,
    ui::{
        components::{
            Activate, button,
            glass_control::Material,
            overlay::{SelectChoice, SelectLabel},
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
    },
};

use super::{FeedSource, HomeMode, HomeSpace, MainView};

pub(super) struct HomeHeader<'a> {
    pub home: &'a HomeView,
    pub active: &'a FeedSource,
    pub visible: &'a [&'a FeedSource],
    pub mode: HomeMode,
    pub refreshing: bool,
    pub compact: bool,
}

impl MainView {
    pub(super) fn home_header(
        &self,
        header: HomeHeader<'_>,
        heading: impl IntoElement,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let HomeHeader {
            home,
            active,
            visible,
            mode,
            refreshing,
            ..
        } = header;
        let show_sources = mode != HomeMode::ForYou || self.home_personalization_enabled();
        let combined_overview = mode == HomeMode::Overview && visible.len() > 1;
        let mut refreshing_visible_state = false;
        let mut cached_issue = false;
        let mut visible_cards = false;
        let mut loading_source = false;
        for source in visible.iter().filter(|_| show_sources) {
            let feed = self.home.feeds.get(source, active, home, refreshing);
            if let Some(snapshot) = feed.snapshot() {
                refreshing_visible_state |= feed.refreshing;
                cached_issue |= feed.issue().is_some();
                visible_cards |= !snapshot.home.items.is_empty();
            } else {
                refreshing_visible_state |= feed.refreshing && feed.issue().is_some();
                loading_source |= feed.cold();
            }
        }
        let show_refresh =
            refreshing_visible_state || (combined_overview && visible_cards && loading_source);
        div()
            .id("home-space-header")
            .accessibility_id("home-space-header")
            .role(Role::Group)
            .aria_label(crate::tr!("space.label"))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::MD))
                    .child(div().flex_1().min_w_0().child(heading))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(space::XS))
                            .when(show_sources && !visible.is_empty(), |row| {
                                row.child(
                                    div().w(px(crate::ui::fluid_glass::tokens::size::XS))
                                        .flex_none().flex().justify_center().items_center()
                                        .when(show_refresh, |slot| {
                                            slot.child(crate::ui::components::content_state::refresh_indicator(
                                                "home-heading-refreshing",
                                                crate::tr!("home.refreshing"),
                                                cx,
                                            ))
                                        })
                                        .when(!show_refresh && cached_issue, |slot| {
                                            let label = crate::tr!("home.cached-short");
                                            slot.child(div().id("home-heading-cached").role(Role::Status)
                                                .aria_label(label).tooltip(guise::tooltip(label))
                                                .child(Icon::new(IconName::CircleAlert).pixel_size(px(15.))))
                                        }),
                                )
                            })
                            .when(self.home_mode_switch_visible(home), |row| {
                                row.child(self.home_mode_switch(home, mode, window, cx))
                            })
                            .child(self.home_actions(&header, cx)),
                    ),
            )
    }

    pub(in crate::ui) fn sidebar_home_source(
        &self,
    ) -> (Option<crate::music::library::Scope>, Option<ProviderId>) {
        use crate::music::library::Scope;
        match &self.home.space {
            HomeSpace::All => (None, None),
            HomeSpace::Local => (Some(Scope::Local), None),
            HomeSpace::Feed(source) => match &source.profile {
                Some(profile) => (
                    Some(Scope::Provider {
                        provider: source.provider,
                        profile: profile.clone(),
                    }),
                    None,
                ),
                None => (None, Some(source.provider)),
            },
        }
    }

    pub(in crate::ui) fn sidebar_guest_source(&self, home: &HomeView) -> Option<ProviderId> {
        FeedSource::available(home)
            .into_iter()
            .find(|source| source.profile.is_none())
            .map(|source| source.provider)
    }

    pub(in crate::ui) fn sidebar_source_notice(
        &self,
        home: &HomeView,
        provider: ProviderId,
        profile: Option<&str>,
    ) -> Option<&'static str> {
        let source = FeedSource {
            provider,
            profile: profile.map(str::to_owned),
        };
        let refreshing = matches!(
            self.state.screen(),
            crate::state::Screen::Pending(crate::state::Intent::Refresh)
        );
        let feed = self
            .home
            .feeds
            .get(&source, &FeedSource::active(home), home, refreshing);
        feed.issue().map(|_| feed.status())
    }

    pub(in crate::ui) fn set_sidebar_home_source(
        &mut self,
        scope: Option<&crate::music::library::Scope>,
        guest: Option<ProviderId>,
        cx: &mut Context<Self>,
    ) {
        use crate::music::library::Scope;
        let space = match scope {
            Some(Scope::Local) => HomeSpace::Local,
            Some(Scope::Provider { provider, profile }) => HomeSpace::Feed(FeedSource {
                provider: *provider,
                profile: Some(profile.clone()),
            }),
            None => guest.map_or(HomeSpace::All, |provider| {
                HomeSpace::Feed(FeedSource {
                    provider,
                    profile: None,
                })
            }),
        };
        if self.music_page() == crate::ui::workspace::Page::Home {
            self.select_home_space(space, cx);
        } else {
            self.home.space = space;
        }
    }

    fn home_mode_switch_visible(&self, home: &HomeView) -> bool {
        (!self.home.space.is_local()
            && (!matches!(home.session, crate::state::ActiveSession::Guest)
                || self.service_home_supported(home)))
            || self.for_you_supported()
    }

    fn home_mode_switch(
        &self,
        home: &HomeView,
        mode: HomeMode,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let service = self.service_home_supported(home);
        let for_you = self.for_you_supported();
        let choices = HomeMode::ALL
            .into_iter()
            .map(|candidate| {
                let (enabled, reason) = match candidate {
                    HomeMode::Overview => (true, ""),
                    HomeMode::Service => (service, crate::tr!("space.service-unavailable")),
                    HomeMode::ForYou => (for_you, crate::tr!("space.for-you-disabled")),
                };
                let mut choice = SelectChoice::new(
                    candidate.id(),
                    crate::localization::text(candidate.label_key()),
                    candidate == mode,
                );
                if !enabled {
                    choice.enabled = false;
                    choice.description = Some(reason.into());
                }
                choice
            })
            .collect::<Vec<_>>();
        let modes = HomeMode::ALL;
        let mode_label = crate::localization::text(mode.label_key());
        self.home
            .mode_select
            .view(
                SelectLabel {
                    trigger: "home-mode-select",
                    menu: "home-mode-menu",
                    label: crate::tr!("space.mode"),
                    value: mode_label.into(),
                    display: Some(mode_label.into()),
                    enabled: true,
                },
                choices,
                |view| &mut view.home.mode_select,
                move |view, index, _, cx| {
                    view.select_home_mode(modes[index], cx);
                },
                self.glass_controls(cx),
                !self.reduced_motion && !self.fluid_high_contrast(cx),
                window,
                cx,
            )
            .into_any_element()
    }

    fn home_actions(&self, header: &HomeHeader<'_>, cx: &Context<Self>) -> Div {
        let HomeHeader {
            home,
            active,
            visible,
            refreshing,
            compact,
            ..
        } = *header;
        let glass = self.glass_controls(cx);
        let can_refresh = visible.iter().any(|source| {
            self.home
                .feeds
                .get(source, active, home, refreshing)
                .can_refresh()
        });
        div()
            .flex()
            .gap(px(space::XS))
            .when(
                !visible.is_empty() && !self.for_you_sources_paused(),
                |row| {
                    row.child(
                        header_action(
                            "refresh",
                            crate::tr!("home.refresh"),
                            IconName::RefreshCw,
                            27,
                            compact,
                            can_refresh,
                            glass,
                        )
                        .when(can_refresh, |action| {
                            action.on_activate(
                                cx.listener(|view, _, _, cx| view.refresh_visible_home(cx)),
                            )
                        }),
                    )
                },
            )
            .child(
                header_action(
                    "home-add-account",
                    crate::tr!("navigation.connections"),
                    IconName::Link2,
                    28,
                    compact,
                    true,
                    glass,
                )
                .on_activate(cx.listener(|view, _, window, cx| {
                    view.show_connections_settings(window, cx);
                })),
            )
    }

    pub(super) fn select_home_space(&mut self, space: HomeSpace, cx: &mut Context<Self>) {
        if self.home.space == space {
            return;
        }
        self.home.space = space;
        self.home.shelf_turns.clear();
        self.home.resume = None;
        self.home.mix.clear();
        self.stop_workspace_scrolling();
        self.cancel_workspace_scroll_restore();
        self.reset_scroll();
        self.publish_deferred_home_sources();
        self.publish_deferred_home_daily_mix(cx);
        self.sync_home_sources(cx);
        cx.notify();
    }

    pub(super) fn select_home_mode_from_content(
        &mut self,
        mode: HomeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == HomeMode::ForYou && !self.for_you_supported() {
            return;
        }
        let switch_visible = self
            .state
            .home_view()
            .is_some_and(|(home, _)| self.home_mode_switch_visible(home));
        self.select_home_mode(mode, cx);
        if switch_visible {
            self.home.mode_select.reset();
            self.home.mode_select.focus_trigger(window, cx);
        }
    }

    fn select_home_mode(&mut self, mode: HomeMode, cx: &mut Context<Self>) {
        if self
            .state
            .home_view()
            .is_some_and(|(home, _)| self.home_mode(home) == mode)
        {
            return;
        }
        self.home.modes.insert(self.home.space.clone(), mode);
        self.home.shelf_turns.clear();
        self.home.resume = None;
        self.home.mix.clear();
        self.stop_workspace_scrolling();
        self.cancel_workspace_scroll_restore();
        self.reset_scroll();
        self.publish_deferred_home_sources();
        self.publish_deferred_home_daily_mix(cx);
        self.sync_home_sources(cx);
        cx.notify();
    }

    pub(super) fn filter_home(&mut self, provider: Option<ProviderId>, cx: &mut Context<Self>) {
        let space = provider.map_or(HomeSpace::All, |provider| {
            self.state
                .home_view()
                .and_then(|(home, _)| {
                    FeedSource::available(home)
                        .into_iter()
                        .find(|source| source.provider == provider)
                })
                .map_or(HomeSpace::All, HomeSpace::Feed)
        });
        self.select_home_space(space, cx);
    }

    fn refresh_visible_home(&mut self, cx: &mut Context<Self>) {
        let Some((home, refreshing)) = self.state.home_view() else {
            return;
        };
        let active = FeedSource::active(home);
        let sources = FeedSource::available(home);
        let ready: Vec<_> = self
            .home_visible_sources(&sources)
            .into_iter()
            .filter(|source| {
                self.home
                    .feeds
                    .get(source, &active, home, refreshing)
                    .can_refresh()
            })
            .cloned()
            .collect();
        for source in ready {
            self.refresh_home_source(source, cx);
        }
    }
}

fn header_action(
    id: &'static str,
    label: &'static str,
    icon: IconName,
    order: isize,
    compact: bool,
    enabled: bool,
    material: Material,
) -> Stateful<Div> {
    let variant = if compact {
        ControlVariant::GhostIcon
    } else {
        ControlVariant::TextAction
    };
    let control = button(id, label, order)
        .h(px(size::SM))
        .flex_none()
        .child(Icon::new(icon).pixel_size(px(16.)))
        .when(compact, |control| {
            control
                .w(px(size::SM))
                .justify_center()
                .tooltip(guise::tooltip(label))
        })
        .when(!compact, |control| {
            control
                .px(px(space::SM))
                .gap(px(space::XS))
                .text_size(px(text::METADATA))
                .child(label)
        })
        .when(!enabled, |control| {
            control
                .tab_stop(false)
                .cursor_default()
                .aria_description(crate::tr!("status.unavailable"))
                .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
        });
    variant.paint(
        control,
        material,
        ControlState {
            disabled: !enabled,
            ..ControlState::default()
        },
    )
}
