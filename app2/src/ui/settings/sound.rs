mod equalizer;

use gpui::{Context, Div, Role, Stateful, Task, Toggled, div, prelude::*, px};

use crate::{
    playback::{ReplayGain, SoundPreferences},
    storage::{LocalChange, LocalChangeReceipt, LocalChangeState, Store, StoreError},
    ui::{
        MainView,
        components::{
            Activate, button,
            glass_control::{Material, Tone},
            heading,
        },
        fluid_glass::tokens::{radius, size, space, text},
        music::status,
    },
};

use equalizer::EqEditor;

pub(in crate::ui) struct SoundSettings {
    preferences: Option<SoundPreferences>,
    editor: EqEditor,
    task: Option<Task<()>>,
    pending: Option<LocalChangeReceipt>,
    saving: bool,
    error: Option<String>,
}

impl SoundSettings {
    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            preferences: None,
            editor: EqEditor::new(cx),
            task: None,
            pending: None,
            saving: false,
            error: None,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.editor.refresh_language(cx);
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.saving
    }
}

enum Work {
    Load,
    Save(SoundPreferences),
    Resume(LocalChangeReceipt),
}

enum Completed {
    Read(SoundPreferences),
    Pending(LocalChangeReceipt),
}

impl Work {
    fn run(self) -> Result<Completed, StoreError> {
        let store = match Store::open_default() {
            Ok(store) => store,
            Err(error) => {
                return match self {
                    Self::Resume(receipt) => Ok(Completed::Pending(receipt)),
                    _ => Err(error),
                };
            }
        };
        let state = match self {
            Self::Load => return store.sound_preferences().map(Completed::Read),
            Self::Save(preferences) => {
                store.write_local_change(LocalChange::SoundPreferences(preferences))?
            }
            Self::Resume(receipt) => store.resume_local_change(receipt)?,
        };
        match state {
            LocalChangeState::Applied => store.sound_preferences().map(Completed::Read),
            LocalChangeState::Pending(receipt) => Ok(Completed::Pending(receipt)),
        }
    }
}

impl MainView {
    pub(in crate::ui) fn load_sound_settings(&mut self, cx: &mut Context<Self>) {
        self.run_sound_settings(Work::Load, cx);
    }

    fn save_sound_settings(&mut self, preferences: SoundPreferences, cx: &mut Context<Self>) {
        if self.sound_settings.task.is_some() || self.sound_settings.pending.is_some() {
            return;
        }
        if let Err(error) = preferences.validate() {
            self.sound_settings.error = Some(error.into());
            cx.notify();
            return;
        }
        if self.sound_settings.preferences.as_ref() == Some(&preferences) {
            self.sound_settings.error = None;
            cx.notify();
        } else {
            self.run_sound_settings(Work::Save(preferences), cx);
        }
    }

    fn run_sound_settings(&mut self, work: Work, cx: &mut Context<Self>) {
        if self.sound_settings.task.is_some() {
            return;
        }
        self.sound_settings.saving = !matches!(&work, Work::Load);
        self.sound_settings.error = None;
        self.sound_settings.task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database().spawn(move || work.run()).await;
            let _ = view.update(cx, |view, cx| {
                view.sound_settings.task = None;
                view.sound_settings.saving = false;
                match result {
                    Ok(Completed::Read(preferences)) => {
                        view.player.update(cx, |player, cx| {
                            player.apply_sound_preferences(&preferences, cx)
                        });
                        view.sound_settings.preferences = Some(preferences);
                    }
                    Ok(Completed::Pending(receipt)) => view.sound_settings.pending = Some(receipt),
                    Err(error) => view.sound_settings.error = Some(error.to_string()),
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn sound_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let settings = &self.sound_settings;
        let enabled = interactive && settings.task.is_none() && settings.pending.is_none();
        let glass = self.glass_controls(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(space::MD))
            .when_some(settings.preferences.as_ref(), |section, preferences| {
                section
                    .child(self.transition_settings(preferences, enabled, glass, cx))
                    .child(self.equalizer_settings(preferences, enabled, interactive, glass, cx))
            })
            .when(
                settings.preferences.is_none() && settings.task.is_some(),
                |section| {
                    section.child(status(
                        "sound-settings-loading",
                        crate::tr!("settings.sound-loading"),
                    ))
                },
            )
            .when(
                settings.preferences.is_none() && settings.error.is_some(),
                |section| {
                    section.child(
                        option(
                            glass,
                            "sound-settings-load",
                            crate::tr!("action.retry-load"),
                            1_101,
                            None,
                            enabled,
                        )
                        .when(enabled, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                view.load_sound_settings(cx);
                            }))
                        }),
                    )
                },
            )
            .when(settings.pending.is_some(), |section| {
                section
                    .child(status(
                        "sound-settings-pending",
                        crate::tr!("settings.sound-save-pending"),
                    ))
                    .child(
                        option(
                            glass,
                            "sound-settings-retry-save",
                            crate::tr!("action.retry-save"),
                            1_143,
                            None,
                            interactive,
                        )
                        .when(interactive, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                if view.sound_settings.task.is_none()
                                    && let Some(receipt) = view.sound_settings.pending.take()
                                {
                                    view.run_sound_settings(Work::Resume(receipt), cx);
                                }
                            }))
                        }),
                    )
            })
            .when_some(settings.error.as_deref(), |section, error| {
                section.child(status("sound-settings-error", error.to_owned()))
            })
    }

    fn transition_settings(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let options = preferences.transitions;
        let replay_gain = [
            (ReplayGain::Off, crate::tr!("settings.off-short")),
            (ReplayGain::Track, crate::tr!("panel.track")),
            (ReplayGain::Album, crate::tr!("track.album")),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(heading("ReplayGain", 18.))
            .child(
                div()
                    .id("sound-replaygain")
                    .role(Role::Group)
                    .aria_label("ReplayGain")
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        replay_gain
                            .into_iter()
                            .enumerate()
                            .map(|(index, (mode, label))| {
                                option(
                                    glass,
                                    format!("replaygain-{index}"),
                                    label,
                                    1_101 + index as isize,
                                    Some(options.replay_gain == mode),
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        if let Some(mut preferences) =
                                            view.sound_settings.preferences.clone()
                                        {
                                            preferences.transitions.replay_gain = mode;
                                            view.save_sound_settings(preferences, cx);
                                        }
                                    }))
                                })
                            }),
                    ),
            )
            .child(heading(crate::tr!("settings.crossfade"), 18.))
            .child(
                div()
                    .id("sound-crossfade")
                    .role(Role::Group)
                    .aria_label(crate::tr!("settings.crossfade-duration"))
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        [0, 3, 6, 9, 12]
                            .into_iter()
                            .enumerate()
                            .map(|(index, seconds)| {
                                let label = if seconds == 0 {
                                    crate::tr!("settings.off-short").into()
                                } else {
                                    crate::trf!("units.seconds", seconds)
                                };
                                option(
                                    glass,
                                    format!("crossfade-{seconds}"),
                                    label,
                                    1_105 + index as isize,
                                    Some(options.crossfade_secs == seconds),
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        if let Some(mut preferences) =
                                            view.sound_settings.preferences.clone()
                                        {
                                            preferences.transitions.crossfade_secs = seconds;
                                            view.save_sound_settings(preferences, cx);
                                        }
                                    }))
                                })
                            }),
                    ),
            )
    }
}

fn option(
    glass: Material,
    id: impl Into<gpui::SharedString>,
    label: impl Into<gpui::SharedString>,
    order: isize,
    selected: Option<bool>,
    enabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    glass.paint_enabled(
        button(id.into(), label.clone(), order)
            .tab_stop(enabled)
            .h(px(size::SM))
            .px(px(space::SM))
            .rounded(px(radius::CONTROL))
            .text_size(px(text::METADATA))
            .when_some(selected, |item, selected| {
                item.role(Role::RadioButton)
                    .aria_selected(selected)
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
            })
            .child(label),
        if selected == Some(true) {
            Tone::Selected
        } else {
            Tone::Outlined
        },
        enabled,
    )
}
