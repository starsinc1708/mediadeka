//! Fluid Glass palette controls inside the profile settings.

#[cfg(feature = "capture")]
mod gallery;
#[cfg(feature = "capture")]
pub(super) mod menus;
#[cfg(feature = "capture")]
mod rows;
#[cfg(feature = "capture")]
mod transport;

use gpui::{Context, Div, FontWeight, Role, Toggled, Window, div, prelude::*, px, rgb};
use guise::{Chip, Size, theme};

use crate::{
    appearance::{GlassPalette, TrackColumn, TrackDensity},
    storage::LocalChange,
    ui::{
        MainView,
        components::{Activate, button},
        design_system::controls::{ControlState, ControlVariant, control_availability},
        fluid_glass::tokens::{self, space, text},
        theme::secondary,
    },
};

const PALETTE_ORDER: isize = 760;

impl MainView {
    pub(super) fn appearance_settings(
        &self,
        compact: bool,
        _window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        let palette = theme(cx);
        let interactive = !self.is_settings_login() && !self.soloist.is_open();
        let row_gap = px(if compact { space::MD } else { space::LG });
        let control = |id: &'static str, label: &'static str, selected: bool, order: isize| {
            let choice = button(id, label, order)
                .role(Role::RadioButton)
                .aria_selected(selected)
                .aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .h(px(tokens::size::SM))
                .px(px(space::MD))
                .text_size(px(text::METADATA))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .child(label);
            let state = ControlState {
                active: selected,
                disabled: !interactive,
                ..ControlState::default()
            };
            control_availability(ControlVariant::Tab.paint(choice, glass, state), state)
        };
        let mut palette_choices = div().flex().flex_wrap().items_center().gap(px(space::SM));
        for (index, choice) in GlassPalette::ALL.into_iter().enumerate() {
            let selected = self.appearance.palette == choice;
            let id = match choice {
                GlassPalette::Auto => "appearance-palette-auto",
                GlassPalette::Solar => "appearance-palette-solar",
                GlassPalette::Abyss => "appearance-palette-abyss",
                GlassPalette::Ultraviolet => "appearance-palette-ultraviolet",
                GlassPalette::Monochrome => "appearance-palette-monochrome",
                GlassPalette::Ember => "appearance-palette-ember",
                GlassPalette::Acid => "appearance-palette-acid",
                GlassPalette::Glacier => "appearance-palette-glacier",
                GlassPalette::Rosewood => "appearance-palette-rosewood",
            };
            palette_choices =
                palette_choices.child(
                    control(id, choice.label(), selected, PALETTE_ORDER + index as isize).when(
                        interactive,
                        |control| {
                            control.on_activate(cx.listener(move |view, _, _, cx| {
                                view.select_glass_palette(choice, cx)
                            }))
                        },
                    ),
                );
        }
        let palette_row = div()
            .id("appearance-palette-group")
            .accessibility_id("appearance-palette-group")
            .role(Role::RadioGroup)
            .aria_label(crate::tr!("settings.palette.heading"))
            .flex()
            .items_start()
            .gap(px(space::SM))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(tokens::size::SM))
                    .w(px(if compact { 118. } else { 150. }))
                    .text_size(px(12.))
                    .text_color(palette.dimmed())
                    .child(crate::tr!("settings.palette.heading")),
            )
            .child(palette_choices.flex_1().min_w_0());
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(row_gap)
            .child(
                div()
                    .text_size(px(text::METADATA))
                    .text_color(palette.dimmed())
                    .child(crate::tr!("settings.palette.instant")),
            )
            .child(self.appearance_theme_settings(interactive, cx))
            .child(palette_row)
            .child(self.track_density_control(interactive, cx))
            .child(self.track_columns_control(interactive, cx))
            .when(self.capture_visual_controls(), |section| {
                section.child(
                    div()
                        .pt(px(space::SM))
                        .child(self.visual_settings(compact, cx)),
                )
            });
        #[cfg(feature = "capture")]
        if self.settings_diagnostics {
            section = section.child(
                div()
                    .pt(px(space::SM))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.icon_gallery_section(compact, cx))
                    .child(self.editorial_menu_samples.render(glass, _window, cx)),
            );
        }
        section = section.when_some(
            self.appearance_writes.save_error(false).map(str::to_owned),
            |section, error| {
                section.child(
                    div()
                        .id("appearance-error")
                        .accessibility_id("appearance-error")
                        .role(Role::Alert)
                        .text_size(px(text::METADATA))
                        .text_color(rgb(tokens::contrast::ACCENT))
                        .child(error),
                )
            },
        );
        if !self.fluid_high_contrast(cx) {
            section = section.child(div().text_size(px(12.)).text_color(palette.dimmed()).child(
                crate::trf!(
                    "settings.palette.active",
                    palette = self.appearance.palette.label()
                ),
            ));
        }
        section
    }

    fn capture_visual_controls(&self) -> bool {
        #[cfg(feature = "capture")]
        return self.settings_diagnostics;
        #[cfg(not(feature = "capture"))]
        false
    }

    fn appearance_theme_settings(&self, interactive: bool, cx: &Context<Self>) -> Div {
        use super::presentation;

        let glass = self.glass_controls(cx);
        let neutral = self.appearance.visual.surface.neutral;
        let title = crate::tr!("settings.appearance.theme");
        presentation::control_row()
            .child(presentation::intro(
                title,
                crate::tr!("settings.appearance.theme-help"),
                cx,
            ))
            .child(
                presentation::row_actions().children(
                    [
                        (
                            false,
                            "settings-theme-dynamic",
                            crate::tr!("settings.appearance.dynamic"),
                        ),
                        (
                            true,
                            "settings-theme-neutral",
                            crate::tr!("settings.appearance.neutral"),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (choice, id, label))| {
                        let active = neutral == choice;
                        let state = ControlState {
                            active,
                            disabled: !interactive,
                            ..ControlState::default()
                        };
                        let control = button(id, label, 755 + index as isize)
                            .role(Role::RadioButton)
                            .aria_selected(active)
                            .aria_toggled(if active {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .h(px(tokens::size::SM))
                            .px(px(space::MD))
                            .child(label);
                        control_availability(
                            ControlVariant::Tab.paint(control, glass, state),
                            state,
                        )
                        .when(interactive, |control| {
                            control.on_activate(cx.listener(move |view, _, window, cx| {
                                let mut visual = view.appearance.visual;
                                visual.surface.neutral = choice;
                                view.update_visual(visual, window, cx);
                            }))
                        })
                    }),
                ),
            )
    }

    fn track_density_control(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let glass = self.glass_controls(cx);
        div()
            .flex()
            .items_start()
            .gap(px(space::SM))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(tokens::size::SM))
                    .text_size(px(text::METADATA))
                    .text_color(secondary())
                    .child(crate::tr!("settings.palette.density")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM))
                    .flex_1()
                    .min_w_0()
                    .children(
                        TrackDensity::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(index, density)| {
                                let tab = super::super::components::section_tab(
                                    format!("appearance-density-{}", density.as_str()),
                                    density.label(),
                                    self.track_density == density,
                                    PALETTE_ORDER + 25 + index as isize,
                                    glass,
                                );
                                control_availability(
                                    tab,
                                    ControlState {
                                        disabled: !interactive,
                                        ..ControlState::default()
                                    },
                                )
                                .when(interactive, |tab| {
                                    tab.on_activate(cx.listener(move |view, _, _, cx| {
                                        view.choose_track_density(density, cx);
                                    }))
                                })
                            }),
                    ),
            )
    }

    fn track_columns_control(&self, interactive: bool, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_start()
            .gap(px(space::SM))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(tokens::size::SM))
                    .text_size(px(text::METADATA))
                    .text_color(secondary())
                    .child(crate::tr!("settings.palette.columns")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM))
                    .flex_1()
                    .min_w_0()
                    .children(
                        TrackColumn::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(index, column)| {
                                let label = match column {
                                    TrackColumn::Artist => crate::tr!("settings.palette.artist"),
                                    TrackColumn::Album => crate::tr!("settings.palette.album"),
                                    TrackColumn::Date => crate::tr!("settings.palette.date"),
                                    TrackColumn::Source => crate::tr!("settings.palette.service"),
                                };
                                Chip::new(format!("appearance-column-{}", column.as_str()), label)
                                    .size(Size::Sm)
                                    .tab_order(PALETTE_ORDER + 28 + index as isize)
                                    .checked(self.track_column_visibility.shows(column))
                                    .when(interactive, |chip| {
                                        chip.on_change(cx.listener(move |view, _, _, cx| {
                                            view.toggle_track_column(column, cx);
                                        }))
                                    })
                            }),
                    ),
            )
    }

    fn select_glass_palette(&mut self, palette: GlassPalette, cx: &mut Context<Self>) {
        if self.appearance.palette == palette {
            return;
        }
        self.appearance.palette = palette;
        self.visual_preset_copied = false;
        crate::ui::appearance::set_palette(cx, palette);
        if let Some(backdrop) = &self.fluid_backdrop {
            let artwork = self.player.read(cx).current_artwork().map(str::to_owned);
            backdrop.update(cx, |backdrop, cx| {
                backdrop.set_palette(palette, artwork.as_deref(), cx)
            });
        }
        self.persist_appearance(LocalChange::Palette(palette), cx);
        cx.notify();
    }
}
