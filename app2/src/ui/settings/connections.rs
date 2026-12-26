use gpui::{AnyElement, Context, Div, FontWeight, IntoElement, Pixels, Role, div, prelude::*, px};
use guise::{Button, Size, Variant, theme};

use crate::{
    providers::{ErrorKind, Profile, ProviderId},
    state::{ActiveSession, HomeContent, HomeView, Intent, Issue, Screen},
    ui::{
        MainView,
        assets::{provider_index, provider_mark},
        components::focus_reveal::RevealFocusedItem,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
    },
};

use super::presentation::{self, Tone};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Health {
    Disconnected,
    Connected,
    Saved,
    Loading,
    SigningOut,
    Authorize,
    Offline,
    Unavailable,
    Limited,
    Problem,
}

impl Health {
    fn for_issue(issue: &Issue) -> Self {
        match issue {
            Issue::Provider(error) if error.needs_sign_in() => Self::Authorize,
            Issue::Provider(error) => match error.kind {
                ErrorKind::Network => Self::Offline,
                ErrorKind::Unavailable => Self::Unavailable,
                ErrorKind::RateLimited { .. } => Self::Limited,
                _ => Self::Problem,
            },
            Issue::Storage(_) => Self::Problem,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Disconnected => crate::tr!("settings.disconnected"),
            Self::Connected => crate::tr!("account.connected"),
            Self::Saved => crate::tr!("settings.connections.saved-account"),
            Self::Loading => crate::tr!("account.syncing"),
            Self::SigningOut => crate::tr!("settings.connections.signing-out"),
            Self::Authorize => crate::tr!("account.sign-in-required"),
            Self::Offline => crate::tr!("home.source-offline"),
            Self::Unavailable => crate::tr!("settings.connections.temporarily-unavailable"),
            Self::Limited => crate::tr!("settings.connections.rate-limited"),
            Self::Problem => crate::tr!("home.source-refresh-failed"),
        }
    }

    fn tone(self) -> Tone {
        match self {
            Self::Disconnected | Self::Saved => Tone::Neutral,
            Self::Connected => Tone::Good,
            Self::Authorize | Self::Problem => Tone::Error,
            _ => Tone::Caution,
        }
    }

    fn can_retry(self) -> bool {
        matches!(self, Self::Offline | Self::Unavailable | Self::Problem)
    }
}

fn primary(home: &HomeView, provider: ProviderId, profile: &Profile) -> bool {
    matches!(&home.session, ActiveSession::Account { provider: current, profile: active, .. }
        if *current == provider && active.id == profile.id)
}

fn health(
    home: &HomeView,
    provider: ProviderId,
    profile: Option<&Profile>,
    screen: &Screen,
) -> Health {
    if matches!(screen, Screen::Pending(Intent::Disconnect(current)) if *current == provider) {
        return Health::SigningOut;
    }
    let Some(profile) = profile else {
        return Health::Disconnected;
    };
    if !primary(home, provider, profile) {
        return Health::Saved;
    }
    if matches!(
        screen,
        Screen::Pending(Intent::Refresh | Intent::Startup | Intent::SwitchAccount)
    ) {
        return Health::Loading;
    }
    match &home.content {
        HomeContent::Independent => Health::Saved,
        HomeContent::Loading => Health::Loading,
        HomeContent::Fresh(_) => Health::Connected,
        HomeContent::Partial { issue, .. }
        | HomeContent::Cached { issue, .. }
        | HomeContent::Empty(issue) => Health::for_issue(issue),
    }
}

impl MainView {
    pub(super) fn connection_services(
        &self,
        home: &HomeView,
        interactive: bool,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(presentation::intro(
                crate::tr!("settings.connections.music-sources"),
                crate::tr!("settings.connections.music-sources-description"),
                cx,
            ))
            .when_some(home.switch_issue.as_deref(), |body, issue| {
                let message = match Health::for_issue(issue) {
                    Health::Problem => crate::tr!("settings.connections.change-failed"),
                    status => status.label(),
                };
                body.child(presentation::state(
                    "settings-connection-error",
                    message,
                    Tone::Error,
                    cx,
                ))
            })
            .child(
                presentation::stack()
                    .gap(px(if compact { space::XS } else { space::SM }))
                    .children(ProviderId::ALL.into_iter().enumerate().flat_map(
                        |(index, provider)| {
                            let order = 31 + 8 * index as isize;
                            let row = self.reveal_connection_focus(
                                provider.as_str(),
                                self.connection_row(
                                    home,
                                    provider,
                                    interactive,
                                    compact,
                                    order,
                                    cx,
                                ),
                            );
                            let soloist = (provider == ProviderId::Spotify).then(|| {
                                self.reveal_connection_focus(
                                    "soloist",
                                    self.soloist_settings(interactive, order + 5, cx),
                                )
                            });
                            [Some(row), soloist].into_iter().flatten()
                        },
                    )),
            )
    }

    fn reveal_connection_focus(&self, id: &'static str, row: impl IntoElement) -> AnyElement {
        RevealFocusedItem {
            id: (gpui::ElementId::from("settings-reveal-focus"), id).into(),
            item: row.into_any_element(),
            scroll: self.scroll.clone(),
            top_clearance: Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .into_any_element()
    }

    fn connection_row(
        &self,
        home: &HomeView,
        provider: ProviderId,
        interactive: bool,
        compact: bool,
        order: isize,
        cx: &Context<Self>,
    ) -> Div {
        let profiles: Vec<_> = home
            .accounts
            .iter()
            .filter(|account| account.provider == provider)
            .map(|account| &account.profile)
            .collect();
        let profile = profiles
            .iter()
            .copied()
            .find(|p| primary(home, provider, p))
            .or_else(|| profiles.first().copied());
        let connected = profile.is_some();
        let is_primary = profile.is_some_and(|p| primary(home, provider, p));
        let health = health(home, provider, profile, self.state.screen());
        let saved_content = is_primary
            && health.can_retry()
            && matches!(
                &home.content,
                HomeContent::Cached { .. } | HomeContent::Partial { .. }
            );
        let palette = theme(cx);
        let glass = self.glass_controls(cx);
        let name = provider.display_name();
        let sign_in = !connected || health == Health::Authorize;
        let unavailable = sign_in && !crate::providers::sign_in_available(provider);
        let action_id = if sign_in { "sign-in" } else { "sign-out" };
        let label = if health == Health::Authorize {
            crate::tr!("settings.connections.sign-in-again")
        } else if connected {
            crate::tr!("settings.sign-out")
        } else {
            crate::tr!("settings.sign-in")
        };
        let control = if sign_in {
            ControlVariant::SecondaryButton
        } else {
            ControlVariant::TextAction
        };
        let action = control
            .text_button(
                Button::new(format!("settings-{action_id}-{}", provider.as_str()), label)
                    .variant(Variant::Default),
                glass,
            )
            .accessible_name(format!("{label} · {name}"))
            .size(Size::Xs)
            .disabled(!interactive || unavailable);
        let action = if interactive && !unavailable {
            let focus = self.provider_focus[provider_index(provider)]
                .clone()
                .tab_index(order + 2);
            action
                .track_focus(&focus)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if sign_in {
                        view.open_settings_connection(provider, window, cx);
                    } else {
                        view.run(Intent::Disconnect(provider), cx);
                    }
                }))
        } else {
            action
        };
        let detail = profile.map(|p| {
            if is_primary {
                crate::trf!("settings.primary-detail", name = p.name)
            } else {
                p.name.clone()
            }
        });
        let info = div()
            .flex_1()
            .min_w(px(if compact { 128. } else { 190. }))
            .flex()
            .items_start()
            .gap(px(space::SM))
            .child(
                div()
                    .size(px(space::XL))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(provider_mark(provider, if compact { 20. } else { 24. })),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(text::CARD_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .when_some(detail, |col, label| {
                        col.child(
                            div()
                                .text_size(px(text::CAPTION))
                                .text_color(palette.text())
                                .child(label),
                        )
                    })
                    .child(presentation::state(
                        format!("settings-provider-state-{}", provider.as_str()),
                        if unavailable {
                            crate::tr!("provider.service-unconfigured")
                        } else {
                            health.label()
                        },
                        if unavailable {
                            Tone::Caution
                        } else {
                            health.tone()
                        },
                        cx,
                    ))
                    .when(saved_content, |info| {
                        info.child(presentation::note(
                            crate::tr!("settings.connections.saved-content"),
                            cx,
                        ))
                    }),
            );
        let actions = presentation::row_actions()
            .when_some(profile.filter(|_| !is_primary), |actions, profile| {
                let profile_id = profile.id.clone();
                actions.child(
                    ControlVariant::TextAction
                        .text_button(
                            Button::new(
                                format!("settings-primary-{}", provider.as_str()),
                                crate::tr!("settings.make-primary"),
                            )
                            .variant(Variant::Subtle),
                            glass,
                        )
                        .size(Size::Xs)
                        .tab_order(order)
                        .disabled(!interactive)
                        .accessible_name(crate::trf!("settings.make-primary-provider", name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.run_account(provider, profile_id.clone(), cx)
                        })),
                )
            })
            .when(is_primary && health.can_retry(), |actions| {
                actions.child(
                    ControlVariant::SecondaryButton
                        .text_button(
                            Button::new(
                                format!("settings-provider-retry-{}", provider.as_str()),
                                crate::tr!("settings.connections.retry-load"),
                            )
                            .variant(Variant::Default),
                            glass,
                        )
                        .size(Size::Xs)
                        .tab_order(order + 1)
                        .disabled(!interactive)
                        .accessible_name(format!(
                            "{} · {name}",
                            crate::tr!("settings.connections.retry-load")
                        ))
                        .on_click(cx.listener(|view, _, _, cx| view.run(Intent::Refresh, cx))),
                )
            })
            .child(action)
            .when(connected && sign_in, |actions| {
                actions.child(
                    ControlVariant::TextAction
                        .text_button(
                            Button::new(
                                format!("settings-sign-out-{}", provider.as_str()),
                                crate::tr!("settings.sign-out"),
                            )
                            .variant(Variant::Subtle),
                            glass,
                        )
                        .size(Size::Xs)
                        .tab_order(order + 3)
                        .disabled(!interactive)
                        .accessible_name(format!("{} · {name}", crate::tr!("settings.sign-out")))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.run(Intent::Disconnect(provider), cx)
                        })),
                )
            });
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(
                presentation::control_row()
                    .id(("settings-provider", provider_index(provider)))
                    .accessibility_id(format!("settings-provider-{}", provider.as_str()))
                    .role(Role::Group)
                    .aria_label(name)
                    .py(px(space::XS))
                    .child(info)
                    .child(actions),
            )
            .children(
                profiles
                    .into_iter()
                    .filter(|other| profile.is_some_and(|p| p.id != other.id))
                    .enumerate()
                    .map(|(index, profile)| {
                        let profile_name = profile.name.clone();
                        let profile_id = profile.id.clone();
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .justify_between()
                            .gap(px(space::SM))
                            .pl(px(32.))
                            .pb(px(space::XS))
                            .child(
                                div()
                                    .text_size(px(text::CAPTION))
                                    .child(profile_name.clone()),
                            )
                            .child(
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(
                                            format!(
                                                "settings-profile-{}-{index}",
                                                provider.as_str()
                                            ),
                                            crate::tr!("settings.make-primary"),
                                        )
                                        .variant(Variant::Subtle),
                                        glass,
                                    )
                                    .size(Size::Xs)
                                    .tab_order(order + 4)
                                    .disabled(!interactive)
                                    .accessible_name(crate::trf!(
                                        "settings.make-primary-provider",
                                        name = profile_name
                                    ))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.run_account(provider, profile_id.clone(), cx)
                                    })),
                            )
                    }),
            )
    }
}
