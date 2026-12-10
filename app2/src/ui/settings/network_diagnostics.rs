use std::{
    io::{self, Write as _},
    path::Path,
    time::Duration,
};

use gpui::{Context, Div, Global, Role, Stateful, Task, div, prelude::*, px};
use guise::{Button, Variant, theme};

use crate::{
    telemetry::diagnostics,
    ui::{
        MainView,
        components::glass_control::Material,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
    },
};

use super::presentation::{self, Tone};

#[derive(Default)]
struct Export {
    task: Option<Task<()>>,
    result: Option<bool>,
}

impl Global for Export {}

#[derive(Default)]
struct CaptureRefresh {
    _task: Option<Task<()>>,
}

impl Global for CaptureRefresh {}

struct Capture {
    recording: bool,
    remaining: Duration,
    retention: Duration,
    retained_events: usize,
    dropped_events: u64,
}

impl Capture {
    fn current() -> Option<Self> {
        diagnostics::capture_summary().map(
            |(recording, remaining, retention, retained_events, dropped_events)| Self {
                recording,
                remaining,
                retention,
                retained_events,
                dropped_events,
            },
        )
    }

    fn detail(&self, cx: &Context<MainView>) -> Stateful<Div> {
        let locale = crate::localization::active();
        let events = locale.integer(self.retained_events as u64);
        let dropped = locale.integer(self.dropped_events);
        div()
            .id("settings-netdiag-summary")
            .accessibility_id("settings-netdiag-summary")
            .role(Role::Group)
            .aria_label(crate::tr!("settings.netdiag.summary-title"))
            .flex()
            .flex_wrap()
            .gap(px(space::SM))
            .text_size(px(text::CAPTION))
            .text_color(theme(cx).dimmed())
            .child(crate::trf!("settings.netdiag.events", events))
            .when(self.dropped_events > 0, |row| {
                row.child(crate::trf!("settings.netdiag.events-dropped", dropped))
            })
            .child(if self.recording {
                let left = time_left(self.remaining);
                crate::trf!("settings.netdiag.recording-left", left)
            } else {
                let left = time_left(self.retention);
                crate::trf!("settings.netdiag.report-expires", left)
            })
    }
}

fn time_left(duration: Duration) -> String {
    let seconds = duration
        .as_secs()
        .saturating_add(if duration.subsec_nanos() > 0 { 1 } else { 0 });
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub(super) fn section(interactive: bool, glass: Material, cx: &Context<MainView>) -> Div {
    let capture = Capture::current();
    let recording = capture.as_ref().is_some_and(|capture| capture.recording);
    let report = capture.is_some();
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
    presentation::stack()
        .child(presentation::intro(
            crate::tr!("settings.netdiag.title"),
            crate::tr!("settings.netdiag.storage-note"),
            cx,
        ))
        .child(presentation::note(
            crate::tr!("settings.netdiag.captured-data"),
            cx,
        ))
        .child(presentation::state(
            "settings-netdiag-state",
            hint,
            if recording {
                Tone::Caution
            } else if report {
                Tone::Good
            } else {
                Tone::Neutral
            },
            cx,
        ))
        .when_some(capture.as_ref(), |column, capture| {
            column.child(capture.detail(cx))
        })
        .when(exporting, |column| {
            column.child(presentation::state(
                "settings-netdiag-exporting",
                crate::tr!("settings.netdiag.exporting"),
                Tone::Caution,
                cx,
            ))
        })
        .child(
            presentation::actions()
                .child(
                    action("settings-netdiag-toggle", toggle, 724, !exporting).on_click(
                        cx.listener(move |_, _, _, cx| {
                            if recording {
                                diagnostics::stop();
                            } else {
                                diagnostics::start();
                                cx.set_global(Export::default());
                                watch_capture(cx);
                            }
                            cx.notify();
                        }),
                    ),
                )
                .when(report && !exporting, |row| {
                    row.child(
                        action(
                            "settings-netdiag-export",
                            if recording {
                                crate::tr!("settings.netdiag.export-current")
                            } else {
                                crate::tr!("settings.netdiag.export")
                            },
                            725,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| export_report(cx))),
                    )
                    .child(
                        action(
                            "settings-netdiag-clear",
                            if recording {
                                crate::tr!("settings.netdiag.stop-clear")
                            } else {
                                crate::tr!("settings.netdiag.clear")
                            },
                            726,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            diagnostics::clear();
                            cx.set_global(CaptureRefresh::default());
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
            column.child(presentation::state(
                "settings-netdiag-export-result",
                hint,
                if saved { Tone::Good } else { Tone::Error },
                cx,
            ))
        })
}

fn watch_capture(cx: &mut Context<MainView>) {
    let task = cx.spawn(async move |view, cx| {
        let mut visible = true;
        while let Some(capture) = Capture::current() {
            let step = if visible && capture.recording {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(30)
            };
            let boundary = if capture.recording {
                capture.remaining
            } else {
                capture.retention
            };
            cx.background_executor()
                .timer(step.min(boundary.max(Duration::from_millis(100))))
                .await;
            let Ok(on_settings) = view.update(cx, |view, cx| {
                let on_settings = view.workspace.on_settings();
                if on_settings {
                    cx.notify();
                }
                on_settings
            }) else {
                break;
            };
            visible = on_settings;
        }
    });
    cx.set_global(CaptureRefresh { _task: Some(task) });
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
