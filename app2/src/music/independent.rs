mod cache;
mod discovery;
#[cfg(all(test, windows, feature = "capture"))]
pub(crate) use cache::seed_q1_detail;
pub(crate) use discovery::{Shelf, retry_shelf};
mod native;
pub(crate) use native::refresh_native_catalog;
pub(crate) mod pages;
mod progressive;
mod rank;
mod source;
#[cfg(test)]
mod tests;

use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use super::{CatalogId, identity::IdentityScheme};
use crate::{
    model::{ObjectKind, PublicLink, SearchQuery},
    storage::Store,
};

#[cfg(test)]
use progressive::progressive_with;
pub(crate) use source::CatalogSource;
pub(crate) type CatalogResult<T> = Result<T, CatalogError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CatalogError {
    Unavailable,
    Missing,
    CredentialRequired,
    Cancelled,
    Temporary(Duration),
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CatalogHit {
    pub(crate) link: PublicLink,
    pub(crate) title: String,
    pub(crate) artists: Vec<String>,
    pub(crate) album: Option<String>,
    pub(crate) year: Option<u32>,
    #[serde(default)]
    pub(crate) release_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) release_kind: Option<crate::model::ReleaseKind>,
    pub(crate) artwork: Option<String>,
    pub(crate) identities: Vec<(IdentityScheme, String)>,
    pub(crate) sources: Vec<PublicLink>,
    #[serde(default)]
    pub(crate) via_lidarr: bool,
    #[serde(skip)]
    pub(crate) discovery: Option<Box<discovery::Discovery>>,
    #[serde(default)]
    pub(crate) lidarr_managed: bool,
    pub(crate) canonical: Option<CatalogId>,
    pub(crate) tracklist: Vec<String>,
    pub(crate) edition: Option<String>,
    #[serde(default)]
    pub(crate) disc_track: Option<(u32, u32)>,
}

impl CatalogHit {
    pub(crate) fn artwork_source(&self) -> Option<&'static str> {
        let url = crate::model::parse_https(self.artwork.as_deref()?, None)?;
        let host = url.host_str()?;
        let matches = |domain: &str| {
            host == domain || host.strip_suffix(domain).is_some_and(|s| s.ends_with('.'))
        };
        if matches("coverartarchive.org") {
            Some("Cover Art Archive")
        } else if matches("mzstatic.com") {
            Some("iTunes")
        } else if matches("dzcdn.net") || matches("deezer.com") {
            Some("Deezer")
        } else {
            None
        }
    }

    pub(crate) fn new(link: PublicLink, title: String) -> Self {
        Self {
            link,
            title,
            artists: Vec::new(),
            album: None,
            year: None,
            release_date: None,
            release_kind: None,
            artwork: None,
            identities: Vec::new(),
            sources: Vec::new(),
            via_lidarr: false,
            discovery: None,
            lidarr_managed: false,
            canonical: None,
            tracklist: Vec::new(),
            edition: None,
            disc_track: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CatalogDetail {
    pub(crate) item: CatalogHit,
    pub(crate) related: Vec<CatalogHit>,
    #[serde(default)]
    pub(crate) partial: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CatalogSearch {
    pub(crate) hits: Vec<CatalogHit>,
    pub(crate) failures: Vec<(CatalogSource, CatalogError)>,
}

pub(crate) fn clear() {
    cache::clear();
}

fn region_key(region: &str) -> String {
    if region.len() == 2 && region.bytes().all(|c| c.is_ascii_alphabetic()) {
        region.to_ascii_uppercase()
    } else {
        "US".to_owned()
    }
}

const MAX_SEARCHES: usize = 2;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct SearchSlot;

impl SearchSlot {
    fn acquire() -> Option<Self> {
        ACTIVE
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_SEARCHES).then_some(n + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for SearchSlot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn public_query(query: &str) -> bool {
    if query.is_empty()
        || query.len() > 1024
        || query.chars().count() > 256
        || query.chars().any(char::is_control)
    {
        return false;
    }
    let lower = query.to_ascii_lowercase();
    if lower.contains("://")
        || lower.contains("\\")
        || [
            "?passkey=",
            "&passkey=",
            "?token=",
            "&token=",
            "api_key=",
            "apikey=",
            "access_token=",
            "xt=urn:btih",
            "xt=urn:btmh",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return false;
    }
    !lower
        .split_whitespace()
        .map(|word| word.trim_start_matches(['(', '[', '<', '"', '\'']))
        .any(|word| {
            let b = word.as_bytes();
            word.starts_with('/')
                || word.starts_with("~/")
                || word.starts_with("./")
                || word.starts_with("../")
                || word.starts_with('\\')
                || (b.len() > 2
                    && b[0].is_ascii_alphabetic()
                    && b[1] == b':'
                    && matches!(b[2], b'/' | b'\\'))
                || [
                    "magnet:",
                    "urn:",
                    "file:",
                    "data:",
                    "mailto:",
                    "spotify:",
                    "ed2k:",
                    "ipfs:",
                    "ipns:",
                    "smb:",
                    "ftp:",
                    "http:",
                    "https:",
                    "rtsp:",
                    "javascript:",
                    "blob:",
                    "about:",
                    "www.",
                ]
                .iter()
                .any(|scheme| word.starts_with(scheme))
        })
}

pub(crate) fn search_progressive(
    kind: ObjectKind,
    query: &str,
    region: &str,
    stop: &AtomicBool,
    mut publish: impl FnMut(CatalogSearch),
) {
    const SEARCH_DEADLINE: Duration = Duration::from_secs(18);
    let query = query.trim();
    if !matches!(
        kind,
        ObjectKind::Artist | ObjectKind::Album | ObjectKind::Track
    ) || stop.load(Ordering::Acquire)
        || !public_query(query)
    {
        return;
    }
    let Some(terms) = SearchQuery::parse(query) else {
        return;
    };
    let disk = Store::open_default().ok();
    let mut previous = disk
        .as_ref()
        .and_then(|store| store.native_catalog_search(&terms, kind, 50).ok())
        .unwrap_or_default();
    if !previous.is_empty() && !stop.load(Ordering::Acquire) {
        attach_canonical(previous.iter_mut(), &region_key(region));
        publish(CatalogSearch {
            hits: previous.clone(),
            failures: Vec::new(),
        });
    }
    let deadline = Instant::now() + SEARCH_DEADLINE;
    let lidarr_epoch = super::links::lidarr_catalog::configured_epoch(kind);
    let sources = CatalogSource::active(lidarr_epoch.is_some());
    let slot = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            publish(CatalogSearch {
                hits: previous,
                failures: sources
                    .iter()
                    .copied()
                    .map(|source| (source, CatalogError::Temporary(Duration::from_secs(1))))
                    .collect(),
            });
            return;
        }
        if let Some(slot) = SearchSlot::acquire() {
            break slot;
        }
        std::thread::sleep(remaining.min(progressive::CANCEL_POLL));
    };
    let market = region_key(region);
    let network_market = market.clone();
    let query = query.to_owned();
    progressive::progressive_with(
        sources,
        &terms,
        stop,
        deadline.saturating_duration_since(Instant::now()),
        move |source, cancelled| {
            let _slot = &slot;
            if source == CatalogSource::Lidarr {
                super::links::lidarr_catalog::configured_search(
                    kind,
                    &query,
                    lidarr_epoch,
                    cancelled,
                )
            } else {
                let rows = cache::search(source, kind, &query, &network_market, cancelled)?;
                if source == CatalogSource::MusicBrainz
                    && let Some(store) = &disk
                    && !cancelled.load(Ordering::Acquire)
                    && !rows.is_empty()
                {
                    let _ = store.cache_native_hits(&rows, crate::music::likes::timestamp_ms());
                }
                Ok(rows)
            }
        },
        |rows| {
            cache::project_relations(rows, &market);
            attach_canonical(rows.iter_mut().map(|(_, hit)| hit), &market);
        },
        |mut live| {
            if !previous.is_empty() {
                let rows = live
                    .hits
                    .into_iter()
                    .chain(previous.iter().cloned())
                    .enumerate()
                    .collect();
                live.hits = rank::aggregate(rows, &terms);
            }
            publish(live);
        },
    );
}

pub(crate) fn detail(
    link: &PublicLink,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    detail_progressive(link, region, stop, |_| {})
}

pub(crate) fn detail_progressive(
    link: &PublicLink,
    region: &str,
    stop: &AtomicBool,
    mut publish: impl FnMut(&CatalogDetail),
) -> CatalogResult<CatalogDetail> {
    let source = CatalogSource::from_link(link).ok_or(CatalogError::Missing)?;
    let market = region_key(region);
    let mut page = cache::detail(source, link, &market, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    publish(&page);
    if page.item.link.kind == ObjectKind::Artist {
        discovery::refresh_shelf(&mut page, Shelf::Top, &market, stop);
        if !stop.load(Ordering::Acquire) {
            publish(&page);
        }
    }
    enrich_artwork(&mut page, &market, stop);
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    attach_canonical(
        std::iter::once(&mut page.item).chain(page.related.iter_mut()),
        &market,
    );
    Ok(page)
}

fn norm_title(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn enrich_artwork(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    match page.item.link.kind {
        ObjectKind::Artist => discovery::artist(page, market, stop),
        ObjectKind::Album => enrich_album(page, market, stop),
        ObjectKind::Track => {
            enrich_cover(page, market, stop);
            discovery::refresh_shelf(page, discovery::Shelf::Similar, market, stop);
        }
        _ => {}
    }
}

fn enrich_album(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    enrich_cover(page, market, stop);
    if let Some(artwork) = &page.item.artwork {
        for row in &mut page.related {
            if row.link.kind == ObjectKind::Track && row.artwork.is_none() {
                row.artwork = Some(artwork.clone());
            }
        }
    }
}

fn enrich_cover(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    let item = &page.item;
    if item.artwork.is_some() || stop.load(Ordering::Acquire) {
        return;
    }
    let Some(artist) = item.artists.first() else {
        return;
    };
    let query = format!("{artist} {}", item.title);
    if let Ok(rows) = cache::search(CatalogSource::ITunes, item.link.kind, &query, market, stop) {
        let mut matches = rows.iter().filter(|row| cover_matches(item, row));
        if let Some(row) = matches.next()
            && matches.next().is_none()
        {
            page.item.artwork = row.artwork.clone();
        }
    }
}

fn cover_matches(seed: &CatalogHit, row: &CatalogHit) -> bool {
    let same = |a: &str, b: &str| !norm_title(a).is_empty() && norm_title(a) == norm_title(b);
    seed.link.kind == row.link.kind
        && same(&seed.title, &row.title)
        && seed
            .artists
            .first()
            .zip(row.artists.first())
            .is_some_and(|(a, b)| same(a, b))
        && seed.year.zip(row.year).is_none_or(|(a, b)| a == b)
        && seed
            .edition
            .as_ref()
            .zip(row.edition.as_ref())
            .is_none_or(|(a, b)| a == b)
        && seed
            .album
            .as_ref()
            .is_none_or(|a| row.album.as_ref().is_some_and(|b| same(a, b)))
        && !seed
            .identities
            .iter()
            .any(|(scheme, id)| row.identities.iter().any(|(k, v)| k == scheme && v != id))
}

fn attach_canonical<'a>(items: impl Iterator<Item = &'a mut CatalogHit>, region: &str) {
    let mut rows = Vec::new();
    let mut links = Vec::new();
    for row in items.filter(|r| matches!(r.link.kind, ObjectKind::Album | ObjectKind::Artist)) {
        links.push(row.link.clone());
        rows.push(row);
    }
    if !links.is_empty()
        && let Ok(store) = Store::open_default()
        && let Ok(ids) = store.catalog_ids_for_public(region, &links)
    {
        for (row, id) in rows.into_iter().zip(ids) {
            row.canonical = id;
        }
    }
}
