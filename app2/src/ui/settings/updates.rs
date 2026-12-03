use std::cmp::Ordering;

use gpui::{
    App, ClipboardItem, Context, Div, IntoElement, Task, WeakEntity, Window, div, prelude::*, px,
};
use guise::{Button, Variant, theme};

use crate::{
    runtime,
    ui::{
        components::glass_control::Material,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
        music::{heading, status},
    },
    updates::{self, CheckError, INSTALLED_VERSION, Release},
};

#[derive(IntoElement)]
pub(super) struct Section {
    pub(super) interactive: bool,
    pub(super) glass: Material,
    pub(super) heading_size: f32,
}

#[derive(Default)]
struct Operation {
    phase: Phase,
    copied: bool,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking {
        _task: Task<()>,
    },
    Finished(Result<Option<Release>, CheckError>),
}

impl Operation {
    fn check(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Checking { .. }) {
            return;
        }
        let task = cx.spawn(async move |operation, cx| {
            let result = runtime::network().spawn(updates::check).await;
            let _ = operation.update(cx, |operation, cx| {
                operation.phase = Phase::Finished(result);
                cx.notify();
            });
        });
        self.phase = Phase::Checking { _task: task };
        self.copied = false;
        cx.notify();
    }
}

impl RenderOnce for Section {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let operation =
            window.use_keyed_state("settings-update-operation", cx, |_, _| Operation::default());
        let state = operation.read(cx);
        let checking = matches!(state.phase, Phase::Checking { .. });
        let handle = operation.downgrade();
        let body = match &state.phase {
            Phase::Idle => None,
            Phase::Checking { .. } => Some(message("Проверяем обновления…")),
            Phase::Finished(Ok(None)) => Some(message("Опубликованных версий не найдено.")),
            Phase::Finished(Err(error)) => Some(message(error_message(*error))),
            Phase::Finished(Ok(Some(release))) => {
                Some(self.release(release, state.copied, handle.clone()))
            }
        };
        div()
            .id("settings-updates")
            .border_t_1()
            .border_color(theme(cx).border())
            .pt(px(space::LG))
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                heading("settings-updates-heading", "Обновления").text_size(px(self.heading_size)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM))
                    .child(format!("Установленная версия {INSTALLED_VERSION}"))
                    .child(
                        action(
                            self.glass,
                            "settings-updates-check",
                            "Проверить обновления",
                            1_200,
                        )
                        .disabled(!self.interactive || checking)
                        .on_click(move |_, _, cx| {
                            let _ = handle.update(cx, Operation::check);
                        }),
                    ),
            )
            .children(body)
    }
}

impl Section {
    fn release(&self, release: &Release, copied: bool, operation: WeakEntity<Operation>) -> Div {
        let version_status = match release.comparison() {
            Ordering::Greater => "Доступно обновление.",
            Ordering::Equal => "Установлена актуальная версия.",
            Ordering::Less => "Установленная версия новее опубликованной.",
        };
        let url = release.url();
        let command = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            release.manual_deb_command()
        } else {
            None
        };
        let notes = if release.notes().is_empty() {
            "Заметки к выпуску не опубликованы."
        } else {
            release.notes()
        };
        message(format!("{version_status} Последний выпуск {}.", release.tag()))
            .child(
                action(self.glass, "settings-updates-release", "Открыть выпуск на GitHub", 1_201)
                    .disabled(!self.interactive)
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
            .child("Подтверждённый установщик недоступен.")
            .when_some(command, |body, command| {
                let copy_label = if copied {
                    "Команда скопирована"
                } else {
                    "Копировать команду"
                };
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::XS))
                        .child("Ручная установка на Ubuntu 24.04 x64. Скачайте DEB со страницы выпуска и запустите команду из папки с файлом.")
                        .child(div().overflow_hidden().child(command.clone()))
                        .child(
                            action(self.glass, "settings-updates-copy-deb", copy_label, 1_202)
                                .disabled(!self.interactive)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                                    let _ = operation.update(cx, |state, cx| {
                                        state.copied = true;
                                        cx.notify();
                                    });
                                }),
                        ),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(
                        heading("settings-updates-notes-heading", "Заметки к выпуску")
                            .text_size(px(18.)),
                    )
                    .child(
                        div()
                            .id("settings-updates-notes")
                            .min_w_0()
                            .whitespace_normal()
                            .overflow_hidden()
                            .child(notes.to_owned()),
                    ),
            )
    }
}

fn action(glass: Material, id: &'static str, label: &'static str, order: isize) -> Button {
    ControlVariant::SecondaryButton
        .text_button(Button::new(id, label).variant(Variant::Default), glass)
        .tab_order(order)
}

fn message(label: impl Into<gpui::SharedString>) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(space::SM))
        .text_size(px(text::METADATA))
        .child(status("settings-updates-status", label))
}

fn error_message(error: CheckError) -> &'static str {
    match error {
        CheckError::Network => {
            "Не удалось получить список выпусков GitHub. Проверьте соединение и повторите попытку."
        }
        CheckError::HttpStatus(403 | 429) => {
            "GitHub временно ограничил запросы. Повторите попытку позже."
        }
        CheckError::HttpStatus(_) => {
            "GitHub не предоставил список выпусков. Повторите попытку позже."
        }
        CheckError::IncompleteResponse => "Список выпусков GitHub превышает допустимый объём.",
        CheckError::InvalidResponse => "GitHub вернул список выпусков в неизвестном формате.",
        CheckError::UnsupportedInstalledVersion => "Формат установленной версии не поддерживается.",
    }
}
