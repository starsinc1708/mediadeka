use std::{
    io::{self, Write as _},
    path::Path,
};

use gpui::{Context, Div, Global, Task, div, prelude::*, px};
use guise::{Button, Variant};

use crate::{
    telemetry::diagnostics,
    ui::{
        MainView,
        components::{glass_control::Material, heading},
        design_system::controls::ControlVariant,
        fluid_glass::tokens::space,
        music::status,
    },
};

#[derive(Default)]
struct Export {
    task: Option<Task<()>>,
    result: Option<bool>,
}

impl Global for Export {}

pub(super) fn section(interactive: bool, glass: Material, cx: &Context<MainView>) -> Div {
    let (recording, report) = diagnostics::status();
    let export = cx.try_global::<Export>();
    let exporting = export.is_some_and(|export| export.task.is_some());
    let export_result = export.and_then(|export| export.result);
    let action = |id, label, order, enabled: bool| {
        ControlVariant::SecondaryButton
            .text_button(Button::new(id, label).variant(Variant::Default), glass)
            .tab_order(order)
            .disabled(!interactive || !enabled)
    };
    let (toggle, hint) = if recording {
        (
            crate::tr!("settings.netdiag.stop"),
            crate::tr!("settings.netdiag.active"),
        )
    } else if report {
        (
            crate::tr!("settings.netdiag.restart"),
            crate::tr!("settings.netdiag.ready"),
        )
    } else {
        (
            crate::tr!("settings.netdiag.start"),
            crate::tr!("settings.netdiag.help"),
        )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(space::SM))
        .child(heading(crate::tr!("settings.netdiag.title"), 18.))
        .child(status("settings-netdiag-state", hint))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::SM))
                .child(
                    action("settings-netdiag-toggle", toggle, 724, !exporting).on_click(
                        cx.listener(move |_, _, _, cx| {
                            if recording {
                                diagnostics::stop();
                            } else {
                                diagnostics::start();
                                cx.set_global(Export::default());
                                watch_expiration(cx);
                            }
                            cx.notify();
                        }),
                    ),
                )
                .when(report && !exporting, |row| {
                    row.child(
                        action(
                            "settings-netdiag-export",
                            crate::tr!("settings.netdiag.export"),
                            725,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| export_report(cx))),
                    )
                    .child(
                        action(
                            "settings-netdiag-clear",
                            crate::tr!("settings.netdiag.clear"),
                            726,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            diagnostics::clear();
                            cx.set_global(Export::default());
                            cx.notify();
                        })),
                    )
                }),
        )
        .when_some(export_result, |column, saved| {
            let hint = if saved {
                crate::tr!("settings.netdiag.saved")
            } else {
                crate::tr!("settings.netdiag.failed")
            };
            column.child(status("settings-netdiag-export-result", hint))
        })
}

fn watch_expiration(cx: &mut Context<MainView>) {
    cx.spawn(async move |view, cx| {
        for duration in [
            diagnostics::RECORD_FOR,
            diagnostics::RETAIN_FOR - diagnostics::RECORD_FOR,
        ] {
            cx.background_executor().timer(duration).await;
            diagnostics::status();
            let _ = view.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

fn export_report(cx: &mut Context<MainView>) {
    let directory = std::env::home_dir().unwrap_or_default();
    let prompt = cx.prompt_for_new_path(&directory, Some("mediadeka-network-diagnostics.json"));
    let task = cx.spawn(async move |view, cx| {
        let result = match prompt.await {
            Ok(Ok(Some(path))) => {
                let saved = crate::runtime::disk()
                    .spawn(move || save_report(&path).is_ok())
                    .await;
                Some(saved)
            }
            Ok(Ok(None)) => None,
            _ => Some(false),
        };
        let _ = view.update(cx, |_, cx| {
            cx.set_global(Export { task: None, result });
            cx.notify();
        });
    });
    cx.set_global(Export {
        task: Some(task),
        result: None,
    });
    cx.notify();
}

fn save_report(path: &Path) -> io::Result<()> {
    let report = diagnostics::report().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(&report)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}
