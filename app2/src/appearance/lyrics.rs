use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct LyricsTypography {
    pub(crate) font: LyricsFont,
    pub(crate) size: LyricsTextSize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LyricsFont {
    #[default]
    Default,
    SystemSans,
    Serif,
}

impl LyricsFont {
    pub(crate) const ALL: [Self; 3] = [Self::Default, Self::SystemSans, Self::Serif];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::SystemSans => "system-sans",
            Self::Serif => "serif",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|font| font.as_str() == value)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LyricsTextSize {
    Small,
    #[default]
    Standard,
    Large,
}

impl LyricsTextSize {
    pub(crate) const ALL: [Self; 3] = [Self::Small, Self::Standard, Self::Large];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Standard => "standard",
            Self::Large => "large",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.as_str() == value)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Small => crate::tr!("settings.lyrics.small"),
            Self::Standard => crate::tr!("settings.lyrics.standard"),
            Self::Large => crate::tr!("settings.lyrics.large"),
        }
    }

    pub(crate) fn apply(self, baseline: f32) -> f32 {
        baseline
            * match self {
                Self::Small => 0.85,
                Self::Standard => 1.,
                Self::Large => 1.25,
            }
    }
}
