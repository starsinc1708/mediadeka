use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderId {
    Spotify,
    YouTubeMusic,
    YandexMusic,
    #[serde(rename = "soundcloud")]
    SoundCloud,
    Jellyfin,
    #[serde(rename = "opensubsonic")]
    OpenSubsonic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProviderCapabilities {
    pub home: bool,
    pub search: bool,
    pub collections: bool,
    pub track_radio: bool,
    pub station: bool,
    pub recommendations: bool,
    pub like_read: bool,
    pub like_write: bool,
    pub playlist_append: bool,
    pub original_download: bool,
    pub server_history: bool,
    pub scrobble: bool,
    pub guest_home: bool,
    pub profile_selection: bool,
    pub device_code: bool,
}

impl ProviderCapabilities {
    const NONE: Self = Self {
        home: false,
        search: false,
        collections: false,
        track_radio: false,
        station: false,
        recommendations: false,
        like_read: false,
        like_write: false,
        playlist_append: false,
        original_download: false,
        server_history: false,
        scrobble: false,
        guest_home: false,
        profile_selection: false,
        device_code: false,
    };
}

impl ProviderId {
    pub const ALL: [Self; 6] = [
        Self::Spotify,
        Self::YouTubeMusic,
        Self::YandexMusic,
        Self::SoundCloud,
        Self::Jellyfin,
        Self::OpenSubsonic,
    ];

    pub(crate) const fn capabilities(self) -> ProviderCapabilities {
        match self {
            Self::Spotify => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                track_radio: true,
                recommendations: true,
                like_read: true,
                like_write: true,
                playlist_append: true,
                ..ProviderCapabilities::NONE
            },
            Self::YandexMusic => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                track_radio: true,
                station: true,
                recommendations: true,
                like_read: true,
                like_write: true,
                playlist_append: true,
                device_code: true,
                ..ProviderCapabilities::NONE
            },
            Self::YouTubeMusic => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                recommendations: true,
                like_read: true,
                like_write: true,
                playlist_append: true,
                server_history: true,
                guest_home: true,
                profile_selection: true,
                ..ProviderCapabilities::NONE
            },
            Self::SoundCloud => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                track_radio: true,
                station: true,
                recommendations: true,
                like_read: true,
                like_write: true,
                original_download: true,
                server_history: true,
                ..ProviderCapabilities::NONE
            },
            Self::Jellyfin => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                like_read: true,
                like_write: true,
                playlist_append: true,
                original_download: true,
                device_code: true,
                ..ProviderCapabilities::NONE
            },
            Self::OpenSubsonic => ProviderCapabilities {
                home: true,
                search: true,
                collections: true,
                like_read: true,
                ..ProviderCapabilities::NONE
            },
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::YouTubeMusic => "youtube-music",
            Self::YandexMusic => "yandex-music",
            Self::SoundCloud => "soundcloud",
            Self::Jellyfin => "jellyfin",
            Self::OpenSubsonic => "opensubsonic",
        }
    }

    pub(crate) const fn is_profile_scoped(self) -> bool {
        matches!(self, Self::Jellyfin | Self::OpenSubsonic)
    }
}

pub(crate) fn provider_index(provider: ProviderId) -> usize {
    ProviderId::ALL
        .into_iter()
        .position(|entry| entry == provider)
        .expect("built-in provider")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_gated_matrix() {
        for provider in ProviderId::ALL {
            let capabilities = provider.capabilities();
            assert!(capabilities.home);
            assert!(capabilities.search);
            assert!(capabilities.collections);
            assert!(capabilities.like_read);
            assert_eq!(
                capabilities.track_radio,
                matches!(
                    provider,
                    ProviderId::Spotify | ProviderId::YandexMusic | ProviderId::SoundCloud
                )
            );
            assert_eq!(
                capabilities.station,
                matches!(provider, ProviderId::YandexMusic | ProviderId::SoundCloud)
            );
            assert_eq!(
                capabilities.recommendations,
                matches!(
                    provider,
                    ProviderId::Spotify
                        | ProviderId::YandexMusic
                        | ProviderId::YouTubeMusic
                        | ProviderId::SoundCloud
                )
            );
            assert_eq!(
                capabilities.like_write,
                provider != ProviderId::OpenSubsonic
            );
            assert_eq!(
                capabilities.playlist_append,
                matches!(
                    provider,
                    ProviderId::Spotify
                        | ProviderId::YandexMusic
                        | ProviderId::YouTubeMusic
                        | ProviderId::Jellyfin
                )
            );
            assert_eq!(
                capabilities.original_download,
                matches!(provider, ProviderId::Jellyfin | ProviderId::SoundCloud)
            );
            assert_eq!(
                capabilities.guest_home,
                provider == ProviderId::YouTubeMusic
            );
            assert_eq!(
                capabilities.profile_selection,
                provider == ProviderId::YouTubeMusic
            );
            assert_eq!(
                capabilities.device_code,
                matches!(provider, ProviderId::YandexMusic | ProviderId::Jellyfin)
            );
            assert!(!capabilities.scrobble);
        }
    }

    #[test]
    fn only_youtube_music_has_a_guest_home() {
        for provider in ProviderId::ALL {
            assert_eq!(
                provider.capabilities().guest_home,
                provider == ProviderId::YouTubeMusic
            );
        }
    }
}
