use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::TransitionPreferences;

const MAX_PRESETS: usize = 12;
const MAX_OUTPUTS: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SoundPreferences {
    pub transitions: TransitionPreferences,
    pub equalizer: EqualizerSettings,
}

impl SoundPreferences {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.transitions.crossfade_secs > TransitionPreferences::MAX_CROSSFADE {
            return Err("Длительность сведения должна быть от 0 до 12 секунд.");
        }
        self.equalizer.validate()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct EqualizerSettings {
    pub presets: BTreeMap<String, EqBands>,
    pub outputs: BTreeMap<String, String>,
}

impl EqualizerSettings {
    pub(crate) fn preset_for(&self, output: &str) -> Option<&str> {
        self.outputs.get(output).map(String::as_str)
    }

    pub(super) fn bands_for(&self, output: &str) -> Option<EqBands> {
        self.presets.get(self.preset_for(output)?).copied()
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.presets.len() > MAX_PRESETS || self.outputs.len() > MAX_OUTPUTS {
            return Err("Доступно до 12 пресетов и 32 привязок к аудиовыходам.");
        }
        for (name, bands) in &self.presets {
            if name.trim() != name
                || name.is_empty()
                || name.chars().count() > 48
                || name.chars().any(char::is_control)
            {
                return Err("Введите название пресета длиной от 1 до 48 знаков.");
            }
            if !bands.iter().all(|band| band.is_valid()) {
                return Err("Допустимы 20–20 000 Гц, −12…12 дБ и Q от 0,1 до 12.");
            }
        }
        if self.outputs.iter().any(|(output, preset)| {
            output.is_empty()
                || output.len() > 1_024
                || output.chars().any(char::is_control)
                || output.starts_with("dlna:")
                || !self.presets.contains_key(preset)
        }) {
            return Err("Некорректная привязка пресета к аудиовыходу.");
        }
        Ok(())
    }
}

pub(crate) type EqBands = [EqBand; 3];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct EqBand {
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

impl EqBand {
    pub(crate) const FLAT: EqBands = [Self::flat(120.0), Self::flat(1_000.0), Self::flat(6_000.0)];

    const fn flat(frequency_hz: f64) -> Self {
        Self {
            frequency_hz,
            gain_db: 0.0,
            q: 1.0,
        }
    }

    fn is_valid(self) -> bool {
        (20.0..=20_000.0).contains(&self.frequency_hz)
            && (-12.0..=12.0).contains(&self.gain_db)
            && (0.1..=12.0).contains(&self.q)
    }
}
