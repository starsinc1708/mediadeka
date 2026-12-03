use std::time::Instant;

use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px};
use guise::{Icon, IconName};

use super::PlayerBar;
use crate::{
    playback::SleepTimer,
    ui::{
        components::{Activate, button, glass_control::Material, overlay::MenuLayout},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{space, text},
        theme::secondary,
    },
};

const TIMER_ORDER: isize = 600;
const PRESETS: [u16; 4] = [15, 30, 45, 60];

impl PlayerBar {
    pub(super) fn sleep_section(
        &self,
        layout: MenuLayout,
        material: Material,
        cx: &Context<Self>,
    ) -> Div {
        let timer = self.playback.sleep_timer();
        let available = self.playback.can_start_sleep_timer();
        let duration = match timer {
            Some(SleepTimer::Deadline { minutes, .. }) => Some(minutes),
            _ => None,
        };
        let ends_with_track = matches!(timer, Some(SleepTimer::TrackEnd { .. }));
        let summary = match timer {
            Some(timer @ SleepTimer::Deadline { .. }) => {
                let seconds = timer.remaining_seconds(Instant::now()).unwrap_or_default();
                crate::trf!(
                    "player.sleep-remaining",
                    time = format!("{}:{:02}", seconds / 60, seconds % 60)
                )
            }
            Some(SleepTimer::TrackEnd { .. }) => crate::tr!("player.sleep-track-end").into(),
            None => crate::tr!("player.sleep-off").into(),
        };
        let row = || {
            div()
                .flex()
                .h(px(layout.item_height))
                .items_center()
                .px(px(space::SM))
                .gap(px(space::XS))
        };
        div()
            .child(
                row()
                    .justify_between()
                    .text_size(px(text::CAPTION))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::tr!("player.sleep-timer")),
                    )
                    .child(
                        div()
                            .id("player-sleep-state")
                            .accessibility_id("player-sleep-state")
                            .role(Role::Label)
                            .aria_label(summary.clone())
                            .text_color(secondary())
                            .child(summary),
                    ),
            )
            .child(
                row().children(PRESETS.into_iter().enumerate().map(|(index, minutes)| {
                    sleep_button(
                        format!("player-sleep-{minutes}"),
                        crate::trf!("units.minutes", minutes),
                        TIMER_ORDER + 1 + index as isize,
                        material,
                        available,
                        duration == Some(minutes),
                    )
                    .when(available, |control| {
                        control.on_activate(cx.listener(move |bar, _, _, cx| {
                            bar.command(cx, |playback| playback.sleep_after(minutes));
                        }))
                    })
                })),
            )
            .child(
                row()
                    .child(
                        sleep_button(
                            "player-sleep-track-end",
                            crate::tr!("player.sleep-track-end"),
                            TIMER_ORDER + 5,
                            material,
                            available,
                            ends_with_track,
                        )
                        .when(available, |control| {
                            control.on_activate(cx.listener(|bar, _, _, cx| {
                                bar.command(cx, |playback| playback.sleep_at_track_end());
                            }))
                        }),
                    )
                    .child(
                        sleep_button(
                            "player-sleep-cancel",
                            crate::tr!("player.turn-off"),
                            TIMER_ORDER + 6,
                            material,
                            timer.is_some(),
                            false,
                        )
                        .when(timer.is_some(), |control| {
                            control.on_activate(cx.listener(|bar, _, _, cx| {
                                bar.command(cx, |playback| playback.cancel_sleep_timer());
                            }))
                        }),
                    ),
            )
    }
}

fn sleep_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    order: isize,
    material: Material,
    enabled: bool,
    active: bool,
) -> Stateful<Div> {
    let label = label.into();
    let control = button(id, label.clone(), order)
        .role(Role::MenuItem)
        .aria_selected(active)
        .tab_stop(enabled)
        .when(!enabled, |control| {
            control
                .aria_description(crate::tr!("status.unavailable"))
                .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
        })
        .h(px(space::XL))
        .flex_1()
        .min_w_0()
        .gap(px(3.))
        .justify_center()
        .text_size(px(text::CAPTION))
        .child(label)
        .when(active, |control| {
            control.child(Icon::new(IconName::Check).pixel_size(px(11.)))
        });
    ControlVariant::SecondaryButton.paint(
        control,
        material,
        ControlState {
            active,
            disabled: !enabled,
            ..ControlState::default()
        },
    )
}
