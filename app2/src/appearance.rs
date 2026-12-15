//! The shell and Fluid Glass palette stored in the profile settings.
//!
//! Environment variables remain test and acceptance overrides. A normal launch
//! reads the saved row and keeps it across restarts.

use serde::{Deserialize, Serialize};

use crate::{localization::Locale, storage::Store, visual::VisualSettings};

mod lyrics;
pub(crate) use lyrics::{LyricsFont, LyricsTextSize, LyricsTypography};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TrackDensity {
    Compact,
    #[default]
    Standard,
    Comfortable,
}

impl TrackDensity {
    pub(crate) const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Comfortable];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Comfortable => "comfortable",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|density| density.as_str() == value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrackColumn {
    Artist,
    Album,
    Date,
    Source,
}

impl TrackColumn {
    pub(crate) const ALL: [Self; 4] = [Self::Artist, Self::Album, Self::Date, Self::Source];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Date => "date",
            Self::Source => "source",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TrackColumnVisibility(u8);

impl TrackColumnVisibility {
    const ALL_HIDDEN: u8 = (1 << TrackColumn::ALL.len()) - 1;

    pub(crate) fn parse(hidden_columns: u8) -> Option<Self> {
        (hidden_columns <= Self::ALL_HIDDEN).then_some(Self(hidden_columns))
    }

    pub(crate) const fn hidden_columns(self) -> u8 {
        self.0
    }

    pub(crate) const fn shows(self, column: TrackColumn) -> bool {
        self.0 & (1 << column as u8) == 0
    }

    pub(crate) const fn toggle(self, column: TrackColumn) -> Self {
        Self(self.0 ^ (1 << column as u8))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlaylistColumn {
    Artist,
    Album,
    Date,
    Duration,
}

impl PlaylistColumn {
    pub(crate) const ALL: [Self; 4] = [Self::Artist, Self::Album, Self::Date, Self::Duration];

    pub(crate) const fn width_bounds(self) -> (u16, u16) {
        match self {
            Self::Artist | Self::Album => (84, 440),
            Self::Date => (84, 180),
            Self::Duration => (44, 128),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct PlaylistColumnWidths([Option<u16>; PlaylistColumn::ALL.len()]);

impl PlaylistColumnWidths {
    pub(crate) fn width(self, column: PlaylistColumn) -> Option<f32> {
        self.0[column as usize].map(f32::from)
    }

    pub(crate) fn set(&mut self, column: PlaylistColumn, width: f32) {
        let (min, max) = column.width_bounds();
        self.0[column as usize] = Some((width.round() as u16).clamp(min, max));
    }

    pub(crate) fn is_valid(self) -> bool {
        PlaylistColumn::ALL
            .into_iter()
            .zip(self.0)
            .all(|(column, width)| {
                let (min, max) = column.width_bounds();
                width.is_none_or(|width| (min..=max).contains(&width))
            })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GlassPalette {
    #[default]
    Auto,
    Solar,
    Abyss,
    Ultraviolet,
    Monochrome,
    Ember,
    Acid,
    Glacier,
    Rosewood,
}

impl GlassPalette {
    pub const ALL: [Self; 9] = [
        Self::Auto,
        Self::Solar,
        Self::Abyss,
        Self::Ultraviolet,
        Self::Monochrome,
        Self::Ember,
        Self::Acid,
        Self::Glacier,
        Self::Rosewood,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Solar => "solar",
            Self::Abyss => "abyss",
            Self::Ultraviolet => "ultraviolet",
            Self::Monochrome => "monochrome",
            Self::Ember => "ember",
            Self::Acid => "acid",
            Self::Glacier => "glacier",
            Self::Rosewood => "rosewood",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "solar" => Some(Self::Solar),
            "abyss" => Some(Self::Abyss),
            "ultraviolet" => Some(Self::Ultraviolet),
            "monochrome" => Some(Self::Monochrome),
            "ember" => Some(Self::Ember),
            "acid" => Some(Self::Acid),
            "glacier" => Some(Self::Glacier),
            "rosewood" => Some(Self::Rosewood),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => crate::tr!("settings.palette.auto"),
            Self::Solar => "Solar",
            Self::Abyss => "Abyss",
            Self::Ultraviolet => "Ultraviolet",
            Self::Monochrome => "Monochrome",
            Self::Ember => "Ember",
            Self::Acid => "Acid",
            Self::Glacier => "Glacier",
            Self::Rosewood => "Rosewood",
        }
    }

    /// `MEDIADEKA_GLASS_THEME` keeps fixed-theme acceptance runs reproducible.
    pub fn env_override() -> Option<Self> {
        Self::parse(
            &std::env::var("MEDIADEKA_GLASS_THEME")
                .ok()?
                .trim()
                .to_ascii_lowercase(),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Appearance {
    pub palette: GlassPalette,
    pub visual: VisualSettings,
    pub(crate) lyrics: LyricsTypography,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct StartupPreferences {
    pub(crate) appearance: Appearance,
    pub(crate) language: Locale,
    pub(crate) interface_size: Option<u8>,
}

static PRELOADED: std::sync::OnceLock<StartupPreferences> = std::sync::OnceLock::new();

impl StartupPreferences {
    fn load() -> Self {
        let store = match Store::open_default() {
            Ok(store) => store,
            Err(error) => {
                eprintln!("Не удалось открыть профиль Mediadeka: {error}");
                return Self::default();
            }
        };
        let appearance = store.appearance().unwrap_or_else(|error| {
            eprintln!("Не удалось прочитать сохранённое оформление: {error}");
            None
        });
        let language = store.interface_language().unwrap_or_else(|error| {
            eprintln!("Не удалось прочитать язык интерфейса: {error}");
            Locale::default()
        });
        let interface_size = store
            .profile_preferences()
            .map(|profile| profile.interface_size)
            .inspect_err(|error| eprintln!("Не удалось прочитать размер интерфейса: {error}"))
            .ok();
        Self {
            appearance: appearance.unwrap_or_default(),
            language,
            interface_size,
        }
    }

    pub(crate) fn preload() {
        #[cfg(test)]
        if std::env::var_os("MEDIADEKA_NATIVE_E2E").is_none() {
            return;
        }
        if PRELOADED.get().is_none() {
            let loaded = crate::runtime::wait(crate::runtime::database().spawn(Self::load));
            let _ = PRELOADED.set(loaded);
        }
    }

    pub(crate) fn startup() -> Self {
        let mut preferences = PRELOADED.get().copied().unwrap_or_else(Self::load);
        if let Some(palette) = GlassPalette::env_override() {
            preferences.appearance.palette = palette;
        }
        preferences.appearance.visual = preferences.appearance.visual.with_env();
        preferences
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_round_trips_through_its_stored_name() {
        for palette in GlassPalette::ALL {
            assert_eq!(GlassPalette::parse(palette.as_str()), Some(palette));
        }
        assert_eq!(GlassPalette::parse("unknown"), None);
    }
}
