use std::{
    io::Read as _,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::Deserialize;
use url::Url;

use crate::{
    model::{
        Lookup, Lyrics, LyricsVersions, MAX_TEXT_BYTES, Recording, Source, Timing, normalized,
    },
    providers::{
        Idempotency, Service, http_agent,
        lyrics::{
            ArtistCredits, matches_recording, parse_lrc, response_max_age, search_spelling,
            search_terms,
        },
        request_external_until, response_limit,
    },
    telemetry,
};

use super::ttml;

const ORIGIN: &str = "https://lrc.red";
const PROJECT: &str = "https://github.com/starsinc1708/mediadeka";
const API_CONTACT: Option<&str> = option_env!("MEDIADEKA_LRC_RED_CONTACT_EMAIL");
const LABEL: &str = "lrc.red";
const TIMEOUT: Duration = Duration::from_secs(12);
const MAX_SEARCH_BYTES: usize = 256 * 1024;
const MAX_QUERY_BYTES: usize = 1024;
const MAX_CURSOR_BYTES: usize = 256;
const INVALID_RESPONSE: &str = "lrc.red вернул неожиданный ответ.";

#[derive(Deserialize)]
struct Search {
    hits: Vec<Hit>,
    next: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Hit {
    isrc: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration: Option<f64>,
}

enum Match {
    Found(String),
    Missing,
    Ambiguous,
}

fn choose(recording: &Recording, hits: &[Hit]) -> Match {
    let Some(wanted_ms) = recording.duration_ms else {
        return Match::Missing;
    };
    let album = recording.album.as_deref().map(normalized);
    let mut best: Option<(String, (bool, u64))> = None;
    let mut ambiguous = false;
    for hit in hits {
        let Some(isrc) = canonical_isrc(&hit.isrc) else {
            continue;
        };
        let Some(duration_ms) = hit.duration.and_then(milliseconds) else {
            continue;
        };
        if !matches_recording(
            recording,
            &hit.title,
            ArtistCredits::displayed(&hit.artist),
            Some(duration_ms),
        ) {
            continue;
        }
        let same_album = album
            .as_ref()
            .filter(|album| !album.is_empty())
            .zip(hit.album.as_deref())
            .is_some_and(|(wanted, found)| *wanted == normalized(found));
        let rank = (!same_album, wanted_ms.abs_diff(duration_ms));
        match &best {
            Some((known, score)) if rank == *score => ambiguous |= *known != isrc,
            Some((_, score)) if rank > *score => {}
            _ => {
                best = Some((isrc, rank));
                ambiguous = false;
            }
        }
    }
    if ambiguous {
        Match::Ambiguous
    } else {
        best.map_or(Match::Missing, |(isrc, _)| Match::Found(isrc))
    }
}

fn milliseconds(seconds: f64) -> Option<u64> {
    let ms = (seconds * 1000.0).round();
    (ms > 0.0 && ms < u64::MAX as f64).then_some(ms as u64)
}

fn canonical_isrc(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    (bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_alphabetic)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit))
    .then(|| value.to_ascii_uppercase())
}

fn contact_email(value: &str) -> Option<&str> {
    let (local, domain) = value.split_once('@')?;
    (value.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        }))
    .then_some(value)
}

fn user_agent(contact: &str) -> String {
    format!(
        "Mediadeka/{} ({PROJECT}; {contact})",
        env!("CARGO_PKG_VERSION")
    )
}

pub(crate) fn available() -> bool {
    API_CONTACT.and_then(contact_email).is_some()
}

fn search_url(recording: &Recording) -> Option<Url> {
    if recording.duration_ms.unwrap_or_default() == 0 {
        return None;
    }
    let (title, artist) = search_terms(recording).unwrap_or_else(|| {
        (
            search_spelling(&recording.title),
            search_spelling(&recording.artist),
        )
    });
    if title.is_empty() || artist.is_empty() || title.len() + artist.len() + 1 > MAX_QUERY_BYTES {
        return None;
    }
    let mut url = Url::parse(&format!("{ORIGIN}/search.json")).expect("fixed lrc.red URL");
    url.query_pairs_mut()
        .append_pair("q", &format!("{title} {artist}"));
    Some(url)
}

fn cursor(value: &serde_json::Value) -> Option<&str> {
    let value = value.as_str()?;
    (value.len() <= MAX_CURSOR_BYTES
        && !value.trim().is_empty()
        && !value.chars().any(char::is_control))
    .then_some(value)
}

pub(super) fn fetch(recording: &Recording, cancelled: &AtomicBool) -> Result<Lookup, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    let contact = API_CONTACT
        .and_then(contact_email)
        .ok_or("lrc.red недоступен. В этой сборке не указан контакт Mediadeka для API.")?;
    let client = http_agent();
    let agent = user_agent(contact);
    let deadline = Instant::now() + TIMEOUT;
    resolve(recording, cancelled, |url, limit| {
        get(&client, &agent, url, limit, deadline, cancelled)
    })
}

struct Download {
    body: Option<Vec<u8>>,
    max_age: Option<i64>,
}

fn search_page(download: Download) -> Result<(Search, Option<i64>), String> {
    let body = download.body.ok_or(INVALID_RESPONSE)?;
    let search = serde_json::from_slice(&body).map_err(|_| INVALID_RESPONSE)?;
    Ok((search, download.max_age))
}

fn resolve(
    recording: &Recording,
    cancelled: &AtomicBool,
    mut download: impl FnMut(&Url, usize) -> Result<Download, String>,
) -> Result<Lookup, String> {
    let Some(mut url) = search_url(recording) else {
        return Ok(Lookup::Indeterminate);
    };
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    let result = download(&url, MAX_SEARCH_BYTES);
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    let (mut search, mut search_age) = search_page(result?)?;
    let mut selected = choose(recording, &search.hits);
    if !matches!(selected, Match::Found(_))
        && let Some(next) = search.next.take()
    {
        let Some(after) = cursor(&next) else {
            return Ok(Lookup::Indeterminate);
        };
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Lookup::Indeterminate);
        }
        url.query_pairs_mut().append_pair("after", after);
        let result = download(&url, MAX_SEARCH_BYTES);
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Lookup::Indeterminate);
        }
        let (page, age) = search_page(result?)?;
        if page
            .next
            .as_ref()
            .is_some_and(|next| cursor(next).is_none_or(|next| next == after))
        {
            return Ok(Lookup::Indeterminate);
        }
        search.next = page.next;
        search.hits.extend(page.hits);
        search_age = min_age(search_age, age);
        selected = choose(recording, &search.hits);
    }
    let isrc = match selected {
        Match::Found(isrc) => isrc,
        Match::Missing if search.next.is_none() => return Ok(Lookup::Missing(search_age)),
        Match::Missing | Match::Ambiguous => return Ok(Lookup::Indeterminate),
    };
    let page = format!("{ORIGIN}/s/{isrc}");
    let mut read_format = |suffix, parse| {
        let url = Url::parse(&format!("{page}.{suffix}")).expect("validated lrc.red URL");
        let response = download(&url, MAX_TEXT_BYTES)?;
        let lyrics = response
            .body
            .map(|body| parse_format(body, parse))
            .transpose()?;
        Ok::<_, String>((lyrics, response.max_age))
    };
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    let ttml = read_format("ttml", ttml::parse_with_source);
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    let (plain, ttml_age, ttml_error) = match ttml {
        Ok((Some(lyrics), age)) if lyrics.timing() >= Timing::Lines => {
            return Ok(found(lyrics, None, &page, min_age(search_age, age)));
        }
        Ok((lyrics, age)) => (lyrics, min_age(search_age, age), None),
        Err(error) => (None, None, Some(error)),
    };
    let lrc = read_format("lrc", |text, source| parse_lrc(source, text));
    if cancelled.load(Ordering::Relaxed) {
        return Ok(Lookup::Indeterminate);
    }
    match (lrc, plain) {
        (Ok((Some(timed), age)), plain) => Ok(found(timed, plain, &page, min_age(ttml_age, age))),
        (Ok((None, age)), Some(plain)) => Ok(found(plain, None, &page, min_age(ttml_age, age))),
        (Err(_), Some(plain)) => Ok(found(plain, None, &page, None)),
        (Err(error), None) => Err(error),
        (Ok((None, age)), None) => {
            ttml_error.map_or(Ok(Lookup::Missing(min_age(ttml_age, age))), Err)
        }
    }
}

fn parse_format(
    body: Vec<u8>,
    parse: fn(&str, Source) -> Option<Lyrics>,
) -> Result<Lyrics, String> {
    let text = String::from_utf8(body).map_err(|_| INVALID_RESPONSE)?;
    parse(&text, Source::LrcRed)
        .filter(Lyrics::usable)
        .ok_or_else(|| INVALID_RESPONSE.to_owned())
}

fn found(
    mut preferred: Lyrics,
    mut plain: Option<Lyrics>,
    page: &str,
    max_age: Option<i64>,
) -> Lookup {
    preferred.attribution = Some(page.to_owned());
    if let Some(plain) = &mut plain {
        plain.attribution = preferred.attribution.clone();
    }
    Lookup::Found(LyricsVersions::from_source(preferred, plain), max_age)
}

fn min_age(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    a.zip(b).map(|(a, b)| a.min(b))
}

fn get(
    client: &ureq::Agent,
    agent: &str,
    url: &Url,
    limit: usize,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<Download, String> {
    let mut response = request_external_until(
        Service::LrcRed,
        LABEL,
        Some(cancelled),
        Idempotency::Idempotent,
        deadline,
        || {
            client
                .get(url.as_str())
                .header("User-Agent", agent)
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
    .map_err(|error| error.message)?;
    let max_age = response_max_age(response.headers());
    match response.status().as_u16() {
        204 | 404 => Ok(Download {
            body: None,
            max_age,
        }),
        200 => {
            let mut body = Vec::new();
            telemetry::api_body(
                response
                    .body_mut()
                    .with_config()
                    .limit(limit as u64)
                    .reader(),
            )
            .read_to_end(&mut body)
            .map_err(|_| INVALID_RESPONSE)?;
            Ok(Download {
                body: Some(body),
                max_age,
            })
        }
        status => Err(response_limit(LABEL, &response)
            .unwrap_or_else(|| format!("{LABEL} вернул HTTP {status}."))),
    }
}

#[cfg(test)]
mod tests;
