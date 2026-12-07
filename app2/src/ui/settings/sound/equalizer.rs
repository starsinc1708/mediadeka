use gpui::{App, AppContext as _, Context, Div, Entity, Role, div, prelude::*, px};
use guise::{Size, TextInput, theme};

use crate::{
    playback::{EqBand, EqPreset, MAX_BANDS, SoundPreferences},
    ui::{
        MainView,
        components::{Activate, glass_control::Material, heading},
        fluid_glass::tokens::{space, text},
    },
};

use super::option;

const DEFAULT_ACTIVE: usize = 3;

const FIELDS: [[&str; 3]; MAX_BANDS] = [
    ["eq-1-hz", "eq-1-db", "eq-1-q"],
    ["eq-2-hz", "eq-2-db", "eq-2-q"],
    ["eq-3-hz", "eq-3-db", "eq-3-q"],
    ["eq-4-hz", "eq-4-db", "eq-4-q"],
    ["eq-5-hz", "eq-5-db", "eq-5-q"],
    ["eq-6-hz", "eq-6-db", "eq-6-q"],
    ["eq-7-hz", "eq-7-db", "eq-7-q"],
    ["eq-8-hz", "eq-8-db", "eq-8-q"],
    ["eq-9-hz", "eq-9-db", "eq-9-q"],
    ["eq-10-hz", "eq-10-db", "eq-10-q"],
    ["eq-11-hz", "eq-11-db", "eq-11-q"],
    ["eq-12-hz", "eq-12-db", "eq-12-q"],
];

pub(super) struct EqEditor {
    name: Entity<TextInput>,
    preamp: Entity<TextInput>,
    bands: Vec<[Entity<TextInput>; 3]>,
    active: usize,
    selected: Option<String>,
}

impl EqEditor {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        let defaults = EqBand::default_bands();
        let bands = (0..MAX_BANDS)
            .map(|slot| {
                let band = defaults.get(slot).copied().unwrap_or(EqBand {
                    frequency_hz: 1_000.0,
                    gain_db: 0.0,
                    q: 1.0,
                });
                let values = values(band);
                std::array::from_fn(|index| {
                    let label = band_parameter_label(index);
                    cx.new(|cx| {
                        TextInput::new(cx)
                            .id(FIELDS[slot][index])
                            .label(label)
                            .accessible_name(crate::trf!(
                                "settings.eq-band-field",
                                band = slot + 1,
                                label
                            ))
                            .value(&values[index].to_string())
                            .size(Size::Sm)
                            .max_length(10)
                            .tab_order(1_131 + (3 * slot + index) as isize)
                    })
                })
            })
            .collect();
        Self {
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .id("eq-preset-name")
                    .label(crate::tr!("settings.eq-preset-name"))
                    .size(Size::Sm)
                    .max_length(48)
                    .tab_order(1_129)
            }),
            preamp: cx.new(|cx| {
                TextInput::new(cx)
                    .id("eq-preamp")
                    .label(crate::tr!("settings.eq-preamp"))
                    .size(Size::Sm)
                    .max_length(8)
                    .tab_order(1_130)
            }),
            bands,
            active: DEFAULT_ACTIVE,
            selected: None,
        }
    }

    pub(super) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.name.update(cx, |field, cx| {
            field.set_label(crate::tr!("settings.eq-preset-name"), cx);
        });
        self.preamp.update(cx, |field, cx| {
            field.set_label(crate::tr!("settings.eq-preamp"), cx);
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

    fn edit(&mut self, selected: Option<String>, preset: EqPreset, cx: &mut App) {
        self.name.update(cx, |field, cx| {
            field.set_text(selected.as_deref().unwrap_or_default(), cx)
        });
        self.preamp.update(cx, |field, cx| {
            field.set_text(&preset.preamp_db.to_string(), cx)
        });
        self.active = preset.bands.len().clamp(1, MAX_BANDS);
        for (slot, fields) in self.bands.iter().enumerate() {
            let band = preset.bands.get(slot).copied().unwrap_or(EqBand {
                frequency_hz: 1_000.0,
                gain_db: 0.0,
                q: 1.0,
            });
            for (field, value) in fields.iter().zip(values(band)) {
                field.update(cx, |field, cx| field.set_text(&value.to_string(), cx));
            }
        }
        self.selected = selected;
    }

    fn add_band(&mut self, cx: &mut App) {
        if self.active >= MAX_BANDS {
            return;
        }
        let fields = &self.bands[self.active];
        let band = EqBand {
            frequency_hz: 1_000.0,
            gain_db: 0.0,
            q: 1.0,
        };
        for (field, value) in fields.iter().zip(values(band)) {
            field.update(cx, |field, cx| field.set_text(&value.to_string(), cx));
        }
        self.active += 1;
    }

    fn remove_band(&mut self) {
        if self.active > 1 {
            self.active -= 1;
        }
    }

    fn import(&mut self, text: &str, cx: &mut App) -> bool {
        let Ok(preset) = crate::playback::autoeq::parse(text) else {
            return false;
        };
        let selected = self.selected.clone();
        self.edit(selected, preset, cx);
        true
    }

    fn read_profile(&self, cx: &App) -> Option<EqPreset> {
        let preamp_db = number(&self.preamp.read(cx).text())?;
        let mut bands = Vec::with_capacity(self.active);
        for fields in &self.bands[..self.active] {
            let mut values = [0.0; 3];
            for (index, field) in fields.iter().enumerate() {
                values[index] = number(&field.read(cx).text())?;
            }
            bands.push(EqBand {
                frequency_hz: values[0],
                gain_db: values[1],
                q: values[2],
            });
        }
        Some(EqPreset { preamp_db, bands })
    }
}

fn number(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse::<f64>().ok()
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
                    .children(equalizer.presets.iter().enumerate().map(
                        |(index, (name, preset))| {
                            let name = name.clone();
                            let preset = preset.clone();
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
                                    view.edit_equalizer(Some(name.clone()), preset.clone(), cx);
                                }))
                            })
                        },
                    ))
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
                                view.edit_equalizer(None, EqPreset::flat(), cx);
                            }))
                        }),
                    ),
            )
            .when(interactive, |section| {
                section
                    .child(
                        div()
                            .flex()
                            .gap(px(space::SM))
                            .child(div().max_w(px(280.)).child(editor.name.clone()))
                            .child(div().w(px(115.)).child(editor.preamp.clone())),
                    )
                    .children(editor.bands.iter().take(editor.active).enumerate().map(
                        |(index, fields)| {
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
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::XS))
                            .child(
                                option(
                                    glass,
                                    "eq-add-band",
                                    crate::tr!("settings.eq-add-band"),
                                    1_170,
                                    None,
                                    enabled && editor.active < MAX_BANDS,
                                )
                                .when(
                                    enabled && editor.active < MAX_BANDS,
                                    |row| {
                                        row.on_activate(cx.listener(|view, _, _, cx| {
                                            view.sound_settings.editor.add_band(cx);
                                            cx.notify();
                                        }))
                                    },
                                ),
                            )
                            .child(
                                option(
                                    glass,
                                    "eq-remove-band",
                                    crate::tr!("settings.eq-remove-band"),
                                    1_171,
                                    None,
                                    enabled && editor.active > 1,
                                )
                                .when(
                                    enabled && editor.active > 1,
                                    |row| {
                                        row.on_activate(cx.listener(|view, _, _, cx| {
                                            view.sound_settings.editor.remove_band();
                                            cx.notify();
                                        }))
                                    },
                                ),
                            ),
                    )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .child(
                        option(
                            glass,
                            "eq-import-autoeq",
                            crate::tr!("settings.eq-import-autoeq"),
                            1_172,
                            None,
                            enabled,
                        )
                        .when(enabled, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                let imported = cx
                                    .read_from_clipboard()
                                    .and_then(|item| item.text())
                                    .is_some_and(|text| {
                                        view.sound_settings.editor.import(&text, cx)
                                    });
                                view.sound_settings.error = (!imported)
                                    .then(|| crate::tr!("settings.eq-autoeq-failed").to_string());
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        option(
                            glass,
                            "eq-save-preset",
                            crate::tr!("settings.eq-save"),
                            1_173,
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
                                1_174,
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
                                    1_175,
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
                                1_176,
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

    fn edit_equalizer(
        &mut self,
        selected: Option<String>,
        preset: EqPreset,
        cx: &mut Context<Self>,
    ) {
        self.sound_settings.error = None;
        self.sound_settings.editor.edit(selected, preset, cx);
        cx.notify();
    }

    fn save_equalizer_preset(&mut self, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.sound_settings.preferences.clone() else {
            return;
        };
        let editor = &self.sound_settings.editor;
        let name = editor.name.read(cx).text().trim().to_owned();
        let Some(preset) = editor.read_profile(cx) else {
            self.sound_settings.error = Some(crate::tr!("settings.eq-enter-numbers").into());
            cx.notify();
            return;
        };
        preferences.equalizer.presets.insert(name.clone(), preset);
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
