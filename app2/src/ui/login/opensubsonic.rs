use gpui::{
    App, AppContext, Context, Div, Entity, Role, Stateful, Subscription, Toggled, Window, div,
    prelude::*, px,
};
use guise::{TextInput, TextInputEvent, theme};

use crate::providers::{ErrorKind, LoginInput, OpenSubsonicAuth};

use super::{Activate, Form, MainView, Material, Phase, Tone, button, login_field};

#[derive(Clone, Copy, Eq, PartialEq)]
enum AuthMethod {
    Password,
    ApiKey,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Field {
    Server,
    Username,
    Password,
    ApiKey,
}

impl Field {
    fn missing_message(self) -> &'static str {
        match self {
            Self::Server => crate::tr!("account.enter-server"),
            Self::Username => crate::tr!("account.enter-username"),
            Self::Password => crate::tr!("account.enter-password"),
            Self::ApiKey => crate::tr!("account.enter-api-key"),
        }
    }

    fn is_empty(self, text: &str) -> bool {
        if self == Self::Password {
            text.is_empty()
        } else {
            text.trim().is_empty()
        }
    }
}

pub(super) struct OpenSubsonicForm {
    pub(super) server: Entity<TextInput>,
    username: Entity<TextInput>,
    password: Entity<TextInput>,
    api_key: Entity<TextInput>,
    method: AuthMethod,
    missing: Option<Field>,
    _subscriptions: Vec<Subscription>,
}

impl OpenSubsonicForm {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            server: cx.new(|cx| {
                login_field("opensubsonic-server", crate::tr!("account.server"), 20, cx)
                    .placeholder(crate::tr!("account.server-placeholder"))
            }),
            username: cx.new(|cx| {
                login_field(
                    "opensubsonic-username",
                    crate::tr!("account.username"),
                    23,
                    cx,
                )
            }),
            password: cx.new(|cx| {
                login_field(
                    "opensubsonic-password",
                    crate::tr!("account.password"),
                    24,
                    cx,
                )
                .password(true)
            }),
            api_key: cx.new(|cx| {
                login_field(
                    "opensubsonic-api-key",
                    crate::tr!("account.api-key"),
                    24,
                    cx,
                )
                .password(true)
            }),
            method: AuthMethod::Password,
            missing: None,
            _subscriptions: Vec::new(),
        }
    }

    pub(super) fn subscribe(&mut self, window: &Window, cx: &mut Context<MainView>) {
        self._subscriptions = [
            Field::Server,
            Field::Username,
            Field::Password,
            Field::ApiKey,
        ]
        .into_iter()
        .map(|field| {
            cx.subscribe_in(
                self.field(field),
                window,
                move |view, _, event: &TextInputEvent, window, cx| match event {
                    TextInputEvent::Submit(_) => view.submit_opensubsonic(window, cx),
                    TextInputEvent::Change(value) if !field.is_empty(value) => {
                        if let Some(Form::OpenSubsonic(form)) =
                            view.login.as_mut().and_then(|login| login.form.as_mut())
                            && form.missing == Some(field)
                        {
                            form.missing = None;
                            cx.notify();
                        }
                    }
                    TextInputEvent::Change(_) => {}
                },
            )
        })
        .collect();
    }

    fn field(&self, field: Field) -> &Entity<TextInput> {
        match field {
            Field::Server => &self.server,
            Field::Username => &self.username,
            Field::Password => &self.password,
            Field::ApiKey => &self.api_key,
        }
    }

    fn secret_field(&self) -> Field {
        match self.method {
            AuthMethod::Password => Field::Password,
            AuthMethod::ApiKey => Field::ApiKey,
        }
    }

    pub(super) fn recovery_field(&self, kind: ErrorKind) -> Entity<TextInput> {
        match kind {
            ErrorKind::Rejected | ErrorKind::Expired | ErrorKind::Revoked => {
                self.field(self.secret_field()).clone()
            }
            _ => self.server.clone(),
        }
    }

    fn input(&self, cx: &App) -> Result<LoginInput, Field> {
        let server = self.server.read(cx).text();
        if Field::Server.is_empty(&server) {
            return Err(Field::Server);
        }
        let username = if self.method == AuthMethod::Password {
            let username = self.username.read(cx).text();
            if Field::Username.is_empty(&username) {
                return Err(Field::Username);
            }
            username
        } else {
            String::new()
        };
        let field = self.secret_field();
        let secret = self.field(field).read(cx).text();
        if field.is_empty(&secret) {
            return Err(field);
        }
        let auth = match self.method {
            AuthMethod::Password => OpenSubsonicAuth::Password { password: secret },
            AuthMethod::ApiKey => OpenSubsonicAuth::ApiKey {
                key: secret.trim().to_owned(),
            },
        };
        Ok(LoginInput::OpenSubsonic {
            server,
            username,
            auth,
        })
    }

    pub(super) fn focused_rows(
        &self,
        start: usize,
        side_by_side: bool,
    ) -> Vec<(usize, Entity<TextInput>)> {
        let mut rows = vec![(start, self.server.clone())];
        if self.method == AuthMethod::Password {
            rows.push((start + 2, self.username.clone()));
        }
        let secret_row = if self.method == AuthMethod::ApiKey || side_by_side {
            2
        } else {
            3
        };
        rows.push((start + secret_row, self.field(self.secret_field()).clone()));
        rows
    }

    pub(super) fn render(
        &self,
        form: Stateful<Div>,
        side_by_side: bool,
        glass: Material,
        cx: &Context<MainView>,
    ) -> Stateful<Div> {
        let secret = self.render_field(self.secret_field(), cx);
        let form = form
            .child(self.render_field(Field::Server, cx).flex_none())
            .child(self.method_choices(glass, cx).flex_none());
        if self.method == AuthMethod::ApiKey {
            return form.child(secret.flex_none());
        }
        let username = self.render_field(Field::Username, cx);
        if side_by_side {
            form.child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(10.))
                    .child(username.flex_1())
                    .child(secret.flex_1()),
            )
        } else {
            form.child(username.flex_none()).child(secret.flex_none())
        }
    }

    fn render_field(&self, field: Field, cx: &Context<MainView>) -> Div {
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.field(field).clone())
            .when(self.missing == Some(field), |row| {
                row.child(
                    div()
                        .id("opensubsonic-field-error")
                        .accessibility_id("opensubsonic-field-error")
                        .role(Role::Alert)
                        .aria_label(field.missing_message())
                        .text_size(px(13.))
                        .text_color(theme(cx).text())
                        .child(field.missing_message()),
                )
            })
    }

    fn method_choices(&self, glass: Material, cx: &Context<MainView>) -> Stateful<Div> {
        let choices = [
            (
                AuthMethod::Password,
                "opensubsonic-use-password",
                crate::tr!("account.use-password"),
            ),
            (
                AuthMethod::ApiKey,
                "opensubsonic-use-api-key",
                crate::tr!("account.use-api-key"),
            ),
        ];
        div()
            .id("opensubsonic-auth-method")
            .accessibility_id("opensubsonic-auth-method")
            .role(Role::RadioGroup)
            .aria_label(crate::tr!("account.sign-in-method"))
            .flex()
            .items_center()
            .gap(px(8.))
            .children(
                choices
                    .into_iter()
                    .enumerate()
                    .map(|(index, (method, id, label))| {
                        let selected = method == self.method;
                        let choice = button(id, label, 21 + index as isize)
                            .role(Role::RadioButton)
                            .aria_selected(selected)
                            .aria_toggled(if selected {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(9.))
                            .text_size(px(13.))
                            .child(label);
                        glass
                            .paint(
                                choice,
                                if selected {
                                    Tone::Selected
                                } else {
                                    Tone::Quiet
                                },
                            )
                            .on_activate(cx.listener(move |view, _, _, cx| {
                                if let Some(login) = view.login.as_mut()
                                    && matches!(login.phase, Phase::Setup | Phase::Finished)
                                    && let Some(Form::OpenSubsonic(form)) = login.form.as_mut()
                                    && form.method != method
                                {
                                    form.method = method;
                                    form.missing = None;
                                    login.phase = Phase::Setup;
                                    cx.notify();
                                }
                            }))
                    }),
            )
    }
}

impl MainView {
    pub(super) fn submit_opensubsonic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(login) = self.login.as_mut() else {
            return;
        };
        if !matches!(login.phase, Phase::Setup | Phase::Finished) {
            return;
        }
        let Some(Form::OpenSubsonic(form)) = login.form.as_mut() else {
            return;
        };
        match form.input(cx) {
            Ok(input) => self.submit_connection(input, window, cx),
            Err(field) => {
                form.missing = Some(field);
                login.phase = Phase::Setup;
                login.revealed_field.set(None);
                form.field(field)
                    .update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }
        }
    }
}
