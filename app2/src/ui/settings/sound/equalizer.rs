use std::{
    cell::{Cell, RefCell},
    io::Read,
    rc::Rc,
};

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, PathPromptOptions, Role, Task, div,
    prelude::*, px,
};
use guise::{Size, TextInput, TextInputEvent, theme};
#[cfg(all(windows, feature = "capture"))]
use serde_json::{Value, json};

use crate::{
    playback::{EqBand, EqPreset, MAX_BANDS, SoundPreferences, eq_response},
    ui::{
        MainView,
        components::{
            Activate,
            content_state::{NoticeTone, inline_notice},
            focus_reveal::RevealFocusedItem,
            glass_control::Material,
            heading,
        },
        fluid_glass::tokens::{space, text},
    },
};

use super::super::presentation;
use super::{option, primary_option};

mod eq_plot;

const DEFAULT_ACTIVE: usize = 3;
const MAX_IMPORT_BYTES: u64 = 64 * 1024;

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
    heading: FocusHandle,
    name: Entity<TextInput>,
    preamp: Entity<TextInput>,
    bands: Vec<[Entity<TextInput>; 3]>,
    focus: Vec<FocusHandle>,
    active: usize,
    selected: Option<String>,
    drag: eq_plot::BandDrag,
    preview: RefCell<Option<Rc<EqPreview>>>,
    preview_dirty: Cell<bool>,
    preview_valid: Cell<bool>,
    import: Option<Task<()>>,
}

#[derive(PartialEq)]
struct EqDraft {
    selected: Option<String>,
    name: String,
    preamp: String,
    bands: Vec<[String; 3]>,
}

struct EqPreview {
    bands: Vec<EqBand>,
    points: Rc<[f64]>,
    peak: f64,
    preamp_db: f64,
}

impl From<EqPreset> for EqPreview {
    fn from(preset: EqPreset) -> Self {
        Self {
            points: eq_response::curve(&preset.bands, eq_response::PLOT_POINTS)
                .collect::<Vec<_>>()
                .into(),
            peak: eq_response::peak_db(&preset.bands) + preset.preamp_db,
            preamp_db: preset.preamp_db,
            bands: preset.bands,
        }
    }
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
        let focus = (0..MAX_BANDS)
            .map(|slot| {
                cx.focus_handle()
                    .tab_index(1_180 + slot as isize)
                    .tab_stop(true)
            })
            .collect();
        let editor = Self {
            heading: cx.focus_handle().tab_index(1_112),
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
                    .value("0")
                    .size(Size::Sm)
                    .max_length(8)
                    .tab_order(1_130)
            }),
            bands,
            focus,
            active: DEFAULT_ACTIVE,
            selected: None,
            drag: eq_plot::BandDrag::default(),
            preview: RefCell::new(None),
            preview_dirty: Cell::new(true),
            preview_valid: Cell::new(false),
            import: None,
        };
        cx.subscribe(&editor.name, |_, _, event, cx| {
            if matches!(event, TextInputEvent::Change(_)) {
                cx.notify();
            }
        })
        .detach();
        for field in editor
            .bands
            .iter()
            .flatten()
            .chain(std::iter::once(&editor.preamp))
        {
            cx.observe(field, |view, _, cx| {
                view.sound_settings.editor.preview_dirty.set(true);
                cx.notify();
            })
            .detach();
        }
        editor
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
        self.selected = selected;
        self.set_response(preset, cx);
    }

    fn set_response(&mut self, preset: EqPreset, cx: &mut App) {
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
        self.preview_dirty.set(true);
        self.drag.cancel();
    }

    fn set_band(&mut self, index: usize, band: EqBand, cx: &mut App) {
        if index >= self.active {
            return;
        }
        let band = EqBand {
            frequency_hz: band.frequency_hz.round().clamp(20., 20_000.),
            gain_db: (band.gain_db * 10.).round() / 10.,
            ..band
        };
        self.preview_dirty.set(true);
        for (field, value) in self.bands[index].iter().zip(values(band)) {
            field.update(cx, |field, cx| field.set_text(&value.to_string(), cx));
        }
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
        self.preview_dirty.set(true);
    }

    fn remove_band(&mut self) {
        if self.active > 1 {
            self.active -= 1;
            self.preview_dirty.set(true);
        }
    }

    fn import(&mut self, text: &str, cx: &mut App) -> bool {
        let Ok(preset) = crate::playback::autoeq::parse(text) else {
            return false;
        };
        self.set_response(preset, cx);
        true
    }

    fn preview(&self, cx: &App) -> (Rc<EqPreview>, bool) {
        let mut preview = self.preview.borrow_mut();
        if self.preview_dirty.replace(false) {
            let profile = self.read_profile(cx);
            self.preview_valid.set(profile.is_some());
            if let Some(profile) = profile {
                *preview = Some(Rc::new(profile.into()));
            }
        }
        let preview = preview.get_or_insert_with(|| Rc::new(EqPreset::flat().into()));
        (Rc::clone(preview), self.preview_valid.get())
    }

    fn band_text(&self, cx: &App) -> Vec<[String; 3]> {
        self.bands[..self.active]
            .iter()
            .map(|fields| std::array::from_fn(|index| fields[index].read(cx).text()))
            .collect()
    }

    fn draft(&self, cx: &App) -> EqDraft {
        EqDraft {
            selected: self.selected.clone(),
            name: self.name.read(cx).text(),
            preamp: self.preamp.read(cx).text(),
            bands: self.band_text(cx),
        }
    }

    fn read_profile(&self, cx: &App) -> Option<EqPreset> {
        profile_from_fields(&self.preamp.read(cx).text(), &self.band_text(cx))
    }
}

fn profile_from_fields(preamp: &str, fields: &[[String; 3]]) -> Option<EqPreset> {
    let preamp_db = preamp_db(preamp).filter(|value| (-30. ..=12.).contains(value))?;
    let mut bands = Vec::with_capacity(fields.len());
    for fields in fields {
        let mut values = [0.0; 3];
        for (index, text) in fields.iter().enumerate() {
            values[index] = number(text)?;
        }
        if !(20. ..=20_000.).contains(&values[0])
            || !(-12. ..=12.).contains(&values[1])
            || !(0.1..=12.).contains(&values[2])
        {
            return None;
        }
        bands.push(EqBand {
            frequency_hz: values[0],
            gain_db: values[1],
            q: values[2],
        });
    }
    Some(EqPreset { preamp_db, bands })
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn preamp_db(text: &str) -> Option<f64> {
    if text.trim().is_empty() {
        Some(0.0)
    } else {
        number(text)
    }
}

fn read_eq_import(path: std::path::PathBuf) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_IMPORT_BYTES)
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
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
    pub(in crate::ui) fn equalizer_palette_focus(&self) -> Option<FocusHandle> {
        self.sound_settings
            .preferences
            .as_ref()
            .map(|_| self.sound_settings.editor.heading.clone())
    }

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
        let mode = eq_plot::Mode::for_output(preferences.output_mode, output.is_some(), enabled);
        let editable = mode.editable();
        let notice = mode.notice();
        let (preview, valid) = editor.preview(cx);
        let plot_mode = if valid || !editable {
            mode
        } else {
            eq_plot::Mode::Locked
        };
        let invalid_draft_notice =
            (!valid && notice.is_none()).then(|| crate::tr!("settings.eq-invalid-draft"));
        let peak = preview.peak;
        let assigned = output.and_then(|output| equalizer.preset_for(&output.id));
        let selected = editor
            .selected
            .as_ref()
            .filter(|name| equalizer.presets.contains_key(*name));
        let draft_changed = selected
            .and_then(|name| equalizer.presets.get_key_value(name))
            .is_some_and(|(name, saved)| {
                editor.name.read(cx).text().trim() != name.as_str()
                    || !valid
                    || saved.bands != preview.bands
                    || saved.preamp_db != preview.preamp_db
            });
        div()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(RevealFocusedItem {
                id: "eq-heading-reveal".into(),
                item: div()
                    .id("eq-heading")
                    .track_focus(&editor.heading)
                    .role(Role::Heading)
                    .aria_label(crate::tr!("settings.eq-title"))
                    .child(heading(crate::tr!("settings.eq-title"), 18.))
                    .into_any_element(),
                scroll: self.scroll.clone(),
                top_clearance: px(space::MD),
                #[cfg(all(test, windows, feature = "capture"))]
                capture: None,
            })
            .when_some(output, |section, output| {
                let title = crate::trf!(
                    "settings.eq-device-assignment",
                    output = &output.label,
                    profile = assigned.unwrap_or(crate::tr!("settings.eq-off"))
                );
                section.child(
                    div()
                        .id("eq-output")
                        .accessibility_id("eq-output")
                        .role(Role::Status)
                        .aria_label(title.clone())
                        .text_size(px(text::METADATA))
                        .text_color(theme(cx).dimmed())
                        .child(title),
                )
            })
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
                                editable,
                            )
                            .when(editable, |row| {
                                row.on_activate(cx.listener(move |view, _, _, cx| {
                                    if view.can_edit_equalizer() {
                                        view.edit_equalizer(Some(name.clone()), preset.clone(), cx);
                                    }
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
                            editable,
                        )
                        .when(editable, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                if view.can_edit_equalizer() {
                                    view.edit_equalizer(None, EqPreset::flat(), cx);
                                }
                            }))
                        }),
                    ),
            )
            .child(RevealFocusedItem {
                id: "eq-plot-reveal".into(),
                item: eq_plot::plot(
                    &preview.bands,
                    Rc::clone(&preview.points),
                    &editor.focus,
                    &editor.drag,
                    plot_mode,
                    MainView::edit_equalizer_band,
                    cx,
                )
                .when_some(invalid_draft_notice, |plot, message| {
                    plot.aria_description(message)
                })
                .into_any_element(),
                scroll: self.scroll.clone(),
                top_clearance: px(space::MD),
                #[cfg(all(test, windows, feature = "capture"))]
                capture: None,
            })
            .child(
                div()
                    .w_full()
                    .text_size(px(text::METADATA))
                    .text_color(theme(cx).dimmed())
                    .child(crate::tr!("settings.eq-curve")),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(text::METADATA))
                    .text_color(theme(cx).dimmed())
                    .child(crate::tr!("settings.eq-axis")),
            )
            .when(valid && peak > 0.0 && notice.is_none(), |section| {
                let peak = crate::localization::active().decimal(peak, 1);
                section.child(inline_notice(
                    "eq-clipping",
                    crate::trf!("settings.eq-clipping", peak = peak),
                    NoticeTone::Warning,
                    cx,
                ))
            })
            .when_some(invalid_draft_notice, |section, message| {
                section.child(inline_notice(
                    "eq-invalid-draft",
                    message,
                    NoticeTone::Warning,
                    cx,
                ))
            })
            .when_some(notice, |section, (id, message)| {
                section.child(
                    div()
                        .w_full()
                        .text_size(px(text::METADATA))
                        .child(crate::ui::music::status(id, message)),
                )
            })
            .when(interactive && notice.is_none(), |section| {
                section
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::SM))
                            .child(div().w_full().max_w(px(280.)).child(editor.name.clone()))
                            .child(div().w_full().max_w(px(140.)).child(editor.preamp.clone())),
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
                                    editable && editor.active < MAX_BANDS,
                                )
                                .when(
                                    editable && editor.active < MAX_BANDS,
                                    |row| {
                                        row.on_activate(cx.listener(|view, _, _, cx| {
                                            if view.can_edit_equalizer() {
                                                view.sound_settings.editor.add_band(cx);
                                                cx.notify();
                                            }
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
                                    editable && editor.active > 1,
                                )
                                .when(
                                    editable && editor.active > 1,
                                    |row| {
                                        row.on_activate(cx.listener(|view, _, _, cx| {
                                            if view.can_edit_equalizer() {
                                                view.sound_settings.editor.remove_band();
                                                cx.notify();
                                            }
                                        }))
                                    },
                                ),
                            ),
                    )
            })
            .child(
                presentation::actions()
                    .items_center()
                    .child(
                        option(
                            glass,
                            "eq-import-autoeq",
                            crate::tr!("settings.eq-import-autoeq"),
                            1_172,
                            None,
                            editable,
                        )
                        .when(editable, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                if !view.can_edit_equalizer() {
                                    return;
                                }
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
                            "eq-import-file",
                            crate::tr!("settings.eq-import-file"),
                            1_177,
                            None,
                            editable,
                        )
                        .when(editable, |row| {
                            row.on_activate(cx.listener(|view, _, _, cx| {
                                view.import_equalizer_file(cx);
                            }))
                        }),
                    )
                    .child(
                        primary_option(
                            glass,
                            "eq-save-preset",
                            crate::tr!("settings.eq-save"),
                            1_173,
                            editable && valid,
                        )
                        .when(editable && valid, |row| {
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
                                editable,
                            )
                            .when(editable, |row| {
                                row.on_activate(cx.listener(move |view, _, _, cx| {
                                    view.delete_equalizer_preset(&name, cx);
                                }))
                            }),
                        )
                    }),
            )
            .when(draft_changed && notice.is_none(), |section| {
                section.child(presentation::note(
                    crate::tr!("settings.eq-save-before-assign"),
                    cx,
                ))
            })
            .child(
                presentation::actions()
                    .when_some(
                        selected
                            .zip(output)
                            .filter(|(name, _)| assigned != Some(name.as_str())),
                        |row, (selected, output)| {
                            let label = crate::trf!(
                                "settings.eq-output-action-accessible",
                                action = crate::tr!("settings.eq-assign"),
                                profile = selected,
                                output = &output.label,
                            );
                            let name = selected.clone();
                            let output = output.id.clone();
                            row.child(
                                option(
                                    glass,
                                    "eq-assign-output",
                                    crate::tr!("settings.eq-assign"),
                                    1_175,
                                    None,
                                    editable && !draft_changed,
                                )
                                .aria_label(label)
                                .when(
                                    editable && !draft_changed,
                                    |row| {
                                        row.on_activate(cx.listener(move |view, _, _, cx| {
                                            view.assign_equalizer(&output, Some(name.clone()), cx);
                                        }))
                                    },
                                ),
                            )
                        },
                    )
                    .when_some(output.zip(assigned), |row, (output, profile)| {
                        let label = crate::trf!(
                            "settings.eq-output-action-accessible",
                            action = crate::tr!("settings.eq-disable"),
                            profile,
                            output = &output.label,
                        );
                        let output = output.id.clone();
                        row.child(
                            option(
                                glass,
                                "eq-clear-output",
                                crate::tr!("settings.eq-disable"),
                                1_176,
                                None,
                                editable,
                            )
                            .aria_label(label)
                            .when(editable, |row| {
                                row.on_activate(cx.listener(move |view, _, _, cx| {
                                    view.assign_equalizer(&output, None, cx);
                                }))
                            }),
                        )
                    }),
            )
    }

    fn editable_equalizer_preferences(&self) -> Option<&SoundPreferences> {
        self.sound_settings
            .preferences
            .as_ref()
            .filter(|preferences| {
                eq_plot::Mode::for_output(
                    preferences.output_mode,
                    self.player_snapshot.equalizer_output.is_some(),
                    self.sound_settings.controls_enabled(),
                )
                .editable()
            })
    }

    fn can_edit_equalizer(&self) -> bool {
        self.editable_equalizer_preferences().is_some()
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

    fn edit_equalizer_band(&mut self, index: usize, band: EqBand, cx: &mut Context<Self>) {
        if !self.can_edit_equalizer() {
            return;
        }
        self.sound_settings.editor.set_band(index, band, cx);
        cx.notify();
    }

    fn import_equalizer_file(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_equalizer() || self.sound_settings.editor.import.is_some() {
            return;
        }
        let draft = self.sound_settings.editor.draft(cx);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::tr!("settings.eq-import-file").into()),
        });
        self.sound_settings.editor.import = Some(cx.spawn(async move |view, cx| {
            let path = paths
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let Some(path) = path else {
                let _ = view.update(cx, |view, cx| {
                    view.sound_settings.editor.import = None;
                    cx.notify();
                });
                return;
            };
            let text = crate::runtime::disk()
                .spawn(move || read_eq_import(path))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.sound_settings.editor.import = None;
                if !view.can_edit_equalizer() || view.sound_settings.editor.draft(cx) != draft {
                    cx.notify();
                    return;
                }
                let imported =
                    text.is_some_and(|text| view.sound_settings.editor.import(&text, cx));
                view.sound_settings.error =
                    (!imported).then(|| crate::tr!("settings.eq-file-failed").to_string());
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_equalizer_preset(&mut self, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.editable_equalizer_preferences().cloned() else {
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
        if preferences.validate().is_ok() {
            self.sound_settings.editor.selected = Some(name);
        }
        self.save_sound_settings(preferences, cx);
    }

    fn delete_equalizer_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(mut preferences) = self.editable_equalizer_preferences().cloned() else {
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
        if self
            .player_snapshot
            .equalizer_output
            .as_ref()
            .is_none_or(|device| device.id != output)
        {
            return;
        }
        let Some(mut preferences) = self.editable_equalizer_preferences().cloned() else {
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

#[cfg(all(windows, feature = "capture"))]
impl MainView {
    pub fn edit_equalizer_for_capture(
        &mut self,
        bands: Vec<(f64, f64, f64)>,
        preamp_db: f64,
        presets: &[&str],
        bypassed: bool,
        cx: &mut Context<Self>,
    ) {
        let preset = EqPreset {
            preamp_db,
            bands: bands
                .into_iter()
                .map(|(frequency_hz, gain_db, q)| EqBand {
                    frequency_hz,
                    gain_db,
                    q,
                })
                .collect(),
        };
        if let Some(preferences) = self.sound_settings.preferences.as_mut() {
            preferences.equalizer.presets = presets
                .iter()
                .map(|name| ((*name).to_owned(), preset.clone()))
                .collect();
            preferences.output_mode = if bypassed {
                crate::playback::OutputMode::BitPerfect
            } else {
                crate::playback::OutputMode::Shared
            };
        }
        let selected = presets.first().map(|name| (*name).to_owned());
        self.edit_equalizer(selected, preset, cx);
    }

    pub fn set_equalizer_output_for_capture(
        &mut self,
        id: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        self.player_snapshot.equalizer_output = Some(crate::playback::AudioDevice {
            id: id.to_owned(),
            label: label.to_owned(),
        });
        cx.notify();
    }

    pub fn clear_equalizer_output_for_capture(&mut self, cx: &mut Context<Self>) {
        self.player_snapshot.equalizer_output = None;
        cx.notify();
    }

    pub fn focus_equalizer_band_for_capture(
        &mut self,
        index: usize,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> bool {
        let Some(handle) = self.sound_settings.editor.focus.get(index).cloned() else {
            return false;
        };
        window.focus(&handle, cx);
        handle.is_focused(window)
    }

    pub fn save_equalizer_preset_for_capture(&mut self, name: &str, cx: &mut Context<Self>) {
        self.sound_settings
            .editor
            .name
            .update(cx, |field, cx| field.set_text(name, cx));
        self.save_equalizer_preset(cx);
    }

    pub fn select_equalizer_preset_for_capture(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(preset) = self
            .sound_settings
            .preferences
            .as_ref()
            .and_then(|preferences| preferences.equalizer.presets.get(name))
            .cloned()
        else {
            return false;
        };
        self.edit_equalizer(Some(name.to_owned()), preset, cx);
        true
    }

    pub fn assign_equalizer_for_capture(
        &mut self,
        output: &str,
        preset: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.assign_equalizer(output, preset, cx);
    }

    pub fn import_equalizer_for_capture(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let imported = self.sound_settings.editor.import(text, cx);
        self.sound_settings.error =
            (!imported).then(|| crate::tr!("settings.eq-autoeq-failed").to_string());
        cx.notify();
        imported
    }

    pub fn equalizer_state_for_capture(&self, cx: &App) -> Value {
        let preferences = self.sound_settings.preferences.as_ref();
        let editor = &self.sound_settings.editor;
        let profile = editor.read_profile(cx);
        let bypassed =
            preferences.is_some_and(|preferences| preferences.output_mode.bypasses_dsp());
        let peak = profile
            .as_ref()
            .map(|profile| eq_response::peak_db(&profile.bands) + profile.preamp_db);
        let output = self.player_snapshot.equalizer_output.as_ref();
        json!({
            "ready": preferences.is_some(),
            "bypassed": bypassed,
            "output_mode": preferences.map(|preferences| match preferences.output_mode {
                crate::playback::OutputMode::Shared => "shared",
                crate::playback::OutputMode::Exclusive => "exclusive",
                crate::playback::OutputMode::BitPerfect => "bit-perfect",
            }),
            "preamp_db": profile.as_ref().map(|profile| profile.preamp_db),
            "bands": profile.as_ref().map(|profile| profile.bands.iter().map(|band| json!([
                band.frequency_hz,
                band.gain_db,
                band.q,
            ])).collect::<Vec<_>>()),
            "active": editor.active,
            "presets": preferences.map(|preferences| {
                preferences.equalizer.presets.keys().cloned().collect::<Vec<_>>()
            }),
            "preset_profiles": preferences.map(|preferences| &preferences.equalizer.presets),
            "outputs": preferences.map(|preferences| &preferences.equalizer.outputs),
            "output": output.map(|output| json!({ "id": output.id, "label": output.label })),
            "assigned": output.and_then(|output| {
                preferences.and_then(|preferences| preferences.equalizer.preset_for(&output.id))
            }),
            "selected": editor.selected,
            "saving": self.sound_settings.saving,
            "pending": self.sound_settings.pending.is_some(),
            "peak_db": peak,
            "clipping": peak.is_some_and(|peak| peak > 0.),
            "curve": profile.as_ref().map(|profile| {
                eq_response::curve(&profile.bands, 9).collect::<Vec<_>>()
            }),
            "plot": eq_plot::geometry_for_capture(),
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::{App, AppContext as _, TestAppContext};
    use guise::TextInput;

    use super::eq_plot::{frequency_fraction, gain_fraction};
    use super::{EqEditor, preamp_db};

    fn editor_with(cx: &mut App, preamp: &str, rows: &[[&str; 3]]) -> EqEditor {
        EqEditor {
            heading: cx.focus_handle(),
            name: cx.new(TextInput::new),
            preamp: cx.new(|cx| TextInput::new(cx).value(preamp)),
            bands: rows
                .iter()
                .map(|row| {
                    std::array::from_fn(|index| cx.new(|cx| TextInput::new(cx).value(row[index])))
                })
                .collect(),
            focus: (0..12).map(|_| cx.focus_handle()).collect(),
            active: rows.len(),
            selected: None,
            drag: super::eq_plot::BandDrag::default(),
            preview: Default::default(),
            preview_dirty: true.into(),
            preview_valid: false.into(),
            import: None,
        }
    }

    #[test]
    fn empty_preamp_reaches_read_profile_with_bands_intact() {
        let context = TestAppContext::single();
        context.update(|cx| {
            let editor = editor_with(cx, "", &[["120", "6", "1"], ["1000", "3", "1.2"]]);
            let preset = editor
                .read_profile(cx)
                .expect("empty preamp is zero and bands stay intact");
            assert_eq!(preset.preamp_db, 0.0);
            assert_eq!(preset.bands.len(), 2);
            assert_eq!(preset.bands[0].frequency_hz, 120.0);
            assert_eq!(preset.bands[0].gain_db, 6.0);
            assert_eq!(preset.bands[1].q, 1.2);
        });
    }

    #[test]
    fn empty_preamp_means_zero_instead_of_flat_plot() {
        assert_eq!(preamp_db(""), Some(0.0));
        assert_eq!(preamp_db("   "), Some(0.0));
        assert_eq!(preamp_db("0"), Some(0.0));
        assert_eq!(preamp_db("-6,5"), Some(-6.5));
        assert_eq!(preamp_db("nope"), None);
    }

    #[test]
    fn plot_axes_are_logarithmic_in_frequency_and_linear_in_gain() {
        assert_eq!(frequency_fraction(20.), 0.);
        assert_eq!(frequency_fraction(20_000.), 1.);
        assert_eq!(frequency_fraction(2_000_000.), 1.);
        assert!((frequency_fraction(632.455_532_475_939_3) - 0.5).abs() < 1e-4);
        assert_eq!(gain_fraction(12.), 0.);
        assert_eq!(gain_fraction(0.), 0.5);
        assert_eq!(gain_fraction(-12.), 1.);
        assert_eq!(gain_fraction(40.), 0.);
    }
}
