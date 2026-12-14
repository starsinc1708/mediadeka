use gpui::{App, Context, Div, Global, PromptButton, PromptLevel, Task, Window, div, prelude::*};
use guise::{Button, Size, Variant};

use crate::{
    runtime::{Priority, disk},
    storage::{
        Store,
        cache::{MeasuredBytes, OfflineStorageUsage},
    },
    ui::{
        MainView,
        components::{
            artwork::{
                ArtworkClearStatus, artwork_cache_budget, artwork_clear_status, artwork_disk_usage,
            },
            glass_control::Material,
        },
        design_system::controls::ControlVariant,
    },
};

use super::presentation::{self, Tone};

#[derive(Clone, Copy, Default)]
struct Reading {
    usage: OfflineStorageUsage,
    artwork: MeasuredBytes,
}

impl Reading {
    fn complete(self) -> bool {
        [
            self.usage.audio_downloads,
            self.usage.audio_cache,
            self.artwork,
            self.usage.catalog_details,
            self.usage.catalog_playlists,
            self.usage.other_catalog,
            self.usage.lyrics,
            self.usage.references,
            self.usage.local_tags,
        ]
        .into_iter()
        .all(MeasuredBytes::is_complete)
    }
}

#[derive(Default)]
struct Overview {
    last: Option<Reading>,
    task: Option<Task<()>>,
    dirty: bool,
}

impl Global for Overview {}

pub(in crate::ui) fn refresh(cx: &mut App) {
    if let Some(overview) = cx.try_global::<Overview>()
        && overview.task.is_some()
    {
        cx.default_global::<Overview>().dirty = true;
        return;
    }
    let task = cx.spawn(async move |cx| {
        let reading = disk()
            .spawn_with(Priority::Background, || {
                let Ok(profile) = Store::profile_directory() else {
                    return Reading::default();
                };
                Reading {
                    usage: OfflineStorageUsage::read(&profile).unwrap_or_default(),
                    artwork: artwork_disk_usage(&profile)
                        .map_or(MeasuredBytes::Unknown, MeasuredBytes::Complete),
                }
            })
            .await;
        cx.update(|cx| {
            let overview = cx.default_global::<Overview>();
            overview.last = Some(reading);
            overview.task = None;
            let repeat = std::mem::take(&mut overview.dirty);
            if repeat {
                refresh(cx);
            } else {
                cx.refresh_windows();
            }
        });
    });
    cx.default_global::<Overview>().task = Some(task);
    cx.refresh_windows();
}

pub(super) fn confirm_clear(
    action: &'static str,
    scope: &'static str,
    window: &mut Window,
    cx: &mut Context<MainView>,
    clear: impl FnOnce(&mut MainView, &mut Context<MainView>) + 'static,
) {
    let choice = window.prompt(
        PromptLevel::Warning,
        action,
        Some(scope),
        &[
            PromptButton::cancel(crate::tr!("action.cancel")),
            PromptButton::ok(action),
        ],
        cx,
    );
    cx.spawn(async move |view, cx| {
        if let Ok(1) = choice.await {
            let _ = view.update(cx, |view, cx| {
                if view.workspace.on_settings() && view.shutdown_window.is_none() {
                    clear(view, cx);
                }
            });
        }
    })
    .detach();
}

pub(super) fn section(
    interactive: bool,
    advanced: bool,
    glass: Material,
    cx: &Context<MainView>,
) -> Div {
    let overview = cx.try_global::<Overview>();
    let last = overview.and_then(|overview| overview.last);
    let loading = overview.is_none_or(|overview| overview.task.is_some());
    let reading = last.unwrap_or_default();
    let usage = reading.usage;
    let artwork = if artwork_clear_status(cx) == ArtworkClearStatus::Clearing {
        MeasuredBytes::Unknown
    } else {
        reading.artwork
    };
    let feedback = if loading {
        Some((crate::tr!("settings.storage.measuring"), Tone::Neutral))
    } else if !reading.complete() {
        Some((crate::tr!("settings.storage.partial"), Tone::Caution))
    } else {
        None
    };
    let rows = [
        (
            crate::tr!("settings.storage.downloads"),
            usage.audio_downloads,
            None,
        ),
        (
            crate::tr!("settings.storage.audio-cache"),
            usage.audio_cache,
            None,
        ),
        (
            crate::tr!("settings.artwork.heading"),
            artwork,
            Some(artwork_cache_budget()),
        ),
        (
            crate::tr!("settings.storage.catalog-details"),
            usage.catalog_details,
            Some(OfflineStorageUsage::CATALOG_DETAILS_LIMIT),
        ),
        (
            crate::tr!("settings.storage.catalog-playlists"),
            usage.catalog_playlists,
            Some(OfflineStorageUsage::CATALOG_PLAYLISTS_LIMIT),
        ),
        (
            crate::tr!("settings.storage.other-catalog"),
            usage.other_catalog,
            None,
        ),
        (
            crate::tr!("settings.storage.lyrics"),
            usage.lyrics,
            Some(OfflineStorageUsage::LYRICS_LIMIT),
        ),
        (
            crate::tr!("settings.storage.references"),
            usage.references,
            None,
        ),
        (
            crate::tr!("settings.storage.local-tags"),
            usage.local_tags,
            Some(OfflineStorageUsage::LOCAL_TAGS_LIMIT),
        ),
    ];
    presentation::stack()
        .when(advanced, |section| {
            section
                .child(presentation::intro(
                    crate::tr!("settings.storage.usage"),
                    crate::tr!("settings.storage.description"),
                    cx,
                ))
                .child(presentation::note(
                    crate::trf!(
                        "settings.storage.audio-limit",
                        limit = bytes(OfflineStorageUsage::AUDIO_LIMIT)
                    ),
                    cx,
                ))
        })
        .children(
            rows.into_iter()
                .take(if advanced { rows.len() } else { 1 })
                .map(|(label, value, limit)| {
                    let value = match value {
                        MeasuredBytes::Unknown if loading && last.is_none() => {
                            crate::tr!("settings.storage.pending").to_owned()
                        }
                        MeasuredBytes::Unknown => crate::tr!("settings.storage.unknown").to_owned(),
                        MeasuredBytes::Complete(value) => bytes(value),
                        MeasuredBytes::Partial(value) => {
                            crate::trf!("settings.storage.lower-bound", size = bytes(value))
                        }
                    };
                    let value = if let Some(limit) = limit {
                        crate::trf!(
                            "settings.storage.usage-limit",
                            size = value,
                            limit = bytes(limit)
                        )
                    } else {
                        value
                    };
                    presentation::actions()
                        .justify_between()
                        .child(div().min_w_0().child(label))
                        .child(presentation::note(value, cx))
                }),
        )
        .child(
            presentation::actions()
                .child(
                    ControlVariant::SecondaryButton
                        .text_button(
                            Button::new(
                                "settings-storage-refresh",
                                crate::tr!("settings.storage.refresh"),
                            )
                            .variant(Variant::Default)
                            .size(Size::Xs)
                            .tab_order(707)
                            .disabled(!interactive || loading),
                            glass,
                        )
                        .on_click(|_, _, cx| refresh(cx)),
                )
                .when_some(feedback, |row, (label, tone)| {
                    row.child(presentation::state(
                        "settings-storage-status",
                        label,
                        tone,
                        cx,
                    ))
                }),
        )
}

pub(super) fn bytes(value: u64) -> String {
    let locale = crate::localization::active();
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    if value >= GIB {
        crate::trf!(
            "units.gib",
            value = locale.decimal(value as f64 / GIB as f64, 2)
        )
    } else if value >= MIB {
        crate::trf!(
            "units.mib",
            value = locale.decimal(value as f64 / MIB as f64, 2)
        )
    } else if value >= KIB {
        crate::trf!(
            "units.kib",
            value = locale.decimal(value as f64 / KIB as f64, 1)
        )
    } else {
        crate::trf!("units.bytes", value = locale.integer(value))
    }
}
