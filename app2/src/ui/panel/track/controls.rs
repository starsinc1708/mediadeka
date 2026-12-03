use gpui::{AnyElement, Context, FontWeight, IntoElement, prelude::*, px};
use guise::{Icon, IconName};

use super::super::panel_icon_action;

use crate::{
    playback::QueueEntry,
    ui::{
        MainView,
        components::{Activate, button},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        playlist::actions::QueueAction,
    },
};

impl MainView {
    pub(super) fn inspector_play(
        &self,
        playable: bool,
        playing: bool,
        index: usize,
        entry: Option<&QueueEntry>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let entry = entry.cloned();
        let play = cx.listener(move |view, _: &(), _, cx| {
            if playing {
                view.restart_current(cx);
            } else if let Some(entry) = &entry {
                view.player.update(cx, |bar, cx| {
                    bar.command(cx, |playback| playback.play(vec![entry.clone()], 0))
                });
            } else {
                view.playlist_queue(QueueAction::Play, Some(index), cx);
            }
        });
        let id = "playlist-inspector-play";
        let label = if playing {
            crate::tr!("player.restart")
        } else {
            crate::tr!("action.listen")
        };
        let glyph = Icon::new(IconName::Play).pixel_size(px(16.));
        let button = button(id, label, 594)
            .h(px(size::SM))
            .px(px(space::MD))
            .gap(px(space::SM))
            .text_size(px(text::METADATA))
            .font_weight(FontWeight::SEMIBOLD)
            .when(playing && playable, |button| {
                button.aria_description(crate::tr!("player.play-from-start"))
            })
            .child(glyph)
            .child(label);
        ControlVariant::DialogAction
            .paint(
                button,
                self.glass_controls(cx),
                ControlState {
                    disabled: !playable,
                    ..Default::default()
                },
            )
            .when(playable, |button| button.on_activate(play))
            .when(!playable, |button| {
                button
                    .aria_description(crate::tr!("status.unavailable"))
                    .tab_stop(false)
                    .cursor_default()
            })
            .into_any_element()
    }

    pub(super) fn inspector_enqueue(
        &self,
        playable: bool,
        entry: Option<QueueEntry>,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let enqueue = cx.listener(move |view, _: &(), _, cx| match entry.clone() {
            Some(entry) => view.enqueue_entry(entry, cx),
            None => view.playlist_queue(QueueAction::End, Some(index), cx),
        });
        let id = "playlist-inspector-enqueue";
        let label = crate::tr!("player.add-to-queue");
        panel_icon_action(
            id,
            label,
            IconName::ListEnd,
            596,
            self.glass_controls(cx),
            playable,
        )
        .tooltip(guise::tooltip(label))
        .when(playable, |button| button.on_activate(enqueue))
        .into_any_element()
    }
}
