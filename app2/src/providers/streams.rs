use std::sync::atomic::AtomicBool;

use super::{
    Credentials, ErrorKind, ProviderError, ProviderId, catalog::missing_access, jellyfin,
    opensubsonic, soundcloud, transport::check_cancelled, yandex,
};

pub(crate) struct DirectStream {
    pub url: String,
    pub codec: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub headers: Vec<(String, String)>,
}

pub(crate) enum StreamOffer {
    Full(DirectStream),
    OpenSubsonic(Box<opensubsonic::OpenSubsonicStream>),
    Preview,
}

pub(crate) fn direct_stream(
    provider: ProviderId,
    credentials: Option<&Credentials>,
    id: &str,
    economical: bool,
    cancelled: &AtomicBool,
) -> Result<StreamOffer, ProviderError> {
    check_cancelled(cancelled)?;
    let result = match (provider, credentials) {
        (ProviderId::YandexMusic, Some(Credentials::YandexMusic { access_token, .. })) => {
            yandex::direct_stream(access_token, id, economical, cancelled)
        }
        (ProviderId::SoundCloud, Some(Credentials::SoundCloud { token, client_id })) => {
            soundcloud::direct_stream(token, client_id, id, economical, cancelled)
        }
        (
            ProviderId::Jellyfin,
            Some(Credentials::Jellyfin {
                server,
                device,
                access_token,
            }),
        ) => jellyfin::track_stream(server, device, access_token, id, cancelled).map(|stream| {
            StreamOffer::Full(DirectStream {
                url: stream.url,
                codec: None,
                bitrate_kbps: None,
                headers: stream.headers,
            })
        }),
        (ProviderId::OpenSubsonic, Some(credential @ Credentials::OpenSubsonic { .. })) => {
            opensubsonic::prepare_stream(credential, id, cancelled)
                .map(Box::new)
                .map(StreamOffer::OpenSubsonic)
        }
        (ProviderId::Spotify | ProviderId::YouTubeMusic, _) => Err(ProviderError::new(
            ErrorKind::Unavailable,
            crate::trf!(
                "provider.stream-unavailable",
                service = provider.display_name()
            ),
        )),
        _ => Err(missing_access(provider)),
    };
    check_cancelled(cancelled)?;
    result
}
