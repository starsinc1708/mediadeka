use gpui::{AppContext as _, Context, Div, Entity, Task, div, prelude::*, px};
use guise::{Button, Size, TextInput, Variant};

use crate::{
    music::lyrics::genius,
    runtime,
    storage::Store,
    ui::{MainView, design_system::controls::ControlVariant},
};

use super::presentation::{self, Tone};

pub(in crate::ui) struct GeniusSettings {
    token: Entity<TextInput>,
    connected: Option<bool>,
    error: Option<&'static str>,
    task: Option<Task<()>>,
}

enum Work {
    Load,
    Connect(String),
    Disconnect,
}

impl GeniusSettings {
    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.task.is_some()
    }

    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        let token = cx.new(|cx| {
            TextInput::new(cx)
                .id("settings-genius-token")
                .accessible_name(crate::tr!("settings.genius.token-placeholder"))
                .placeholder(crate::tr!("settings.genius.token-placeholder"))
                .size(Size::Sm)
                .password(true)
                .max_length(2_000)
                .tab_order(80)
        });
        Self {
            token,
            connected: None,
            error: None,
            task: None,
        }
    }
}

impl Work {
    async fn run(self) -> Result<bool, String> {
        let store = runtime::database()
            .spawn(|| Store::open_default().map_err(|error| error.to_string()))
            .await?;
        match self {
            Self::Load => {
                runtime::database()
                    .spawn(move || store.genius_connected().map_err(|error| error.to_string()))
                    .await
            }
            Self::Connect(token) => {
                genius::connect_async(&store, token).await?;
                Ok(true)
            }
            Self::Disconnect => {
                runtime::database()
                    .spawn(move || {
                        store
                            .set_genius_token(None)
                            .map_err(|error| error.to_string())?;
                        Ok(false)
                    })
                    .await
            }
        }
    }
}

impl MainView {
    pub(in crate::ui) fn load_genius_settings(&mut self, cx: &mut Context<Self>) {
        if self.genius_settings.connected.is_none() {
            self.run_genius_settings(Work::Load, cx);
        }
    }

    fn submit_genius_settings(&mut self, cx: &mut Context<Self>) {
        let token = self.genius_settings.token.read(cx).text();
        if token.trim().is_empty() {
            self.genius_settings.error = Some(crate::tr!("settings.genius.token-required"));
            cx.notify();
            return;
        }
        self.genius_settings
            .token
            .update(cx, |input, cx| input.set_text("", cx));
        self.run_genius_settings(Work::Connect(token), cx);
    }

    fn run_genius_settings(&mut self, work: Work, cx: &mut Context<Self>) {
        let settings = &mut self.genius_settings;
        if settings.task.is_some() {
            return;
        }
        let error_message = match &work {
            Work::Load => crate::tr!("settings.genius.load-failed"),
            Work::Connect(_) => crate::tr!("settings.genius.connect-failed"),
            Work::Disconnect => crate::tr!("settings.genius.disconnect-failed"),
        };
        let changed = !matches!(work, Work::Load);
        settings.error = None;
        settings.task = Some(cx.spawn(async move |view, cx| {
            let result = work.run().await;
            let _ = view.update(cx, |view, cx| {
                let settings = &mut view.genius_settings;
                settings.task = None;
                match result {
                    Ok(connected) => {
                        settings.connected = Some(connected);
                        if changed {
                            view.genius_settings_changed(cx);
                        }
                    }
                    Err(error) => {
                        settings.error =
                            Some(if error == crate::tr!("provider.genius.invalid-token") {
                                crate::tr!("provider.genius.invalid-token")
                            } else {
                                error_message
                            })
                    }
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn genius_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let settings = &self.genius_settings;
        let busy = settings.task.is_some();
        let glass = self.glass_controls(cx);
        presentation::subgroup(cx)
            .child(presentation::intro(
                "Genius",
                crate::tr!("settings.genius.description"),
                cx,
            ))
            .when(busy || settings.connected.is_some(), |group| {
                let (message, tone) = if busy {
                    (crate::tr!("settings.genius.connecting"), Tone::Caution)
                } else if settings.connected == Some(true) {
                    (crate::tr!("account.connected"), Tone::Good)
                } else {
                    (crate::tr!("settings.disconnected"), Tone::Neutral)
                };
                let id = if busy {
                    "settings-genius-loading"
                } else {
                    "settings-genius-status"
                };
                group.child(presentation::state(id, message, tone, cx))
            })
            .when_some(settings.connected, |group, connected| {
                group.child(
                    presentation::actions()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(160.))
                                .max_w(px(300.))
                                .child(settings.token.clone()),
                        )
                        .child(
                            ControlVariant::SecondaryButton
                                .text_button(
                                    Button::new(
                                        "settings-genius-connect",
                                        if connected {
                                            crate::tr!("settings.genius.replace-token")
                                        } else {
                                            crate::tr!("settings.genius.connect")
                                        },
                                    )
                                    .size(Size::Xs)
                                    .variant(Variant::Default),
                                    glass,
                                )
                                .tab_order(81)
                                .disabled(!interactive || busy)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.submit_genius_settings(cx);
                                })),
                        )
                        .when(connected, |actions| {
                            actions.child(
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(
                                            "settings-genius-disconnect",
                                            crate::tr!("settings.genius.disconnect"),
                                        )
                                        .size(Size::Xs)
                                        .variant(Variant::Default),
                                        glass,
                                    )
                                    .tab_order(82)
                                    .disabled(!interactive || busy)
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.genius_settings.token.update(cx, |input, cx| {
                                            input.set_text("", cx);
                                        });
                                        view.run_genius_settings(Work::Disconnect, cx);
                                    })),
                            )
                        }),
                )
            })
            .when_some(settings.error, |group, error| {
                group
                    .child(presentation::state(
                        "settings-genius-error",
                        error,
                        Tone::Error,
                        cx,
                    ))
                    .when(settings.connected.is_none(), |group| {
                        group.child(
                            ControlVariant::TextAction
                                .text_button(
                                    Button::new(
                                        "settings-genius-retry",
                                        crate::tr!("settings.genius.retry"),
                                    )
                                    .size(Size::Xs)
                                    .variant(Variant::Default),
                                    glass,
                                )
                                .tab_order(80)
                                .disabled(!interactive || busy)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.load_genius_settings(cx);
                                })),
                        )
                    })
            })
    }
}
