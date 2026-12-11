use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::atomic::AtomicBool,
};

use super::super::{
    list_torznab_indexes,
    registry::visit_searchable_catalogs,
    search::{PreparedSearch, TorrentSearchHit, TorrentSearchQuery, rank_network_matches},
};
use super::{
    MAX_ENDPOINTS, MAX_HITS, NetworkCatalogEndpoint, NetworkSearchFailure, RequestGuard,
    check_cancelled, http,
};

const ATTR_NS: &str = "http://torznab.com/schemas/2015/feed";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TorznabHit {
    pub(crate) endpoint: String,
    pub(crate) info_hash: String,
    pub(crate) seeders: Option<u32>,
    pub(crate) authorized: TorrentSearchHit,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct TorznabResults {
    pub(crate) hits: Vec<TorznabHit>,
    pub(crate) failures: Vec<NetworkSearchFailure>,
}

pub(crate) fn search_torznab_indexes(
    profile_dir: &Path,
    query: &TorrentSearchQuery,
    endpoints: &[NetworkCatalogEndpoint],
    stop: &AtomicBool,
) -> Result<TorznabResults, String> {
    search_with(&http::Client::new(), profile_dir, query, endpoints, stop)
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(super) fn search_with(
    client: &http::Client,
    profile_dir: &Path,
    query: &TorrentSearchQuery,
    endpoints: &[NetworkCatalogEndpoint],
    stop: &AtomicBool,
) -> Result<TorznabResults, String> {
    let _active = RequestGuard::for_slot(&ACTIVE)?;
    check_cancelled(stop)?;
    let prepared = PreparedSearch::parse(query)?;
    let mut result = TorznabResults::default();
    if prepared.empty() || endpoints.is_empty() {
        return Ok(result);
    }
    if endpoints.len() > MAX_ENDPOINTS {
        return Err("Too many configured Torznab indexes".into());
    }
    let enrolled = list_torznab_indexes(profile_dir)?;
    if endpoints.iter().any(|ep| !enrolled.contains(ep)) {
        return Err("Torznab index not enrolled for this profile".into());
    }
    let year = query.year.map(|year| year.to_string());
    let text = [
        &query.artist,
        &query.album,
        &query.track,
        &query.edition,
        &year,
    ]
    .into_iter()
    .filter_map(|s| s.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .collect::<Vec<_>>()
    .join(" ");
    let mut visited = HashSet::new();
    let mut matches = BTreeMap::<String, (&NetworkCatalogEndpoint, Option<u32>)>::new();
    for endpoint in endpoints.iter().filter(|ep| visited.insert(*ep)) {
        check_cancelled(stop)?;
        if !list_torznab_indexes(profile_dir)?.contains(endpoint) {
            return Err("Torznab index was removed".into());
        }
        let report = client
            .fetch_torznab(endpoint, &text, stop)
            .and_then(|bytes| parse_feed(&bytes));
        check_cancelled(stop)?;
        match report {
            Ok(rows) => {
                for (hash, seeders) in rows {
                    matches
                        .entry(hash)
                        .and_modify(|current| {
                            if seeders > current.1
                                || (seeders == current.1 && endpoint.as_str() < current.0.as_str())
                            {
                                *current = (endpoint, seeders);
                            }
                        })
                        .or_insert((endpoint, seeders));
                }
            }
            Err(reason) => result.failures.push(NetworkSearchFailure {
                endpoint: endpoint.as_str().into(),
                reason,
            }),
        }
    }
    if matches.is_empty() {
        return Ok(result);
    }
    let enrolled = list_torznab_indexes(profile_dir)?;
    let mut resolved = Vec::new();
    visit_searchable_catalogs(profile_dir, |catalog| {
        for entry in catalog.entries() {
            if let Some((endpoint, seeders)) = matches.get(&entry.info_hash)
                && enrolled.contains(endpoint)
                && let Some(hit) =
                    prepared.match_source(entry, catalog.digest(), catalog.catalog_id())
            {
                resolved.push(((endpoint.as_str(), entry.info_hash.clone(), *seeders), hit));
            }
        }
    })?;
    result.hits = rank_network_matches(resolved, query, MAX_HITS, Ord::cmp)
        .into_iter()
        .map(|((ep, info_hash, seeders), authorized)| TorznabHit {
            endpoint: ep.into(),
            info_hash,
            seeders,
            authorized,
        })
        .collect();
    check_cancelled(stop)?;
    Ok(result)
}

fn parse_feed(bytes: &[u8]) -> Result<Vec<(String, Option<u32>)>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Torznab response must be UTF-8 XML")?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 8192,
            ..Default::default()
        },
    )
    .map_err(|_| "Invalid or oversized Torznab XML")?;
    let rss = doc.root_element();
    let channel = rss
        .children()
        .find(|node| bare(*node, "channel"))
        .filter(|_| bare(rss, "rss"))
        .ok_or("Torznab response has no RSS channel")?;
    let mut rows = Vec::new();
    for (index, item) in channel
        .children()
        .filter(|node| bare(*node, "item"))
        .enumerate()
    {
        if index >= MAX_HITS {
            break;
        }
        let mut hash = None;
        let mut seeders = None;
        let mut invalid = false;
        for attr in item
            .children()
            .filter(|node| node.has_tag_name((ATTR_NS, "attr")))
        {
            match (attr.attribute("name"), attr.attribute("value")) {
                (Some("infohash"), Some(value))
                    if value.len() == 40
                        && value.bytes().all(|b| b.is_ascii_hexdigit())
                        && hash.is_none() =>
                {
                    hash = Some(value.to_ascii_lowercase())
                }
                (Some("infohash"), _) => invalid = true,
                (Some("seeders"), Some(value)) => seeders = value.parse::<u32>().ok(),
                _ => (),
            }
        }
        if let Some(hash) = hash
            && !invalid
        {
            rows.push((hash, seeders));
        }
    }
    Ok(rows)
}

fn bare(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.has_tag_name(name) && node.tag_name().namespace().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_accepts_explicit_hashes_only_and_never_uses_enclosure_urls() {
        let hash = "A".repeat(40);
        let feed = format!(
            r#"<rss xmlns:t="{ATTR_NS}"><channel>
            <item><link>https://unrelated.example/file.torrent</link></item>
            <item><t:attr name="infohash" value="{hash}"/><t:attr name="infohash" value="{hash}"/></item>
            <item><t:attr name="infohash" value="{hash}"/><t:attr name="seeders" value="5"/></item>
        </channel></rss>"#
        );
        assert_eq!(
            parse_feed(feed.as_bytes()).unwrap(),
            vec![(hash.to_ascii_lowercase(), Some(5))]
        );
        assert!(
            parse_feed(b"<!DOCTYPE rss [<!ENTITY x 'test'>]><rss><channel>&x;</channel></rss>")
                .is_err()
        );
        assert!(parse_feed(b"<rss xmlns='urn:unknown'><channel/></rss>").is_err());
        assert!(parse_feed(b"<error code='100' description='API key required'/>").is_err());
    }
}
