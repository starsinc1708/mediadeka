use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::{OutputMode, SourcePriority, TransitionPreferences};

const MAX_PRESETS: usize = 12;
const MAX_OUTPUTS: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SoundPreferences {
    pub transitions: TransitionPreferences,
    pub equalizer: EqualizerSettings,
    pub prefer_uncensored: bool,
    pub output_mode: OutputMode,
    #[serde(alias = "prefer_internal_audio", deserialize_with = "source_priority")]
    pub source_priority: SourcePriority,
}

fn source_priority<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourcePriority, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredPriority {
        Priority(SourcePriority),
        PreferInternal(bool),
    }

    StoredPriority::deserialize(deserializer).map(|stored| match stored {
        StoredPriority::Priority(priority) => priority,
        StoredPriority::PreferInternal(true) => SourcePriority::PreferInternal,
        StoredPriority::PreferInternal(false) => SourcePriority::Automatic,
    })
}

impl SoundPreferences {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.transitions.crossfade_secs > TransitionPreferences::MAX_CROSSFADE {
            return Err(crate::tr!("settings.crossfade-range"));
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
            return Err(crate::tr!("settings.eq-limit"));
        }
        for (name, bands) in &self.presets {
            if name.trim() != name
                || name.is_empty()
                || name.chars().count() > 48
                || name.chars().any(char::is_control)
            {
                return Err(crate::tr!("settings.eq-name-length"));
            }
            if !bands.iter().all(|band| band.is_valid()) {
                return Err(crate::tr!("settings.eq-range"));
            }
        }
        if self.outputs.iter().any(|(output, preset)| {
            output.is_empty()
                || output.len() > 1_024
                || output.chars().any(char::is_control)
                || output.starts_with("dlna:")
                || !self.presets.contains_key(preset)
        }) {
            return Err(crate::tr!("settings.eq-invalid-output"));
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

#[cfg(test)]
#[test]
fn legacy_profiles_default_to_shared_output() {
    let preferences: SoundPreferences =
        serde_json::from_str(r#"{"transitions":{"crossfade_secs":3}}"#).unwrap();
    assert_eq!(preferences.output_mode, OutputMode::Shared);
    assert_eq!(preferences.transitions.crossfade_secs, 3);
}
