use std::{mem::discriminant, path::PathBuf, sync::atomic::AtomicBool};

use gpui::{Context, Div, Entity, PathPromptOptions, Role, Task, Toggled, div, prelude::*, px};
use guise::{Button, Size, Switch, TextInput};

use crate::{
    runtime,
    storage::{FolderScan, ProfilePreferenceChange, ProfilePreferences, Store, StoreError},
    ui::{
        MainView,
        components::{Activate, button, glass_control::Tone as ControlTone},
        design_system::controls::{ControlVariant, switch_color},
    },
};

use super::{
    Section,
    presentation::{self, Tone},
};

pub(in crate::ui) struct ProfileControls {
    name: Entity<TextInput>,
    snapshot: Option<ProfilePreferences>,
    folders: Vec<PathBuf>,
    pending: Vec<ProfilePreferenceChange>,
    writing: bool,
    query: Option<Task<()>>,
    selecting: bool,
    read_error: bool,
    scan_status: Option<(&'static str, Tone)>,
}

impl ProfileControls {
    pub(super) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.name.update(cx, |input, cx| {
            input.set_labels("", crate::tr!("settings.profile.name"), "", cx);
        });
    }

    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        let name = cx.new(|cx| {
            TextInput::new(cx)
                .id("settings-profile-display-name")
                .accessible_name(crate::tr!("settings.profile.name"))
                .max_length(64)
                .tab_order(25)
        });
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        Self {
            name,
            snapshot: None,
            folders: Vec::new(),
            pending: Vec::new(),
            writing: false,
            query: None,
            selecting: false,
            read_error: false,
            scan_status: None,
        }
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.writing
    }

    pub(super) fn has_failed(&self) -> bool {
        !self.writing && !self.pending.is_empty()
    }

    pub(super) fn retry_blocked(&self) -> bool {
        self.has_failed() && (self.query.is_some() || self.selecting)
    }

    fn editable(&self, interactive: bool) -> bool {
        interactive && self.snapshot.is_some() && self.query.is_none() && !self.selecting
    }
}

struct Readback {
    snapshot: ProfilePreferences,
    folders: Vec<PathBuf>,
}

fn read_profile(store: &Store) -> Result<Readback, StoreError> {
    Ok(Readback {
        snapshot: store.profile_preferences()?,
        folders: store
            .connected_local_folders()?
            .into_iter()
            .map(|(_, path)| path)
            .collect(),
    })
}

fn write_profile(
    changes: Vec<ProfilePreferenceChange>,
) -> (Vec<ProfilePreferenceChange>, Result<Readback, StoreError>) {
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(error) => return (Vec::new(), Err(error)),
    };
    let completed = changes
        .into_iter()
        .filter(
            |change| match store.save_profile_preference(change.clone()) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("Не удалось сохранить параметр профиля Mediadeka: {error}");
                    false
                }
            },
        )
        .collect();
    (completed, read_profile(&store))
}

fn name_change(changes: &[ProfilePreferenceChange]) -> Option<&str> {
    changes.iter().find_map(|change| match change {
        ProfilePreferenceChange::DisplayName(name) => Some(name.as_str()),
        _ => None,
    })
}

impl MainView {
    pub(in crate::ui) fn load_profile_settings(&mut self, cx: &mut Context<Self>) {
        self.run_profile_settings(Vec::new(), cx);
    }

    pub(super) fn retry_profile_settings(&mut self, cx: &mut Context<Self>) {
        self.run_profile_settings(self.profile_controls.pending.clone(), cx);
    }

    fn save_profile_setting(&mut self, change: ProfilePreferenceChange, cx: &mut Context<Self>) {
        self.run_profile_settings(vec![change], cx);
    }

    fn run_profile_settings(
        &mut self,
        changes: Vec<ProfilePreferenceChange>,
        cx: &mut Context<Self>,
    ) {
        let controls = &mut self.profile_controls;
        if controls.query.is_some() || self.shutdown_window.is_some() {
            return;
        }
        controls.writing = !changes.is_empty();
        if controls.writing {
            self.settings_saved = false;
            controls.pending.retain(|pending| {
                changes
                    .iter()
                    .all(|change| discriminant(change) != discriminant(pending))
            });
            controls.pending.extend(changes.iter().cloned());
        }
        controls.query = Some(cx.spawn(async move |view, cx| {
            let (completed, result) = runtime::database()
                .spawn(move || write_profile(changes))
                .await;
            let _ = view.update(cx, |view, cx| {
                let controls = &mut view.profile_controls;
                let input = controls.name.read(cx).text();
                let confirmed_or_submitted_name = name_change(&controls.pending).or_else(|| {
                    controls
                        .snapshot
                        .as_ref()
                        .map(|old| old.display_name.as_str())
                });
                let has_draft = input.trim() != confirmed_or_submitted_name.unwrap_or("");

                controls.query = None;
                controls.writing = false;
                controls.read_error = result.is_err();
                controls.pending.retain(|pending| {
                    completed
                        .iter()
                        .all(|change| discriminant(change) != discriminant(pending))
                });
                match result {
                    Ok(readback) => {
                        let name = &readback.snapshot.display_name;
                        if name_change(&controls.pending).is_none() && !has_draft && &input != name
                        {
                            controls
                                .name
                                .update(cx, |input, cx| input.set_text(name, cx));
                        }
                        crate::ui::theme::set_interface_size(readback.snapshot.interface_size, cx);
                        controls.snapshot = Some(readback.snapshot);
                        controls.folders = readback.folders;
                    }
                    Err(error) => {
                        eprintln!("Не удалось прочитать параметры профиля Mediadeka: {error}")
                    }
                }
                if !completed.is_empty() {
                    view.settings_saved = true;
                }
                if completed
                    .iter()
                    .any(|change| matches!(change, ProfilePreferenceChange::AutoRefresh(_)))
                {
                    view.reload_local_folder_watch();
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn interface_size_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let controls = &self.profile_controls;
        let selected = controls
            .snapshot
            .as_ref()
            .map(|profile| profile.interface_size);
        let enabled = controls.editable(interactive);
        let choices = [
            (
                90,
                "settings-interface-small",
                crate::tr!("settings.appearance.size-small"),
            ),
            (
                100,
                "settings-interface-standard",
                crate::tr!("settings.appearance.size-standard"),
            ),
            (
                115,
                "settings-interface-large",
                crate::tr!("settings.appearance.size-large"),
            ),
        ];
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("settings.appearance.size"),
                crate::tr!("settings.appearance.size-help"),
                cx,
            ))
            .child(
                presentation::actions().children(choices.into_iter().enumerate().map(
                    |(index, (choice, id, label))| {
                        let active = Some(choice) == selected;
                        crate::ui::components::section_tab(
                            id,
                            label,
                            active,
                            914 + index as isize,
                            self.glass_controls(cx),
                        )
                        .role(Role::RadioButton)
                        .aria_toggled(if active {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .tab_stop(enabled)
                        .when(enabled, |tab| {
                            tab.on_activate(cx.listener(move |view, _, _, cx| {
                                view.save_profile_setting(
                                    ProfilePreferenceChange::InterfaceSize(choice),
                                    cx,
                                );
                            }))
                        })
                    },
                )),
            )
            .children(self.profile_read_error(interactive, cx))
    }

    pub(super) fn profile_name_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let controls = &self.profile_controls;
        let name = controls.name.read(cx).text();
        let changed = controls
            .snapshot
            .as_ref()
            .is_some_and(|profile| profile.display_name != name.trim());
        let enabled =
            controls.editable(interactive) && (changed || name_change(&controls.pending).is_some());
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("settings.profile.name"),
                crate::tr!("settings.profile.name-help"),
                cx,
            ))
            .child(
                presentation::control_row()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .min_w(px(144.))
                            .child(controls.name.clone()),
                    )
                    .child(
                        profile_button(
                            self,
                            "settings-profile-save-name",
                            crate::tr!("settings.profile.save-name"),
                            26,
                            enabled,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            let focus = view.profile_controls.name.read(cx).focus_handle();
                            window.focus(&focus, cx);
                            let name = view.profile_controls.name.read(cx).text();
                            view.save_profile_setting(
                                ProfilePreferenceChange::DisplayName(name.trim().to_owned()),
                                cx,
                            );
                        })),
                    ),
            )
            .children(self.profile_read_error(interactive, cx))
    }

    pub(super) fn library_refresh_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let controls = &self.profile_controls;
        let enabled = controls.editable(interactive);
        let automatic = controls
            .snapshot
            .as_ref()
            .is_some_and(|profile| profile.auto_refresh);
        let label = crate::tr!("settings.media-library.auto-refresh");
        presentation::stack()
            .children(
                controls
                    .folders
                    .iter()
                    .map(|path| presentation::note(path.display().to_string(), cx)),
            )
            .child(
                presentation::control_row()
                    .child(
                        self.glass_controls(cx).paint_enabled(
                            button("settings-library-auto-refresh", label, 701)
                                .role(Role::Switch)
                                .aria_toggled(if automatic {
                                    Toggled::True
                                } else {
                                    Toggled::False
                                })
                                .tab_stop(enabled)
                                .child(
                                    Switch::new("settings-library-auto-refresh-decoration")
                                        .label(label)
                                        .size(Size::Sm)
                                        .checked(automatic)
                                        .color(switch_color(self.glass_controls(cx))),
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        view.save_profile_setting(
                                            ProfilePreferenceChange::AutoRefresh(!automatic),
                                            cx,
                                        );
                                    }))
                                }),
                            ControlTone::Quiet,
                            enabled,
                        ),
                    )
                    .child(
                        profile_button(
                            self,
                            "settings-library-rescan",
                            crate::tr!("action.refresh-list"),
                            702,
                            enabled && !controls.folders.is_empty(),
                            cx,
                        )
                        .on_click(
                            cx.listener(|view, _, _, cx| view.rescan_settings_music_folders(cx)),
                        ),
                    ),
            )
            .child(self.watch_frequency_control(interactive, cx))
            .children(controls.scan_status.map(|(label, tone)| {
                presentation::state("settings-library-rescan-status", label, tone, cx)
            }))
            .children(self.profile_read_error(interactive, cx))
    }

    fn rescan_settings_music_folders(&mut self, cx: &mut Context<Self>) {
        if !self.profile_controls.editable(true) || self.shutdown_window.is_some() {
            return;
        }
        self.request_workspace_focus(self.settings_heading_focus.clone());
        self.profile_controls.scan_status =
            Some((crate::tr!("settings.media-library.scanning"), Tone::Neutral));
        self.profile_controls.query = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(|| {
                    let store = Store::open_default()?;
                    let folders = store.connected_local_folders()?;
                    let mut changed = Vec::new();
                    let mut complete = true;
                    for (id, path) in folders {
                        match store.rescan_local_folder(id, &path, &AtomicBool::new(false)) {
                            Ok(FolderScan::Changed) => changed.push(id),
                            Ok(FolderScan::Unchanged) => {}
                            Ok(FolderScan::Retry) | Err(_) => complete = false,
                        }
                    }
                    Ok::<_, StoreError>((changed, complete))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.profile_controls.query = None;
                let complete = match result {
                    Ok((changed, complete)) => {
                        view.local_folders_updated(&changed, cx);
                        complete
                    }
                    Err(error) => {
                        eprintln!("Не удалось обновить музыкальные папки Mediadeka: {error}");
                        false
                    }
                };
                view.profile_controls.scan_status = Some(if complete {
                    (
                        crate::tr!("settings.media-library.scan-complete"),
                        Tone::Good,
                    )
                } else {
                    (
                        crate::tr!("settings.media-library.scan-incomplete"),
                        Tone::Error,
                    )
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn download_location_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let controls = &self.profile_controls;
        let enabled = controls.editable(interactive);
        let folder = controls
            .snapshot
            .as_ref()
            .and_then(|profile| profile.download_folder.as_ref());
        let rate = controls
            .snapshot
            .as_ref()
            .map(|profile| profile.download_mib_per_second);
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("settings.downloads.location"),
                crate::tr!("settings.downloads.location-help"),
                cx,
            ))
            .child(presentation::note(
                folder.map_or_else(
                    || crate::tr!("settings.downloads.in-library").into(),
                    |path| path.display().to_string(),
                ),
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        profile_button(
                            self,
                            "settings-downloads-folder",
                            crate::tr!("settings.downloads.choose-folder"),
                            700,
                            enabled,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.choose_download_folder(cx))),
                    )
                    .when(folder.is_some(), |row| {
                        row.child(
                            profile_button(
                                self,
                                "settings-downloads-folder-reset",
                                crate::tr!("settings.downloads.reset-folder"),
                                701,
                                enabled,
                                cx,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.request_workspace_focus(view.settings_heading_focus.clone());
                                view.save_profile_setting(
                                    ProfilePreferenceChange::DownloadFolder(None),
                                    cx,
                                )
                            })),
                        )
                    }),
            )
            .child(presentation::intro(
                crate::tr!("settings.downloads.speed"),
                if crate::acquisition::uses_bundled_torrent_worker() {
                    crate::tr!("settings.downloads.speed-help-bundled")
                } else {
                    crate::tr!("settings.downloads.speed-help")
                },
                cx,
            ))
            .child(
                presentation::actions().children([0_u8, 1, 4].into_iter().enumerate().map(
                    |(index, choice)| {
                        let active = rate == Some(choice);
                        let tab = crate::ui::components::section_tab(
                            format!("settings-download-rate-{choice}"),
                            if choice == 0 {
                                if crate::acquisition::uses_bundled_torrent_worker() {
                                    crate::tr!("settings.downloads.default-rate")
                                } else {
                                    crate::tr!("settings.downloads.unlimited")
                                }
                            } else if choice == 1 {
                                crate::tr!("settings.downloads.rate-one")
                            } else {
                                crate::tr!("settings.downloads.rate-four")
                            },
                            active,
                            702 + index as isize,
                            self.glass_controls(cx),
                        )
                        .role(Role::RadioButton)
                        .aria_toggled(if active {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .tab_stop(enabled);
                        tab.when(enabled, |tab| {
                            tab.on_activate(cx.listener(move |view, _, _, cx| {
                                view.save_profile_setting(
                                    ProfilePreferenceChange::DownloadSpeed(choice),
                                    cx,
                                );
                            }))
                        })
                    },
                )),
            )
            .children(self.profile_read_error(interactive, cx))
    }

    fn choose_download_folder(&mut self, cx: &mut Context<Self>) {
        if !self.profile_controls.editable(true) || self.shutdown_window.is_some() {
            return;
        }
        self.request_workspace_focus(self.settings_heading_focus.clone());
        self.profile_controls.selecting = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("settings.downloads.choose-folder").into()),
        });
        cx.spawn(async move |view, cx| {
            let result = selection.await;
            let _ = view.update(cx, |view, cx| {
                view.profile_controls.selecting = false;
                if view.workspace.on_settings() && view.settings_section == Some(Section::Downloads)
                {
                    if let Ok(Ok(Some(paths))) = result
                        && let Some(path) = paths.into_iter().next()
                    {
                        view.save_profile_setting(
                            ProfilePreferenceChange::DownloadFolder(Some(path)),
                            cx,
                        );
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn profile_read_error(&self, interactive: bool, cx: &Context<Self>) -> Option<Div> {
        self.profile_controls.read_error.then(|| {
            presentation::stack()
                .child(presentation::state(
                    "settings-profile-read-error",
                    crate::tr!("settings.profile.read-error"),
                    Tone::Error,
                    cx,
                ))
                .child(
                    profile_button(
                        self,
                        "settings-profile-reload",
                        crate::tr!("action.retry-load"),
                        29,
                        interactive,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.request_workspace_focus(view.settings_heading_focus.clone());
                        view.load_profile_settings(cx);
                    })),
                )
        })
    }
}

fn profile_button(
    view: &MainView,
    id: &'static str,
    label: &'static str,
    order: isize,
    enabled: bool,
    cx: &Context<MainView>,
) -> Button {
    ControlVariant::SecondaryButton.text_button(
        Button::new(id, label)
            .size(Size::Xs)
            .tab_order(order)
            .disabled(!enabled),
        view.glass_controls(cx),
    )
}
