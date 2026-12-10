use gpui::{
    AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, Role, Stateful, Toggled, Window, div,
    prelude::*, px,
};
use guise::{Button, Size, Switch, TextInput, Variant};

use crate::{
    integrations::{AccountStatus, Preferences, Service},
    ui::{
        MainView,
        components::{
            Activate, button,
            glass_control::{Material, Tone},
        },
        design_system::controls::{ControlDensity, ControlVariant},
        fluid_glass::tokens::{radius, space, text},
        music::status,
    },
};

use super::presentation::{self, Tone as StateTone};

pub(in crate::ui) struct IntegrationControls {
    discord_id: Entity<TextInput>,
    lastfm_key: Entity<TextInput>,
    lastfm_secret: Entity<TextInput>,
    listenbrainz_token: Entity<TextInput>,
    connect_focus: [FocusHandle; Service::ALL.len()],
    prompt: Option<Service>,
}

type PreferenceToggle = fn(&mut Preferences) -> &mut bool;
const LINK_TAB_ORDERS: [isize; Service::ALL.len()] = [750, 760];

fn lastfm_scrobble(preferences: &mut Preferences) -> &mut bool {
    &mut preferences.consent_slot(Service::LastFm).scrobble
}

fn lastfm_now_playing(preferences: &mut Preferences) -> &mut bool {
    &mut preferences.consent_slot(Service::LastFm).now_playing
}

fn listenbrainz_scrobble(preferences: &mut Preferences) -> &mut bool {
    &mut preferences.consent_slot(Service::ListenBrainz).scrobble
}

fn listenbrainz_now_playing(preferences: &mut Preferences) -> &mut bool {
    &mut preferences.consent_slot(Service::ListenBrainz).now_playing
}
const LISTENBRAINZ_SETTINGS: &str = "https://listenbrainz.org/settings/";

impl IntegrationControls {
    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.discord_id.update(cx, |field, cx| {
            field.set_placeholder(crate::tr!("settings.integration.discord-id"), cx);
        });
        for (field, label) in [
            (
                &self.lastfm_key,
                crate::tr!("settings.integration.lastfm-key"),
            ),
            (
                &self.lastfm_secret,
                crate::tr!("settings.integration.lastfm-secret"),
            ),
            (
                &self.listenbrainz_token,
                crate::tr!("settings.integration.listenbrainz-token"),
            ),
        ] {
            field.update(cx, |field, cx| field.set_label(label, cx));
        }
    }

    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        let lastfm = LINK_TAB_ORDERS[Service::LastFm as usize];
        let listenbrainz = LINK_TAB_ORDERS[Service::ListenBrainz as usize];
        Self {
            discord_id: cx.new(|cx| {
                TextInput::new(cx)
                    .id("settings-discord-application-id")
                    .placeholder(crate::tr!("settings.integration.discord-id"))
                    .size(Size::Sm)
                    .max_length(20)
                    .tab_order(731)
            }),
            lastfm_key: secret_field(
                "settings-lastfm-key",
                crate::tr!("settings.integration.lastfm-key"),
                lastfm,
                cx,
            ),
            lastfm_secret: secret_field(
                "settings-lastfm-secret",
                crate::tr!("settings.integration.lastfm-secret"),
                lastfm + 1,
                cx,
            ),
            listenbrainz_token: secret_field(
                "settings-listenbrainz-token",
                crate::tr!("settings.integration.listenbrainz-token"),
                listenbrainz,
                cx,
            ),
            connect_focus: LINK_TAB_ORDERS
                .map(|order| cx.focus_handle().tab_index(order + 2).tab_stop(true)),
            prompt: None,
        }
    }
}

fn secret_field(
    id: &'static str,
    name: &'static str,
    order: isize,
    cx: &mut Context<MainView>,
) -> Entity<TextInput> {
    cx.new(|cx| {
        TextInput::new(cx)
            .id(id)
            .accessible_name(name)
            .label(name)
            .size(Size::Sm)
            .password(true)
            .max_length(2_000)
            .tab_order(order)
    })
}

impl MainView {
    pub(super) fn listening_integration_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let integrations = self.integrations.read(cx);
        let preferences = integrations.preferences();
        let can_change_preferences = interactive && !integrations.preferences_busy();
        presentation::stack()
            .gap(px(space::MD))
            .child(presentation::intro(
                crate::tr!("settings.integration.activity"),
                crate::tr!("settings.integration.activity-description"),
                cx,
            ))
            .child(self.discord_settings(
                preferences,
                can_change_preferences,
                integrations.preferences_validation_error(),
                cx,
            ))
            .child(self.scrobbler_settings(Service::LastFm, interactive, cx))
            .child(self.scrobbler_settings(Service::ListenBrainz, interactive, cx))
            .when_some(
                integrations.preferences_storage_error(),
                |section, _| {
                    section.child(presentation::state(
                        "settings-integrations-error",
                        crate::tr!("settings.integration.preferences-failed"),
                        StateTone::Error,
                        cx,
                    ))
                },
            )
    }

    fn discord_settings(
        &self,
        preferences: &Preferences,
        can_change_preferences: bool,
        validation_error: Option<&'static str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let has_override = preferences.discord_application_id_override().is_some();
        let app_id = preferences.effective_discord_application_id();
        let glass = self.glass_controls(cx);
        let field = div()
            .flex_1()
            .min_w(px(140.))
            .max_w(px(300.))
            .child(self.integration_controls.discord_id.clone());
        #[cfg(feature = "capture")]
        let field = field.relative().children(integration_capture_marker(
            "settings-discord-application-id",
        ));
        service_group("settings-discord", "Discord Rich Presence", cx)
            .child(self.integration_switch(
                (
                    "settings-discord-enabled",
                    crate::tr!("settings.integration.discord-share"),
                    730,
                ),
                preferences.discord_enabled,
                can_change_preferences,
                |preferences| &mut preferences.discord_enabled,
                cx,
            ))
            .child(status(
                "settings-discord-active-id",
                if has_override {
                    crate::trf!("settings.integration.app-id", app_id = app_id)
                } else {
                    crate::trf!("settings.integration.default-app-id", app_id = app_id)
                },
            ))
            .child(
                presentation::actions().child(field)
                    .child(
                        action(
                            "settings-discord-save",
                            crate::tr!("settings.integration.save-id"),
                            732,
                            can_change_preferences,
                            glass,
                            ControlVariant::SecondaryButton,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.save_discord_id(cx))),
                    )
                    .when(has_override, |row| {
                        row.child(
                            action(
                                "settings-discord-use-default",
                                crate::tr!("settings.integration.use-default-id"),
                                733,
                                can_change_preferences,
                                glass,
                                ControlVariant::TextAction,
                            )
                            .on_click(cx.listener(
                                |view, _, window, cx| {
                                    view.set_discord_id(String::new(), cx);
                                    view.integration_controls
                                        .discord_id
                                        .update(cx, |input, cx| input.focus(window, cx));
                                },
                            )),
                        )
                    }),
            )
            .when_some(validation_error, |group, error| group.child(presentation::state(
                "settings-discord-id-error", error, StateTone::Error, cx,
            )))
            .child(self.integration_switch(
                (
                    "settings-discord-paused",
                    crate::tr!("settings.integration.show-paused"),
                    734,
                ),
                preferences.discord_paused,
                can_change_preferences,
                |preferences| &mut preferences.discord_paused,
                cx,
            ))
            .child(self.integration_switch(
                (
                    "settings-discord-private",
                    crate::tr!("settings.integration.hide-track"),
                    735,
                ),
                preferences.discord_private,
                can_change_preferences,
                |preferences| &mut preferences.discord_private,
                cx,
            ))
    }

    fn scrobbler_settings(
        &self,
        service: Service,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let integrations = self.integrations.read(cx);
        let glass = self.glass_controls(cx);
        let preferences = integrations.preferences();
        let order = LINK_TAB_ORDERS[service as usize];
        let (prefix, name, scrobble, now_playing, scrobble_change, now_playing_change): (
            _,
            _,
            _,
            _,
            PreferenceToggle,
            PreferenceToggle,
        ) = match service {
            Service::LastFm => (
                "settings-lastfm",
                "Last.fm",
                preferences.consent(Service::LastFm).scrobble,
                preferences.consent(Service::LastFm).now_playing,
                lastfm_scrobble,
                lastfm_now_playing,
            ),
            Service::ListenBrainz => (
                "settings-listenbrainz",
                "ListenBrainz",
                preferences.consent(Service::ListenBrainz).scrobble,
                preferences.consent(Service::ListenBrainz).now_playing,
                listenbrainz_scrobble,
                listenbrainz_now_playing,
            ),
        };
        let account = integrations.account(service);
        let connected = integrations.is_connected(service);
        let pending = matches!(account, AccountStatus::Loading | AccountStatus::Connecting);
        let prompt = self.integration_controls.prompt == Some(service) && !pending;
        let (account_detail, account_tone): (String, _) = match account {
            AccountStatus::Loading => (crate::tr!("settings.integration.connecting").into(), StateTone::Caution),
            AccountStatus::Disconnected => (crate::tr!("settings.integration.disconnected").into(), StateTone::Neutral),
            AccountStatus::Connecting => (match service {
                Service::LastFm => crate::tr!("settings.integration.lastfm-confirm"),
                Service::ListenBrainz => crate::tr!("settings.integration.listenbrainz-check"),
            }.into(), StateTone::Caution),
            AccountStatus::Connected(name) if !name.is_empty() => {
                (crate::trf!("settings.integration.account-name", name), StateTone::Good)
            }
            AccountStatus::Connected(_) => (crate::tr!("settings.integration.connected").into(), StateTone::Good),
            AccountStatus::Failed(error) => {
                let (message, tone) = integration_failure(error);
                (message.into(), tone)
            }
        };
        let detail = match account {
            AccountStatus::Loading | AccountStatus::Connecting | AccountStatus::Failed(_) => account_detail,
            _ => {
                let permission = match (scrobble || now_playing, connected) {
                    (true, true) => crate::tr!("settings.integration.sharing-permitted"),
                    (true, false) => crate::tr!("settings.integration.sending-after-connect"),
                    (false, _) => crate::tr!("settings.integration.not-sending"),
                };
                format!("{account_detail} · {permission}")
            }
        };

        service_group(prefix, name, cx)
            .child(presentation::state(format!("{prefix}-status"), detail, account_tone, cx))
            .child(self.integration_switch(
                (
                    format!("{prefix}-enabled"),
                    crate::trf!("settings.integration.scrobble-service", name),
                    order - 2,
                ),
                scrobble,
                interactive && !integrations.preferences_busy(),
                scrobble_change,
                cx,
            ))
            .child(self.integration_switch(
                (
                    format!("{prefix}-now-playing"),
                    crate::trf!("settings.integration.now-playing-service", name),
                    order - 1,
                ),
                now_playing,
                interactive && !integrations.preferences_busy(),
                now_playing_change,
                cx,
            ))
            .when(service == Service::ListenBrainz, |section| {
                section.child(presentation::intro(
                    crate::tr!("settings.integration.listenbrainz-privacy-title"),
                    crate::tr!("settings.integration.listenbrainz-privacy"),
                    cx,
                ))
            })
            .when(service == Service::ListenBrainz && integrations.history_ready(), |section| {
                let ready = interactive && connected && !pending && !integrations.preferences_busy()
                    && integrations.history_ready();
                let consent = preferences.consent(Service::ListenBrainz);
                let actions_enabled = ready && !integrations.history_busy();
                section
                    .child(self.integration_switch(
                        ("settings-listenbrainz-read-consent", crate::tr!("settings.integration.listenbrainz-read-consent"), 765),
                        consent.remote_reads, ready,
                        |prefs| &mut prefs.consent_slot(Service::ListenBrainz).remote_reads, cx,
                    ))
                    .child(action("settings-listenbrainz-read", crate::tr!("settings.integration.listenbrainz-read"), 766,
                        actions_enabled && consent.remote_reads, glass, ControlVariant::SecondaryButton)
                        .on_click(cx.listener(|view, _, _, cx| view.integrations.update(cx, |state,cx| state.read_history(true,cx)))))
                    .when_some(integrations.remote_listens(), |section, rows| {
                        let mut text = crate::trf!("settings.integration.listenbrainz-read-count", count = rows.len());
                        for listen in rows.iter().take(8) {
                            if let Some(at) = chrono::DateTime::from_timestamp(listen.listened_at, 0) {
                                text.push_str(&format!("\n{} · {} · {}", at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"),
                                    listen.artist, listen.title));
                            }
                        }
                        section.child(status("settings-listenbrainz-remote-preview", text))
                    })
                    .child(self.integration_switch(
                        ("settings-listenbrainz-export-consent", crate::tr!("settings.integration.listenbrainz-export-consent"), 767),
                        consent.publish_history, ready,
                        |prefs| &mut prefs.consent_slot(Service::ListenBrainz).publish_history, cx,
                    ))
                    .child(action("settings-listenbrainz-export", crate::tr!("settings.integration.listenbrainz-export"), 768,
                        actions_enabled && consent.publish_history, glass, ControlVariant::SecondaryButton)
                        .on_click(cx.listener(|view, _, _, cx| view.integrations.update(cx, |state,cx| state.export_history(cx)))))
                    .child(action("settings-listenbrainz-queue", crate::tr!("settings.integration.listenbrainz-queue"), 769,
                        actions_enabled, glass, ControlVariant::TextAction)
                        .on_click(cx.listener(|view, _, _, cx| view.integrations.update(cx, |state,cx| state.queue_summary(false,cx)))))
                    .child(action("settings-listenbrainz-clear-queue", if integrations.confirm_queue_clear() {
                        crate::tr!("settings.integration.listenbrainz-queue-confirm")
                    } else { crate::tr!("settings.integration.listenbrainz-queue-clear") }, 770,
                        actions_enabled, glass, ControlVariant::TextAction)
                        .on_click(cx.listener(|view, _, _, cx| view.integrations.update(cx, |state,cx| state.queue_summary(true,cx)))))
                    .when_some(integrations.history_note(), |section, message| {
                        section.child(status("settings-listenbrainz-history-note", message.to_owned()))
                    })
            })
            .when(prompt, |section| {
                section.child(self.integration_link_form(service))
            })
            .child(
                presentation::actions()
                    .when(prompt && service == Service::ListenBrainz, |actions| {
                        actions.child(listenbrainz_token_action(order + 1, interactive, glass))
                    })
                    .when(!pending, |actions| {
                        actions.child(
                            action(
                                format!("{prefix}-connect"),
                                if prompt || !connected {
                                    crate::tr!("settings.integration.connect")
                                } else {
                                    crate::tr!("settings.integration.reconnect")
                                },
                                order + 2,
                                interactive,
                                glass,
                                if connected && !prompt && !matches!(account, AccountStatus::Failed(error)
                                    if error == crate::tr!("account.listenbrainz-token-refused"))
                                {
                                    ControlVariant::TextAction
                                } else {
                                    ControlVariant::SecondaryButton
                                },
                            )
                            .accessible_name(crate::trf!("settings.integration.connection", name))
                            .when(interactive, |button| {
                                button.track_focus(
                                    &self.integration_controls.connect_focus[service as usize],
                                )
                            })
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    if view.integration_controls.prompt == Some(service) {
                                        view.submit_integration_link(service, cx);
                                    } else {
                                        view.open_integration_link(service, window, cx);
                                    }
                                },
                            )),
                        )
                    })
                    .when(connected && !pending && !prompt, |actions| {
                        actions.child(
                            action(
                                format!("{prefix}-disconnect"),
                                crate::tr!("settings.integration.remove"),
                                order + 3,
                                interactive,
                                glass,
                                ControlVariant::TextAction,
                            )
                            .accessible_name(crate::trf!(
                                "settings.integration.remove-service",
                                name
                            ))
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    view.integrations
                                        .update(cx, |state, cx| state.disconnect(service, cx));
                                },
                            )),
                        )
                    })
                    .when(
                        prompt || matches!(account, AccountStatus::Connecting),
                        |actions| {
                            actions.child(
                                action(
                                    format!("{prefix}-cancel"),
                                    crate::tr!("settings.integration.cancel"),
                                    order + 3,
                                    interactive,
                                    glass,
                                    ControlVariant::TextAction,
                                )
                                .accessible_name(crate::trf!(
                                    "settings.integration.cancel-service",
                                    name
                                ))
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        if view.integration_controls.prompt == Some(service) {
                                            view.clear_integration_secrets(cx);
                                        } else {
                                            view.integrations
                                                .update(cx, |state, cx| state.cancel(service, cx));
                                        }
                                        view.integration_controls.connect_focus[service as usize]
                                            .focus(window, cx);
                                    },
                                )),
                            )
                        },
                    ),
            )
    }

    fn integration_link_form(&self, service: Service) -> Div {
        let controls = &self.integration_controls;
        let fields = match service {
            Service::LastFm => [
                Some(("settings-lastfm-key", &controls.lastfm_key)),
                Some(("settings-lastfm-secret", &controls.lastfm_secret)),
            ],
            Service::ListenBrainz => [
                Some(("settings-listenbrainz-token", &controls.listenbrainz_token)),
                None,
            ],
        };
        let form = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .max_w(px(310.))
            .children(fields.into_iter().flatten().map(|(_id, field)| {
                #[cfg(feature = "capture")]
                {
                    div()
                        .relative()
                        .child(field.clone())
                        .children(integration_capture_marker(_id))
                        .into_any_element()
                }
                #[cfg(not(feature = "capture"))]
                field.clone().into_any_element()
            }));
        #[cfg(feature = "capture")]
        let form = form
            .relative()
            .children(integration_capture_marker(match service {
                Service::LastFm => "settings-lastfm-form",
                Service::ListenBrainz => "settings-listenbrainz-form",
            }));
        form
    }

    fn open_integration_link(
        &mut self,
        service: Service,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_integration_secrets(cx);
        self.integration_controls.prompt = Some(service);
        let field = match service {
            Service::LastFm => &self.integration_controls.lastfm_key,
            Service::ListenBrainz => &self.integration_controls.listenbrainz_token,
        };
        field.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(in crate::ui) fn clear_integration_secrets(&mut self, cx: &mut Context<Self>) {
        if self.integration_controls.prompt.take().is_none() {
            return;
        }
        for field in [
            &self.integration_controls.lastfm_key,
            &self.integration_controls.lastfm_secret,
            &self.integration_controls.listenbrainz_token,
        ] {
            field.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    fn submit_integration_link(&mut self, service: Service, cx: &mut Context<Self>) {
        let controls = &self.integration_controls;
        match service {
            Service::LastFm => {
                let key = controls.lastfm_key.read(cx).text();
                let secret = controls.lastfm_secret.read(cx).text();
                self.clear_integration_secrets(cx);
                self.integrations
                    .update(cx, |state, cx| state.connect_lastfm(key, secret, cx));
            }
            Service::ListenBrainz => {
                let token = controls.listenbrainz_token.read(cx).text();
                self.clear_integration_secrets(cx);
                self.integrations
                    .update(cx, |state, cx| state.connect_listenbrainz(token, cx));
            }
        }
    }

    fn save_discord_id(&mut self, cx: &mut Context<Self>) {
        let id = self.integration_controls.discord_id.read(cx).text();
        let id = id.trim();
        if id.is_empty() {
            return;
        }
        self.set_discord_id(id.to_owned(), cx);
    }

    fn set_discord_id(&mut self, id: String, cx: &mut Context<Self>) {
        self.integration_controls
            .discord_id
            .update(cx, |input, cx| input.set_text("", cx));
        self.integrations.update(cx, |state, cx| {
            let mut preferences = state.preferences().clone();
            preferences.discord_application_id = id;
            state.set_preferences(preferences, cx);
        });
    }

    fn integration_switch(
        &self,
        (id, name, order): (
            impl Into<gpui::ElementId>,
            impl Into<gpui::SharedString>,
            isize,
        ),
        enabled: bool,
        interactive: bool,
        selection: PreferenceToggle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let name = name.into();
        let glass = self.glass_controls(cx);
        let row = ControlVariant::TextAction.with_density(
                button(id, name.clone(), order)
                    .role(Role::Switch)
                    .tab_stop(interactive)
                    .aria_toggled(if enabled {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .w_full()
                    .max_w(px(384.))
                    .justify_between()
                    .items_center()
                    .gap(px(space::MD))
                    .py(px(space::XS))
                    .rounded(px(radius::CONTROL)),
                ControlDensity::Standard,
            );
        glass
            .paint_enabled(
                row,
                Tone::Quiet,
                interactive,
            )
            .child(div().min_w_0().flex_1().child(name))
            .child(div().flex_none().child(
                Switch::new("appearance")
                    .size(Size::Sm)
                    .color(crate::ui::design_system::controls::switch_color(glass))
                    .checked(enabled)
                    .disabled(!interactive),
            ))
            .when(interactive, |control| {
                control.on_activate(cx.listener(move |view, _, _, cx| {
                    view.integrations.update(cx, |state, cx| {
                        let mut preferences = state.preferences().clone();
                        let selected = selection(&mut preferences);
                        *selected = !*selected;
                        state.set_preferences(preferences, cx);
                    });
                }))
            })
    }
}

#[cfg(feature = "capture")]
impl MainView {
    pub fn load_listening_integrations_for_capture(&self, cx: &mut Context<Self>) {
        self.integrations
            .update(cx, |state, cx| state.load_for_capture(cx));
    }

    pub fn reveal_listening_integrations_for_capture(
        &self,
        target: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bounds) = self.listening_integration_bounds_for_capture(target, window) else {
            return false;
        };
        let viewport = self.scroll.bounds();
        let scroll = bounds.top()
            - viewport.top()
            - px(crate::ui::fluid_glass::tokens::space::XS)
            - self.scroll.offset().y;
        self.set_home_scroll_offset_for_capture(f32::from(scroll), cx);
        true
    }

    pub fn listening_integration_bounds_for_capture(
        &self,
        target: &str,
        window: &Window,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let (_, span) = INTEGRATION_CAPTURE_SPANS
            .iter()
            .find(|(id, _)| *id == target)?;
        window.rendered_span(*span)
    }

    pub fn listening_integrations_busy_for_capture(&self, cx: &Context<Self>) -> bool {
        self.integrations.read(cx).preferences_busy()
    }

    pub fn enter_discord_id_for_capture(
        &self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.integration_controls
            .discord_id
            .update(cx, |field, cx| {
                field.focus(window, cx);
                field.set_text(id, cx);
            });
    }

    pub fn enter_scrobble_drafts_for_capture(&self, text: &str, cx: &mut Context<Self>) {
        let controls = &self.integration_controls;
        let fields = match controls.prompt {
            Some(Service::LastFm) => [Some(&controls.lastfm_key), Some(&controls.lastfm_secret)],
            Some(Service::ListenBrainz) => [Some(&controls.listenbrainz_token), None],
            None => return,
        };
        for field in fields.into_iter().flatten() {
            field.update(cx, |field, cx| field.set_text(text, cx));
        }
    }
}

fn integration_failure(error: &str) -> (&'static str, StateTone) {
    if error == crate::tr!("account.listenbrainz-token-refused") {
        (crate::tr!("account.listenbrainz-token-refused"), StateTone::Error)
    } else if error == crate::tr!("account.listenbrainz-offline")
        || error == crate::tr!("account.lastfm-offline")
    {
        (crate::tr!("settings.integration.delivery-offline"), StateTone::Caution)
    } else if error == crate::trf!("account.listenbrainz-status", status = 429_u16)
        || error == crate::trf!("account.lastfm-http-status", status = 429_u16)
    {
        (crate::tr!("settings.connections.rate-limited"), StateTone::Caution)
    } else if error == crate::tr!("account.listenbrainz-token-required") {
        (crate::tr!("account.listenbrainz-token-required"), StateTone::Error)
    } else if error == crate::tr!("account.lastfm-enter-credentials") {
        (crate::tr!("account.lastfm-enter-credentials"), StateTone::Error)
    } else {
        (crate::tr!("settings.integration.operation-failed"), StateTone::Error)
    }
}

fn service_group(id: &'static str, name: &'static str, cx: &Context<MainView>) -> Stateful<Div> {
    let group = presentation::subgroup(cx)
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(name)
        .gap(px(space::SM))
        .text_size(px(text::METADATA))
        .child(div().text_size(px(text::CARD_TITLE)).font_weight(FontWeight::SEMIBOLD).child(name));
    #[cfg(feature = "capture")]
    let group = group.relative().children(integration_capture_marker(id));
    group
}

#[cfg(feature = "capture")]
const INTEGRATION_CAPTURE_SPANS: [(&str, u64); 9] = [
    ("settings-discord", 0x494e544700),
    ("settings-lastfm", 0x494e544701),
    ("settings-listenbrainz", 0x494e544702),
    ("settings-lastfm-form", 0x494e544703),
    ("settings-listenbrainz-form", 0x494e544704),
    ("settings-discord-application-id", 0x494e544705),
    ("settings-lastfm-key", 0x494e544706),
    ("settings-lastfm-secret", 0x494e544707),
    ("settings-listenbrainz-token", 0x494e544708),
];

#[cfg(feature = "capture")]
fn integration_capture_marker(id: &'static str) -> Option<impl IntoElement> {
    let (_, span) = INTEGRATION_CAPTURE_SPANS
        .iter()
        .find(|(target, _)| *target == id)?;
    let span = *span;
    Some(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| window.with_paint_span(span, bounds, |_| {}),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

fn action(
    id: impl Into<gpui::ElementId>,
    name: &'static str,
    order: isize,
    interactive: bool,
    glass: Material,
    variant: ControlVariant,
) -> Button {
    variant
        .text_button(
            Button::new(id, name)
                .tab_order(order)
                .variant(Variant::Default),
            glass,
        )
        .size(Size::Xs)
        .disabled(!interactive)
}

fn listenbrainz_token_action(order: isize, interactive: bool, glass: Material) -> Button {
    action(
        "settings-listenbrainz-get-token",
        crate::tr!("settings.integration.listenbrainz-get-token"),
        order,
        interactive,
        glass,
        ControlVariant::TextAction,
    )
    .on_click(|_, _, cx| cx.open_url(LISTENBRAINZ_SETTINGS))
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use gpui::{Modifiers, Render, TestAppContext, VisualTestContext};

    use super::*;

    struct TokenAction;

    impl Render for TokenAction {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .justify_center()
                .items_center()
                .child(listenbrainz_token_action(
                    761,
                    true,
                    crate::ui::design_system::controls::material(cx),
                ))
        }
    }

    #[test]
    fn listenbrainz_get_token_opens_the_official_settings_on_click() {
        let mut cx = TestAppContext::single();
        let window = cx.add_window(|_, cx| {
            crate::ui::theme::install(cx);
            TokenAction
        });
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);
        let center = visual.update(|window, _| {
            let viewport = window.viewport_size();
            gpui::point(viewport.width * 0.5, viewport.height * 0.5)
        });
        visual.simulate_click(center, Modifiers::default());
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://listenbrainz.org/settings/")
        );
    }
}
