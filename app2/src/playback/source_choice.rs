use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::providers::ProviderId;

use super::{AudioQuality, SoundSource};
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
    ProfilePriority(ProviderId, Option<String>),
    Only(SourceKey),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SourceFallback {
    PreferredProfile(ProviderId),
}

impl SourceFallback {
    pub(crate) fn label(self) -> String {
        match self {
            Self::PreferredProfile(provider) => {
                crate::trf!("playback.preferred-profile-unavailable", provider = provider.display_name())
            }
        }
    }
}

impl SourcePreference {
    pub(super) fn allows_prepared_cache(&self) -> bool {
        matches!(self, Self::Automatic | Self::Priority(SourcePriority::PreferLocal))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourcePriority {
    #[default]
    Automatic,
    PreferInternal,
    PreferQuality,
    PreferLocal,
    PreferProvider(ProviderId),
}

impl SourcePriority {
    pub(crate) fn supports_provider(provider: ProviderId) -> bool {
        matches!(provider,
            ProviderId::Spotify | ProviderId::YandexMusic | ProviderId::SoundCloud
                | ProviderId::Jellyfin | ProviderId::OpenSubsonic)
    }
}

#[derive(Clone)]
pub(crate) struct SourceOption {
    pub key: SourceKey,
    pub source: SoundSource,
    pub quality: Option<AudioQuality>,
    pub label_detail: Option<String>,
}

impl SourceOption {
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

#[derive(Clone, Default)]
pub(super) struct SourceStart {
    pub preference: SourcePreference,
    pub paused: bool,
}
