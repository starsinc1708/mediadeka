//! The connections card at the bottom of the workspace sidebar.

use gpui::{Context, Div, div, prelude::*, px, rgb};
use guise::{Icon, IconName};

use crate::{
    providers::{ErrorKind, ProviderId},
    state::{ActiveSession, HomeContent, HomeView, Issue},
    ui::{
        MainView,
        assets::provider_mark,
        components::{Activate, button},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{self as fluid, size, space, text},
        labels::{connection_count, counted},
        theme::{playlist, secondary},
    },
};

const MARKS: usize = 3;

impl MainView {
    pub(super) fn accounts_card(
        &self,
        home: Option<&HomeView>,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let Some(home) = home else {
            return div();
        };
        let accounts = home.accounts.as_slice();
        let guest = home.session.scope().is_none();
        let full_text = if guest {
            crate::tr!("account.guest").to_owned()
        } else {
            connection_count(accounts.len())
        };
        let state = active_connection(home);
        let name = if let Some((provider, status, _)) = state {
            crate::trf!(
                "account.summary-with-service",
                full_text,
                provider = provider.display_name(),
                status
            )
        } else {
            crate::trf!("account.summary", full_text)
        };
        let text = if guest {
            full_text
        } else {
            counted(accounts.len(), "count.service")
        };
        let card = ControlVariant::TextAction
            .paint(
                button("home-accounts", name.clone(), 18)
                    .debug_selector(|| "home-accounts".into())
                    .h(px(size::SM))
                    .flex_none()
                    .gap(px(space::SM))
                    .px(px(if compact { 0. } else { space::MD }))
                    .rounded(px(playlist::RADIUS)),
                self.glass_controls(cx),
                ControlState::default(),
            )
            .when(compact || state.is_some(), |card| {
                card.tooltip(guise::tooltip(name))
            })
            .when(compact, |card| card.justify_center())
            .child(
                Icon::new(IconName::Plug)
                    .pixel_size(px(18.))
                    .color(secondary()),
            )
            .when(compact, |card| {
                card.relative().children(state.map(|(_, _, color)| {
                    status_dot(color)
                        .absolute()
                        .right(px(space::SM))
                        .bottom(px(space::XS))
                }))
            })
            .when(!compact, |card| {
                card.children(accounts.iter().take(MARKS).map(|account| {
                    div()
                        .relative()
                        .flex_none()
                        .child(provider_mark(account.provider, 16.))
                        .children(
                            state
                                .filter(|(provider, _, _)| *provider == account.provider)
                                .map(|(_, _, color)| {
                                    status_dot(color).absolute().right_0().bottom_0()
                                }),
                        )
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(text::CAPTION))
                        .text_color(secondary())
                        .child(text),
                )
            })
            .on_activate(
                cx.listener(|this, _, window, cx| this.show_connections_settings(window, cx)),
            );
        div().flex_none().child(card)
    }
}

fn active_connection(home: &HomeView) -> Option<(ProviderId, &'static str, u32)> {
    let ActiveSession::Account { provider, .. } = home.session else {
        return None;
    };
    let (status, color) = match &home.content {
        HomeContent::Independent => return None,
        HomeContent::Loading => (crate::tr!("account.syncing"), fluid::WARNING),
        HomeContent::Fresh(_) => (crate::tr!("account.connected"), fluid::SUCCESS),
        HomeContent::Partial { issue, .. }
        | HomeContent::Cached { issue, .. }
        | HomeContent::Empty(issue) => match issue {
            Issue::Provider(error) if error.needs_sign_in() => {
                (crate::tr!("account.sign-in-required"), fluid::ERROR)
            }
            Issue::Provider(error)
                if matches!(error.kind, ErrorKind::Network | ErrorKind::Unavailable) =>
            {
                (crate::tr!("status.unavailable"), fluid::WARNING)
            }
            _ => (crate::tr!("status.error"), fluid::ERROR),
        },
    };
    Some((provider, status, color))
}

fn status_dot(color: u32) -> Div {
    div().size(px(6.)).flex_none().rounded_full().bg(rgb(color))
}
