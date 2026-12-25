mod resources;

#[cfg(test)]
#[path = "../../tests/lidarr_guest/acceptance.rs"]
mod guest_acceptance;

#[cfg(test)]
mod tests;

use std::{
    io::BufReader,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use serde::de::DeserializeOwned;
use ureq::http::HeaderValue;
use url::{Host, Url};

use super::{ErrorKind, ProviderError, transport};
pub(crate) use resources::{Album, Artist, RootFolder, Status, TrackFile};

const LABEL: &str = "Lidarr";
const DEADLINE: Duration = Duration::from_secs(12);
const BODY_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Client {
    server: Url,
    key: HeaderValue,
    timeout: Duration,
    deadline: Option<Instant>,
}

pub(crate) fn normalized_server(input: &str) -> Result<Url, ProviderError> {
    let invalid = || {
        ProviderError::new(
            ErrorKind::InvalidInput,
            crate::tr!("provider.lidarr.invalid-server"),
        )
    };
    if input.len() > 2048 || input.chars().any(char::is_control) || input.contains('\\') {
        return Err(invalid());
    }
    let url = super::jellyfin::server(input).map_err(|_| invalid())?;
    let private = match url.host() {
        Some(Host::Domain("localhost" | "localhost.")) => true,
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|ip| ip.is_private() || ip.is_loopback())
        }
        _ => false,
    };
    (url.scheme() == "https" || private)
        .then_some(url)
        .ok_or_else(invalid)
}

impl Client {
    pub(crate) fn new(server: &str, api_key: &str) -> Result<Self, ProviderError> {
        let server = normalized_server(server)?;
        let invalid = || {
            ProviderError::new(
                ErrorKind::InvalidInput,
                crate::tr!("provider.lidarr.invalid-key"),
            )
        };
        if !transport::valid_token(api_key, 512) {
            return Err(invalid());
        }
        let mut key = HeaderValue::try_from(api_key).map_err(|_| invalid())?;
        key.set_sensitive(true);
        Ok(Self {
            server,
            key,
            timeout: DEADLINE,
            deadline: None,
        })
    }

    pub(crate) fn before(&self, deadline: Instant) -> Self {
        Self {
            deadline: Some(self.deadline.map_or(deadline, |prior| prior.min(deadline))),
            ..self.clone()
        }
    }

    pub(crate) fn status(&self, stop: &AtomicBool) -> Result<Status, ProviderError> {
        let status: Status = self.get("system/status", None, stop)?;
        if status.app_name != LABEL
            || !(1..=64).contains(&status.version.len())
            || !status
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
        {
            return Err(invalid_response());
        }
        Ok(status)
    }

    pub(crate) fn lookup_artists(
        &self,
        term: &str,
        stop: &AtomicBool,
    ) -> Result<Vec<Artist>, ProviderError> {
        self.lookup("artist/lookup", term, stop)
    }

    pub(crate) fn lookup_albums(
        &self,
        term: &str,
        stop: &AtomicBool,
    ) -> Result<Vec<Album>, ProviderError> {
        self.lookup("album/lookup", term, stop)
    }

    pub(crate) fn artists(&self, stop: &AtomicBool) -> Result<Vec<Artist>, ProviderError> {
        let rows: Vec<Artist> = self.get("artist", None, stop)?;
        validated(rows, |row| row.id > 0 && !row.artist_name.trim().is_empty())
    }

    pub(crate) fn managed_albums(&self, stop: &AtomicBool) -> Result<Vec<Album>, ProviderError> {
        let rows: Vec<Album> = self.get("album", None, stop)?;
        validated(rows, |row| {
            row.id > 0
                && row.artist_id > 0
                && !row.title.trim().is_empty()
                && row.artist.as_ref().is_none_or(|artist| {
                    artist.id == row.artist_id && !artist.artist_name.trim().is_empty()
                })
        })
    }

    pub(crate) fn track_files(
        &self,
        artist_id: i64,
        stop: &AtomicBool,
    ) -> Result<Vec<TrackFile>, ProviderError> {
        if !(1..=i64::from(i32::MAX)).contains(&artist_id) {
            return Err(ProviderError::new(
                ErrorKind::InvalidInput,
                crate::trf!("provider.invalid-response", service = LABEL),
            ));
        }
        let rows: Vec<TrackFile> = self.get(
            "trackfile",
            Some(("artistId", &artist_id.to_string())),
            stop,
        )?;
        validated(rows, |row| {
            row.id > 0
                && row.album_id > 0
                && row.artist_id == artist_id
                && !row.path.trim().is_empty()
        })
    }

    pub(crate) fn root_folders(&self, stop: &AtomicBool) -> Result<Vec<RootFolder>, ProviderError> {
        let rows: Vec<RootFolder> = self.get("rootfolder", None, stop)?;
        validated(rows, |row| row.id > 0 && !row.path.trim().is_empty())
    }

    fn lookup<T: DeserializeOwned>(
        &self,
        endpoint: &'static str,
        term: &str,
        stop: &AtomicBool,
    ) -> Result<Vec<T>, ProviderError> {
        let term = term.trim();
        if term.is_empty() || term.len() > 512 || term.chars().any(char::is_control) {
            return Err(ProviderError::new(
                ErrorKind::InvalidInput,
                crate::tr!("provider.catalog.invalid-search"),
            ));
        }
        self.get(endpoint, Some(("term", term)), stop)
    }

    fn get<T: DeserializeOwned>(
        &self,
        endpoint: &'static str,
        param: Option<(&str, &str)>,
        stop: &AtomicBool,
    ) -> Result<T, ProviderError> {
        transport::check_cancelled(stop)?;
        let mut url = self
            .server
            .join(&format!("api/v1/{endpoint}"))
            .map_err(|_| invalid_response())?;
        if let Some((name, value)) = param {
            url.query_pairs_mut().append_pair(name, value);
        }
        let http = transport::agent();
        let uri = url.as_str().parse().map_err(|_| invalid_response())?;
        let limit = || {
            transport::rate_limit_remaining(&uri).and_then(|remaining| {
                Instant::now().checked_add(remaining).map(|retry_at| {
                    ProviderError::new(
                        ErrorKind::RateLimited { retry_at },
                        crate::trf!("provider.http-error", status = 429, service = LABEL),
                    )
                })
            })
        };
        if let Some(error) = limit() {
            return Err(error);
        }
        let now = Instant::now();
        let deadline = self.deadline.map_or(now + self.timeout, |deadline| {
            deadline.min(now + self.timeout)
        });
        if now >= deadline {
            return Err(timeout());
        }
        let mut response = transport::request_external_until(
            transport::Service::PublicLinks,
            LABEL,
            Some(stop),
            transport::Idempotency::Idempotent,
            deadline,
            || {
                http.get(url.as_str())
                    .header("Accept", "application/json")
                    .header("X-Api-Key", self.key.clone())
                    .config()
                    .timeout_global(Some(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(1)),
                    ))
                    .build()
                    .call()
            },
        )
        .map_err(|error| {
            if error.kind == ErrorKind::Network {
                limit().unwrap_or(error)
            } else {
                error
            }
        })?;
        transport::check_cancelled(stop)?;
        let status = response.status().as_u16();
        if status != 200 {
            let kind = match status {
                401 | 403 => ErrorKind::Rejected,
                300..=399 => ErrorKind::InvalidResponse,
                429 => transport::response_rate_limit(&response)
                    .map_or(ErrorKind::Network, |retry_at| ErrorKind::RateLimited {
                        retry_at,
                    }),
                408 | 500..=599 => ErrorKind::Network,
                _ => ErrorKind::Unavailable,
            };
            return Err(ProviderError::new(
                kind,
                crate::trf!("provider.http-error", status, service = LABEL),
            ));
        }
        let body = crate::telemetry::api_body(
            response.body_mut().with_config().limit(BODY_LIMIT).reader(),
        );
        let decoded = serde_json::from_reader(BufReader::new(body));
        transport::check_cancelled(stop)?;
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        decoded.map_err(|_| invalid_response())
    }
}

fn validated<T>(rows: Vec<T>, valid: impl FnMut(&T) -> bool) -> Result<Vec<T>, ProviderError> {
    rows.iter()
        .all(valid)
        .then_some(rows)
        .ok_or_else(invalid_response)
}

fn invalid_response() -> ProviderError {
    ProviderError::new(
        ErrorKind::InvalidResponse,
        crate::trf!("provider.invalid-response", service = LABEL),
    )
}

fn timeout() -> ProviderError {
    ProviderError::new(ErrorKind::Network, crate::tr!("provider.response-timeout"))
}
