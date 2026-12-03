use crate::{
    model::{ObjectKind, PlaylistTrack, ProviderId, SoundCloudShelf, Source},
    tr,
};

impl ProviderId {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::YouTubeMusic => "YouTube Music",
            Self::YandexMusic => tr!("provider.yandex-music"),
            Self::SoundCloud => "SoundCloud",
            Self::Jellyfin => "Jellyfin",
            Self::OpenSubsonic => "OpenSubsonic",
        }
    }
}

impl ObjectKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Artist => tr!("catalog.artist"),
            Self::Album => tr!("track.album"),
            Self::Track => tr!("panel.track"),
            Self::Playlist => tr!("playlist.type"),
            Self::Collection => tr!("catalog.collection"),
            Self::Station => tr!("catalog.station"),
        }
    }
}

impl Source {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Local => tr!("sound.local-file"),
            Self::YandexMusic => ProviderId::YandexMusic.display_name(),
            Self::Lrclib => "LRCLIB",
            Self::Spotify => ProviderId::Spotify.display_name(),
            Self::YouTubeMusic => ProviderId::YouTubeMusic.display_name(),
            Self::LrcRed => "lrc.red",
            Self::Genius => "Genius",
        }
    }
}

impl PlaylistTrack {
    pub(crate) fn localized_title(&self) -> &str {
        if self.media.is_none()
            && self.artist.is_empty()
            && self.album.is_none()
            && self.duration.is_none()
            && self.title == super::base_text("catalog.unavailable-track-title")
        {
            tr!("catalog.unavailable-track-title")
        } else {
            &self.title
        }
    }
}

impl SoundCloudShelf {
    pub(crate) fn localized_title(self) -> &'static str {
        match self {
            Self::Discover => tr!("soundcloud.shelf-discover"),
            Self::Buzzing => tr!("soundcloud.shelf-buzzing"),
            Self::Activity => tr!("soundcloud.shelf-activity"),
            Self::Recent => tr!("soundcloud.shelf-recent"),
            Self::History => tr!("soundcloud.shelf-history"),
            Self::Likes => tr!("soundcloud.shelf-likes"),
            Self::Following => tr!("soundcloud.shelf-following"),
        }
    }
}
