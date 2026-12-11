use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use serde::Deserialize;
use url::Url;

use super::{
    NetworkCatalogEndpoint, PreparedSearch, PublicIndexHit, RequestGuard, TorrentSearchQuery,
    check_cancelled,
    http::Client,
    public_index::{clean_label, match_public_title},
};

const ENDPOINT: &str = "https://api.knaben.org/v2/search";
const AUDIO_CATEGORIES: &str = "1000000,1001000,1002000,1003000,1004000,1005000,1006000";
const MAX_ROWS: usize = 32;
const MAX_REQUEST_BYTES: usize = 4096;
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn search_knaben_index(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
) -> Result<Vec<PublicIndexHit>, String> {
    let _active = RequestGuard::for_slot(&ACTIVE)?;
    let endpoint = NetworkCatalogEndpoint::parse(ENDPOINT)?;
    let client = Client::new();
    search_with(query, stop, |request| {
        client.fetch_knaben(&endpoint, request, stop)
    })
}

fn search_with(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
    fetch: impl FnOnce(&Url) -> Result<Vec<u8>, String>,
) -> Result<Vec<PublicIndexHit>, String> {
    check_cancelled(stop)?;
    let Some(url) = search_url(query)? else {
        return Ok(Vec::new());
    };
    let bytes = fetch(&url)?;
    check_cancelled(stop)?;
    let hits = parse_response(query, &bytes)?;
    check_cancelled(stop)?;
    Ok(hits)
}

fn search_url(query: &TorrentSearchQuery) -> Result<Option<Url>, String> {
    PreparedSearch::parse(query)?;
    let fields = [
        query.artist.as_deref(),
        query.album.as_deref(),
        query.track.as_deref(),
        query.edition.as_deref(),
    ];
    let mut terms = fields
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return Ok(None);
    }
    let year = query.year.map(|year| year.to_string());
    terms.extend(year.as_deref());
    let text = terms.join(" ");
    let mut url = Url::parse(ENDPOINT).map_err(|_| "Invalid Knaben search endpoint")?;
    url.query_pairs_mut().extend_pairs([
        ("sf", "title"),
        ("q", &text),
        ("c", AUDIO_CATEGORIES),
        ("s", &MAX_ROWS.to_string()),
        ("o", "seeders"),
        ("d", "desc"),
    ]);
    if url.as_str().len() > MAX_REQUEST_BYTES {
        return Err("The Knaben search is too long".into());
    }
    Ok(Some(url))
}

#[derive(Deserialize)]
struct SearchResponse<'a> {
    #[serde(borrow)]
    hits: Vec<RawIndexHit<'a>>,
}

#[derive(Deserialize)]
struct RawIndexHit<'a> {
    title: Option<std::borrow::Cow<'a, str>>,
    tracker: Option<std::borrow::Cow<'a, str>>,
    #[serde(rename = "cachedOrigin")]
    cached_origin: Option<std::borrow::Cow<'a, str>>,
    seeders: Option<u32>,
}

fn parse_response(query: &TorrentSearchQuery, bytes: &[u8]) -> Result<Vec<PublicIndexHit>, String> {
    let response: SearchResponse<'_> =
        serde_json::from_slice(bytes).map_err(|_| "Knaben returned invalid search results")?;
    let mut rows = BTreeMap::<(String, Option<String>), PublicIndexHit>::new();
    for raw in response.hits.into_iter().take(MAX_ROWS) {
        let Some(title) = raw
            .title
            .as_deref()
            .and_then(|title| clean_label(title, 256))
        else {
            continue;
        };
        let Some(exact_title_match) = match_public_title(&title, query) else {
            continue;
        };
        let origin = raw
            .tracker
            .as_deref()
            .and_then(|origin| clean_label(origin, 48))
            .or_else(|| {
                raw.cached_origin
                    .as_deref()
                    .and_then(|origin| clean_label(origin, 48))
            });
        let key = (crate::model::normalized_search(&title), origin.clone());
        rows.entry(key)
            .and_modify(|row| row.seeders = row.seeders.max(raw.seeders))
            .or_insert(PublicIndexHit {
                title,
                origin,
                seeders: raw.seeders,
                exact_title_match,
            });
    }
    let mut hits = rows.into_values().collect::<Vec<_>>();
    hits.sort_by(|left, right| {
        right
            .exact_title_match
            .cmp(&left.exact_title_match)
            .then_with(|| right.seeders.cmp(&left.seeders))
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.origin.cmp(&right.origin))
    });
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyrillic_lookup_targets_one_safe_music_request_and_filters_untrusted_json() {
        let query = TorrentSearchQuery {
            artist: Some("Северный Тон".into()),
            ..Default::default()
        };
        let result = search_with(&query, &AtomicBool::new(false), |url| {
            assert_eq!(url.origin().ascii_serialization(), "https://api.knaben.org");
            assert_eq!(url.path(), "/v2/search");
            let pairs: BTreeMap<_, _> = url.query_pairs().collect();
            assert_eq!(pairs["q"], "Северный Тон");
            assert_eq!(pairs["c"], AUDIO_CATEGORIES);
            assert_eq!(pairs["s"], "32");
            assert!(!pairs.contains_key("unsafe") && !pairs.contains_key("xxx"));
            Ok(serde_json::to_vec(&serde_json::json!({"hits":[
                {"title":"Северный Тон — Сборник (FLAC)","tracker":"Sample index","seeders":2,"link":"https://outside.example/ignore.torrent","magnetUrl":"magnet:?xt=ignore","hash":"ignored"},
                {"title":"Северный Тон — Сборник (FLAC)","tracker":"Sample index","seeders":5},
                {"title":"Северный Тон","cachedOrigin":"Another index","seeders":1},
                {"title":"Северный Ветер","tracker":"Sample index","seeders":180},
                {"title":"Северный Тон magnet:?xt=ignore","tracker":"Sample index","seeders":180},
                {"title":"Северный Тон \u{202e}unsafe title"},
                {"title":null}
            ]})).unwrap())
        }).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].title, "Северный Тон");
        assert_eq!(result[0].origin.as_deref(), Some("Another index"));
        assert!(result[0].exact_title_match);
        assert_eq!(result[1].seeders, Some(5));
        assert!(!result[1].exact_title_match);
    }

    #[test]
    fn empty_query_cancelled_query_and_invalid_response_fail_closed() {
        let query = TorrentSearchQuery {
            year: Some(2001),
            ..Default::default()
        };
        assert!(
            search_with(&query, &AtomicBool::new(false), |_| panic!("No query"))
                .unwrap()
                .is_empty()
        );
        assert!(search_with(&query, &AtomicBool::new(true), |_| panic!("Cancelled")).is_err());
        assert!(parse_response(&query, br#"{"error":"denied"}"#).is_err());
        assert!(
            parse_response(&query, br#"{"hits":[]}"#)
                .unwrap()
                .is_empty()
        );
    }
}
