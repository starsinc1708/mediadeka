use gpui::{Context, Div, Global, Task, Window, div, prelude::*, px};
use guise::{Button, Variant};

use crate::{
    music::clear_catalog_cache,
    ui::{
        MainView,
        components::{glass_control::Material, heading},
        design_system::controls::ControlVariant,
        music::status,
    },
};

#[cfg(all(test, feature = "capture"))]
mod tests;

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Clearing,
    Cleared,
    Failed,
}

struct Operation {
    phase: Phase,
    _task: Option<Task<()>>,
}

impl Global for Operation {}

pub(super) fn section(interactive: bool, glass: Material, cx: &Context<MainView>) -> Div {
    let phase = cx
        .try_global::<Operation>()
        .map_or(Phase::Idle, |operation| operation.phase);
    let hint = match phase {
        Phase::Idle => None,
        Phase::Clearing => Some(crate::tr!("settings.catalog.clearing")),
        Phase::Cleared => Some(crate::tr!("settings.catalog.cleared")),
        Phase::Failed => Some(crate::tr!("settings.catalog.failed")),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(heading(crate::tr!("settings.catalog.heading"), 18.))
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
                                "settings-clear-catalog",
                                crate::tr!("settings.catalog.clear"),
                            )
                            .variant(Variant::Default),
                            glass,
                        )
                        .tab_order(709)
                        .disabled(!interactive || matches!(phase, Phase::Clearing))
                        .on_click(cx.listener(|_, _, window, cx| confirm_clear(window, cx))),
                )
                .when_some(hint, |row, hint| {
                    row.child(status("settings-clear-catalog-status", hint).text_size(px(13.)))
                }),
        )
}

fn confirm_clear(window: &mut Window, cx: &mut Context<MainView>) {
    super::offline_storage::confirm_clear(
        crate::tr!("settings.catalog.clear"),
        crate::tr!("settings.catalog.clear-scope"),
        window,
        cx,
        request,
    );
}

fn request(view: &mut MainView, cx: &mut Context<MainView>) {
    if cx
        .try_global::<Operation>()
        .is_some_and(|operation| matches!(operation.phase, Phase::Clearing))
    {
        return;
    }
    view.clear_music_prefetch();
    let task = cx.spawn(async move |view, cx| {
        let result = crate::runtime::disk().spawn(clear_catalog_cache).await;
        let phase = match result {
            Ok(generation) => {
                let _ = view.update(cx, |view, _| {
                    view.retire_catalog_playlists(generation);
                    view.forget_artist_discography();
                });
                Phase::Cleared
            }
            Err(_) => Phase::Failed,
        };
        cx.update(|cx| {
            cx.set_global(Operation { phase, _task: None });
            super::offline_storage::refresh(cx);
        });
    });
    cx.set_global(Operation {
        phase: Phase::Clearing,
        _task: Some(task),
    });
    cx.notify();
}
