mod work;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{AppContext as _, Context, Div, Entity, Task, prelude::*};
use guise::{Size, TextInput};

use super::{
    integrations::action,
    presentation::{self, Tone},
};
use crate::{
    storage::lidarr::{LidarrConfig, LidarrSetup},
    ui::{MainView, design_system::controls::ControlVariant, workspace::Route},
};
use work::Work;

pub(in crate::ui) struct LidarrSettings {
    server: Entity<TextInput>,
    key: Entity<TextInput>,
    remote: Entity<TextInput>,
    local: Entity<TextInput>,
    epoch: Option<i64>,
    configured: bool,
    mapped: bool,
    note: Option<(String, Tone)>,
    task: Option<Task<()>>,
    sync_stop: Option<Arc<AtomicBool>>,
}

impl LidarrSettings {
    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        let mut field = |id: &'static str, label: &'static str, order, password, limit| {
            cx.new(|cx| {
                TextInput::new(cx)
                    .id(id)
                    .label(label)
                    .accessible_name(label)
                    .size(Size::Sm)
                    .tab_order(order)
                    .password(password)
                    .max_length(limit)
            })
        };
        Self {
            server: field(
                "lidarr-server",
                crate::tr!("settings.lidarr.server"),
                790,
                false,
                2048,
            ),
            key: field(
                "lidarr-key",
                crate::tr!("settings.lidarr.key"),
                791,
                true,
                512,
            ),
            remote: field(
                "lidarr-remote-root",
                crate::tr!("settings.lidarr.remote"),
                792,
                false,
                4096,
            ),
            local: field(
                "lidarr-local-root",
                crate::tr!("settings.lidarr.local"),
                793,
                false,
                4096,
            ),
            epoch: None,
            configured: false,
            mapped: false,
            note: None,
            task: None,
            sync_stop: None,
        }
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.task.is_some()
    }

    pub(in crate::ui) fn cancel_import(&self) {
        if let Some(stop) = &self.sync_stop {
            stop.store(true, Ordering::Release);
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        for (input, label) in [
            (&self.server, crate::tr!("settings.lidarr.server")),
            (&self.key, crate::tr!("settings.lidarr.key")),
            (&self.remote, crate::tr!("settings.lidarr.remote")),
            (&self.local, crate::tr!("settings.lidarr.local")),
        ] {
            input.update(cx, |field, cx| field.set_label(label, cx));
        }
    }

    fn set_config(&mut self, config: Option<&LidarrConfig>, cx: &mut Context<MainView>) {
        self.configured = config.is_some();
        self.mapped = config.is_some_and(|c| c.local_root.is_some() && c.remote_root.is_some());
        for (field, value) in [
            (&self.server, config.map(|c| c.server.as_str())),
            (&self.remote, config.and_then(|c| c.remote_root.as_deref())),
            (
                &self.local,
                config
                    .and_then(|c| c.local_root.as_deref())
                    .and_then(|p| p.to_str()),
            ),
        ] {
            field.update(cx, |input, cx| {
                input.set_text(value.unwrap_or_default(), cx)
            });
        }
    }
}

impl Drop for LidarrSettings {
    fn drop(&mut self) {
        self.cancel_import();
    }
}

impl MainView {
    pub(in crate::ui) fn clear_lidarr_key(&mut self, cx: &mut Context<Self>) {
        self.lidarr_settings
            .key
            .update(cx, |field, cx| field.set_text("", cx));
    }

    pub(in crate::ui) fn load_lidarr_settings(&mut self, cx: &mut Context<Self>) {
        if self.lidarr_settings.epoch.is_none() {
            self.run_lidarr(Work::Load, cx);
        }
    }

    fn save_lidarr_settings(&mut self, epoch: i64, cx: &mut Context<Self>) {
        let s = &self.lidarr_settings;
        let server = s.server.read(cx).text().trim().to_owned();
        let key = s.key.read(cx).text();
        let remote = s.remote.read(cx).text();
        let local = s.local.read(cx).text();
        let remote_root = (!remote.trim().is_empty()).then(|| remote.trim().to_owned());
        let local_root = (!local.trim().is_empty()).then(|| PathBuf::from(local.trim()));
        if remote_root.is_some() != local_root.is_some()
            || local_root.as_ref().is_some_and(|p| !p.is_absolute())
        {
            self.lidarr_settings.note = Some((
                crate::tr!("settings.lidarr.invalid-mapping").into(),
                Tone::Error,
            ));
            cx.notify();
            return;
        }
        self.clear_lidarr_key(cx);
        self.run_lidarr(
            Work::Save(
                epoch,
                LidarrSetup {
                    server,
                    api_key: key,
                    remote_root,
                    local_root,
                },
            ),
            cx,
        );
    }

    fn run_lidarr(&mut self, work: Work, cx: &mut Context<Self>) {
        if self.lidarr_settings.task.is_some() {
            return;
        }
        let changed = matches!(work, Work::Save(..) | Work::Forget(..));
        let refresh = changed || matches!(work, Work::Load);
        let imported = matches!(work, Work::Sync(_));
        let stop = Arc::new(AtomicBool::new(false));
        self.lidarr_settings.sync_stop = imported.then(|| Arc::clone(&stop));
        self.lidarr_settings.note = None;
        self.lidarr_settings.task = Some(cx.spawn(async move |view, cx| {
            let result = work.run(stop).await;
            let _ = view.update(cx, |view, cx| {
                let state = &mut view.lidarr_settings;
                state.task = None;
                state.sync_stop = None;
                match result {
                    Ok(outcome) => {
                        state.epoch = Some(outcome.epoch);
                        if refresh {
                            state.set_config(outcome.config.as_ref(), cx);
                        }
                        state.note = outcome.message.map(|m| (m, Tone::Good));
                        if imported {
                            view.refresh_local_playlists(cx);
                            view.refresh_local_folder_library(cx);
                            view.catalog_search_accounts_changed(cx);
                        }
                        if changed {
                            view.catalog_search_accounts_changed(cx);
                            if matches!(view.workspace.routes.current(), Route::PublicMusic { .. })
                            {
                                view.open_music_route(cx);
                            }
                        }
                    }
                    Err(message) => state.note = Some((message, Tone::Error)),
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn lidarr_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let s = &self.lidarr_settings;
        let glass = self.glass_controls(cx);
        let ready = interactive && s.task.is_none();
        let make = |id, name, order, enabled| {
            action(
                id,
                name,
                order,
                enabled,
                glass,
                ControlVariant::SecondaryButton,
            )
        };
        let mut body = presentation::subgroup(cx)
            .child(presentation::intro(
                "Lidarr",
                crate::tr!("settings.lidarr.description"),
                cx,
            ))
            .child(presentation::state(
                "lidarr-connection-state",
                if s.is_saving() {
                    crate::tr!("settings.lidarr.working")
                } else if s.configured {
                    crate::tr!("settings.lidarr.saved")
                } else {
                    crate::tr!("settings.disconnected")
                },
                Tone::Neutral,
                cx,
            ));
        if let Some(epoch) = s.epoch {
            let actions = presentation::actions()
                .child(
                    make(
                        "lidarr-save",
                        crate::tr!("settings.lidarr.save"),
                        794,
                        ready,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| v.save_lidarr_settings(epoch, cx))),
                )
                .when(s.configured, |row| {
                    row.child(
                        make(
                            "lidarr-verify",
                            crate::tr!("settings.lidarr.verify"),
                            795,
                            ready,
                        )
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.run_lidarr(Work::Verify(epoch), cx)),
                        ),
                    )
                    .child(
                        make(
                            "lidarr-sync",
                            crate::tr!("settings.lidarr.sync"),
                            796,
                            ready && s.mapped,
                        )
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.run_lidarr(Work::Sync(epoch), cx)),
                        ),
                    )
                    .child(
                        make(
                            "lidarr-forget",
                            crate::tr!("settings.lidarr.forget"),
                            797,
                            ready,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.clear_lidarr_key(cx);
                            v.run_lidarr(Work::Forget(epoch), cx);
                        })),
                    )
                });
            body = body
                .child(s.server.clone())
                .child(s.key.clone())
                .child(presentation::note(
                    crate::tr!("settings.lidarr.mapping-help"),
                    cx,
                ))
                .child(s.remote.clone())
                .child(s.local.clone())
                .child(actions);
        }
        if ready
            && (s.epoch.is_none()
                || s.note
                    .as_ref()
                    .is_some_and(|(_, tone)| matches!(tone, Tone::Error)))
        {
            body = body.child(
                make(
                    "lidarr-reload",
                    crate::tr!("settings.lidarr.reload"),
                    794,
                    true,
                )
                .on_click(cx.listener(|v, _, _, cx| v.run_lidarr(Work::Load, cx))),
            );
        }
        if let Some(stop) = s.sync_stop.clone() {
            body = body.child(
                make(
                    "lidarr-stop",
                    crate::tr!("settings.lidarr.stop"),
                    798,
                    interactive,
                )
                .on_click(move |_, _, _| stop.store(true, Ordering::Release)),
            );
        }
        if let Some((note, tone)) = &s.note {
            body = body.child(presentation::state(
                "lidarr-result",
                note.clone(),
                *tone,
                cx,
            ));
        }
        body
    }
}
