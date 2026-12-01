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
}

impl ProviderId {
    pub const ALL: [Self; 5] = [
        Self::Spotify,
        Self::YouTubeMusic,
        Self::YandexMusic,
        Self::SoundCloud,
        Self::Jellyfin,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::YouTubeMusic => "youtube-music",
            Self::YandexMusic => "yandex-music",
            Self::SoundCloud => "soundcloud",
            Self::Jellyfin => "jellyfin",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::YouTubeMusic => "YouTube Music",
            Self::YandexMusic => "Яндекс Музыка",
            Self::SoundCloud => "SoundCloud",
            Self::Jellyfin => "Jellyfin",
        }
    }
}

pub(crate) fn provider_index(provider: ProviderId) -> usize {
    ProviderId::ALL
        .into_iter()
        .position(|entry| entry == provider)
        .expect("built-in provider")
}
