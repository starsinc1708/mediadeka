use gpui::{App, AppContext as _, Context, Div, Entity, Role, div, prelude::*, px};
use guise::{Size, TextInput, theme};

use crate::{
    playback::{EqBand, EqBands, SoundPreferences},
    ui::{
        MainView,
        components::{Activate, glass_control::Material, heading},
        fluid_glass::tokens::{space, text},
    },
};

use super::option;

const FIELDS: [[&str; 3]; 3] = [
    ["eq-1-hz", "eq-1-db", "eq-1-q"],
    ["eq-2-hz", "eq-2-db", "eq-2-q"],
    ["eq-3-hz", "eq-3-db", "eq-3-q"],
];

pub(super) struct EqEditor {
    name: Entity<TextInput>,
    bands: [[Entity<TextInput>; 3]; 3],
    selected: Option<String>,
}

impl EqEditor {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .id("eq-preset-name")
                    .label(crate::tr!("settings.eq-preset-name"))
                    .size(Size::Sm)
                    .max_length(48)
                    .tab_order(1_129)
            }),
            bands: std::array::from_fn(|band| {
                let values = values(EqBand::FLAT[band]);
                std::array::from_fn(|index| {
                    let label = band_parameter_label(index);
                    cx.new(|cx| {
                        TextInput::new(cx)
                            .id(FIELDS[band][index])
                            .label(label)
                            .accessible_name(crate::trf!(
                                "settings.eq-band-field",
                                band = band + 1,
                                label
                            ))
                            .value(&values[index].to_string())
                            .size(Size::Sm)
                            .max_length(10)
                            .tab_order(1_130 + (3 * band + index) as isize)
                    })
                })
            }),
            selected: None,
        }
    }

    pub(super) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.name.update(cx, |field, cx| {
            field.set_label(crate::tr!("settings.eq-preset-name"), cx);
        });
        for (band, fields) in self.bands.iter().enumerate() {
            for (index, field) in fields.iter().enumerate() {
                let label = band_parameter_label(index);
                field.update(cx, |field, cx| {
                    field.set_label(label, cx);
                    field.set_labels(
                        "",
                        crate::trf!("settings.eq-band-field", band = band + 1, label),
                        "",
                        cx,
                    );
                });
            }
        }
    }

    fn edit(&mut self, selected: Option<String>, bands: EqBands, cx: &mut App) {
        self.name.update(cx, |field, cx| {
            field.set_text(selected.as_deref().unwrap_or_default(), cx)
        });
        for (fields, band) in self.bands.iter().zip(bands) {
            for (field, value) in fields.iter().zip(values(band)) {
                field.update(cx, |field, cx| field.set_text(&value.to_string(), cx));
            }
        }
        self.selected = selected;
    }

    fn read_bands(&self, cx: &App) -> Option<EqBands> {
        let mut bands = EqBand::FLAT;
        for (band, [frequency, gain, q]) in bands.iter_mut().zip(&self.bands) {
            let number = |field: &Entity<TextInput>| {
                field
                    .read(cx)
                    .text()
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
            };
            *band = EqBand {
                frequency_hz: number(frequency)?,
                gain_db: number(gain)?,
                q: number(q)?,
            };
        }
        Some(bands)
    }
}

fn band_parameter_label(index: usize) -> &'static str {
    [
        crate::tr!("settings.eq-frequency"),
        crate::tr!("settings.eq-gain"),
        "Q",
    ][index]
}

fn values(band: EqBand) -> [f64; 3] {
    [band.frequency_hz, band.gain_db, band.q]
}

impl MainView {
    pub(super) fn equalizer_settings(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        interactive: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let editor = &self.sound_settings.editor;
        let equalizer = &preferences.equalizer;
        let output = self.player_snapshot.equalizer_output.as_ref();
        let assigned = output.and_then(|output| equalizer.preset_for(&output.id));
        let output_id = output.map(|output| output.id.as_str());
        let selected = editor
            .selected
            .as_ref()
            .filter(|name| equalizer.presets.contains_key(*name));
        let title = match output {
            Some(output) => format!(
                "{} · {}",
                output.label,
                assigned.unwrap_or(crate::tr!("settings.eq-off"))
            ),
            None => crate::tr!("settings.eq-local-output").into(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(heading(crate::tr!("settings.eq-title"), 18.))
            .child(
                div()
                    .id("eq-output")
                    .accessibility_id("eq-output")
                    .role(Role::Status)
                    .aria_label(title.clone())
                    .text_size(px(text::METADATA))
                    .text_color(theme(cx).dimmed())
                    .child(title),
            )
            .child(
                div()
                    .id("eq-presets")
                    .role(Role::Group)
                    .aria_label(crate::tr!("settings.eq-presets"))
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children(
                        equalizer
                            .presets
                            .iter()
                            .enumerate()
                            .map(|(index, (name, bands))| {
                                let name = name.clone();
                                let bands = *bands;
                                option(
                                    glass,
                                    format!("eq-preset-{index}"),
                                    name.clone(),
                                    1_113 + index as isize,
                                    Some(selected == Some(&name)),
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        view.edit_equalizer(Some(name.clone()), bands, cx);
                                    }))
                                })
                            }),
                    )
                    .child(
                        option(
                            glass,
                            "eq-new-preset",
                            crate::tr!("settings.eq-new"),
                            1_126,
                            None,
                            enabled,
                        )
                        .when(enabled, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                view.edit_equalizer(None, EqBand::FLAT, cx);
                            }))
                        }),
                    ),
            )
            .when(interactive, |section| {
                section
                    .child(div().max_w(px(280.)).child(editor.name.clone()))
                    .children(editor.bands.iter().enumerate().map(|(index, fields)| {
                        div()
                            .id(("eq-band", index))
                            .role(Role::Group)
                            .aria_label(crate::trf!("settings.eq-band", band = index + 1))
                            .flex()
                            .flex_wrap()
                            .gap(px(space::SM))
                            .children(
                                fields
                                    .iter()
                                    .cloned()
                                    .map(|field| div().w(px(115.)).child(field)),
                            )
                    }))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .child(
                        option(
                            glass,
                            "eq-save-preset",
                            crate::tr!("settings.eq-save"),
                            1_139,
                            None,
                            enabled,
                        )
                        .when(enabled, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                view.save_equalizer_preset(cx);
                            }))
                        }),
                    )
                    .when_some(selected, |row, selected| {
                        let name = selected.clone();
                        row.child(
                            option(
                                glass,
                                "eq-delete-preset",
                                crate::tr!("settings.eq-delete"),
                                1_140,
                                None,
                                enabled,
                            )
                            .when(enabled, |row| {
                                row.on_activate(cx.listener(move |view, _, _, cx| {
                                    view.delete_equalizer_preset(&name, cx);
                                }))
                            }),
                        )
                    })
                    .when_some(
                        selected
                            .zip(output_id)
                            .filter(|(name, _)| assigned != Some(name.as_str())),
                        |row, (selected, output)| {
                            let name = selected.clone();
                            let output = output.to_owned();
                            row.child(
                                option(
                                    glass,
                                    "eq-assign-output",
                                    crate::tr!("settings.eq-assign"),
                                    1_141,
                                    None,
                                    enabled,
                                )
                                .when(enabled, |row| {
                                    row.on_activate(cx.listener(move |view, _, _, cx| {
                                        view.assign_equalizer(&output, Some(name.clone()), cx);
                                    }))
                                }),
                            )
                        },
                    )
                    .when_some(output_id.filter(|_| assigned.is_some()), |row, output| {
                        let output = output.to_owned();
                        row.child(
                            option(
                                glass,
                                "eq-clear-output",
                                crate::tr!("settings.eq-disable"),
                                1_142,
                                None,
                                enabled,
                            )
                            .when(enabled, |row| {
                                row.on_activate(cx.listener(move |view, _, _, cx| {
                                    view.assign_equalizer(&output, None, cx);
                                }))
                            }),
                        )
                    }),
            )
    }

    fn edit_equalizer(&mut self, selected: Option<String>, bands: EqBands, cx: &mut Context<Self>) {
        self.sound_settings.error = None;
        self.sound_settings.editor.edit(selected, bands, cx);
        cx.notify();
    }

    fn save_equalizer_preset(&mut self, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.sound_settings.preferences.clone() else {
            return;
        };
        let editor = &self.sound_settings.editor;
        let name = editor.name.read(cx).text().trim().to_owned();
        let Some(bands) = editor.read_bands(cx) else {
            self.sound_settings.error = Some(crate::tr!("settings.eq-enter-numbers").into());
            cx.notify();
            return;
        };
        preferences.equalizer.presets.insert(name.clone(), bands);
        self.sound_settings.editor.selected = Some(name);
        self.save_sound_settings(preferences, cx);
    }

    fn delete_equalizer_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.sound_settings.preferences.clone() else {
            return;
        };
        preferences.equalizer.presets.remove(name);
        preferences
            .equalizer
            .outputs
            .retain(|_, preset| preset != name);
        self.save_sound_settings(preferences, cx);
    }

    fn assign_equalizer(&mut self, output: &str, preset: Option<String>, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.sound_settings.preferences.clone() else {
            return;
        };
        if let Some(preset) = preset {
            preferences.equalizer.outputs.insert(output.into(), preset);
        } else {
            preferences.equalizer.outputs.remove(output);
        }
        self.save_sound_settings(preferences, cx);
    }
}
