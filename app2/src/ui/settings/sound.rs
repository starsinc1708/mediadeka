mod equalizer;
mod playback;

use std::collections::BTreeMap;

use gpui::{Context, Div, Role, Stateful, Task, Toggled, Window, div, prelude::*, px};
use guise::{Size, Switch, theme};

use crate::{
    playback::{
        AudioSupport, Normalization, OutputMode, Playback, ReplayGain, SoundPreferences,
        SourcePriority,
    },
    providers::ProviderId,
    storage::{Account, LocalChange, LocalChangeReceipt, LocalChangeState, Store, StoreError},
    ui::{
        MainView,
        components::{
            Activate, button,
            content_state::loading_state,
            glass_control::{Material, Tone},
            heading,
            overlay::{Select, SelectChoice, SelectLabel},
        },
        design_system::controls::{
            ControlDensity, ControlState, ControlVariant, control_availability, switch_color,
        },
        fluid_glass::tokens::{radius, size, space, text},
        music::status,
        theme::secondary,
    },
};

use super::presentation::{self, Tone as StateTone};
use equalizer::EqEditor;

pub(in crate::ui) struct SoundSettings {
    preferences: Option<SoundPreferences>,
    editor: EqEditor,
    devices: Select,
    task: Option<Task<()>>,
    pending: Option<LocalChangeReceipt>,
    pending_source: Option<SourceDraft>,
    failed_source: Option<SourceDraft>,
    reread_required: bool,
    source_accounts: BTreeMap<ProviderId, Account>,
    source_accounts_query: Option<Task<()>>,
    source_accounts_dirty: bool,
    saving: bool,
    error: Option<String>,
}

impl SoundSettings {
    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            preferences: None,
            editor: EqEditor::new(cx),
            devices: Select::new(1_093, cx).with_menu_width(320.),
            task: None,
            pending: None,
            pending_source: None,
            failed_source: None,
            reread_required: false,
            source_accounts: BTreeMap::new(),
            source_accounts_query: None,
            source_accounts_dirty: false,
            saving: false,
            error: None,
        }
    }

    pub(super) fn prefers_explicit(&self) -> bool {
        self.preferences
            .as_ref()
            .is_some_and(|settings| settings.prefer_uncensored)
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.editor.refresh_language(cx);
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.saving
    }

    fn controls_enabled(&self) -> bool {
        self.task.is_none() && self.pending.is_none() && !self.reread_required
    }
}

enum Work {
    Load,
    Save(SoundPreferences, Option<SourceDraft>),
    Resume(LocalChangeReceipt),
}

#[derive(Clone, PartialEq, Eq)]
struct SourceDraft {
    priority: SourcePriority,
    account: Option<Account>,
    label: String,
}

impl SourceDraft {
    fn profile(&self) -> Option<&str> {
        self.account
            .as_ref()
            .map(|account| account.profile.id.as_str())
    }
}

enum SourceEligibility {
    Available(Account),
    Changed,
}

enum Completed {
    Read(SoundPreferences),
    Pending(LocalChangeReceipt),
    SourceChanged,
    ConfirmedSourceNeedsRead,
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
            Self::Save(preferences, source) => {
                if let Some(source) = source
                    && let Some(provider) = source.priority.provider()
                    && !eligible_draft(&store, provider, source.account.as_ref())?
                {
                    return Ok(Completed::SourceChanged);
                }
                store.write_local_change(LocalChange::SoundPreferences(preferences))?
            }
            Self::Resume(receipt) => store.resume_local_change(receipt)?,
        };
        match state {
            LocalChangeState::Applied => match store.sound_preferences() {
                Ok(preferences) => Ok(Completed::Read(preferences)),
                Err(_) => Ok(Completed::ConfirmedSourceNeedsRead),
            },
            LocalChangeState::Pending(receipt) => Ok(Completed::Pending(receipt)),
        }
    }
}

fn eligible_draft(
    store: &Store,
    provider: ProviderId,
    account: Option<&Account>,
) -> Result<bool, StoreError> {
    let Some(account) = account.filter(|account| account.provider == provider) else {
        return Ok(false);
    };
    Ok(
        matches!(source_eligibility(store, provider, &account.profile.id)?,
        SourceEligibility::Available(current) if account.same_binding(&current)),
    )
}

fn source_eligibility(
    store: &Store,
    provider: ProviderId,
    profile: &str,
) -> Result<SourceEligibility, StoreError> {
    if SourcePriority::supports_provider(provider)
        && let Some(account) = store.account(provider, profile)?
        && store.account_binding_is_current(&account)?
        && store.credentials(&account)?.is_some()
    {
        Ok(SourceEligibility::Available(account))
    } else {
        Ok(SourceEligibility::Changed)
    }
}

fn source_profile_label(provider: ProviderId, profile: &str) -> String {
    let service = provider.display_name();
    if profile.trim().is_empty() {
        service.to_owned()
    } else {
        format!("{service} · {profile}")
    }
}

impl MainView {
    pub(super) fn ensure_sound_settings(&mut self, cx: &mut Context<Self>) {
        let sound = &self.sound_settings;
        if sound.preferences.is_none() && sound.task.is_none() && sound.pending.is_none() {
            self.load_sound_settings(cx);
        }
    }

    pub(in crate::ui) fn load_sound_settings(&mut self, cx: &mut Context<Self>) {
        self.run_sound_settings(Work::Load, cx);
        self.refresh_sound_source_accounts(cx);
    }

    pub(in crate::ui) fn refresh_sound_source_accounts(&mut self, cx: &mut Context<Self>) {
        if self.sound_settings.source_accounts_query.is_some() {
            self.sound_settings.source_accounts_dirty = true;
            return;
        }
        let visible: Vec<_> = self
            .state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts)
            .filter(|account| SourcePriority::supports_provider(account.provider))
            .cloned()
            .collect();
        self.sound_settings.source_accounts_query = Some(cx.spawn(async move |view, cx| {
            let accounts = crate::runtime::database()
                .spawn(move || {
                    let mut accounts = BTreeMap::new();
                    if let Ok(store) = Store::open_default() {
                        for summary in visible {
                            if let Ok(SourceEligibility::Available(account)) =
                                source_eligibility(&store, summary.provider, &summary.profile.id)
                            {
                                accounts.insert(summary.provider, account);
                            }
                        }
                    }
                    accounts
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.sound_settings.source_accounts_query = None;
                if std::mem::take(&mut view.sound_settings.source_accounts_dirty) {
                    view.refresh_sound_source_accounts(cx);
                    return;
                }
                view.sound_settings.source_accounts = accounts;
                cx.notify();
            });
        }));
    }

    #[cfg(all(windows, feature = "capture"))]
    pub fn load_sound_settings_for_capture(&mut self, cx: &mut Context<Self>) {
        self.load_sound_settings(cx);
    }

    #[cfg(all(windows, feature = "capture"))]
    pub fn prefer_uncensored_for_capture(&self) -> Option<bool> {
        self.sound_settings
            .preferences
            .as_ref()
            .map(|preferences| preferences.prefer_uncensored)
    }

    fn save_sound_settings(&mut self, preferences: SoundPreferences, cx: &mut Context<Self>) {
        if !self.sound_settings.controls_enabled() {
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
            self.run_sound_settings(Work::Save(preferences, None), cx);
        }
    }

    fn save_source_priority(&mut self, draft: SourceDraft, cx: &mut Context<Self>) {
        if !self.sound_settings.controls_enabled() || self.state.has_pending_account_change() {
            return;
        }
        if let Some(provider) = draft.priority.provider()
            && (draft.profile().is_none()
                || self.connected_provider_profile(provider) != draft.profile())
        {
            self.sound_settings.failed_source = None;
            self.sound_settings.error =
                Some(crate::tr!("settings.audio-source-profile-unavailable").into());
            cx.notify();
            return;
        }
        let Some(mut preferences) = self.sound_settings.preferences.clone() else {
            return;
        };
        preferences.set_source_priority(draft.priority, draft.profile().map(str::to_owned));
        if let Err(error) = preferences.validate() {
            self.sound_settings.error = Some(error.into());
            cx.notify();
            return;
        }
        if self.sound_settings.preferences.as_ref() == Some(&preferences) {
            self.sound_settings.error = None;
            self.sound_settings.failed_source = None;
            cx.notify();
            return;
        }
        self.sound_settings.pending_source = Some(draft.clone());
        self.sound_settings.failed_source = None;
        self.run_sound_settings(Work::Save(preferences, Some(draft)), cx);
    }

    fn run_sound_settings(&mut self, work: Work, cx: &mut Context<Self>) {
        if self.sound_settings.task.is_some() {
            return;
        }
        let loading = matches!(&work, Work::Load);
        self.sound_settings.saving = !loading;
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
                        view.sound_settings.pending_source = None;
                        view.sound_settings.failed_source = None;
                        view.sound_settings.reread_required = false;
                    }
                    Ok(Completed::Pending(receipt)) => view.sound_settings.pending = Some(receipt),
                    Ok(Completed::SourceChanged) => {
                        view.sound_settings.pending_source = None;
                        view.sound_settings.failed_source = None;
                        view.sound_settings.error =
                            Some(crate::tr!("settings.audio-source-profile-unavailable").into());
                        view.refresh_sound_source_accounts(cx);
                    }
                    Ok(Completed::ConfirmedSourceNeedsRead) => {
                        view.sound_settings.reread_required = true;
                        view.sound_settings.error =
                            Some(crate::tr!("settings.sound.load-failed").into());
                    }
                    Err(_) => {
                        if !view.sound_settings.reread_required {
                            let source = view.sound_settings.pending_source.take();
                            view.sound_settings.failed_source = source;
                        }
                        view.sound_settings.error = Some(
                            if loading {
                                crate::tr!("settings.sound.load-failed")
                            } else {
                                crate::tr!("settings.sound.save-failed")
                            }
                            .into(),
                        );
                    }
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn sound_settings(
        &self,
        interactive: bool,
        advanced: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let settings = &self.sound_settings;
        let enabled = interactive && settings.controls_enabled();
        let glass = self.glass_controls(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(space::MD))
            .when_some(settings.preferences.as_ref(), |section, preferences| {
                if advanced {
                    return section
                        .child(self.sound_signal_summary(cx))
                        .child(self.source_priority_setting(preferences, enabled, glass, cx))
                        .child(self.playback_policy_settings(preferences, enabled, glass, cx));
                }
                section
                    .child(presentation::intro(
                        crate::tr!("settings.sound.output-heading"),
                        crate::tr!("settings.sound.output-description"),
                        cx,
                    ))
                    .child(self.sound_device_controls(interactive, glass, window, cx))
                    .child(self.output_mode_setting(preferences, enabled, glass, cx))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(space::MD))
                            .border_t_1()
                            .border_color(theme(cx).border())
                            .pt(px(space::LG))
                            .child(presentation::intro(
                                crate::tr!("settings.sound.playback-heading"),
                                crate::tr!("settings.sound.playback-description"),
                                cx,
                            ))
                            .child(self.playback_quality_setting(preferences, enabled, glass, cx))
                            .child(self.transition_settings(preferences, enabled, glass, cx))
                            .child(self.normalization_setting(preferences, enabled, glass, cx))
                            .child(self.uncensored_setting(preferences, enabled, glass, cx)),
                    )
                    .child(
                        div()
                            .w_full()
                            .border_t_1()
                            .border_color(theme(cx).border())
                            .pt(px(space::LG))
                            .child(self.equalizer_settings(
                                preferences,
                                enabled,
                                interactive,
                                glass,
                                cx,
                            )),
                    )
            })
            .when(
                settings.preferences.is_none() && settings.task.is_some(),
                |section| {
                    section.child(loading_state(
                        "sound-settings-loading",
                        crate::tr!("settings.sound-loading"),
                        cx,
                    ))
                },
            )
            .when(
                (settings.preferences.is_none() || settings.reread_required)
                    && settings.error.is_some(),
                |section| {
                    let can_reload = interactive && settings.task.is_none();
                    section.child(
                        option(
                            glass,
                            "sound-settings-load",
                            crate::tr!("action.retry-load"),
                            1_101,
                            None,
                            can_reload,
                        )
                        .when(can_reload, |row| {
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
            .when_some(settings.failed_source.as_ref(), |section, draft| {
                let draft = draft.clone();
                section.child(
                    option(
                        glass,
                        "sound-source-priority-retry",
                        crate::tr!("action.retry-save"),
                        1_144,
                        None,
                        enabled,
                    )
                    .when(enabled, |row| {
                        row.on_activate(cx.listener(move |view, _, _, cx| {
                            view.save_source_priority(draft.clone(), cx);
                        }))
                    }),
                )
            })
            .when(settings.saving, |section| {
                section.child(presentation::state(
                    "sound-settings-saving",
                    crate::tr!("settings.sound.saving"),
                    StateTone::Neutral,
                    cx,
                ))
            })
            .when_some(settings.error.as_deref(), |section, error| {
                section.child(presentation::state(
                    "sound-settings-error",
                    error.to_owned(),
                    StateTone::Error,
                    cx,
                ))
            })
    }

    fn sound_device_controls(
        &self,
        interactive: bool,
        glass: Material,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let player = self.player.read(cx);
        let Some((current, devices)) = player.settings_audio_devices() else {
            return presentation::stack().child(presentation::state(
                "sound-active-device",
                crate::tr!("player.system-output-unavailable"),
                StateTone::Caution,
                cx,
            ));
        };
        let current_label = devices
            .iter()
            .find(|device| device.id == current)
            .map(|device| device.label.as_str())
            .or_else(|| {
                self.player_snapshot
                    .equalizer_output
                    .as_ref()
                    .filter(|device| device.id == current)
                    .map(|device| device.label.as_str())
            });
        let value =
            current_label.unwrap_or_else(|| crate::tr!("settings.sound.output-unconfirmed"));
        let ids = devices
            .iter()
            .map(|device| device.id.clone())
            .collect::<Vec<_>>();
        let mut row = presentation::actions();
        if !devices.is_empty() {
            row = row.child(
                self.sound_settings.devices.view(
                    SelectLabel {
                        trigger: "sound-device-select",
                        menu: "sound-device-options",
                        label: crate::tr!("player.output-device"),
                        value: value.to_owned().into(),
                        display: None,
                        enabled: interactive,
                    },
                    devices
                        .iter()
                        .map(|device| {
                            SelectChoice::new(
                                format!("sound-output-{}", device.id),
                                device.label.clone(),
                                device.id == current,
                            )
                        })
                        .collect(),
                    |view| &mut view.sound_settings.devices,
                    move |view, index, _, cx| {
                        if let Some(id) = ids.get(index).cloned() {
                            view.player.update(cx, |bar, cx| {
                                bar.command(cx, |playback| {
                                    if playback.can_select_device()
                                        && playback.devices().iter().any(|device| device.id == id)
                                        && playback.audio_device() != id
                                    {
                                        playback.select_device(id);
                                    }
                                });
                            });
                        }
                    },
                    glass,
                    !self.reduced_motion && !self.fluid_high_contrast(cx),
                    window,
                    cx,
                ),
            );
        }
        let refresh = option(
            glass,
            "sound-device-refresh",
            crate::tr!("settings.sound.refresh-devices"),
            1_094,
            None,
            interactive,
        )
        .when(interactive, |item| {
            item.on_activate(cx.listener(|view, _, _, cx| {
                view.player
                    .update(cx, |bar, cx| bar.command(cx, Playback::request_devices));
            }))
        });
        presentation::stack()
            .child(presentation::state(
                "sound-active-device",
                current_label.map_or_else(
                    || crate::tr!("settings.sound.output-unconfirmed").to_owned(),
                    |name| crate::trf!("settings.sound.output-device", name),
                ),
                StateTone::Neutral,
                cx,
            ))
            .child(row.child(refresh))
    }

    fn sound_signal_summary(&self, cx: &Context<Self>) -> Div {
        let (source, details) = self.player.read(cx).sound_report();
        let signal = [
            (
                crate::tr!("settings.sound.detected-source"),
                source.map(|source| source.label().to_owned()),
            ),
            (
                crate::tr!("settings.sound.detected-quality"),
                details.quality.as_ref().map(|quality| quality.label()),
            ),
            (
                crate::tr!("player.decoded-signal"),
                details.decoded_signal.as_ref().map(|format| format.label()),
            ),
            (
                crate::tr!("player.output-signal"),
                details.output_signal.as_ref().map(|format| format.label()),
            ),
        ];
        let visible = signal.iter().any(|(_, value)| value.is_some());
        presentation::stack()
            .when(!visible, |section| {
                section.child(presentation::note(
                    crate::tr!("settings.sound.signal-unreported"),
                    cx,
                ))
            })
            .children(signal.into_iter().filter_map(|(label, value)| {
                value.map(|value| presentation::note(format!("{label}: {value}"), cx))
            }))
    }

    fn source_priority_setting(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let label = crate::tr!("settings.audio-source-priority");
        let selected = preferences.source_priority;
        let strict = matches!(selected, SourcePriority::StrictProvider(_))
            || matches!(selected, SourcePriority::PreferProvider(_))
                && !preferences.playback.fallback;
        let stored_profile = preferences.source_profile.as_deref();
        let enabled = enabled && !self.state.has_pending_account_change();
        let accounts = self
            .sound_settings
            .source_accounts
            .values()
            .filter(|account| {
                self.connected_provider_profile(account.provider)
                    == Some(account.profile.id.as_str())
            });
        let active = match selected.provider() {
            Some(provider) => accounts.clone().find(|account| {
                account.provider == provider
                    && Some(account.profile.id.as_str()) == stored_profile
                    && SourcePriority::supports_provider(provider)
            }),
            _ => None,
        };
        let choices = [
            (
                "auto",
                crate::tr!("settings.audio-source-auto"),
                SourcePriority::Automatic,
            ),
            (
                "original",
                crate::tr!("settings.audio-source-original"),
                SourcePriority::Original,
            ),
            (
                "ordered",
                crate::tr!("settings.audio-source-ordered"),
                SourcePriority::Ordered,
            ),
            (
                "internal",
                crate::tr!("settings.prefer-internal-audio"),
                SourcePriority::PreferInternal,
            ),
            (
                "quality",
                crate::tr!("settings.audio-source-quality"),
                SourcePriority::PreferQuality,
            ),
            (
                "local",
                crate::tr!("settings.audio-source-local"),
                SourcePriority::PreferLocal,
            ),
        ]
        .into_iter()
        .map(|(id, label, priority)| (id.to_owned(), label.to_owned(), priority, None));
        let providers = accounts
            .filter(|account| SourcePriority::supports_provider(account.provider))
            .flat_map(|account| {
                let provider = account.provider;
                let profile = source_profile_label(provider, &account.profile.name);
                [
                    (
                        provider.as_str().to_owned(),
                        crate::trf!("settings.audio-source-prefer-profile", profile = profile),
                        SourcePriority::PreferProvider(provider),
                        Some(account.clone()),
                    ),
                    (
                        format!("strict-{}", provider.as_str()),
                        crate::trf!("settings.audio-source-strict", profile = profile),
                        SourcePriority::StrictProvider(provider),
                        Some(account.clone()),
                    ),
                ]
            });
        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(heading(label, 18.))
            .child(
                div()
                    .id("sound-source-priority")
                    .role(Role::Group)
                    .aria_label(label)
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        choices
                            .chain(providers)
                            .map(|(id, label, priority, account)| {
                                let draft = SourceDraft {
                                    priority,
                                    account,
                                    label,
                                };
                                let selected =
                                    selected == priority && stored_profile == draft.profile();
                                option(
                                    glass,
                                    format!("sound-source-priority-{id}"),
                                    draft.label.clone(),
                                    1_104,
                                    Some(selected),
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        view.save_source_priority(draft.clone(), cx);
                                    }))
                                })
                            }),
                    ),
            )
            .child(presentation::note(
                crate::tr!("settings.audio-source-next"),
                cx,
            ))
            .child(presentation::note(
                crate::tr!("settings.audio-source-manual"),
                cx,
            ))
            .when(strict, |section| {
                section.child(presentation::note(
                    crate::tr!("settings.audio-source-strict-summary"),
                    cx,
                ))
            })
            .when_some(
                self.sound_settings.pending_source.as_ref(),
                |section, draft| {
                    section.child(presentation::state(
                        "sound-source-priority-pending",
                        if self.sound_settings.reread_required {
                            crate::trf!("settings.audio-source-verifying", source = draft.label)
                        } else {
                            crate::trf!("settings.audio-source-saving", source = draft.label)
                        },
                        StateTone::Caution,
                        cx,
                    ))
                },
            )
            .when_some(
                selected.provider().filter(|_| active.is_none()),
                |section, provider| {
                    let text = if strict {
                        crate::trf!(
                            "settings.audio-source-strict-unavailable",
                            provider = provider.display_name()
                        )
                    } else {
                        crate::trf!(
                            "settings.audio-source-unavailable",
                            provider = provider.display_name()
                        )
                    };
                    section.child(presentation::state(
                        "sound-source-priority-unavailable",
                        text,
                        StateTone::Caution,
                        cx,
                    ))
                },
            )
    }

    fn output_mode_setting(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let label = crate::tr!("settings.output-mode");
        let description = crate::tr!("settings.output-mode-description");
        let choices = [
            (
                "shared",
                crate::tr!("settings.output-shared"),
                OutputMode::Shared,
            ),
            (
                "exclusive",
                crate::tr!("settings.output-exclusive"),
                OutputMode::Exclusive,
            ),
            (
                "bit-perfect",
                crate::tr!("settings.output-bit-perfect"),
                OutputMode::BitPerfect,
            ),
        ];
        let capabilities = self.player.read(cx).playback_capabilities();
        let confirmation = match preferences.output_mode {
            OutputMode::Shared => None,
            OutputMode::BitPerfect => Some((
                capabilities.bit_perfect,
                "settings.output-bit-perfect-confirmed",
                "settings.output-bit-perfect-unavailable",
            )),
            OutputMode::Exclusive => Some((
                capabilities.exclusive,
                "settings.output-exclusive-confirmed",
                "settings.output-exclusive-unavailable",
            )),
        };
        let selected = preferences.output_mode;
        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(heading(label, 18.))
            .child(
                div()
                    .id("sound-output-mode")
                    .role(Role::Group)
                    .aria_label(label)
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        choices
                            .into_iter()
                            .enumerate()
                            .map(|(index, (id, label, mode))| {
                                option(
                                    glass,
                                    format!("sound-output-mode-{id}"),
                                    label,
                                    1_101 + index as isize,
                                    Some(selected == mode),
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        if let Some(mut preferences) =
                                            view.sound_settings.preferences.clone()
                                        {
                                            preferences.output_mode = mode;
                                            view.save_sound_settings(preferences, cx);
                                        }
                                    }))
                                })
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(px(text::METADATA))
                    .text_color(secondary())
                    .child(description),
            )
            .when_some(confirmation, |section, (support, yes, no)| {
                let (key, tone) = match support {
                    AudioSupport::Available => (yes, StateTone::Good),
                    AudioSupport::Unavailable => (no, StateTone::Caution),
                    AudioSupport::Unknown => {
                        ("settings.sound.mode-unconfirmed", StateTone::Neutral)
                    }
                };
                section.child(presentation::state(
                    "sound-output-mode-confirmation",
                    crate::localization::text(key),
                    tone,
                    cx,
                ))
            })
    }

    fn normalization_setting(
        &self,
        preferences: &SoundPreferences,
        interactive: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let label = crate::tr!("settings.normalization");
        let description = crate::tr!("settings.normalization-description");
        let checked = preferences.normalization == Normalization::Loudness;
        let control = button("settings-normalization", label, 1_108)
            .role(Role::Switch)
            .tab_stop(interactive)
            .aria_toggled(Toggled::from(checked))
            .aria_description(description)
            .min_h(px(size::SM))
            .gap(px(space::SM))
            .px(px(space::XS))
            .rounded(px(radius::CONTROL))
            .text_size(px(text::METADATA))
            .child(label)
            .child(
                Switch::new("settings-normalization-switch")
                    .size(Size::Sm)
                    .color(switch_color(glass))
                    .checked(checked)
                    .disabled(!interactive),
            )
            .when(interactive, |control| {
                control.on_activate(cx.listener(move |view, _, _, cx| {
                    if let Some(mut preferences) = view.sound_settings.preferences.clone() {
                        preferences.normalization = if checked {
                            Normalization::Off
                        } else {
                            Normalization::Loudness
                        };
                        view.save_sound_settings(preferences, cx);
                    }
                }))
            });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::XS))
            .child(glass.paint_enabled(control, Tone::Quiet, interactive))
            .child(
                div()
                    .text_size(px(text::METADATA))
                    .text_color(secondary())
                    .child(description),
            )
    }

    fn uncensored_setting(
        &self,
        preferences: &SoundPreferences,
        interactive: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let label = crate::tr!("settings.prefer-uncensored");
        let description = crate::tr!("settings.prefer-uncensored-description");
        let checked = preferences.prefer_uncensored;
        let control = button("settings-prefer-uncensored", label, 1_110)
            .role(Role::Switch)
            .tab_stop(interactive)
            .aria_toggled(Toggled::from(checked))
            .aria_description(description)
            .min_h(px(size::SM))
            .gap(px(space::SM))
            .px(px(space::XS))
            .rounded(px(radius::CONTROL))
            .text_size(px(text::METADATA))
            .child(label)
            .child(
                Switch::new("settings-prefer-uncensored-switch")
                    .size(Size::Sm)
                    .color(switch_color(glass))
                    .checked(checked)
                    .disabled(!interactive),
            )
            .when(interactive, |control| {
                control.on_activate(cx.listener(|view, _, _, cx| {
                    if let Some(mut preferences) = view.sound_settings.preferences.clone() {
                        preferences.prefer_uncensored = !preferences.prefer_uncensored;
                        view.save_sound_settings(preferences, cx);
                    }
                }))
            });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::XS))
            .child(glass.paint_enabled(control, Tone::Quiet, interactive))
            .child(
                div()
                    .text_size(px(text::METADATA))
                    .text_color(secondary())
                    .child(description),
            )
    }

    fn playback_quality_setting(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("settings.playback.quality"),
                crate::tr!("settings.playback.quality-help"),
                cx,
            ))
            .child(
                presentation::actions().children(
                    [
                        (
                            false,
                            "settings-playback-quality-auto",
                            crate::tr!("settings.playback.quality-auto"),
                        ),
                        (
                            true,
                            "settings-playback-quality-economy",
                            crate::tr!("settings.playback.quality-economy"),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (choice, id, label))| {
                        option(
                            glass,
                            id,
                            label,
                            1_119 + index as isize,
                            Some(preferences.playback.economical_streaming == choice),
                            enabled,
                        )
                        .when(enabled, |row| {
                            row.on_activate(cx.listener(move |view, _, _, cx| {
                                if let Some(mut preferences) =
                                    view.sound_settings.preferences.clone()
                                {
                                    preferences.playback.economical_streaming = choice;
                                    view.save_sound_settings(preferences, cx);
                                }
                            }))
                        })
                    }),
                ),
            )
    }

    fn transition_settings(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let options = preferences.transitions;
        let bypass = preferences.output_mode.bypasses_dsp();
        let live_normalizer = preferences.normalization == Normalization::Loudness;
        let replay_enabled = enabled && !bypass && !live_normalizer;
        let mix_enabled = enabled && !preferences.output_mode.exclusive();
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
                                    1_106,
                                    Some(options.replay_gain == mode),
                                    replay_enabled,
                                )
                                .when(replay_enabled, |row| {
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
            .when(bypass || live_normalizer, |section| {
                section.child(status(
                    "sound-replaygain-inactive",
                    if bypass {
                        crate::tr!("settings.replaygain-bitperfect")
                    } else {
                        crate::tr!("settings.replaygain-loudnorm")
                    },
                ))
            })
            .child(heading(crate::tr!("settings.crossfade"), 18.))
            .child(
                div()
                    .id("sound-crossfade")
                    .role(Role::Group)
                    .aria_label(crate::tr!("settings.crossfade-duration"))
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children([0, 3, 6, 9, 12].into_iter().map(|seconds| {
                        let label = if seconds == 0 {
                            crate::tr!("settings.off-short").into()
                        } else {
                            crate::trf!("units.seconds", seconds)
                        };
                        option(
                            glass,
                            format!("crossfade-{seconds}"),
                            label,
                            1_107,
                            Some(options.crossfade_secs == seconds),
                            mix_enabled,
                        )
                        .when(mix_enabled, |row| {
                            row.on_activate(cx.listener(move |view, _, _, cx| {
                                if let Some(mut preferences) =
                                    view.sound_settings.preferences.clone()
                                {
                                    preferences.transitions.crossfade_secs = seconds;
                                    view.save_sound_settings(preferences, cx);
                                }
                            }))
                        })
                    })),
            )
            .when(preferences.output_mode.exclusive(), |section| {
                section.child(status(
                    "sound-crossfade-inactive",
                    crate::tr!("settings.crossfade-shared"),
                ))
            })
    }
}

fn primary_option(
    glass: Material,
    id: &'static str,
    label: &'static str,
    order: isize,
    enabled: bool,
) -> Stateful<Div> {
    let variant = ControlVariant::PrimaryButton;
    let state = ControlState {
        disabled: !enabled,
        ..ControlState::default()
    };
    let control = variant.with_density(
        button(id, label, order)
            .text_size(px(text::METADATA))
            .child(label),
        ControlDensity::Standard,
    );
    control_availability(variant.paint(control, glass, state), state)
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
