use gpui::{Context, Div, prelude::*, px};
use guise::{Button, Variant};

use crate::ui::{
    MainView,
    components::{
        artwork::{ArtworkClearStatus, artwork_clear_status, clear_artwork_cache_when_finished},
        glass_control::Material,
        heading,
    },
    design_system::controls::ControlVariant,
    music::status,
};

use super::{offline_storage, presentation};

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
                        .on_click(cx.listener(|_, _, window, cx| {
                            offline_storage::confirm_clear(
                                crate::tr!("settings.artwork.clear"),
                                crate::tr!("settings.artwork.clear-scope"),
                                window,
                                cx,
                                |_, cx| request_clear(cx),
                            );
                        })),
                )
                .when_some(label, |row, label| {
                    row.child(status("settings-clear-artwork-status", label).text_size(px(13.)))
                }),
        )
}

fn request_clear(cx: &mut Context<MainView>) {
    if artwork_clear_status(cx) == ArtworkClearStatus::Clearing {
        return;
    }
    let owner = cx.entity().downgrade();
    clear_artwork_cache_when_finished(cx, move |cx| {
        let _ = owner.update(cx, |view, cx| {
            if view.workspace.on_settings() {
                offline_storage::refresh(cx);
            }
        });
    });
}
