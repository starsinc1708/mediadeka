use gpui::{App, Context, Div, FocusHandle, Role, Toggled, div, prelude::*, px};
use guise::{Button, Icon, IconName, Size, Switch, Variant, theme};

use crate::{
    storage::{AntislopTrack, Store},
    ui::{
        MainView,
        components::{Activate, button, glass_control::Tone},
        design_system::controls::{ControlDensity, ControlVariant, switch_color},
        fluid_glass::tokens::{radius, size, space, text},
    },
};

use super::presentation::{self, Tone as StateTone};

pub(in crate::ui) struct AntislopSettings {
    enabled: Option<bool>,
    rows: Option<Vec<AntislopTrack>>,
    expanded: bool,
    pending: Option<Operation>,
    notice: Option<Notice>,
    list_focus: FocusHandle,
}

#[derive(Clone)]
enum Operation {
    ReadPreference,
    SetEnabled(bool),
    ReadExclusions,
    Restore(String),
}

enum Notice {
    Failed(Operation),
    Restored,
}

enum Change {
    Enabled(bool),
    Exclusions(Vec<AntislopTrack>),
    Restored(String),
}

impl AntislopSettings {
    pub(in crate::ui) fn new(cx: &App) -> Self {
        Self {
            enabled: None,
            rows: None,
            expanded: false,
            pending: None,
            notice: None,
            list_focus: cx.focus_handle(),
        }
    }

    pub(in crate::ui) fn writing(&self) -> bool {
        matches!(
            self.pending,
            Some(Operation::SetEnabled(_) | Operation::Restore(_))
        )
    }
}

impl MainView {
    pub(in crate::ui) fn load_antislop_settings(&mut self, cx: &mut Context<Self>) {
        if self.antislop.enabled.is_none() {
            self.run_antislop(Operation::ReadPreference, cx);
        }
    }

    pub(in crate::ui) fn close_antislop_settings(&mut self) {
        self.antislop.expanded = false;
        self.antislop.rows = None;
        self.antislop.notice = None;
    }

    fn run_antislop(&mut self, operation: Operation, cx: &mut Context<Self>) {
        let settings = &mut self.antislop;
        if settings.pending.is_some() || self.shutdown_window.is_some() {
            return;
        }
        settings.pending = Some(operation.clone());
        settings.notice = None;
        cx.spawn(async move |view, cx| {
            let work = operation.clone();
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    match work {
                        Operation::ReadPreference => store.antislop_enabled().map(Change::Enabled),
                        Operation::SetEnabled(enabled) => {
                            store.set_antislop_enabled(enabled)?;
                            Ok(Change::Enabled(enabled))
                        }
                        Operation::ReadExclusions => {
                            store.antislop_exclusions().map(Change::Exclusions)
                        }
                        Operation::Restore(id) => {
                            store.restore_antislop_track(&id)?;
                            Ok(Change::Restored(id))
                        }
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let settings = &mut view.antislop;
                settings.pending = None;
                match result {
                    Ok(Change::Enabled(enabled)) => settings.enabled = Some(enabled),
                    Ok(Change::Exclusions(rows)) if settings.expanded => settings.rows = Some(rows),
                    Ok(Change::Restored(id)) if settings.expanded => {
                        if let Some(rows) = &mut settings.rows {
                            rows.retain(|row| row.id != id);
                        }
                        settings.notice = Some(Notice::Restored);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        eprintln!("Antislop settings: {error}");
                        if settings.expanded
                            || matches!(
                                operation,
                                Operation::ReadPreference | Operation::SetEnabled(_)
                            )
                        {
                            settings.notice = Some(Notice::Failed(operation));
                        }
                    }
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn antislop_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let settings = &self.antislop;
        let glass = self.glass_controls(cx);
        let label = crate::tr!("settings.antislop.title");
        let description = crate::tr!("settings.antislop.description");
        let ready = interactive && settings.pending.is_none();
        let toggle_enabled = ready && settings.enabled.is_some();
        let toggle = ControlVariant::TextAction
            .with_density(
                button("settings-antislop-enabled", label, 0)
                    .role(Role::Switch)
                    .aria_description(description)
                    .tab_stop(toggle_enabled)
                    .when_some(settings.enabled, |control, enabled| {
                        control.aria_toggled(Toggled::from(enabled))
                    })
                    .w_full()
                    .max_w(px(384.))
                    .justify_between()
                    .gap(px(space::MD))
                    .rounded(px(radius::CONTROL)),
                ControlDensity::Standard,
            )
            .child(div().min_w_0().flex_1().child(label))
            .child(
                div().flex_none().child(
                    Switch::new("settings-antislop-indicator")
                        .size(Size::Sm)
                        .color(switch_color(glass))
                        .checked(settings.enabled.unwrap_or(false))
                        .disabled(!toggle_enabled),
                ),
            )
            .when(toggle_enabled, |control| {
                control.on_activate(cx.listener(|view, _, _, cx| {
                    if let Some(enabled) = view.antislop.enabled {
                        view.run_antislop(Operation::SetEnabled(!enabled), cx);
                    }
                }))
            });

        let list_label = crate::tr!("settings.antislop.exclusions");
        let expanded = settings.expanded;
        let disclosure_enabled = interactive && (expanded || toggle_enabled);
        let disclosure_focus = settings
            .list_focus
            .clone()
            .tab_index(1)
            .tab_stop(disclosure_enabled);
        let disclosure = button("settings-antislop-exclusions", list_label, 1)
            .track_focus(&disclosure_focus)
            .aria_expanded(expanded)
            .min_h(px(size::SM))
            .px(px(space::XS))
            .gap(px(space::XS))
            .rounded(px(radius::CONTROL))
            .child(list_label)
            .child(
                Icon::new(if expanded {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                .pixel_size(px(text::CAPTION)),
            )
            .when(disclosure_enabled, |control| {
                control.on_toggle(
                    expanded,
                    cx.listener(|view, _, _, cx| {
                        if view.antislop.expanded {
                            view.antislop.expanded = false;
                            view.antislop.rows = None;
                            if matches!(
                                view.antislop.notice,
                                Some(
                                    Notice::Restored
                                        | Notice::Failed(
                                            Operation::ReadExclusions | Operation::Restore(_)
                                        )
                                )
                            ) {
                                view.antislop.notice = None;
                            }
                            cx.notify();
                        } else if view.antislop.pending.is_none() && view.shutdown_window.is_none()
                        {
                            view.antislop.expanded = true;
                            view.run_antislop(Operation::ReadExclusions, cx);
                        }
                    }),
                )
            });

        div().child(
            div()
                .id("settings-antislop")
                .accessibility_id("settings-antislop")
                .role(Role::Group)
                .aria_label(label)
                .tab_index(720)
                .tab_group()
                .tab_stop(false)
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(space::XS))
                .text_size(px(text::METADATA))
                .child(glass.paint_enabled(toggle, Tone::Quiet, toggle_enabled))
                .child(presentation::note(description, cx))
                .child(glass.paint_enabled(disclosure, Tone::Quiet, disclosure_enabled))
                .when_some(settings.pending.as_ref(), |section, operation| {
                    section.child(presentation::state(
                        "settings-antislop-pending",
                        if matches!(
                            operation,
                            Operation::ReadPreference | Operation::ReadExclusions
                        ) {
                            crate::tr!("settings.antislop.loading")
                        } else {
                            crate::tr!("settings.antislop.saving")
                        },
                        StateTone::Caution,
                        cx,
                    ))
                })
                .when_some(settings.notice.as_ref(), |section, notice| match notice {
                    Notice::Restored => section.child(presentation::state(
                        "settings-antislop-restored",
                        crate::tr!("settings.antislop.restored"),
                        StateTone::Good,
                        cx,
                    )),
                    Notice::Failed(operation) => {
                        let (message, retry) = match operation {
                            Operation::ReadPreference | Operation::ReadExclusions => {
                                (crate::tr!("settings.antislop.load-failed"), true)
                            }
                            Operation::SetEnabled(_) => {
                                (crate::tr!("settings.antislop.save-failed"), false)
                            }
                            Operation::Restore(_) => {
                                (crate::tr!("settings.antislop.restore-failed"), false)
                            }
                        };
                        section
                            .child(presentation::state(
                                "settings-antislop-error",
                                message,
                                StateTone::Error,
                                cx,
                            ))
                            .when(retry, |section| {
                                let operation = operation.clone();
                                section.child(
                                    ControlVariant::TextAction
                                        .text_button(
                                            Button::new(
                                                "settings-antislop-retry",
                                                crate::tr!("action.retry"),
                                            )
                                            .variant(Variant::Subtle),
                                            glass,
                                        )
                                        .size(Size::Xs)
                                        .tab_order(2)
                                        .disabled(!ready)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.run_antislop(operation.clone(), cx);
                                        })),
                                )
                            })
                    }
                })
                .when_some(settings.rows.as_ref(), |section, rows| {
                    section
                        .when(rows.is_empty(), |section| {
                            section.child(presentation::state(
                                "settings-antislop-empty",
                                crate::tr!("settings.antislop.empty"),
                                StateTone::Neutral,
                                cx,
                            ))
                        })
                        .children(rows.iter().enumerate().map(|(index, track)| {
                            self.antislop_track_row(track, index as isize + 3, ready, cx)
                        }))
                }),
        )
    }

    fn antislop_track_row(
        &self,
        track: &AntislopTrack,
        order: isize,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        let AntislopTrack { id, title, artist } = track.clone();
        let name = if artist.is_empty() {
            crate::trf!("settings.antislop.restore-title", title)
        } else {
            crate::trf!("settings.antislop.restore-track", title, artist)
        };
        let palette = theme(cx);
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::SM))
            .min_h(px(size::MD))
            .border_t_1()
            .border_color(palette.border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(text::BODY))
                    .child(div().truncate().child(title))
                    .when(!artist.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(text::CAPTION))
                                .text_color(palette.dimmed())
                                .truncate()
                                .child(artist),
                        )
                    }),
            )
            .child(
                ControlVariant::TextAction
                    .text_button(
                        Button::new(
                            format!("settings-antislop-restore-{id}"),
                            crate::tr!("settings.antislop.restore"),
                        )
                        .variant(Variant::Subtle),
                        self.glass_controls(cx),
                    )
                    .size(Size::Xs)
                    .tab_order(order)
                    .accessible_name(name)
                    .disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        window.focus(&view.antislop.list_focus, cx);
                        view.run_antislop(Operation::Restore(id.clone()), cx);
                    })),
            )
    }
}

#[cfg(all(windows, feature = "capture"))]
impl MainView {
    pub fn seed_antislop_for_capture(directory: &std::path::Path) -> gpui::Result<()> {
        let directory = directory.to_owned();
        crate::runtime::wait(crate::runtime::database().spawn(move || {
            let store = Store::open(directory)?;
            let track = antislop_capture_track();
            let suppressed = store.record_antislop_exclusions(
                std::slice::from_ref(&track),
                &std::sync::atomic::AtomicBool::new(false),
            )?;
            if !suppressed.contains(&track.id) {
                return Err(
                    std::io::Error::other("Antislop did not record the capture fixture").into(),
                );
            }
            Ok(())
        }))
    }

    pub fn verify_antislop_restore_for_capture(directory: &std::path::Path) -> gpui::Result<()> {
        let directory = directory.to_owned();
        crate::runtime::wait(crate::runtime::database().spawn(move || {
            let store = Store::open(directory)?;
            let track = antislop_capture_track();
            if store.antislop_enabled()? || !store.antislop_exclusions()?.is_empty() {
                return Err(std::io::Error::other(
                    "Antislop did not persist the disabled state and restoration",
                )
                .into());
            }
            store.set_antislop_enabled(true)?;
            let suppressed = store
                .record_antislop_exclusions(&[track], &std::sync::atomic::AtomicBool::new(false));
            store.set_antislop_enabled(false)?;
            if !suppressed?.is_empty() {
                return Err(
                    std::io::Error::other("Antislop excluded the restored track again").into(),
                );
            }
            Ok(())
        }))
    }
}

#[cfg(all(windows, feature = "capture"))]
fn antislop_capture_track() -> AntislopTrack {
    AntislopTrack {
        id: "2417".into(),
        title: "Signal Garden".into(),
        artist: "Fixture Artist".into(),
    }
}
