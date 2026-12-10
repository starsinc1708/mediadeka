use std::{collections::HashSet, sync::atomic::AtomicBool};

use serde::Deserialize;
use url::Url;

use super::{
    NetworkCatalogEndpoint, PreparedSearch, PublicIndexHit, RequestGuard, TorrentSearchQuery,
    check_cancelled,
    http::Client,
    public_index::{clean_label, match_public_title},
};
use crate::model::normalized_search;

const ENDPOINT: &str = "https://torrents-csv.com/service/search";
const MAX_ROWS: usize = 64;
const MAX_QUERY_BYTES: usize = 4096;
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize)]
struct Response {
    torrents: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    name: Option<String>,
    seeders: Option<i64>,
}

pub(crate) fn search_torrents_csv(
    query: &TorrentSearchQuery,
    stop: &AtomicBool,
) -> Result<Vec<PublicIndexHit>, String> {
    check_cancelled(stop)?;
    if PreparedSearch::parse(query)?.empty() {
        return Ok(Vec::new());
    }
    let _active = RequestGuard::for_slot(&ACTIVE)?;
    let endpoint = NetworkCatalogEndpoint::parse(ENDPOINT)?;
    let address = search_url(query)?;
    let bytes = Client::new().fetch_torrents_csv(&endpoint, &address, stop)?;
    check_cancelled(stop)?;
    parse_hits(&bytes, query)
}

fn search_url(query: &TorrentSearchQuery) -> Result<Url, String> {
    let year = query.year.map(|year| year.to_string());
    let terms = [
        query.artist.as_deref(),
        query.album.as_deref(),
        query.track.as_deref(),
        query.edition.as_deref(),
        year.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|term| !term.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let mut address = Url::parse(ENDPOINT).map_err(|_| "Invalid TorrentsCSV URL")?;
    address.query_pairs_mut().append_pair("q", &terms);
    if address.as_str().len() > MAX_QUERY_BYTES {
        return Err("The TorrentsCSV search is too long".into());
    }
    Ok(address)
}

fn parse_hits(body: &[u8], query: &TorrentSearchQuery) -> Result<Vec<PublicIndexHit>, String> {
    let response: Response = serde_json::from_slice(body)
        .map_err(|_| "TorrentsCSV did not return valid search results")?;
    let mut hits = response
        .torrents
        .into_iter()
        .take(MAX_ROWS)
        .filter_map(|row| {
            let title = clean_label(row.name.as_deref()?, 300)?;
            let exact_title_match = match_public_title(&title, query)?;
            Some(PublicIndexHit {
                title,
                origin: None,
                seeders: row.seeders.and_then(|n| u32::try_from(n).ok()),
                exact_title_match,
            })
        })
        .collect::<Vec<_>>();
    hits.sort_by(|left, right| {
        right
            .exact_title_match
            .cmp(&left.exact_title_match)
            .then_with(|| right.seeders.cmp(&left.seeders))
            .then_with(|| left.title.cmp(&right.title))
    });
    let mut seen = HashSet::new();
    hits.retain(|hit| seen.insert(normalized_search(&hit.title)));
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unicode_as_one_query_parameter_on_fixed_origin() {
        let query = TorrentSearchQuery {
            artist: Some("Северный Тон & Друзья".into()),
            ..Default::default()
        };
        let url = search_url(&query).unwrap();
        assert_eq!(url.host_str(), Some("torrents-csv.com"));
        assert_eq!(url.path(), "/service/search");
        assert_eq!(
            url.query_pairs().into_owned().collect::<Vec<_>>(),
            [("q".to_owned(), "Северный Тон & Друзья".to_owned())]
        );
    }

    #[test]
    fn filters_and_deduplicates_metadata_without_following_index_locators() {
        let fixture = r#"{"torrents":[
            {"name":"Северный Тон — Свой альбом FLAC","seeders":3,"infohash":"not forwarded"},
            {"name":"Северный Тон — Свой альбом FLAC","seeders":10,"infohash":"also not forwarded"},
            {"name":"Северный Тон — Другой альбом","seeders":999},
            {"name":"Северный Тон — Свой альбом MP3","seeders":-1}
        ],"next":"https://invalid.example/not-followed"}"#;
        let query = TorrentSearchQuery {
            artist: Some("Северный Тон".into()),
            album: Some("Свой альбом".into()),
            ..Default::default()
        };
        let hits = parse_hits(fixture.as_bytes(), &query).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].seeders, Some(10));
        assert_eq!(hits[1].seeders, None);
        assert!(
            hits.iter()
                .all(|hit| !hit.exact_title_match && hit.origin.is_none())
        );
        assert!(
            parse_hits(br#"{"torrents":[]}"#, &query)
                .unwrap()
                .is_empty()
        );
        assert!(parse_hits(br#"{"error":"not a search response"}"#, &query).is_err());
    }
}
