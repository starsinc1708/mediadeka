use gpui::{App, Context, Div, Global, Task, div, prelude::*, px};
use guise::{Button, Variant};

use crate::{
    runtime::{Priority, disk},
    storage::Store,
    ui::{
        MainView,
        components::{
            artwork::{
                ArtworkClearStatus, artwork_clear_status, artwork_disk_usage,
                clear_artwork_cache_when_finished,
            },
            glass_control::Material,
            heading,
        },
        design_system::controls::ControlVariant,
        music::status,
    },
};

use super::presentation::{self, Tone};

enum Usage {
    Unmeasured,
    Loading { _task: Task<()> },
    Measured(u64),
    Failed,
}

impl Global for Usage {}

pub(in crate::ui) fn load_usage(cx: &mut App) {
    if artwork_clear_status(cx) == ArtworkClearStatus::Clearing
        || matches!(cx.try_global::<Usage>(), Some(Usage::Loading { .. }))
    {
        return;
    }
    let task = cx.spawn(async move |cx| {
        let bytes = disk()
            .spawn_with(Priority::Background, || {
                Store::profile_directory()
                    .ok()
                    .and_then(|path| artwork_disk_usage(&path).ok())
            })
            .await;
        cx.update(|cx| {
            cx.set_global(bytes.map_or(Usage::Failed, Usage::Measured));
            cx.refresh_windows();
        });
    });
    cx.set_global(Usage::Loading { _task: task });
    cx.refresh_windows();
}

pub(super) fn section(interactive: bool, glass: Material, cx: &Context<MainView>) -> Div {
    let phase = artwork_clear_status(cx);
    let clearing = phase == ArtworkClearStatus::Clearing;
    let label = match phase {
        ArtworkClearStatus::Idle => None,
        ArtworkClearStatus::Clearing => Some(crate::tr!("settings.artwork.clearing")),
        ArtworkClearStatus::Cleared => Some(crate::tr!("settings.artwork.cleared")),
        ArtworkClearStatus::Failed => Some(crate::tr!("settings.artwork.failed")),
    };
    presentation::stack()
        .child(heading(crate::tr!("settings.artwork.heading"), 18.))
        .children(if clearing {
            None
        } else {
            usage_row(interactive, glass, cx)
        })
        .child(
            presentation::actions()
                .child(
                    ControlVariant::SecondaryButton
                        .text_button(
                            Button::new(
                                "settings-clear-artwork",
                                crate::tr!("settings.artwork.clear"),
                            )
                            .variant(Variant::Default),
                            glass,
                        )
                        .tab_order(708)
                        .disabled(!interactive || clearing)
                        .on_click(cx.listener(|_, _, _, cx| request_clear(cx))),
                )
                .when_some(label, |row, label| {
                    row.child(status("settings-clear-artwork-status", label).text_size(px(13.)))
                }),
        )
}

fn usage_row(interactive: bool, glass: Material, cx: &Context<MainView>) -> Option<Div> {
    let row = match cx.try_global::<Usage>()? {
        Usage::Unmeasured => return None,
        Usage::Loading { .. } => presentation::actions().child(presentation::state(
            "settings-artwork-usage",
            crate::tr!("settings.artwork.usage-reading"),
            Tone::Neutral,
            cx,
        )),
        Usage::Measured(bytes) => {
            let size = crate::trf!(
                "units.bytes",
                value = crate::localization::active().integer(*bytes)
            );
            presentation::note(crate::trf!("settings.artwork.usage", size), cx)
        }
        Usage::Failed => presentation::actions()
            .child(presentation::state(
                "settings-artwork-usage",
                crate::tr!("settings.artwork.usage-failed"),
                Tone::Error,
                cx,
            ))
            .child(
                ControlVariant::SecondaryButton
                    .text_button(
                        Button::new(
                            "settings-retry-artwork-usage",
                            crate::tr!("settings.artwork.usage-retry"),
                        )
                        .variant(Variant::Default),
                        glass,
                    )
                    .tab_order(707)
                    .disabled(!interactive)
                    .on_click(|_, _, cx| load_usage(cx)),
            ),
    };
    Some(row)
}

fn request_clear(cx: &mut Context<MainView>) {
    if artwork_clear_status(cx) == ArtworkClearStatus::Clearing {
        return;
    }
    cx.set_global(Usage::Unmeasured);
    let owner = cx.entity().downgrade();
    clear_artwork_cache_when_finished(cx, move |cx| {
        let _ = owner.update(cx, |view, cx| {
            if view.workspace.on_settings() {
                load_usage(cx);
            }
        });
    });
}
