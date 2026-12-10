use std::{collections::HashSet, sync::atomic::AtomicBool};

use serde_json::Value;
use url::Url;

use super::{
    NetworkCatalogEndpoint, PreparedSearch, RequestGuard, TorrentSearchQuery, check_cancelled,
    http::Client,
};
use crate::model::{SearchQuery, normalized_search};

const ORIGIN: &str = "https://archive.org/";
const MAX_LOOKUPS: usize = 3;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ArchiveTorrentHit {
    pub(crate) identifier: String,
    pub(crate) item_url: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) license_name: &'static str,
}

pub(crate) fn search_archive_torrents(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
) -> Result<Vec<ArchiveTorrentHit>, String> {
    check_cancelled(stop)?;
    if PreparedSearch::parse(query)?.empty() {
        return Ok(Vec::new());
    }
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    let _active = RequestGuard::for_slot(&ACTIVE)?;
    let endpoint = NetworkCatalogEndpoint::parse(ORIGIN)?;
    let client = Client::new();
    search_with(query, stop, |url| {
        client.fetch_archive(&endpoint, url, stop)
    })
}

fn search_with(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
    fetch: impl Fn(&Url) -> Result<Vec<u8>, String>,
) -> Result<Vec<ArchiveTorrentHit>, String> {
    check_cancelled(stop)?;
    let ids = result_ids(&decode(fetch(&search_url(query)?)?)?)?;
    let mut hits = Vec::new();
    let mut failure = None;
    for id in ids {
        check_cancelled(stop)?;
        let address = Url::parse(&format!("{ORIGIN}metadata/{id}"))
            .map_err(|_| "Invalid Internet Archive metadata URL")?;
        match fetch(&address).and_then(decode) {
            Ok(value) => hits.extend(match_item(&value, &id, query)),
            Err(reason) => failure = Some(reason),
        }
        check_cancelled(stop)?;
    }
    if let Some(reason) = failure
        && hits.is_empty()
    {
        return Err(reason);
    }
    Ok(hits)
}

fn search_url(query: &TorrentSearchQuery) -> Result<Url, String> {
    let mut expression = String::from(
        "mediatype:audio AND format:\"Archive BitTorrent\" AND licenseurl:* AND -access-restricted-item:true",
    );
    for (field, value) in [
        ("creator", query.artist.as_deref()),
        ("title", query.album.as_deref().or(query.track.as_deref())),
        ("title", query.edition.as_deref()),
    ] {
        if let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) {
            let letters: String = value
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { ' ' })
                .collect();
            let phrase = letters.split_whitespace().collect::<Vec<_>>().join(" ");
            if phrase.is_empty() {
                return Err("Enter letters or numbers for Internet Archive search".into());
            }
            expression.push_str(&format!(" AND {field}:\"{phrase}\""));
        }
    }
    if let Some(year) = query.year {
        expression.push_str(&format!(" AND year:{year}"));
    }
    let mut url = Url::parse(&format!("{ORIGIN}advancedsearch.php"))
        .map_err(|_| "Invalid Internet Archive search URL")?;
    url.query_pairs_mut().extend_pairs([
        ("q", expression.as_str()),
        ("fl[]", "identifier"),
        ("rows", "12"),
        ("page", "1"),
        ("output", "json"),
    ]);
    if url.as_str().len() > 4096 {
        return Err("The Internet Archive search is too long".into());
    }
    Ok(url)
}

fn decode(bytes: Vec<u8>) -> Result<Value, String> {
    serde_json::from_slice(&bytes).map_err(|_| "Internet Archive returned invalid JSON".into())
}

fn result_ids(value: &Value) -> Result<Vec<String>, String> {
    if value["responseHeader"]["status"].as_i64() != Some(0) {
        return Err("Internet Archive did not accept the search".into());
    }
    let docs = value["response"]["docs"]
        .as_array()
        .ok_or("Invalid Internet Archive search response")?;
    let mut seen = HashSet::new();
    Ok(docs
        .iter()
        .take(12)
        .filter_map(|doc| doc["identifier"].as_str())
        .filter(|id| valid_id(id) && seen.insert(*id))
        .take(MAX_LOOKUPS)
        .map(str::to_owned)
        .collect())
}

fn valid_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn match_item(value: &Value, id: &str, query: &TorrentSearchQuery) -> Option<ArchiveTorrentHit> {
    let metadata = &value["metadata"];
    let files = value["files"].as_array()?;
    let restricted = |field: &Value| match field {
        Value::Null | Value::Bool(false) => false,
        Value::String(v) => v != "false" && v != "0",
        _ => true,
    };
    let torrent_name = format!("{id}_archive.torrent");
    if metadata["identifier"].as_str() != Some(id)
        || metadata["mediatype"].as_str() != Some("audio")
        || restricted(&metadata["access-restricted-item"])
        || restricted(&value["is_dark"])
        || !files.iter().any(|f| {
            f["format"].as_str() == Some("Archive BitTorrent")
                && f["source"].as_str() == Some("metadata")
                && f["name"].as_str() == Some(torrent_name.as_str())
                && !restricted(&f["private"])
        })
    {
        return None;
    }
    let license_name = license(metadata["licenseurl"].as_str()?)?;
    let title = display_text(metadata["title"].as_str()?)?;
    let artist = display_text(metadata["creator"].as_str()?)?;
    if !matches(query.artist.as_deref(), artist)
        || !matches(query.album.as_deref(), title)
        || !matches(query.edition.as_deref(), title)
        || query.year.is_some_and(|year| {
            let year = year.to_string();
            metadata["year"].as_i64().map(|n| n.to_string()).as_deref() != Some(year.as_str())
                && metadata["year"].as_str() != Some(year.as_str())
                && !metadata["date"]
                    .as_str()
                    .is_some_and(|date| date.split('-').next() == Some(year.as_str()))
        })
        || (!matches(query.track.as_deref(), title)
            && !files.iter().any(|file| {
                file["source"].as_str() == Some("original")
                    && !restricted(&file["private"])
                    && file["name"]
                        .as_str()
                        .and_then(|name| name.rsplit('/').next())
                        .and_then(|name| name.rsplit_once('.'))
                        .is_some_and(|(stem, ext)| {
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "flac" | "wav" | "alac" | "m4a" | "mp3" | "opus" | "ogg" | "aiff"
                            ) && matches(query.track.as_deref(), stem)
                        })
            }))
    {
        return None;
    }
    Some(ArchiveTorrentHit {
        identifier: id.into(),
        item_url: format!("{ORIGIN}details/{id}"),
        title: title.into(),
        artist: artist.into(),
        license_name,
    })
}

fn display_text(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()
        && s.len() <= 512
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then_some(s)
}

fn matches(query: Option<&str>, candidate: &str) -> bool {
    query
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .is_none_or(|query| {
            SearchQuery::parse(query)
                .is_some_and(|parsed| parsed.matches_index(&normalized_search(candidate)))
        })
}

fn license(raw: &str) -> Option<&'static str> {
    let canonical = raw
        .strip_prefix("https://creativecommons.org/")
        .or_else(|| raw.strip_prefix("http://creativecommons.org/"))?
        .trim_end_matches('/');
    match canonical {
        "publicdomain/zero/1.0" => Some("CC0 1.0"),
        "licenses/by/3.0" => Some("CC BY 3.0"),
        "licenses/by/4.0" => Some("CC BY 4.0"),
        "licenses/by-sa/3.0" => Some("CC BY-SA 3.0"),
        "licenses/by-sa/4.0" => Some("CC BY-SA 4.0"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::RefCell, sync::atomic::Ordering};

    fn fixture() -> Value {
        json!({
            "metadata": {"identifier": "own-Test42", "creator": "Северный Тон", "title": "Свой альбом", "mediatype": "audio", "licenseurl": "http://creativecommons.org/licenses/by/3.0/"},
            "files": [
                {"name": "own-Test42_archive.torrent", "format": "Archive BitTorrent", "source": "metadata"},
                {"name": "Disc 02/01 Первый трек.flac", "source": "original"}
            ]
        })
    }

    #[test]
    fn archive_discovery_reads_metadata_not_torrents() {
        let requested = RefCell::new(Vec::new());
        let query = TorrentSearchQuery {
            artist: Some("Северный Тон".into()),
            album: Some("Свой альбом".into()),
            track: Some("Первый трек".into()),
            ..Default::default()
        };
        let hits = search_with(&query, &AtomicBool::new(false), |url| {
            assert_eq!(url.host_str(), Some("archive.org"));
            requested.borrow_mut().push(url.path().to_owned());
            let response = if url.path() == "/advancedsearch.php" {
                let expression = url.query_pairs().find(|(k, _)| k == "q").unwrap().1;
                assert!(expression.contains("creator:\"Северный Тон\""));
                assert!(expression.contains("title:\"Свой альбом\""));
                json!({"responseHeader":{"status":0},"response":{"docs":[{"identifier":"../not-a-path"},{"identifier":"own-Test42"},{"identifier":"own-Test42"}]}})
            } else {
                assert_eq!(url.path(), "/metadata/own-Test42");
                fixture()
            };
            Ok(serde_json::to_vec(&response).unwrap())
        }).unwrap();
        assert_eq!(
            requested.into_inner(),
            ["/advancedsearch.php", "/metadata/own-Test42"]
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_url, "https://archive.org/details/own-Test42");
        assert_eq!(hits[0].license_name, "CC BY 3.0");
    }

    #[test]
    fn archive_discovery_requires_evidence_and_never_requests_on_cancellation() {
        let query = TorrentSearchQuery {
            artist: Some("Северный Тон".into()),
            ..Default::default()
        };
        let mut item = fixture();
        item["metadata"]["licenseurl"] =
            json!("https://creativecommons.org.evil.test/licenses/by/3.0/");
        assert!(match_item(&item, "own-Test42", &query).is_none());
        item["metadata"]["licenseurl"] =
            json!("https://creativecommons.org/licenses/by-nc-nd/4.0/");
        assert!(match_item(&item, "own-Test42", &query).is_none());
        item = fixture();
        item["files"][0]["source"] = json!("original");
        assert!(match_item(&item, "own-Test42", &query).is_none());
        item = fixture();
        item["files"][0]["private"] = json!(true);
        assert!(match_item(&item, "own-Test42", &query).is_none());
        item = fixture();
        item["metadata"]["access-restricted-item"] = json!("true");
        assert!(match_item(&item, "own-Test42", &query).is_none());
        let stop = AtomicBool::new(false);
        assert!(
            search_archive_torrents(&TorrentSearchQuery::default(), &stop)
                .unwrap()
                .is_empty()
        );
        stop.store(true, Ordering::Release);
        assert!(search_with(&query, &stop, |_| panic!("cancelled before HTTP")).is_err());
    }
}
