use gpui::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, KeyDownEvent, Role, SharedString,
    Window, div, hsla, prelude::*, px, rgb,
};
use guise::{Button, Icon, IconName, Size, theme};

use crate::{
    providers::ProviderId,
    soloist::{PairProgress, Readiness},
};

use super::{Kind, MainView, Work};
use crate::ui::{
    assets::provider_mark,
    components::{Activate, button, heading, overlay},
    design_system::{
        controls::{ControlState, ControlVariant},
        materials::Material,
    },
    fluid_glass::tokens::{space, text},
    settings::presentation,
    theme::{SETTINGS_ERROR_BACKGROUND, secondary},
};

const DASHBOARD: &str = "https://developer.spotify.com/dashboard/soloist";

impl MainView {
    pub(in crate::ui) fn soloist_settings(
        &self,
        interactive: bool,
        order: isize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let status = match (
            &self.soloist.readiness,
            self.soloist.active(),
            self.spotify_account(),
        ) {
            (_, Some(Kind::Check), _) => crate::tr!("soloist.checking-connection").to_owned(),
            (_, Some(Kind::Install), _) => crate::tr!("soloist.installing").to_owned(),
            (_, Some(Kind::Pair), _) => crate::tr!("soloist.pairing").to_owned(),
            (Some(Readiness::Ready { version }), _, Some(_)) => {
                crate::trf!("soloist.connected-version", version = version)
            }
            (Some(Readiness::Installed { version, .. } | Readiness::Ready { version }), _, _) => {
                crate::trf!("soloist.installed-version", version = version)
            }
            _ if self.soloist.issue.is_some() => crate::tr!("soloist.check-failed").to_owned(),
            _ => crate::tr!("soloist.install-and-pair").to_owned(),
        };
        let focus = self
            .soloist
            .settings_focus
            .clone()
            .tab_index(order)
            .tab_stop(interactive);
        let glass = self.glass_controls(cx);
        let palette = theme(cx);
        let control = ControlVariant::SecondaryButton
            .text_button(
                Button::new("settings-soloist", crate::tr!("soloist.configure")),
                glass,
            )
            .track_focus(&focus)
            .accessible_name(crate::tr!("soloist.configure-a11y"))
            .size(Size::Xs);
        let control = if interactive {
            control.on_click(cx.listener(|view, _, window, cx| view.open_soloist(None, window, cx)))
        } else {
            control.disabled(true)
        };
        presentation::control_row()
            .id("settings-soloist-row")
            .accessibility_id("settings-soloist-row")
            .role(Role::Group)
            .aria_label("Spotify Soloist")
            .py(px(space::XS))
            .child(
                div()
                    .flex_1()
                    .min_w(px(128.))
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
                            .child(
                                Icon::new(IconName::Headphones)
                                    .pixel_size(px(space::LG))
                                    .color(palette.dimmed().hsla()),
                            ),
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
                                    .child("Spotify Soloist"),
                            )
                            .child(
                                div()
                                    .id("settings-soloist-status")
                                    .accessibility_id("settings-soloist-status")
                                    .role(Role::Status)
                                    .aria_label(status.clone())
                                    .text_size(px(text::CAPTION))
                                    .line_height(px(text::CAPTION * 1.4))
                                    .text_color(palette.dimmed())
                                    .child(status),
                            ),
                    ),
            )
            .child(presentation::row_actions().child(control))
    }

    pub(in crate::ui) fn soloist_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let dialog = self.soloist.dialog.as_ref()?;
        let material = self.glass_controls(cx);
        let playback = dialog.opened_for.is_some();
        let active = self.soloist.active();
        let ready = matches!(self.soloist.readiness, Some(Readiness::Ready { .. }));
        let installed = matches!(self.soloist.readiness, Some(Readiness::Installed { .. }));
        let step = if ready || active == Some(Kind::Pair) {
            2
        } else if installed {
            1
        } else {
            0
        };
        let body_height = (window.viewport_size().height - px(158.)).max(px(145.));
        let close_label = if active.is_some_and(|kind| kind != Kind::Check) {
            crate::tr!("action.cancel")
        } else {
            crate::tr!("soloist.close")
        };
        let issue = self.soloist.issue.as_deref().or({
            if let Some(Readiness::Installed { detail, .. }) = &self.soloist.readiness {
                detail.as_deref()
            } else {
                None
            }
        });
        let dialog_title = "Spotify Soloist";
        let close = ControlVariant::GhostIcon
            .paint(
                button("soloist-close", crate::tr!("soloist.close-setup"), 708)
                    .track_focus(&self.soloist.close_focus)
                    .size(px(32.))
                    .justify_center()
                    .rounded(px(7.)),
                material,
                ControlState::default(),
            )
            .child(Icon::new(IconName::X).pixel_size(px(16.)))
            .on_activate(cx.listener(|view, _, window, cx| {
                view.close_soloist(window, cx);
            }));
        let body = div()
            .id("soloist-body")
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .max_h(body_height)
            .gap(px(10.))
            .px(px(2.))
            .py(px(3.))
            .child(progress(step, material))
            .when(playback && !ready, |body| {
                body.child(text(crate::tr!("soloist.for-playback")))
            })
            .children(issue.map(alert))
            .child(self.soloist_step(material));
        let footer = div()
            .mt(px(12.))
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .child(dialog_action(
                "soloist-cancel",
                close_label,
                715,
                false,
                material,
                cx.listener(|view, _, window, cx| {
                    view.close_soloist(window, cx);
                }),
            ))
            .child(div().flex_1())
            .children(self.soloist_next(playback, material, cx));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.72))
                .occlude()
                .child(
                    overlay::menu_surface(
                        div()
                            .id("soloist-dialog")
                            .accessibility_id("soloist-dialog")
                            .role(Role::Dialog)
                            .aria_label(crate::tr!("soloist.setup"))
                            .track_focus(&self.soloist.focus)
                            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                                if event.keystroke.key == "escape" {
                                    view.close_soloist(window, cx);
                                    cx.stop_propagation();
                                } else if event.keystroke.key == "enter"
                                    && view.soloist.focus.is_focused(window)
                                {
                                    view.submit_soloist(window, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .w(px(548.))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .occlude()
                            .px(px(19.))
                            .py(px(14.))
                            .rounded(px(13.))
                            .border_1(),
                        material,
                    )
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .mb(px(10.))
                            .child(provider_mark(ProviderId::Spotify, 25.))
                            .child(div().flex_1().min_w_0().child(heading(dialog_title, 23.)))
                            .child(close),
                    )
                    .child(body)
                    .child(footer),
                ),
        )
    }

    fn soloist_step(&self, material: Material) -> Div {
        let mut content = div().flex().flex_col().gap(px(8.));
        match self.soloist.active() {
            Some(Kind::Check) => {
                return content.child(status(crate::tr!("soloist.check-installation")));
            }
            Some(Kind::Install) => {
                return content.child(status(crate::tr!("soloist.downloading")));
            }
            Some(Kind::Pair) => {
                let state = self
                    .soloist
                    .operation
                    .as_ref()
                    .and_then(|operation| operation.progress.as_ref());
                let description = match state {
                    Some(PairProgress::Waiting { .. }) => crate::tr!("soloist.waiting-device"),
                    Some(PairProgress::Verifying) => crate::tr!("soloist.verify-account"),
                    Some(PairProgress::Starting) | None => crate::tr!("soloist.starting-pair"),
                };
                content = content.child(status(description)).child(pair_steps());
                if let Some(PairProgress::Waiting { port }) = state {
                    content = content.child(text(crate::trf!("soloist.port-help", port = port)));
                }
                return content;
            }
            None => {}
        }
        match &self.soloist.readiness {
            Some(Readiness::Ready { version }) => content
                .child(status(crate::tr!("soloist.connected")))
                .child(text(crate::trf!(
                    "soloist.version-startup",
                    version = version
                ))),
            Some(Readiness::Installed { .. }) if self.spotify_account().is_some() => content
                .child(text(crate::tr!("soloist.key-help")))
                .child(div().flex().child(dialog_action(
                    "soloist-dashboard",
                    crate::tr!("soloist.spotify-dashboard"),
                    709,
                    false,
                    material,
                    |_, _, cx| {
                        cx.open_url(DASHBOARD);
                    },
                )))
                .child(self.soloist.key.clone()),
            Some(Readiness::Installed { .. }) => {
                content.child(text(crate::tr!("soloist.sign-in-help")))
            }
            _ => content.child(text(crate::tr!("soloist.install-help"))),
        }
    }

    fn soloist_next(&self, playback: bool, material: Material, cx: &Context<Self>) -> Option<Div> {
        if self.soloist.active().is_some() {
            return None;
        }
        let (id, label) = match self.soloist.readiness {
            Some(Readiness::Installed { .. }) if self.spotify_account().is_some() => {
                ("soloist-pair", crate::tr!("soloist.begin-pairing"))
            }
            Some(Readiness::Installed { .. }) => (
                "soloist-spotify-signin",
                crate::tr!("soloist.spotify-sign-in"),
            ),
            Some(Readiness::Ready { .. }) if playback => {
                ("soloist-retry-play", crate::tr!("soloist.retry-playback"))
            }
            Some(Readiness::Ready { .. }) => ("soloist-done", crate::tr!("soloist.done")),
            _ => ("soloist-install", crate::tr!("soloist.install")),
        };
        let retry = matches!(
            self.soloist.readiness,
            Some(Readiness::Installed {
                detail: Some(_),
                ..
            })
        ) || self.soloist.issue.is_some() && self.soloist.readiness.is_some();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .when(retry, |row| {
                    row.child(dialog_action(
                        "soloist-recheck",
                        crate::tr!("soloist.check"),
                        714,
                        false,
                        material,
                        cx.listener(|view, _, _, cx| {
                            view.run_soloist(
                                Work::Check {
                                    account: view.spotify_account(),
                                },
                                cx,
                            );
                        }),
                    ))
                })
                .child(dialog_action(
                    id,
                    label,
                    716,
                    true,
                    material,
                    cx.listener(|view, _, window, cx| view.submit_soloist(window, cx)),
                )),
        )
    }
}

fn dialog_action(
    id: &'static str,
    label: &'static str,
    order: isize,
    primary: bool,
    material: Material,
    activate: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> AnyElement {
    let variant = if primary {
        ControlVariant::DialogAction
    } else {
        ControlVariant::TextAction
    };
    variant
        .paint(
            button(id, label, order)
                .h(px(34.))
                .px(px(11.))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(label),
            material,
            ControlState::default(),
        )
        .on_activate(activate)
        .into_any_element()
}

fn progress(step: usize, material: Material) -> Div {
    div().flex().gap(px(6.)).children(
        [
            crate::tr!("soloist.step-install"),
            crate::tr!("soloist.step-key"),
            crate::tr!("soloist.step-pairing"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let current = index == step;
            let ink = ControlVariant::Tab
                .resolve(
                    material,
                    ControlState {
                        active: current,
                        ..ControlState::default()
                    },
                )
                .fg;
            div()
                .flex_1()
                .min_w_0()
                .rounded(px(6.))
                .px(px(8.))
                .py(px(5.))
                .text_size(px(12.))
                .text_center()
                .when(current, |step| step.font_weight(FontWeight::SEMIBOLD))
                .text_color(ink)
                .child(title)
        }),
    )
}

fn pair_steps() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(text(crate::tr!("soloist.step-open-spotify")))
        .child(text(crate::tr!("soloist.step-open-devices")))
        .child(text(crate::tr!("soloist.step-select-device")))
}

fn text(message: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(secondary())
        .child(message.into())
}

fn status(message: &'static str) -> impl IntoElement {
    text(message)
        .id("soloist-progress")
        .accessibility_id("soloist-progress")
        .role(Role::Status)
        .aria_label(message)
}

fn alert(message: &str) -> impl IntoElement {
    text(message.to_owned())
        .id("soloist-error")
        .accessibility_id("soloist-error")
        .role(Role::Alert)
        .aria_label(message.to_owned())
        .px(px(8.))
        .py(px(6.))
        .rounded(px(7.))
        .bg(rgb(SETTINGS_ERROR_BACKGROUND))
}
