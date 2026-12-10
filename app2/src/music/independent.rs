mod cache;
mod rank;
mod source;
#[cfg(test)]
mod tests;

use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};

use super::{CatalogId, identity::IdentityScheme};
use crate::{
    model::{ObjectKind, PublicLink, SearchQuery},
    storage::Store,
};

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
    pub(crate) artwork: Option<String>,
    pub(crate) identities: Vec<(IdentityScheme, String)>,
    pub(crate) sources: Vec<PublicLink>,
    pub(crate) canonical: Option<CatalogId>,
    pub(crate) tracklist: Vec<String>,
    pub(crate) edition: Option<String>,
}

impl CatalogHit {
    pub(crate) fn new(link: PublicLink, title: String) -> Self {
        Self {
            link,
            title,
            artists: Vec::new(),
            album: None,
            year: None,
            artwork: None,
            identities: Vec::new(),
            sources: Vec::new(),
            canonical: None,
            tracklist: Vec::new(),
            edition: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CatalogDetail {
    pub(crate) item: CatalogHit,
    pub(crate) related: Vec<CatalogHit>,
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

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    region: &str,
    stop: &AtomicBool,
) -> CatalogSearch {
    let query = query.trim();
    if !matches!(
        kind,
        ObjectKind::Artist | ObjectKind::Album | ObjectKind::Track
    ) || stop.load(Ordering::Relaxed)
        || !public_query(query)
    {
        return CatalogSearch::default();
    }
    let Some(terms) = SearchQuery::parse(query) else {
        return CatalogSearch::default();
    };
    let Some(_slot) = SearchSlot::acquire() else {
        return CatalogSearch {
            hits: Vec::new(),
            failures: CatalogSource::ALL
                .into_iter()
                .map(|source| (source, CatalogError::Temporary(Duration::from_secs(1))))
                .collect(),
        };
    };
    let market = region_key(region);
    let mut result = CatalogSearch::default();
    let mut rows = std::thread::scope(|scope| {
        let market = &market;
        let tasks: Vec<_> = CatalogSource::ALL
            .into_iter()
            .map(|source| {
                (
                    source,
                    scope.spawn(move || cache::search(source, kind, query, market, stop)),
                )
            })
            .collect();
        let mut rows = Vec::new();
        for (source, handle) in tasks {
            match handle.join().unwrap_or(Err(CatalogError::Unavailable)) {
                Ok(found) => rows.extend(found.into_iter().enumerate()),
                Err(CatalogError::Cancelled) => (),
                Err(error) => result.failures.push((source, error)),
            }
        }
        rows
    });
    if stop.load(Ordering::Relaxed) {
        return CatalogSearch::default();
    }
    cache::project_relations(&mut rows, &market);
    attach_canonical(rows.iter_mut().map(|(_, hit)| hit), &market);
    result.hits = rank::aggregate(rows, &terms);
    result
}

pub(crate) fn detail(
    link: &PublicLink,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    let source = CatalogSource::from_link(link).ok_or(CatalogError::Missing)?;
    let market = region_key(region);
    let mut page = cache::detail(source, link, &market, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    attach_canonical(
        std::iter::once(&mut page.item).chain(page.related.iter_mut()),
        &market,
    );
    Ok(page)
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
