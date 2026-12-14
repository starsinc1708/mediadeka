use gpui::{AnyElement, Context, Div, IntoElement, Role, Stateful, Window, div, prelude::*, px};
use guise::{Icon, IconName};

use crate::{
    providers::ProviderId,
    state::HomeView,
    ui::{
        components::{
            Activate, button,
            overlay::{SelectChoice, SelectLabel},
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space},
    },
};

use super::{FeedSource, HomeMode, HomeSpace, MainView};

pub(super) struct HomeHeader<'a> {
    pub home: &'a HomeView,
    pub active: &'a FeedSource,
    pub visible: &'a [&'a FeedSource],
    pub mode: HomeMode,
    pub refreshing: bool,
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
        } = header;
        let show_sources = mode != HomeMode::ForYou || self.home_personalization_enabled();
        let combined_overview = mode == HomeMode::Overview && visible.len() > 1;
        let mut refreshing_visible_state = false;
        let mut visible_cards = false;
        let mut loading_source = false;
        for source in visible.iter().filter(|_| show_sources) {
            let feed = self.home.feeds.get(source, active, home, refreshing);
            if let Some(snapshot) = feed.snapshot() {
                refreshing_visible_state |= feed.refreshing;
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
            .aria_label(crate::tr!("navigation.home"))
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
                            .when(show_refresh, |row| {
                                row.child(crate::ui::components::content_state::refresh_indicator(
                                    "home-heading-refreshing",
                                    crate::tr!("home.refreshing"),
                                    cx,
                                ))
                            })
                            .when(self.home_mode_switch_visible(home), |row| {
                                row.child(self.home_mode_switch(home, mode, window, cx))
                            })
                            .children(self.home_refresh_action(&header, cx)),
                    ),
            )
            .children(self.home_switch_notice(home, cx))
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
        self.service_home_supported(home) || self.for_you_supported()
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
        let modes = HomeMode::ALL
            .into_iter()
            .filter(|candidate| match candidate {
                HomeMode::Overview => true,
                HomeMode::Service => service,
                HomeMode::ForYou => for_you,
            })
            .collect::<Vec<_>>();
        let choices = modes
            .iter()
            .map(|&candidate| {
                SelectChoice::new(
                    candidate.id(),
                    crate::localization::text(candidate.label_key()),
                    candidate == mode,
                )
            })
            .collect();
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

    fn home_refresh_action(
        &self,
        header: &HomeHeader<'_>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let HomeHeader {
            home,
            active,
            visible,
            refreshing,
            ..
        } = *header;
        let glass = self.glass_controls(cx);
        let can_refresh = !self.for_you_sources_paused()
            && visible.iter().any(|source| {
                self.home
                    .feeds
                    .get(source, active, home, refreshing)
                    .can_refresh()
            });
        can_refresh.then(|| {
            ControlVariant::GhostIcon
                .paint(
                    button("refresh", crate::tr!("home.refresh"), 27)
                        .size(px(size::SM))
                        .justify_center()
                        .tooltip(guise::tooltip(crate::tr!("home.refresh")))
                        .child(Icon::new(IconName::RefreshCw).pixel_size(px(16.))),
                    glass,
                    ControlState::default(),
                )
                .on_activate(cx.listener(|view, _, _, cx| view.refresh_visible_home(cx)))
        })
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
