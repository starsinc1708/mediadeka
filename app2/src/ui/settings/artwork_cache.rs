use gpui::{App, Div, div, prelude::*, px};
use guise::{Button, Variant};

use crate::ui::{
    components::{
        artwork::{ArtworkClearStatus, artwork_clear_status, clear_artwork_cache},
        glass_control::Material,
        heading,
    },
    design_system::controls::ControlVariant,
    music::status,
};

pub(super) fn section(interactive: bool, glass: Material, cx: &App) -> Div {
    let label = match artwork_clear_status(cx) {
        ArtworkClearStatus::Idle => None,
        ArtworkClearStatus::Clearing => Some(crate::tr!("settings.artwork.clearing")),
        ArtworkClearStatus::Cleared => Some(crate::tr!("settings.artwork.cleared")),
        ArtworkClearStatus::Failed => Some(crate::tr!("settings.artwork.failed")),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(heading(crate::tr!("settings.artwork.heading"), 18.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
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
                        .disabled(!interactive)
                        .on_click(|_, _, cx| clear_artwork_cache(cx)),
                )
                .when_some(label, |row, label| {
                    row.child(status("settings-clear-artwork-status", label).text_size(px(13.)))
                }),
        )
}
