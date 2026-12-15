use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::providers::ProviderId;

use super::{AudioQuality, PlaybackPreferences, SoundSource};
use crate::storage::Account;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SourceKey {
    Local(PathBuf),
    Cached(PathBuf),
    Provider {
        provider: ProviderId,
        profile: String,
        id: String,
        binding: Box<Account>,
    },
    Link,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum SourcePreference {
    #[default]
    Automatic,
    Priority(SourcePriority),
    Ranked {
        original: bool,
        uncensored: bool,
        settings: PlaybackPreferences,
    },
    ProfilePriority(ProviderId, Option<String>),
    StrictProfile(ProviderId, Option<String>),
    PreferExplicit(Box<SourcePreference>),
    Only(SourceKey),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct SourceFallback {
    pub(crate) preferred_profile: Option<ProviderId>,
    pub(crate) uncensored_version: bool,
}

impl SourceFallback {
    pub(crate) fn profile_label(self) -> Option<String> {
        self.preferred_profile.map(|provider| {
            crate::trf!(
                "playback.preferred-profile-unavailable",
                provider = provider.display_name()
            )
        })
    }

    pub(crate) fn version_label(self) -> Option<&'static str> {
        self.uncensored_version
            .then(|| crate::tr!("playback.uncensored-version-unavailable"))
    }
}

impl SourcePreference {
    pub(super) fn prefers_explicit(&self) -> bool {
        matches!(
            self,
            Self::PreferExplicit(_)
                | Self::Ranked {
                    uncensored: true,
                    ..
                }
        )
    }

    pub(super) fn without_version(&self) -> &Self {
        match self {
            Self::PreferExplicit(preference) => preference,
            _ => self,
        }
    }

    pub(super) fn allows_prepared_cache(&self) -> bool {
        matches!(
            self,
            Self::Automatic | Self::Priority(SourcePriority::PreferLocal)
        )
    }

    pub(super) fn uses_direct_local_file(&self) -> bool {
        !matches!(
            self,
            Self::StrictProfile(..) | Self::Only(_) | Self::Ranked { .. } | Self::PreferExplicit(_)
        )
    }

    pub(super) fn requires_prepared_transition_file(&self) -> bool {
        matches!(self, Self::PreferExplicit(_) | Self::Ranked { .. })
    }

    pub(super) fn strict_target(&self) -> Option<(ProviderId, Option<&str>)> {
        match self.without_version() {
            Self::StrictProfile(provider, profile) => Some((*provider, profile.as_deref())),
            _ => None,
        }
    }

    pub(super) fn allows_prefetch(&self) -> bool {
        !matches!(self, Self::Only(_))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourcePriority {
    #[default]
    Automatic,
    Original,
    Ordered,
    PreferInternal,
    PreferQuality,
    PreferLocal,
    PreferProvider(ProviderId),
    StrictProvider(ProviderId),
}

impl SourcePriority {
    pub(crate) fn provider(self) -> Option<ProviderId> {
        match self {
            Self::PreferProvider(provider) | Self::StrictProvider(provider) => Some(provider),
            _ => None,
        }
    }

    pub(crate) fn supports_provider(provider: ProviderId) -> bool {
        matches!(
            provider,
            ProviderId::Spotify
                | ProviderId::YandexMusic
                | ProviderId::SoundCloud
                | ProviderId::Jellyfin
                | ProviderId::OpenSubsonic
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SourceReadiness {
    Standard,
    NeedsVerification,
}

#[derive(Clone)]
pub(crate) struct SourceOption {
    pub key: SourceKey,
    pub source: SoundSource,
    pub quality: Option<AudioQuality>,
    pub label_detail: Option<String>,
    pub readiness: SourceReadiness,
}

impl SourceOption {
    pub(crate) fn readiness_label(&self) -> Option<&'static str> {
        (self.readiness == SourceReadiness::NeedsVerification)
            .then_some(crate::tr!("player.verify-managed-original-on-play"))
    }

    pub(crate) fn label(&self) -> String {
        let mut label = self.source.label().to_owned();
        if let Some(detail) = &self.label_detail {
            label.push_str(&format!(" · {detail}"));
        }
        if let Some(quality) = &self.quality {
            label.push_str(&format!(" · {}", quality.compact_label()));
        }
        label
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StrictRetry {
    pub provider: ProviderId,
    profile: Option<String>,
    paused: bool,
}

impl StrictRetry {
    pub(super) fn into_start(self) -> SourceStart {
        SourceStart {
            preference: SourcePreference::StrictProfile(self.provider, self.profile),
            paused: self.paused,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct SourceStart {
    pub preference: SourcePreference,
    pub paused: bool,
}

impl SourceStart {
    pub(super) fn strict_retry(&self) -> Option<StrictRetry> {
        let (provider, profile) = self.preference.strict_target()?;
        Some(StrictRetry {
            provider,
            profile: profile.map(str::to_owned),
            paused: self.paused,
        })
    }
}
