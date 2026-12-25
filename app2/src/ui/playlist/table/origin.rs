use crate::{
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RowOrigin {
    File,
    Url,
    Provider(ProviderId),
    Metadata,
}

impl RowOrigin {
    pub(super) fn from_media(key: &PlaylistKey, media: Option<&Media>) -> Self {
        match media {
            Some(Media::File(_)) => Self::File,
            Some(Media::Provider { provider, .. }) => Self::Provider(*provider),
            Some(Media::Url(_)) => key.provider().map_or(Self::Url, Self::Provider),
            None => key.provider().map_or(Self::Metadata, Self::Provider),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_playlist_rows_keep_their_own_source() {
        let local = PlaylistKey::Local(1);
        let remote = PlaylistKey::Source {
            provider: ProviderId::Spotify,
            profile: None,
            id: "guest".into(),
        };
        let direct = Media::Url("https://example.invalid/audio".into());
        let provider = Media::Provider {
            provider: ProviderId::YandexMusic,
            id: "42".into(),
        };
        assert_eq!(RowOrigin::from_media(&local, None), RowOrigin::Metadata);
        assert_eq!(
            RowOrigin::from_media(&remote, None),
            RowOrigin::Provider(ProviderId::Spotify)
        );
        assert_eq!(RowOrigin::from_media(&local, Some(&direct)), RowOrigin::Url);
        assert_eq!(
            RowOrigin::from_media(&remote, Some(&Media::File("local.flac".into()))),
            RowOrigin::File
        );
        assert_eq!(
            RowOrigin::from_media(&local, Some(&provider)),
            RowOrigin::Provider(ProviderId::YandexMusic)
        );
    }
}
