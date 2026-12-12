use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ureq::{
    Body,
    http::{Response, StatusCode},
};

use super::{ErrorKind, ProviderError, ProviderId, Session, spotify, transport, yandex};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TransferPlaylist {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub artwork: Option<String>,
    pub track_count: Option<usize>,
    pub owned: bool,
    #[serde(default)]
    pub private: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TransferTrack {
    pub id: Option<String>,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub explicit: Option<bool>,
    pub isrc: Option<String>,
    pub mbid: Option<String>,
    pub artwork: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PlaylistContent {
    pub playlist: TransferPlaylist,
    pub tracks: Vec<TransferTrack>,
    pub revision: Option<String>,
}

pub(crate) struct TransferProvider {
    session: Session,
}

static ORIGIN: std::sync::LazyLock<ureq::http::Uri> = std::sync::LazyLock::new(|| {
    spotify::api_url("/")
        .parse()
        .expect("Spotify Web API origin")
});
pub(crate) use spotify::{native_cooldown, restore_native_cooldown};

pub(crate) fn restore_spotify_cooldown(delay: Duration) {
    transport::restore_rate_limit(&ORIGIN, delay);
}

pub(crate) fn spotify_cooldown_seconds() -> Option<u64> {
    transport::rate_limit_remaining(&ORIGIN).map(cooldown_seconds)
}

pub(crate) fn cooldown_seconds(delay: Duration) -> u64 {
    delay
        .as_secs()
        .saturating_add(u64::from(delay.subsec_nanos() != 0))
}

impl TransferProvider {
    pub(crate) fn native_spotify_cooldown_profile(&self) -> Option<&str> {
        (self.session.provider == ProviderId::Spotify
            && spotify::PlaylistAdapter::native(&self.session.credentials))
        .then_some(self.session.profile.id.as_str())
    }
}

fn operation(label: &'static str) -> impl FnOnce(ProviderError) -> ProviderError {
    move |mut error| {
        error.message = format!("{label} · {}", error.message);
        error
    }
}

impl TransferProvider {
    pub(crate) fn new(session: &Session) -> Result<Self, ProviderError> {
        if !matches!(
            session.provider,
            ProviderId::Spotify | ProviderId::YandexMusic
        ) || session.credentials.provider() != session.provider
        {
            return Err(invalid_input(session.provider));
        }
        Ok(Self {
            session: session.clone(),
        })
    }

    pub(crate) fn uses_native_playlists(&self) -> bool {
        self.session.provider == ProviderId::Spotify
            && spotify::PlaylistAdapter::native(&self.session.credentials)
    }

    fn spotify<'a>(&'a self, cancelled: &'a AtomicBool) -> spotify::PlaylistAdapter<'a> {
        spotify::PlaylistAdapter::new(&self.session.credentials, &self.session.profile, cancelled)
    }

    pub(crate) fn playlists(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Vec<TransferPlaylist>, ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).list(),
            _ => yandex::transfer::playlists(&self.session, cancelled),
        }
        .map_err(operation(crate::tr!("transfer.list-playlists")))
    }

    pub(crate) fn likes(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Vec<TransferTrack>, ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => spotify::transfer::likes(&self.session, cancelled),
            _ => yandex::transfer::likes(&self.session, cancelled),
        }
        .map_err(operation(crate::tr!("transfer.read-likes")))
    }

    pub(crate) fn playlist(
        &self,
        id: &str,
        cancelled: &AtomicBool,
    ) -> Result<PlaylistContent, ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).read(id),
            _ => yandex::transfer::playlist(&self.session, id, cancelled),
        }
        .map_err(operation(crate::tr!("transfer.read-playlist")))
    }

    pub(crate) fn editable_playlist(
        &self,
        id: &str,
        cancelled: &AtomicBool,
    ) -> Result<PlaylistContent, ProviderError> {
        let content = self.playlist(id, cancelled)?;
        if self.session.provider == ProviderId::Spotify
            && !spotify::PlaylistAdapter::native(&self.session.credentials)
            && !spotify::playlist_write_scope(
                &self.session.credentials,
                content.playlist.private.map(|private| !private),
            )
        {
            return Err(super::playlist_edit::write_denied());
        }
        if content.playlist.id != id
            || !content.playlist.owned
            || content.revision.as_deref().is_none_or(str::is_empty)
        {
            return Err(super::playlist_edit::write_denied());
        }
        Ok(content)
    }

    pub(crate) fn search(
        &self,
        query: &str,
        cancelled: &AtomicBool,
    ) -> Result<Vec<TransferTrack>, ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => spotify::transfer::search(&self.session, query, cancelled),
            _ => yandex::transfer::search(&self.session, query, cancelled),
        }
    }

    #[cfg(test)]
    pub(crate) fn create_playlist(
        &self,
        title: &str,
        description: Option<&str>,
        cancelled: &AtomicBool,
    ) -> Result<String, ProviderError> {
        self.create_tracked(title, description, cancelled, None, |_| Ok(()))
    }

    pub(crate) fn create_tracked(
        &self,
        title: &str,
        description: Option<&str>,
        cancelled: &AtomicBool,
        allocated: Option<&str>,
        checkpoint: impl Fn(&str) -> Result<(), ProviderError>,
    ) -> Result<String, ProviderError> {
        transport::check_cancelled(cancelled)?;
        if self.session.profile.id.trim().is_empty()
            || !super::playlist_edit::supports_append(self.session.provider)
            || title.trim().is_empty()
        {
            return Err(invalid_input(self.session.provider));
        }
        match self.session.provider {
            ProviderId::Spotify => {
                self.spotify(cancelled)
                    .create(title, description, allocated, checkpoint)
            }
            _ => {
                checkpoint("")?;
                yandex::transfer::create_playlist(&self.session, title, cancelled)
            }
        }
        .map_err(operation(crate::tr!("transfer.create-playlist")))
    }

    pub(crate) fn set_playlist_title(
        &self,
        id: &str,
        title: &str,
        cancelled: &AtomicBool,
    ) -> Result<(), ProviderError> {
        if title.trim().is_empty() {
            return Err(invalid_input(self.session.provider));
        }
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).update(id, Some(title), None),
            _ => yandex::transfer::set_playlist_title(&self.session, id, title, cancelled),
        }
    }

    pub(crate) fn set_playlist_description(
        &self,
        id: &str,
        description: &str,
        cancelled: &AtomicBool,
    ) -> Result<(), ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).update(id, None, Some(description)),
            _ => yandex::transfer::set_playlist_description(
                &self.session,
                id,
                description,
                cancelled,
            ),
        }
    }

    pub(crate) fn set_playlist_cover(
        &self,
        id: &str,
        url: &str,
        cancelled: &AtomicBool,
    ) -> Result<bool, ProviderError> {
        transport::check_cancelled(cancelled)?;
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).cover_url(id, url),
            _ => Ok(false),
        }
    }

    pub(crate) fn append(
        &self,
        id: &str,
        tracks: &[String],
        revision: Option<&str>,
        position: usize,
        cancelled: &AtomicBool,
    ) -> Result<Option<String>, ProviderError> {
        if tracks.is_empty() || tracks.len() > self.append_limit() {
            return Err(invalid_input(self.session.provider));
        }
        match self.session.provider {
            ProviderId::Spotify => self
                .spotify(cancelled)
                .insert(id, tracks, revision, position),
            _ => yandex::transfer::append(&self.session, id, tracks, revision, position, cancelled),
        }
        .map_err(operation(crate::tr!("transfer.append-tracks")))
    }

    pub(crate) fn save_likes(
        &self,
        tracks: &[String],
        cancelled: &AtomicBool,
    ) -> Result<(), ProviderError> {
        if tracks.is_empty() || tracks.len() > self.likes_limit() {
            return Err(invalid_input(self.session.provider));
        }
        match self.session.provider {
            ProviderId::Spotify => spotify::transfer::save_likes(&self.session, tracks, cancelled),
            _ => yandex::transfer::save_likes(&self.session, tracks, cancelled),
        }
        .map_err(operation(crate::tr!("transfer.write-likes")))
    }

    #[cfg(test)]
    pub(crate) fn remove_temporary_playlist(
        &self,
        id: &str,
        cancelled: &AtomicBool,
    ) -> Result<(), ProviderError> {
        match self.session.provider {
            ProviderId::Spotify => self.spotify(cancelled).delete(id),
            _ => yandex::transfer::remove_temporary_playlist(&self.session, id, cancelled),
        }
    }

    pub(crate) fn append_limit(&self) -> usize {
        match self.session.provider {
            ProviderId::Spotify => 100,
            _ => 50,
        }
    }

    pub(crate) fn likes_limit(&self) -> usize {
        match self.session.provider {
            ProviderId::Spotify => 40,
            _ => 50,
        }
    }
}

pub(super) fn invalid_input(provider: ProviderId) -> ProviderError {
    super::catalog::invalid_id(provider)
}

pub(super) fn unavailable_title() -> String {
    crate::tr!("catalog.unavailable-track-title").to_owned()
}

pub(super) fn request(
    provider: ProviderId,
    cancelled: &AtomicBool,
    send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError> {
    let result = transport::with_budget(
        provider,
        transport::current_priority(),
        Some(cancelled),
        || -> Result<_, ProviderError> {
            transport::check_cancelled(cancelled)?;
            Ok(send())
        },
    )??;
    match result {
        Ok(response) if response.status().is_success() => Ok(response),
        Ok(mut response) => {
            let mut error = transport::http_error(provider, &response);
            if matches!(response.status().as_u16(), 400 | 413 | 414 | 415 | 422) {
                error.kind = ErrorKind::InvalidInput;
                return Err(error);
            }
            if provider == ProviderId::Spotify
                && response.status() == StatusCode::TOO_MANY_REQUESTS
                && spotify::transfer_quota_exceeded(&mut response)
            {
                error.kind = ErrorKind::QuotaExceeded;
                error.message.push_str(" (QUOTA_EXCEEDED)");
                return Err(error);
            }
            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                let retry_at = transport::response_rate_limit(&response).unwrap_or_else(|| {
                    let delay = transport::retry_delay(
                        response.status(),
                        response.headers(),
                        SystemTime::now(),
                    )
                    .unwrap_or(Duration::from_secs(30));
                    let now = Instant::now();
                    now.checked_add(delay)
                        .unwrap_or(now + Duration::from_secs(3600))
                });
                error.kind = ErrorKind::RateLimited { retry_at };
            }
            Err(error)
        }
        Err(cause) => {
            let retry_at = transport::request_rate_limit(&cause);
            let mut error = transport::network(provider, cause);
            if let Some(retry_at) = retry_at {
                error.message =
                    format!("{} {}", crate::tr!("transfer.waiting-limit"), error.message);
                error.kind = ErrorKind::RateLimited { retry_at };
            }
            Err(error)
        }
    }
}

pub(super) fn read_json(
    provider: ProviderId,
    cancelled: &AtomicBool,
    send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
) -> Result<Value, ProviderError> {
    let mut response = request(provider, cancelled, send)?;
    let data = transport::decode_body(provider, &mut response)?;
    transport::check_cancelled(cancelled)?;
    Ok(data)
}

pub(super) fn write_json(
    provider: ProviderId,
    cancelled: &AtomicBool,
    send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
) -> Result<Value, ProviderError> {
    let mut response = request(provider, cancelled, send)?;
    transport::decode_body(provider, &mut response)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{Ipv4Addr, TcpListener},
        thread,
    };

    use super::*;

    #[test]
    fn definite_input_rejection_is_distinct_from_an_ambiguous_service_failure() {
        let cancelled = AtomicBool::new(false);
        for (status, kind) in [
            (400, ErrorKind::InvalidInput),
            (413, ErrorKind::InvalidInput),
            (414, ErrorKind::InvalidInput),
            (415, ErrorKind::InvalidInput),
            (422, ErrorKind::InvalidInput),
            (503, ErrorKind::Network),
        ] {
            let error = request(ProviderId::YandexMusic, &cancelled, || {
                Ok(reply(status, &[]))
            })
            .unwrap_err();
            assert_eq!(error.kind, kind, "HTTP {status}");
        }
    }

    #[test]
    fn spotify_quota_is_not_timed_and_other_429s_use_the_default_delay() {
        let cancelled = AtomicBool::new(false);
        let quota = request(ProviderId::Spotify, &cancelled, || {
            Ok(reply(429, br#"{"error":{"reason":"QUOTA_EXCEEDED"}}"#))
        })
        .unwrap_err();
        assert_eq!(quota.kind, ErrorKind::QuotaExceeded);
        assert!(quota.message.contains("QUOTA_EXCEEDED"));

        let ordinary =
            request(ProviderId::Spotify, &cancelled, || Ok(reply(429, &[]))).unwrap_err();
        let ErrorKind::RateLimited { retry_at } = ordinary.kind else {
            panic!("expected a timed rate limit");
        };
        let remaining = retry_at.saturating_duration_since(Instant::now());
        assert!(remaining <= Duration::from_secs(30));
        assert!(remaining > Duration::from_secs(25));
    }

    fn reply(status: u16, body: &[u8]) -> Response<Body> {
        Response::builder()
            .status(status)
            .body(Body::builder().data(body.to_vec()))
            .unwrap()
    }

    #[test]
    fn writes_surface_retry_after_without_replaying_and_share_the_origin_cooldown() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/library", server.local_addr().unwrap());
        thread::scope(|scope| {
            scope.spawn(move || {
                let (mut client, _) = server.accept().unwrap();
                let mut reader = BufReader::new(&mut client);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                client.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            });
            let flag = AtomicBool::new(false);
            let attempt = || {
                request(ProviderId::Spotify, &flag, || {
                    transport::agent().post(&url).send_empty()
                })
            };
            let first = attempt().unwrap_err();
            let second = attempt().unwrap_err();
            assert_eq!(first.kind, second.kind);
            for error in [first, second] {
                let ErrorKind::RateLimited { retry_at } = error.kind else {
                    panic!("expected a typed rate limit");
                };
                assert!(
                    retry_at.saturating_duration_since(Instant::now()) > Duration::from_secs(20)
                );
            }
        });
        let cancelled = AtomicBool::new(true);
        let error = request(ProviderId::Spotify, &cancelled, || {
            panic!("request after cancellation")
        })
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
    }
}
