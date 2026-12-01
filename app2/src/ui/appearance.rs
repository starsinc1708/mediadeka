//! The appearance active in this process.

use std::{collections::VecDeque, mem::discriminant};

use gpui::{App, Context, Global, Task};

use crate::{
    appearance::{Appearance, GlassPalette, TrackColumn},
    storage::{LocalChange, Store},
    visual::VisualSettings,
};

#[derive(Default)]
pub(super) struct Writes {
    pending: VecDeque<LocalChange>,
    writer: Option<Task<()>>,
    pub(super) changed_density: bool,
    pub(super) changed_columns: bool,
}

impl Writes {
    pub(super) fn is_saving(&self) -> bool {
        self.writer.is_some()
    }
}

impl super::MainView {
    pub(in crate::ui) fn toggle_track_column(
        &mut self,
        column: TrackColumn,
        cx: &mut Context<Self>,
    ) {
        let visibility = self.track_column_visibility.toggle(column);
        self.track_column_visibility = visibility;
        self.persist_appearance(LocalChange::TrackColumns(visibility.hidden_columns()), cx);
        cx.notify();
    }

    pub(in crate::ui) fn persist_appearance(
        &mut self,
        change: LocalChange,
        cx: &mut Context<Self>,
    ) {
        self.appearance_error = None;
        let writes = &mut self.appearance_writes;
        writes.changed_density |= matches!(change, LocalChange::TrackDensity(_));
        writes.changed_columns |= matches!(change, LocalChange::TrackColumns(_));
        writes
            .pending
            .retain(|pending| discriminant(pending) != discriminant(&change));
        writes.pending.push_back(change);
        if writes.writer.is_some() {
            return;
        }
        writes.writer = Some(cx.spawn(async move |view, cx| {
            while let Ok(Some(change)) =
                view.update(cx, |view, _| view.appearance_writes.pending.pop_front())
            {
                let result = crate::runtime::database()
                    .spawn(move || Store::open_default()?.write_local_change(change))
                    .await;
                if let Err(error) = result {
                    let _ = view.update(cx, |view, cx| {
                        let error = format!("Не удалось сохранить оформление: {error}");
                        eprintln!("{error}");
                        view.appearance_error = Some(error.clone());
                        view.player
                            .update(cx, |player, cx| player.show_notice(error, cx));
                        cx.notify();
                    });
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.appearance_writes.writer = None;
                view.finish_shutdown(cx);
            });
        }));
    }
}

#[derive(Clone, Copy)]
struct ActiveAppearance(Appearance);

impl Global for ActiveAppearance {}

pub(in crate::ui) fn install(cx: &mut App, appearance: Appearance) {
    cx.set_global(ActiveAppearance(appearance));
}

pub(in crate::ui) fn appearance(cx: &App) -> Appearance {
    cx.try_global::<ActiveAppearance>()
        .map_or_else(Appearance::default, |active| active.0)
}

pub(in crate::ui) fn palette(cx: &App) -> GlassPalette {
    appearance(cx).palette
}

pub(in crate::ui) fn visual(cx: &App) -> VisualSettings {
    appearance(cx).visual
}

pub(in crate::ui) fn set_palette(cx: &mut App, palette: GlassPalette) {
    let mut appearance = appearance(cx);
    appearance.palette = palette;
    cx.set_global(ActiveAppearance(appearance));
}

pub(in crate::ui) fn set_visual(cx: &mut App, visual: VisualSettings) {
    let mut appearance = appearance(cx);
    appearance.visual = visual;
    cx.set_global(ActiveAppearance(appearance));
}
