use gpui::{AppContext as _, Context, Div, Entity, Task, div, prelude::*, px};
use guise::{Size, TextInput};

use super::{
    integrations::action,
    presentation::{self, Tone},
};
use crate::{
    music::{
        independent::{self, CatalogError, CatalogSource},
        links::discogs_catalog,
    },
    runtime,
    storage::{
        Store,
        discogs::{self, CredentialSource},
    },
    ui::{MainView, design_system::controls::ControlVariant},
};

const DISCOGS_SETTINGS: &str = "https://www.discogs.com/settings/developers";

pub(in crate::ui) struct PublicCatalogSettings {
    token: Entity<TextInput>,
    source: Option<CredentialSource>,
    error: Option<&'static str>,
    task: Option<Task<()>>,
}

impl PublicCatalogSettings {
    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            token: cx.new(|cx| {
                TextInput::new(cx)
                    .id("discogs-catalog-token")
                    .accessible_name(crate::tr!("settings.public-catalog.token"))
                    .placeholder(crate::tr!("settings.public-catalog.token"))
                    .password(true)
                    .size(Size::Sm)
                    .max_length(256)
                    .tab_order(84)
            }),
            source: None,
            error: None,
            task: None,
        }
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.task.is_some()
    }
}

enum Work {
    Load,
    Save(String),
    Forget,
}

impl Work {
    async fn run(self) -> Result<CredentialSource, &'static str> {
        let operation = match self {
            Self::Save(token) => {
                let checked = runtime::network()
                    .spawn(move || discogs_catalog::verify_token(&token).map(|()| token))
                    .await;
                Self::Save(checked.map_err(|error| match error {
                    CatalogError::CredentialRequired => {
                        crate::tr!("settings.public-catalog.rejected")
                    }
                    _ => crate::tr!("settings.public-catalog.verify-failed"),
                })?)
            }
            other => other,
        };
        runtime::database()
            .spawn(move || {
                let store = Store::open_default()
                    .map_err(|_| crate::tr!("settings.public-catalog.vault-failed"))?;
                match operation {
                    Self::Load => store.discogs_credential().map(|(origin, _)| origin),
                    Self::Save(token) => store.set_discogs_credential(Some(&token)).map(|()| {
                        independent::clear();
                        CredentialSource::Vault
                    }),
                    Self::Forget => store.set_discogs_credential(None).map(|()| {
                        independent::clear();
                        CredentialSource::None
                    }),
                }
                .map_err(|_| crate::tr!("settings.public-catalog.vault-failed"))
            })
            .await
    }
}

impl MainView {
    pub(in crate::ui) fn clear_public_catalog_input(&mut self, cx: &mut Context<Self>) {
        self.pub_catalog_settings.token.update(cx, |input, cx| {
            input.set_text("", cx);
        });
    }

    pub(in crate::ui) fn load_public_catalog_settings(&mut self, cx: &mut Context<Self>) {
        if self.pub_catalog_settings.source.is_none() {
            self.run_catalog_credential(Work::Load, cx);
        }
    }

    fn run_catalog_credential(&mut self, work: Work, cx: &mut Context<Self>) {
        if self.pub_catalog_settings.task.is_some() {
            return;
        }
        self.pub_catalog_settings.error = None;
        self.pub_catalog_settings.task = Some(cx.spawn(async move |view, cx| {
            let changed = !matches!(&work, Work::Load);
            let result = work.run().await;
            let _ = view.update(cx, |view, cx| {
                view.pub_catalog_settings.task = None;
                match result {
                    Ok(source) => {
                        view.pub_catalog_settings.source = Some(source);
                        if changed
                            && matches!(
                                view.workspace.routes.current(),
                                crate::ui::workspace::Route::Search { .. }
                                    | crate::ui::workspace::Route::PublicMusic { .. }
                            )
                        {
                            view.open_music_route(cx);
                        }
                    }
                    Err(message) => view.pub_catalog_settings.error = Some(message),
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn public_catalog_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let settings = &self.pub_catalog_settings;
        let glass = self.glass_controls(cx);
        let editable = interactive && !settings.is_saving();
        let source = settings.source;
        presentation::subgroup(cx)
            .child(presentation::intro(
                crate::tr!("settings.public-catalog.title"),
                crate::tr!("settings.public-catalog.description"),
                cx,
            ))
            .child(presentation::intro(
                "Discogs",
                crate::tr!("settings.public-catalog.discogs"),
                cx,
            ))
            .when_some(source, |group, source| {
                group.child(presentation::state(
                    "discogs-catalog-state",
                    match source {
                        CredentialSource::None => crate::tr!("settings.public-catalog.not-set"),
                        CredentialSource::Vault => crate::tr!("settings.public-catalog.vault"),
                        CredentialSource::Environment => {
                            crate::tr!("settings.public-catalog.environment")
                        }
                    },
                    Tone::Neutral,
                    cx,
                ))
            })
            .when(settings.is_saving(), |group| {
                group.child(presentation::state(
                    "discogs-catalog-working",
                    crate::tr!("settings.public-catalog.working"),
                    Tone::Caution,
                    cx,
                ))
            })
            .when_some(settings.error, |group, message| {
                group.child(presentation::state(
                    "discogs-catalog-error",
                    message,
                    Tone::Error,
                    cx,
                ))
            })
            .child(
                presentation::actions()
                    .child(
                        div()
                            .min_w(px(145.))
                            .max_w(px(320.))
                            .flex_1()
                            .child(settings.token.clone()),
                    )
                    .child(
                        action(
                            "discogs-catalog-save",
                            crate::tr!("settings.public-catalog.save"),
                            85,
                            editable,
                            glass,
                            ControlVariant::SecondaryButton,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            let value = view.pub_catalog_settings.token.read(cx).text();
                            view.clear_public_catalog_input(cx);
                            if !discogs::valid_token(&value) {
                                view.pub_catalog_settings.error =
                                    Some(crate::tr!("settings.public-catalog.invalid"));
                                cx.notify();
                                return;
                            }
                            view.run_catalog_credential(Work::Save(value), cx);
                        })),
                    )
                    .child(
                        action(
                            "discogs-catalog-get",
                            crate::tr!("settings.public-catalog.get"),
                            86,
                            interactive,
                            glass,
                            ControlVariant::TextAction,
                        )
                        .on_click(|_, _, cx| cx.open_url(DISCOGS_SETTINGS)),
                    )
                    .when(
                        matches!(
                            source,
                            Some(CredentialSource::Environment | CredentialSource::Vault)
                        ),
                        |buttons| {
                            buttons.child(
                                action(
                                    "discogs-catalog-forget",
                                    crate::tr!("settings.public-catalog.forget"),
                                    87,
                                    editable,
                                    glass,
                                    ControlVariant::TextAction,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.clear_public_catalog_input(cx);
                                        view.run_catalog_credential(Work::Forget, cx)
                                    },
                                )),
                            )
                        },
                    )
                    .when(settings.error.is_some() && source.is_none(), |buttons| {
                        buttons.child(
                            action(
                                "discogs-catalog-retry",
                                crate::tr!("settings.genius.retry"),
                                88,
                                editable,
                                glass,
                                ControlVariant::TextAction,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.run_catalog_credential(Work::Load, cx)
                            })),
                        )
                    }),
            )
            .child(presentation::intro(
                "Deezer",
                if CatalogSource::Deezer.allowed().is_ok() {
                    crate::tr!("settings.public-catalog.deezer-on")
                } else {
                    crate::tr!("settings.public-catalog.deezer-off")
                },
                cx,
            ))
    }
}
