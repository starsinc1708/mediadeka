use gpui::{
    App, Context, Div, FontWeight, Global, Role, Stateful, Task, Toggled, Window, div, prelude::*,
    px, rgb,
};

use crate::{
    localization::{self, Locale},
    storage::{LocalChange, Store},
    tr,
    ui::{
        MainView,
        components::{Activate, button, glass_control::Tone},
        fluid_glass::tokens::{contrast, radius, size, space, text},
    },
};

use super::presentation;

struct LanguageInstalled;

impl Global for LanguageInstalled {}

pub(in crate::ui) fn install_language(cx: &mut App, locale: Locale) {
    if cx.try_global::<LanguageInstalled>().is_none() {
        localization::activate(locale);
        cx.set_global(LanguageInstalled);
    }
}

#[derive(Default)]
pub(in crate::ui) struct LanguageSettings {
    task: Option<Task<()>>,
    save_failed: bool,
    pending: Option<Locale>,
    #[cfg(feature = "capture")]
    capture_save_gate: Option<async_channel::Receiver<()>>,
}

impl LanguageSettings {
    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.task.is_some()
    }

    pub(in crate::ui) fn has_failed(&self) -> bool {
        self.save_failed && !self.is_saving()
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn hold_next_language_save_for_capture(&mut self) -> async_channel::Sender<()> {
        let (release, gate) = async_channel::bounded(1);
        self.language_settings.capture_save_gate = Some(gate);
        release
    }

    pub(super) fn language_settings(&self, interactive: bool, cx: &Context<Self>) -> Stateful<Div> {
        let current = localization::active();
        let enabled = interactive && !self.language_settings.is_saving();
        let glass = self.glass_controls(cx);
        let title = tr!("settings.language.title");
        let choices = Locale::ALL.into_iter().enumerate().map(|(index, locale)| {
            let (id, label) = match locale {
                Locale::Russian => ("settings-language-ru", tr!("settings.language.russian")),
                Locale::English => ("settings-language-en", tr!("settings.language.english")),
            };
            let selected = current == locale;
            let tone = if selected {
                Tone::Selected
            } else {
                Tone::Quiet
            };
            glass
                .paint_enabled(
                    button(id, label, 31 + index as isize)
                        .role(Role::RadioButton)
                        .aria_selected(selected)
                        .aria_toggled(if selected {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .tab_stop(enabled)
                        .h(px(size::SM))
                        .px(px(space::SM))
                        .rounded(px(radius::CONTROL))
                        .text_size(px(text::BODY))
                        .when(selected, |control| {
                            control.font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(label),
                    tone,
                    enabled,
                )
                .when(enabled, |control| {
                    control.on_activate(cx.listener(move |view, _, window, cx| {
                        view.update_interface_language(locale, window, cx);
                    }))
                })
        });
        div()
            .id("settings-language")
            .accessibility_id("settings-language")
            .role(Role::RadioGroup)
            .aria_label(title)
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                presentation::control_row()
                    .child(
                        div()
                            .id("settings-language-heading")
                            .accessibility_id("settings-language-heading")
                            .role(Role::Heading)
                            .text_size(px(text::CARD_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(presentation::row_actions().children(choices)),
            )
            .when(self.language_settings.save_failed, |section| {
                section.child(
                    div()
                        .id("settings-language-error")
                        .accessibility_id("settings-language-error")
                        .role(Role::Alert)
                        .text_size(px(text::BODY))
                        .text_color(rgb(contrast::ACCENT))
                        .child(tr!("settings.language.save_failed")),
                )
            })
    }

    fn update_interface_language(
        &mut self,
        locale: Locale,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if locale == localization::active()
            || self.language_settings.is_saving()
            || self.shutdown_window.is_some()
        {
            return;
        }

        self.persist_interface_language(locale, window, cx);
    }

    fn persist_interface_language(
        &mut self,
        locale: Locale,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_saved = false;
        self.language_settings.save_failed = false;
        self.language_settings.pending = Some(locale);
        #[cfg(feature = "capture")]
        let capture_save_gate = self.language_settings.capture_save_gate.take();
        self.language_settings.task = Some(cx.spawn_in(window, async move |view, cx| {
            #[cfg(feature = "capture")]
            if let Some(gate) = capture_save_gate {
                let _ = gate.recv().await;
            }
            let result = crate::runtime::database()
                .spawn(move || {
                    Store::open_default()?
                        .write_local_change(LocalChange::InterfaceLanguage(locale))
                })
                .await;
            let _ = view.update_in(cx, |view, _window, cx| {
                view.language_settings.task = None;
                match result {
                    Ok(_) => {
                        view.language_settings.pending = None;
                        view.settings_saved = true;
                        localization::activate(locale);
                        view.profile_controls.refresh_language(cx);
                        view.workspace.search.refresh_language(cx);
                        view.playlist.refresh_language(cx);
                        view.smart_playlists.refresh_language(cx);
                        view.refresh_shared_room_language(cx);
                        view.integration_controls.refresh_language(cx);
                        view.sound_settings.refresh_language(cx);
                        view.lidarr_settings.refresh_language(cx);
                        view.music.refresh_language(cx);
                        view.mini_player.refresh_language(cx);
                        if let Some(window) = view.diagnostics {
                            let _ = window.update(cx, |_, window, _| {
                                window.set_window_title(crate::tr!("window.diagnostics-title"));
                            });
                        }
                        #[cfg(any(target_os = "macos", target_os = "linux"))]
                        view.refresh_tray_language(_window, cx);
                        cx.refresh_windows();
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        view.language_settings.save_failed = true;
                    }
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn retry_language_save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.language_settings.is_saving() {
            return;
        }
        if let Some(locale) = self.language_settings.pending {
            self.persist_interface_language(locale, window, cx);
            cx.notify();
        }
    }
}
