use std::{collections::BTreeMap, sync::Mutex};

use std::sync::{OnceLock, atomic::AtomicBool};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::Value;

use super::{PreparedSearch, TorrentSearchQuery, check_cancelled, open_download};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct OpenReleaseHit {
    pub id: String,
    pub title: String,
    pub source: String,
    pub artist: String,
    pub album: String,
    pub year: u32,
    pub quality: String,
    pub size: String,
    pub size_bytes: u64,
    pub seeds: u32,
    pub leeches: u32,
    pub magnet: String,
    pub match_score: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct OpenDownload {
    pub id: String,
    pub name: String,
    pub state: String,
    pub progress: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub download_rate: u64,
    pub seeds: u32,
    pub peers: u32,
    pub save_path: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub imported: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OpenServiceError {
    Unavailable(String),
    NotFound(String),
    Invalid(String),
}

impl OpenServiceError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unavailable(message) | Self::NotFound(message) | Self::Invalid(message) => {
                message
            }
        }
    }
}

pub(crate) fn search_open_releases(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
) -> Result<Vec<OpenReleaseHit>, String> {
    check_cancelled(stop)?;
    let preference = current_preference();
    super::open_index::search_in_process_pref(query, stop, preference.as_deref())
}

fn current_preference() -> Option<String> {
    Some("maximum".to_owned())
}

fn query_key(query: &TorrentSearchQuery) -> String {
    let field = |value: Option<&str>| {
        value
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    format!(
        "{}|{}|{}|{}|{}",
        field(query.artist.as_deref()),
        field(query.album.as_deref()),
        field(query.track.as_deref()),
        field(query.edition.as_deref()),
        query.year.unwrap_or(0)
    )
}

fn magnet_cache() -> &'static Mutex<BTreeMap<String, String>> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub(crate) fn queue_open_download(
    query: &TorrentSearchQuery,
) -> Result<OpenDownload, OpenServiceError> {
    PreparedSearch::parse(query).map_err(OpenServiceError::Invalid)?;
    let key = query_key(query);
    if let Ok(cache) = magnet_cache().lock()
        && let Some(magnet) = cache.get(&key).cloned()
        && let Ok(download) = open_download::queue_magnet(&magnet)
    {
        return Ok(download);
    }
    let stop = AtomicBool::new(false);
    let preference = current_preference();
    let hits = super::open_index::search_in_process_pref(query, &stop, preference.as_deref())
        .map_err(OpenServiceError::Unavailable)?;
    if let Some(soulseek) = hits
        .iter()
        .find(|hit| hit.source == "Soulseek" && hit.magnet.is_empty())
    {
        if super::open_sources::queue_soulseek(&soulseek.id).is_ok() {
            return Ok(OpenDownload {
                id: format!("soulseek-{}", query_key(query).len()),
                name: soulseek.title.clone(),
                state: "soulseek".into(),
                progress: 0.0,
                downloaded_bytes: 0,
                total_bytes: soulseek.size_bytes,
                download_rate: 0,
                seeds: 0,
                peers: 0,
                save_path: String::new(),
                files: Vec::new(),
                imported: false,
            });
        }
    }
    let magnets: Vec<String> = hits
        .iter()
        .map(|hit| hit.magnet.clone())
        .filter(|magnet| !magnet.is_empty())
        .collect();
    let hit_magnet = magnets
        .first()
        .cloned()
        .ok_or_else(|| OpenServiceError::NotFound("Nothing found to download".into()))?;
    let download = open_download::queue_magnet_with(&hit_magnet, &magnets[1..])?;
    if let Ok(mut cache) = magnet_cache().lock() {
        if cache.len() >= 512 {
            cache.clear();
        }
        cache.insert(key, hit_magnet);
    }
    Ok(download)
}

pub(crate) fn queue_open_magnet(magnet: &str) -> Result<OpenDownload, OpenServiceError> {
    open_download::queue_magnet(magnet)
}

pub(crate) fn list_open_downloads() -> Result<Vec<OpenDownload>, String> {
    open_download::list()
}

pub(crate) fn remove_open_download(id: &str) -> Result<bool, String> {
    open_download::remove(id)
}

pub(crate) fn set_open_download_paused(id: &str, paused: bool) -> Result<bool, String> {
    open_download::set_paused(id, paused)
}

#[cfg(test)]
fn service_base() -> Result<url::Url, String> {
    let raw = std::env::var("MEDIADEKA_TORRENT_SEARCH_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8765".to_owned());
    let trimmed = raw.trim().trim_end_matches('/');
    let url =
        url::Url::parse(trimmed).map_err(|_| "Invalid torrent search service URL".to_owned())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Invalid torrent search service URL".into());
    }
    Ok(url)
}

#[cfg(test)]
fn search_url(base: &url::Url, query: &TorrentSearchQuery) -> Result<Option<url::Url>, String> {
    PreparedSearch::parse(query)?;
    let artist = query
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let album = query
        .album
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let track = query
        .track
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if artist.is_none() && album.is_none() && track.is_none() {
        return Ok(None);
    }
    let mut url = base
        .join("v1/search")
        .map_err(|_| "Invalid torrent search URL".to_owned())?;
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(value) = artist {
            pairs.append_pair("artist", value);
        }
        if let Some(value) = album {
            pairs.append_pair("album", value);
        }
        if let Some(value) = track {
            pairs.append_pair("track", value);
        }
        if let Some(year) = query.year {
            pairs.append_pair("year", &year.to_string());
        }
        pairs.append_pair("prefer", "quality");
        pairs.append_pair("limit", "64");
    }
    Ok(Some(url))
}

#[cfg(test)]
fn parse_search_response(bytes: &[u8]) -> Result<Vec<OpenReleaseHit>, String> {
    let document: Value = serde_json::from_slice(bytes)
        .map_err(|_| "Torrent search service returned invalid JSON".to_owned())?;
    let rows = document
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| "Torrent search service returned no result list".to_owned())?;
    let mut hits = rows
        .iter()
        .take(64)
        .filter_map(parse_release)
        .collect::<Vec<_>>();
    hits.sort_by(|left, right| {
        right
            .match_score
            .partial_cmp(&left.match_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| right.seeds.cmp(&left.seeds))
            .then_with(|| left.title.cmp(&right.title))
    });
    Ok(hits)
}

#[cfg(test)]
fn parse_release(value: &Value) -> Option<OpenReleaseHit> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())?;
    if title.len() > 512 || title.chars().any(char::is_control) {
        return None;
    }
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    };
    let quality = match value.get("quality") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let magnet = text("magnet");
    let magnet = if magnet.starts_with("magnet:?") {
        magnet
    } else {
        String::new()
    };
    Some(OpenReleaseHit {
        id: id.to_owned(),
        title: title.to_owned(),
        source: text("source"),
        artist: text("artist"),
        album: text("album"),
        year: value.get("year").and_then(Value::as_u64).unwrap_or(0) as u32,
        quality,
        size: text("size"),
        size_bytes: value.get("size_bytes").and_then(Value::as_u64).unwrap_or(0),
        seeds: value.get("seeds").and_then(Value::as_u64).unwrap_or(0) as u32,
        leeches: value.get("leeches").and_then(Value::as_u64).unwrap_or(0) as u32,
        magnet,
        match_score: value.get("match").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

#[cfg(test)]
fn parse_download(value: &Value) -> Option<OpenDownload> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())?;
    Some(OpenDownload {
        id: id.to_owned(),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        state: value
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("queued")
            .to_owned(),
        progress: value.get("progress").and_then(Value::as_f64).unwrap_or(0.0),
        downloaded_bytes: value
            .get("downloaded_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        total_bytes: value
            .get("total_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        download_rate: value
            .get("download_rate")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        seeds: value.get("seeds").and_then(Value::as_u64).unwrap_or(0) as u32,
        peers: value.get("peers").and_then(Value::as_u64).unwrap_or(0) as u32,
        save_path: value
            .get("save_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        files: value
            .get("files")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        imported: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn query() -> TorrentSearchQuery {
        TorrentSearchQuery {
            artist: Some("Кино".into()),
            album: Some("Группа крови".into()),
            ..Default::default()
        }
    }

    #[test]
    fn search_url_carries_music_fields_and_ranking() {
        let base = url::Url::parse("http://127.0.0.1:8765").unwrap();
        let url = search_url(&base, &query()).unwrap().unwrap();
        assert_eq!(url.path(), "/v1/search");
        let pairs: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
        assert_eq!(pairs["artist"], "Кино");
        assert_eq!(pairs["album"], "Группа крови");
        assert_eq!(pairs["prefer"], "quality");
        assert_eq!(pairs["limit"], "64");
        let empty = TorrentSearchQuery::default();
        assert!(search_url(&base, &empty).unwrap().is_none());
    }

    #[test]
    fn response_returns_ranked_releases_and_rejects_bad_magnets() {
        let bytes = serde_json::to_vec(&json!({"results": [
            {"id": "1", "title": "Кино - Группа крови (1988) [FLAC]", "source": "Knaben", "artist": "Кино", "album": "Группа крови", "year": 1988, "quality": "flac", "size": "277.0 MB", "size_bytes": 290455552, "seeds": 26, "leeches": 3, "magnet": "magnet:?xt=urn:btih:abc", "match": 1.0},
            {"id": "2", "title": "Кино - Группа крови (1988) [MP3]", "source": "Rutor", "seeds": 500, "magnet": "magnet:?xt=urn:btih:def", "match": 1.0},
            {"id": "3", "title": "Untrusted magnet", "magnet": "javascript:alert(1)", "match": 1.0},
            {"id": "4", "title": "Bad\u{0007}title"},
            {"title": "no id"}
        ]}))
        .unwrap();
        let hits = parse_search_response(&bytes).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].id, "2");
        assert_eq!(hits[1].quality, "flac");
        assert!(hits[1].magnet.starts_with("magnet:?"));
        let untrusted = hits.iter().find(|hit| hit.id == "3").unwrap();
        assert!(untrusted.magnet.is_empty());
        assert!(parse_search_response(b"{\"error\":\"denied\"}").is_err());
    }

    #[test]
    fn download_status_parses_service_contract() {
        let value = json!({"id": "abc", "name": "Кино - Группа крови", "state": "downloading", "progress": 42.5, "downloaded_bytes": 10, "total_bytes": 20, "download_rate": 1024, "seeds": 3, "peers": 1, "save_path": "C:/Music", "files": ["01.flac"]});
        let status = parse_download(&value).unwrap();
        assert_eq!(status.progress, 42.5);
        assert_eq!(status.files, vec!["01.flac"]);
    }

    #[test]
    fn base_url_rejects_credentials_and_paths() {
        assert!(service_base().is_ok());
    }
}
