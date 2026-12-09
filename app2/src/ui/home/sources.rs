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
        let show_refresh = visible.iter().any(|source| {
            let feed = self.home.feeds.get(source, active, home, refreshing);
            feed.refreshing && feed.snapshot().is_some()
        });
        let guest = matches!(home.session, crate::state::ActiveSession::Guest);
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
                            .when(show_refresh, |row| {
                                row.child(crate::ui::components::content_state::refresh_indicator(
                                    "home-heading-refreshing",
                                    crate::tr!("home.refreshing"),
                                    cx,
                                ))
                            })
                            .when(!guest && !self.home.space.is_local(), |row| {
                                row.child(self.home_mode_switch(home, mode, window, cx))
                            })
                            .child(self.home_actions(&header, cx)),
                    ),
            )
    }

    pub(in crate::ui) fn home_sidebar_space_switcher(
        &self,
        home: &HomeView,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let active = FeedSource::active(home);
        let sources = FeedSource::available(home);
        self.home_space_switch(home, &active, &sources, false, window, cx)
    }

    pub(in crate::ui) fn open_home_space_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((home, _)) = self.state.home_view() else {
            return;
        };
        let sources = FeedSource::available(home);
        let initial = match &self.home.space {
            HomeSpace::All => 0,
            HomeSpace::Local => 1,
            HomeSpace::Feed(selected) => {
                2 + sources
                    .iter()
                    .position(|source| source == selected)
                    .unwrap_or_default()
            }
        };
        self.home.space_select.open_from(initial, None, window, cx);
    }

    fn home_space_switch(
        &self,
        home: &HomeView,
        active: &FeedSource,
        sources: &[FeedSource],
        refreshing: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let entries = self.home_space_entries(home, active, sources, refreshing);
        let value = self.home_space_value(home, sources);
        let choices = entries
            .iter()
            .map(|(space, label, id, count)| {
                let checked = match (&self.home.space, space) {
                    (HomeSpace::All, HomeSpace::All) => true,
                    (HomeSpace::Local, HomeSpace::Local) => true,
                    (HomeSpace::Feed(selected), HomeSpace::Feed(candidate)) => {
                        selected == candidate
                    }
                    _ => false,
                };
                let label = if *count > 0 {
                    format!("{label} · {count}")
                } else {
                    label.clone()
                };
                SelectChoice::new(id.clone(), label, checked)
            })
            .collect::<Vec<_>>();
        let spaces = entries
            .into_iter()
            .map(|(space, _, _, _)| space)
            .collect::<Vec<_>>();
        let display = format!("{} · {value}", crate::tr!("space.label"));
        self.home
            .space_select
            .view(
                SelectLabel {
                    trigger: "home-space-select",
                    menu: "home-space-menu",
                    label: crate::tr!("space.label"),
                    value: value.into(),
                    display: Some(display.into()),
                    enabled: true,
                },
                choices,
                |view| &mut view.home.space_select,
                move |view, index, _, cx| {
                    view.select_home_space(spaces[index].clone(), cx);
                },
                self.glass_controls(cx),
                !self.reduced_motion && !self.fluid_high_contrast(cx),
                window,
                cx,
            )
            .into_any_element()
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

    fn home_space_entries(
        &self,
        home: &HomeView,
        active: &FeedSource,
        sources: &[FeedSource],
        refreshing: bool,
    ) -> Vec<(HomeSpace, String, String, usize)> {
        let mut entries = vec![
            (
                HomeSpace::All,
                crate::tr!("action.all").to_owned(),
                "home-space-all".to_owned(),
                sources
                    .iter()
                    .map(|source| self.home_source_count(source, active, home, refreshing))
                    .sum(),
            ),
            (
                HomeSpace::Local,
                crate::tr!("library.on-computer").to_owned(),
                "home-space-local".to_owned(),
                0,
            ),
        ];
        let mut totals: std::collections::BTreeMap<ProviderId, usize> =
            std::collections::BTreeMap::new();
        for source in sources {
            *totals.entry(source.provider).or_default() += 1;
        }
        for source in sources {
            let label = match source.profile.as_ref().and_then(|profile| {
                home.accounts
                    .iter()
                    .find(|account| {
                        account.provider == source.provider && &account.profile.id == profile
                    })
                    .map(|account| account.profile.name.as_str())
            }) {
                Some(name) => format!("{} · {name}", source.provider.display_name()),
                None => format!(
                    "{} · {}",
                    source.provider.display_name(),
                    crate::tr!("home.guest-feed")
                ),
            };
            let suffix = if source.profile.is_none() {
                "guest".to_owned()
            } else if totals.get(&source.provider).copied().unwrap_or_default() > 1 {
                format!(
                    "account-{}-{}",
                    source.provider.as_str(),
                    source.profile.as_deref().unwrap_or_default()
                )
            } else {
                format!("account-{}", source.provider.as_str())
            };
            entries.push((
                HomeSpace::Feed(source.clone()),
                label,
                format!("home-space-{suffix}"),
                self.home_source_count(source, active, home, refreshing),
            ));
        }
        entries
    }

    fn home_source_count(
        &self,
        source: &FeedSource,
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
    ) -> usize {
        self.home
            .feeds
            .get(source, active, home, refreshing)
            .snapshot()
            .map_or(0, |snapshot| snapshot.home.items.len())
    }

    fn home_space_value(&self, home: &HomeView, sources: &[FeedSource]) -> String {
        match &self.home.space {
            HomeSpace::All => crate::tr!("action.all").to_owned(),
            HomeSpace::Local => crate::tr!("library.on-computer").to_owned(),
            HomeSpace::Feed(selected) => sources
                .iter()
                .find(|source| *source == selected)
                .and_then(|source| {
                    source.profile.as_ref().and_then(|profile| {
                        home.accounts
                            .iter()
                            .find(|account| {
                                account.provider == source.provider
                                    && &account.profile.id == profile
                            })
                            .map(|account| {
                                format!(
                                    "{} · {}",
                                    source.provider.display_name(),
                                    account.profile.name
                                )
                            })
                    })
                })
                .or_else(|| {
                    selected
                        .profile
                        .as_ref()
                        .map(|_| selected.provider.display_name().to_owned())
                })
                .unwrap_or_else(|| {
                    format!(
                        "{} · {}",
                        selected.provider.display_name(),
                        crate::tr!("home.guest-feed")
                    )
                }),
        }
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
            !self
                .home
                .feeds
                .get(source, active, home, refreshing)
                .refreshing
        });
        div()
            .flex()
            .gap(px(space::XS))
            .when(!visible.is_empty(), |row| {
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
            })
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
        self.home.mix.clear();
        self.stop_workspace_scrolling();
        self.reset_scroll();
        self.publish_deferred_home_sources();
        self.sync_home_sources(cx);
        cx.notify();
    }

    pub(super) fn select_home_mode(&mut self, mode: HomeMode, cx: &mut Context<Self>) {
        self.home.modes.insert(self.home.space.clone(), mode);
        self.home.shelf_turns.clear();
        self.home.mix.clear();
        self.stop_workspace_scrolling();
        self.reset_scroll();
        self.publish_deferred_home_sources();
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
        if let Some((home, _)) = self.state.home_view() {
            let sources = FeedSource::available(home);
            let visible = self.home_visible_sources(&sources);
            for source in visible {
                self.refresh_home_source(source.clone(), cx);
            }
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
