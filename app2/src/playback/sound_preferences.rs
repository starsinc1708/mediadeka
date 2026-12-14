use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::{OutputMode, SourcePriority, TransitionPreferences};
use crate::providers::ProviderId;

const MAX_PRESETS: usize = 12;
const MAX_OUTPUTS: usize = 32;
const MIN_PREAMP_DB: f64 = -30.0;
const MAX_PREAMP_DB: f64 = 12.0;

pub(crate) const MAX_BANDS: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SoundPreferences {
    pub playback: PlaybackPreferences,
    pub transitions: TransitionPreferences,
    pub equalizer: EqualizerSettings,
    pub prefer_uncensored: bool,
    pub output_mode: OutputMode,
    pub normalization: Normalization,
    #[serde(alias = "prefer_internal_audio", deserialize_with = "source_priority")]
    pub source_priority: SourcePriority,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_profile: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AudioSource {
    Local,
    Torrent,
    Provider(ProviderId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PlaybackPreferences {
    pub prefetch_count: u8,
    pub fallback: bool,
    pub economical_streaming: bool,
    pub order: Vec<AudioSource>,
}

impl Default for PlaybackPreferences {
    fn default() -> Self {
        use AudioSource::{Local, Provider, Torrent};
        Self {
            prefetch_count: 2,
            fallback: true,
            economical_streaming: false,
            order: vec![
                Provider(ProviderId::Spotify),
                Provider(ProviderId::YandexMusic),
                Local,
                Torrent,
                Provider(ProviderId::SoundCloud),
                Provider(ProviderId::Jellyfin),
                Provider(ProviderId::OpenSubsonic),
            ],
        }
    }
}

impl PlaybackPreferences {
    fn valid(&self) -> bool {
        let expected = Self::default().order;
        self.prefetch_count <= 2
            && self.order.len() == expected.len()
            && expected.iter().all(|source| self.order.contains(source))
    }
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
    pub(crate) fn set_source_priority(
        &mut self,
        priority: SourcePriority,
        profile: Option<String>,
    ) {
        self.source_priority = priority;
        self.source_profile = profile;
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.transitions.crossfade_secs > TransitionPreferences::MAX_CROSSFADE {
            return Err(crate::tr!("settings.crossfade-range"));
        }
        if !self.playback.valid()
            || self.source_profile.as_ref().is_some_and(|profile| {
                self.source_priority.provider().is_none()
                    || profile.trim().is_empty()
                    || profile.len() > 4096
                    || profile.chars().any(char::is_control)
            })
        {
            return Err(crate::tr!("settings.audio-source-profile-unavailable"));
        }
        self.equalizer.validate()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Normalization {
    #[default]
    Off,
    Loudness,
}

impl Normalization {
    pub(super) const fn label(self) -> Option<&'static std::ffi::CStr> {
        match self {
            Self::Off => None,
            Self::Loudness => Some(c"lavfi=[loudnorm=I=-16:TP=-1.5:LRA=11]"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct EqualizerSettings {
    pub presets: BTreeMap<String, EqPreset>,
    pub outputs: BTreeMap<String, String>,
}

impl EqualizerSettings {
    pub(crate) fn preset_for(&self, output: &str) -> Option<&str> {
        self.outputs.get(output).map(String::as_str)
    }

    pub(super) fn profile_for(&self, output: &str) -> Option<&EqPreset> {
        self.presets.get(self.preset_for(output)?)
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.presets.len() > MAX_PRESETS || self.outputs.len() > MAX_OUTPUTS {
            return Err(crate::tr!("settings.eq-limit"));
        }
        for (name, preset) in &self.presets {
            if name.trim() != name
                || name.is_empty()
                || name.chars().count() > 48
                || name.chars().any(char::is_control)
            {
                return Err(crate::tr!("settings.eq-name-length"));
            }
            if !preset.is_valid() {
                return Err(crate::tr!("settings.eq-band-count"));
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredPreset")]
pub(crate) struct EqPreset {
    pub preamp_db: f64,
    pub bands: Vec<EqBand>,
}

impl EqPreset {
    pub(crate) fn flat() -> Self {
        Self {
            preamp_db: 0.0,
            bands: EqBand::default_bands(),
        }
    }

    pub(crate) fn headroom_db(&self) -> f64 {
        let boost: f64 = self.bands.iter().map(|band| band.gain_db.max(0.0)).sum();
        if self.preamp_db < 0.0 {
            self.preamp_db
        } else {
            self.preamp_db - boost
        }
    }

    fn is_valid(&self) -> bool {
        (MIN_PREAMP_DB..=MAX_PREAMP_DB).contains(&self.preamp_db)
            && !self.bands.is_empty()
            && self.bands.len() <= MAX_BANDS
            && self.bands.iter().all(|band| band.is_valid())
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredPreset {
    Bands(Vec<EqBand>),
    Profile {
        #[serde(default)]
        preamp_db: f64,
        bands: Vec<EqBand>,
    },
}

impl From<StoredPreset> for EqPreset {
    fn from(stored: StoredPreset) -> Self {
        match stored {
            StoredPreset::Bands(bands) => Self {
                preamp_db: 0.0,
                bands,
            },
            StoredPreset::Profile { preamp_db, bands } => Self { preamp_db, bands },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct EqBand {
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

impl EqBand {
    pub(crate) fn default_bands() -> Vec<Self> {
        vec![Self::flat(120.0), Self::flat(1_000.0), Self::flat(6_000.0)]
    }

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
    assert_eq!(preferences.playback.prefetch_count, 2);
    assert!(preferences.playback.fallback);
    assert_eq!(preferences.output_mode, OutputMode::Shared);
    assert_eq!(preferences.normalization, Normalization::Off);
    assert_eq!(preferences.transitions.crossfade_secs, 3);
}

#[cfg(test)]
#[test]
fn legacy_band_arrays_load_as_profiles_without_preamp() {
    let preferences: SoundPreferences = serde_json::from_str(
        r#"{"equalizer":{"presets":{"Наушники":[{"frequency_hz":120.0,"gain_db":3.0,"q":1.0},{"frequency_hz":1000.0,"gain_db":-2.0,"q":1.4},{"frequency_hz":6000.0,"gain_db":0.0,"q":1.0}]},"outputs":{"wasapi/lab":"Наушники"}}}"#,
    )
    .unwrap();
    let preset = preferences.equalizer.profile_for("wasapi/lab").unwrap();
    assert_eq!(preset.preamp_db, 0.0);
    assert_eq!(preset.bands.len(), 3);
    assert_eq!(preset.bands[1].gain_db, -2.0);
    assert_eq!(preferences.equalizer.presets.len(), 1);
}

#[cfg(test)]
#[test]
fn auto_eq_preamp_supplies_headroom_instead_of_the_gain_sum() {
    let preset = EqPreset {
        preamp_db: -6.5,
        bands: vec![
            EqBand {
                frequency_hz: 105.0,
                gain_db: 5.5,
                q: 0.7,
            },
            EqBand {
                frequency_hz: 8_000.0,
                gain_db: -3.0,
                q: 1.0,
            },
        ],
    };
    assert_eq!(preset.headroom_db(), -6.5);
    let manual = EqPreset {
        preamp_db: 0.0,
        ..preset
    };
    assert_eq!(manual.headroom_db(), -5.5);
}

#[test]
fn playback_settings_accept_only_bounded_depth_and_complete_source_order() {
    let mut settings = PlaybackPreferences::default();
    for depth in 0..=3 {
        settings.prefetch_count = depth;
        assert_eq!(settings.valid(), depth <= 2);
    }
    settings.prefetch_count = 2;
    settings.order[0] = AudioSource::Local;
    assert!(!settings.valid());
}
