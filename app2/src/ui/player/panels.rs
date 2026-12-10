use super::PlayerBar;
use crate::{
    playback::Playback,
    ui::{
        components::{
            Activate, button,
            glass_control::Material,
            overlay::{self, MenuLayout},
        },
        design_system::materials,
        theme::fluid_high_contrast,
    },
};
use gpui::{Context, Div, FontWeight, Role, Stateful, Window, div, prelude::*, px};

impl PlayerBar {
    pub(in crate::ui) fn settings_audio_devices(
        &self,
    ) -> Option<(&str, &[crate::playback::AudioDevice])> {
        (!self.in_shared_room() && self.playback.can_select_device())
            .then(|| (self.playback.audio_device(), self.playback.devices()))
    }

    pub(in crate::ui) fn dismiss_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.devices_open {
            return false;
        }
        self.devices_open = false;
        self.spotify_connect.dismiss();
        if let Some(focus) = self.devices_return.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
        true
    }

    pub(in crate::ui) fn open_palette_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.devices_open {
            window.focus(&self.devices_focus, cx);
        } else {
            self.show_devices(window, cx);
        }
    }

    pub(super) fn show_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_shared_room() {
            return;
        }
        if self.devices_open {
            self.dismiss_devices(window, cx);
        } else {
            self.devices_return = window.focused(cx);
            self.dismiss_sound_popover(window, cx);
            self.devices_open = true;
            window.focus(&self.devices_focus, cx);
            if self.playback.can_select_device() {
                self.command(cx, Playback::request_devices);
            }
            cx.notify();
        }
    }

    pub(super) fn devices_panel(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        if !self.devices_open {
            return None;
        }
        let material =
            materials::Material::new(materials::Kind::SmokedGlass, materials::accent(cx))
                .high_contrast(fluid_high_contrast(cx));
        let layout = MenuLayout::new(window, 310.);
        let local_available = self.playback.can_select_device();
        let local_rows = if local_available {
            self.playback.devices().len()
        } else {
            0
        };
        let (spotify, spotify_rows) =
            self.spotify_device_rows(layout, material, 620 + local_rows as isize, cx);
        let (_, rule, _) = overlay::menu_colors(material);
        let panel = layout
            .frame("player-panel", crate::tr!("player.output-device"), material)
            .role(Role::Group)
            .track_focus(&self.devices_focus)
            .tab_index(611)
            .tab_group()
            .tab_stop(false)
            .child(
                div()
                    .h(px(layout.item_height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("player.output-device")),
            )
            .when(local_rows == 0, |panel| {
                panel.child(
                    div()
                        .h(px(layout.item_height))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .text_size(px(13.))
                        .child(
                            if local_available {
                                self.playback
                                    .error()
                                    .unwrap_or(crate::tr!("player.reading-output"))
                            } else {
                                crate::tr!("player.system-output-unavailable")
                            }
                            .to_owned(),
                        ),
                )
            })
            .when(local_rows != 0, |panel| {
                panel.child(self.device_rows(layout, material, cx))
            })
            .child(layout.rule(rule))
            .child(spotify);
        Some(div().child(layout.place(
            self.devices_anchor.get(),
            true,
            (1 + local_rows.max(1) + spotify_rows, 1),
            panel,
            self.fluid_motion && !self.reduced_motion && !fluid_high_contrast(cx),
            cx.listener(|bar, _, window, cx| {
                bar.dismiss_devices(window, cx);
                cx.stop_propagation();
            }),
        )))
    }

    fn device_rows(
        &self,
        layout: MenuLayout,
        material: Material,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("player-device-items")
            .role(Role::ListBox)
            .aria_label(crate::tr!("player.output-devices"))
            .flex_none()
            .flex()
            .flex_col()
            .children(
                self.playback
                    .devices()
                    .iter()
                    .enumerate()
                    .map(|(index, device)| {
                        let id = device.id.clone();
                        let title = device.label.clone();
                        let selected = id == self.playback.audio_device();
                        let row = button(
                            format!("player-device-{id}"),
                            title.clone(),
                            620 + index as isize,
                        )
                        .role(Role::ListBoxOption)
                        .aria_selected(selected)
                        .when(selected, |row| {
                            row.aria_description(crate::tr!("player.current-output"))
                        });
                        let row = overlay::menu_item(row, layout, material, false);
                        overlay::menu_value(row, title.into(), selected).on_activate(cx.listener(
                            move |bar, _, _, cx| {
                                if bar.playback.can_select_device() {
                                    bar.command(cx, |playback| playback.select_device(id.clone()));
                                }
                            },
                        ))
                    }),
            )
    }
}
