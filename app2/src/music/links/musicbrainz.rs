pub(crate) mod catalog;

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use ureq::Agent;
use url::Url;

use super::{
    PublicLink,
    http::{self, Result},
    metadata::{PublicMetadata, items, number, text, track_row, valid_region, year},
    public_link,
};

pub(in crate::music) use super::http::LookupError;

const REQUEST_INTERVAL: Duration = Duration::from_millis(1_250);
const MAX_SLOT_WAIT: Duration = Duration::from_secs(3);
const ACCESS_DENIED_PAUSE: Duration = Duration::from_secs(300);
static GATE: Mutex<RequestGate> = Mutex::new(RequestGate {
    next: None,
    denied_until: None,
});

#[derive(Default)]
struct RequestGate {
    next: Option<Instant>,
    denied_until: Option<Instant>,
}

impl RequestGate {
    fn wait(&self, now: Instant) -> Result<Duration> {
        if self.denied_until.is_some_and(|until| now < until) {
            return Err(LookupError::Unsupported);
        }
        Ok(self
            .next
            .map_or(Duration::ZERO, |next| next.saturating_duration_since(now)))
    }

    fn slot(&mut self, now: Instant) -> Result<Duration> {
        let delay = self.wait(now)?;
        if delay.is_zero() {
            self.next = Some(now + REQUEST_INTERVAL);
        }
        Ok(delay)
    }

    fn observe(
        &mut self,
        result: Result<http::MusicBrainzDocument>,
        now: Instant,
    ) -> Result<Value> {
        match result {
            Ok(http::MusicBrainzDocument::AccessDenied) => {
                self.denied_until = Some(now + ACCESS_DENIED_PAUSE);
                Err(LookupError::Unsupported)
            }
            Err(LookupError::Temporary(delay)) => {
                let until = now + delay;
                self.next = Some(self.next.map_or(until, |previous| until.max(previous)));
                Err(LookupError::Temporary(delay))
            }
            Ok(http::MusicBrainzDocument::Json(value)) => Ok(value),
            Err(error) => Err(error),
        }
    }
}

/// Check a Qobuz album against a curated link to a specific release and its edition metadata.
pub(super) fn release(
    agent: &Agent,
    link: &PublicLink,
    region: &str,
    cancelled: &AtomicBool,
) -> Result<PublicMetadata> {
    let url = url(
        "https://musicbrainz.org/ws/2/url",
        [
            ("resource", link.url.as_str()),
            ("inc", "release-rels"),
            ("fmt", "json"),
        ],
    )?;
    let address = request(agent, &url, cancelled)?;
    if !address["resource"]
        .as_str()
        .and_then(public_link)
        .is_some_and(|address| link.same_address(&address))
    {
        return Err(LookupError::Missing);
    }
    let mut releases = items(&address["relations"]).filter_map(|relation| {
        relation_active(relation)
            .then(|| relation["release"]["id"].as_str())
            .flatten()
            .filter(|id| crate::model::valid_mbid(id))
    });
    let id = releases.next().ok_or(LookupError::Missing)?;
    if releases.any(|other| other != id) {
        return Err(LookupError::Missing);
    }
    let query = Url::parse_with_params(
        &format!("https://musicbrainz.org/ws/2/release/{id}"),
        [
            ("inc", "recordings+artist-credits+url-rels"),
            ("fmt", "json"),
        ],
    )
    .map_err(|_| LookupError::Unsupported)?;
    let release = request(agent, &query, cancelled)?;
    if release["id"] != id {
        return Err(LookupError::Missing);
    }
    edition(&release, link, region).ok_or(LookupError::Missing)
}

fn relation_active(relation: &Value) -> bool {
    matches!(
        relation["type"].as_str(),
        Some("streaming" | "purchase for download")
    ) && relation["ended"] == false
}

fn edition(release: &Value, link: &PublicLink, region: &str) -> Option<PublicMetadata> {
    if valid_region(region)
        && let Some(country) = release["country"].as_str()
        && country != "XW"
        && !country.eq_ignore_ascii_case(region)
    {
        return None;
    }
    if !items(&release["relations"])
        .filter(|row| relation_active(row))
        .any(|relation| {
            relation["url"]["resource"]
                .as_str()
                .and_then(public_link)
                .is_some_and(|address| link.same_address(&address))
        })
    {
        return None;
    }
    let barcode = text(&release["barcode"])?;
    if !valid_barcode(&barcode) {
        return None;
    }
    let mut media: Vec<_> = items(&release["media"]).collect();
    media.sort_by_key(|medium| number(&medium["position"]));
    let mut tracks = Vec::new();
    for medium in media {
        let mut disc: Vec<_> = items(&medium["tracks"]).collect();
        if number(&medium["track-count"])? as usize != disc.len() {
            return None;
        }
        disc.sort_by_key(|track| number(&track["position"]));
        for row in disc {
            let duration = number(&row["length"]).map(|ms| ms / 1_000);
            let artists = credits(&row["artist-credit"]);
            tracks.push(track_row(
                text(&row["id"])?,
                text(&row["title"])?,
                artists.join(", "),
                artists,
                duration,
            ));
        }
    }
    if tracks.is_empty() {
        return None;
    }
    Some(PublicMetadata {
        title: text(&release["title"])?,
        artists: credits(&release["artist-credit"]),
        year: year(&release["date"]),
        barcode: Some(barcode),
        release_mbid: release["id"]
            .as_str()
            .and_then(crate::music::identity::normalize_mbid),
        tracks,
        ..PublicMetadata::default()
    })
}

fn credits(value: &Value) -> Vec<String> {
    items(value).filter_map(|row| text(&row["name"])).collect()
}

fn valid_barcode(value: &str) -> bool {
    matches!(value.len(), 12..=14) && value.bytes().all(|digit| digit.is_ascii_digit())
}

fn url<const N: usize>(base: &str, parameters: [(&str, &str); N]) -> Result<Url> {
    Url::parse_with_params(base, parameters).map_err(|_| LookupError::Unsupported)
}

pub(in crate::music) fn lookup(url: &Url, cancelled: &AtomicBool) -> Result<Value> {
    request(&http::client(), url, cancelled)
}

const PROJECT_AGENT: &str = concat!(
    "Mediadeka/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/starsinc1708/mediadeka)"
);

pub(in crate::music) fn contact_configured() -> bool {
    true
}

fn configured_user_agent() -> Option<String> {
    let Some(contact) = std::env::var("MEDIADEKA_MUSICBRAINZ_CONTACT").ok() else {
        return Some(PROJECT_AGENT.to_owned());
    };
    let value = contact.trim();
    if value.is_empty()
        || value.len() > 254
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'(' | b')' | b'\\'))
    {
        return Some(PROJECT_AGENT.to_owned());
    }
    let valid_host = |domain: &str| {
        domain.contains('.')
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
    };
    let valid = if let Ok(url) = Url::parse(value) {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.domain().is_some_and(valid_host)
    } else {
        value.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && local.len() <= 64
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && local.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-')
                })
                && valid_host(domain)
        })
    };
    Some(if valid {
        format!("Mediadeka/{} ({value})", env!("CARGO_PKG_VERSION"))
    } else {
        PROJECT_AGENT.to_owned()
    })
}

fn request(agent: &Agent, url: &Url, cancelled: &AtomicBool) -> Result<Value> {
    let user_agent = configured_user_agent().unwrap_or_else(|| PROJECT_AGENT.to_owned());
    request_as(agent, url, &user_agent, cancelled)
}

fn request_as(agent: &Agent, url: &Url, user_agent: &str, cancelled: &AtomicBool) -> Result<Value> {
    let deadline = Instant::now() + MAX_SLOT_WAIT;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(LookupError::Cancelled);
        }
        let now = Instant::now();
        let mut delay = GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .wait(now)?;
        if delay.is_zero() {
            let attempt = http::with_public_budget(cancelled, || {
                let delay = GATE
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .slot(Instant::now())?;
                if !delay.is_zero() {
                    return Ok(Err(delay));
                }
                let result = http::musicbrainz_json(agent, url, user_agent, cancelled);
                GATE.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .observe(result, Instant::now())
                    .map(Ok)
            })?;
            match attempt {
                Ok(document) => return Ok(document),
                Err(retry) => delay = retry,
            }
        }
        if Instant::now() + delay > deadline {
            return Err(LookupError::Temporary(delay));
        }
        thread::sleep(delay.min(Duration::from_millis(100)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn access_denial_suppresses_retries_without_claiming_absence_or_rate_limit() {
        let now = Instant::now();
        let mut gate = RequestGate::default();
        assert_eq!(gate.wait(now), Ok(Duration::ZERO));
        assert_eq!(gate.wait(now), Ok(Duration::ZERO));
        let admitted = now + Duration::from_secs(2);
        assert_eq!(gate.slot(admitted), Ok(Duration::ZERO));
        assert_eq!(gate.slot(admitted), Ok(REQUEST_INTERVAL));
        let now = admitted;
        assert_eq!(
            gate.observe(Ok(http::MusicBrainzDocument::AccessDenied), now),
            Err(LookupError::Unsupported)
        );
        assert_eq!(
            gate.slot(now + REQUEST_INTERVAL),
            Err(LookupError::Unsupported)
        );
        assert_eq!(gate.slot(now + ACCESS_DENIED_PAUSE), Ok(Duration::ZERO));
    }

    #[test]
    fn curated_release_needs_the_exact_active_link_and_complete_media() {
        let link = public_link("https://open.qobuz.com/album/0886443927087").unwrap();
        let mut release = json!({
            "title": "Album",
            "country": "US",
            "barcode": "886443927087",
            "artist-credit": [{"name": "Artist"}],
            "relations": [{"type": "streaming", "ended": false, "url": {"resource": &link.url}}],
            "media": [{"position": 1, "track-count": 1, "tracks": [
                {"id": "track-id", "title": "Song", "position": 1, "length": 170000,
                    "artist-credit": [{"name": "Artist"}]}
            ]}]
        });
        assert_eq!(
            edition(&release, &link, "US").unwrap().tracks[0].duration,
            Some(170)
        );
        assert!(edition(&release, &link, "DE").is_none());
        release["relations"][0]["ended"] = json!(true);
        assert!(edition(&release, &link, "US").is_none());
    }
}
