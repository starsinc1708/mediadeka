use super::{CatalogDetail, CatalogError, CatalogHit, CatalogResult, CatalogSource, rank};
use crate::{
    model::{ObjectKind, PublicLink},
    music::shared_reads::{SharedReads, check_cancelled},
};
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Eq, PartialEq)]
enum Operation {
    Search(ObjectKind, String),
    Detail(PublicLink),
    Similar(PublicLink),
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    source: CatalogSource,
    market: String,
    op: Operation,
    generation: u64,
    services: u64,
}
#[derive(Clone, Debug, serde::Serialize)]
enum Payload {
    Search(Vec<CatalogHit>),
    Detail(Box<CatalogDetail>),
}
struct Entry {
    key: Key,
    data: Payload,
    expires: Instant,
    bytes: usize,
}

static EPOCH: AtomicU64 = AtomicU64::new(0);
static CACHE: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static FLIGHTS: SharedReads<Key, CatalogResult<Payload>> = SharedReads::new();
const BUDGET: usize = 2 * 1024 * 1024;

pub(super) fn clear() {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    EPOCH.fetch_add(1, Ordering::Relaxed);
    cache.clear();
}

pub(super) fn forget_native_page(link: &PublicLink) {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|entry| {
            !(entry.key.source == CatalogSource::MusicBrainz
                && matches!(&entry.key.op, Operation::Detail(old) if old==link))
        });
}

pub(super) fn project_relations(rows: &mut [(usize, CatalogHit)], market: &str) {
    let now = Instant::now();
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let pages = cache
        .iter()
        .filter(|e| {
            e.key.services == crate::runtime::services::epoch()
                && e.key.market == market
                && e.key.source == CatalogSource::MusicBrainz
                && e.expires > now
        })
        .filter_map(|e| match &e.data {
            Payload::Detail(page) => Some(&page.item),
            _ => None,
        });
    let mut relations = std::collections::BTreeMap::new();
    for page in pages {
        for target in &page.sources {
            if (CatalogSource::from_link(target) == Some(CatalogSource::Discogs)
                || page.link.kind == ObjectKind::Artist
                    && matches!(
                        CatalogSource::from_link(target),
                        Some(CatalogSource::ITunes | CatalogSource::Deezer)
                    ))
                && target.kind == page.link.kind
                && rank::grouped(target) == rank::grouped(&page.link)
            {
                let owner = relations
                    .entry((target.platform.as_str(), target.id.as_str()))
                    .or_insert(Some((&page.link, target)));
                if owner.is_some_and(|(link, _)| *link != page.link) {
                    *owner = None;
                }
            }
        }
    }
    for (owner, target) in relations.into_values().flatten() {
        if let Some((_, row)) = rows.iter_mut().find(|(_, row)| row.link == *owner)
            && !row.sources.iter().any(|link| link.same_address(target))
        {
            row.sources.push(target.clone());
        }
    }
}

fn cached(key: &Key) -> Option<Payload> {
    let now = Instant::now();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|entry| entry.expires > now);
    let at = cache.iter().position(|entry| &entry.key == key)?;
    let entry = cache.remove(at)?;
    let data = entry.data.clone();
    cache.push_back(entry);
    Some(data)
}

fn perform(
    source: CatalogSource,
    region: &str,
    op: Operation,
    stop: &AtomicBool,
    fetch: impl FnOnce() -> CatalogResult<Payload>,
) -> CatalogResult<Payload> {
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    source.allowed()?;
    let key = Key {
        source,
        market: region.to_owned(),
        op,
        generation: EPOCH.load(Ordering::Relaxed),
        services: crate::runtime::services::epoch(),
    };
    let retain = matches!(source, CatalogSource::MusicBrainz | CatalogSource::ITunes);
    if retain && let Some(data) = cached(&key) {
        return Ok(data);
    }
    let result = FLIGHTS
        .read(&key, stop, || {
            if retain && let Some(data) = cached(&key) {
                return Ok(Ok(data));
            }
            let result = fetch();
            check_cancelled(stop)?;
            if let Ok(data) = &result
                && retain
                && !matches!(data,Payload::Detail(page) if page.related.len()>super::pages::DETAIL_LIMIT || page.item.tracklist.len()>super::pages::DETAIL_LIMIT)
                && let Ok(encoded) = serde_json::to_vec(data)
                && encoded.len() <= 256 * 1024
            {
                let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
                if key.generation == EPOCH.load(Ordering::Relaxed) {
                    let ttl = if matches!(data,Payload::Search(hits) if hits.is_empty()
                        || key.source == CatalogSource::MusicBrainz
                        && matches!(key.op,Operation::Search(ObjectKind::Artist,_))
                        && hits.iter().all(|hit| hit.sources.is_empty()))
                        || matches!(data,Payload::Detail(detail) if detail.partial)
                    {
                        45
                    } else {
                        600
                    };
                    cache.retain(|v| v.key != key && v.expires > Instant::now());
                    cache.push_back(Entry {
                        key: key.clone(),
                        data: data.clone(),
                        bytes: encoded.len(),
                        expires: Instant::now() + Duration::from_secs(ttl),
                    });
                    let mut bytes = cache.iter().map(|e| e.bytes).sum::<usize>();
                    while cache.len() > 64 || bytes > BUDGET {
                        if let Some(e) = cache.pop_front() {
                            bytes -= e.bytes;
                        } else {
                            break;
                        }
                    }
                }
            }
            Ok(result)
        })
        .map_err(|_| {
            if stop.load(Ordering::Relaxed) {
                CatalogError::Cancelled
            } else {
                CatalogError::Unavailable
            }
        })?;
    if key.services != crate::runtime::services::epoch()
        || key.generation != EPOCH.load(Ordering::Acquire)
        || stop.load(Ordering::Acquire)
    {
        Err(CatalogError::Cancelled)
    } else {
        result
    }
}

pub(super) fn search(
    source: CatalogSource,
    kind: ObjectKind,
    query: &str,
    market: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    match perform(
        source,
        market,
        Operation::Search(kind, query.to_owned()),
        stop,
        || {
            let hits = source
                .search(kind, query, market, stop)?
                .into_iter()
                .take(50)
                .filter(|x| x.link.kind == kind)
                .filter_map(|x| rank::clean(x, source))
                .collect();
            Ok(Payload::Search(hits))
        },
    )? {
        Payload::Search(hits) => Ok(hits),
        _ => Err(CatalogError::Unavailable),
    }
}

pub(super) fn similar(
    link: &PublicLink,
    market: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    match perform(
        CatalogSource::MusicBrainz,
        market,
        Operation::Similar(link.clone()),
        stop,
        || crate::music::links::listenbrainz_similar::similar(link, stop).map(Payload::Search),
    )? {
        Payload::Search(hits) => Ok(hits),
        _ => Err(CatalogError::Unavailable),
    }
}

pub(super) fn forget_similar(link: &PublicLink) {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|entry| !matches!(&entry.key.op,Operation::Similar(seed) if seed==link));
}

#[cfg(all(test, windows, feature = "capture"))]
pub(crate) fn seed_q1_detail(detail: CatalogDetail) {
    let market = super::region_key(&crate::model::region());
    let stop = AtomicBool::new(false);
    let link = detail.item.link.clone();
    let query = format!(
        "{} {}",
        detail.item.artists.first().map_or("", String::as_str),
        detail.item.title
    );
    for (source, op, data) in [
        (
            CatalogSource::MusicBrainz,
            Operation::Detail(link.clone()),
            Payload::Detail(Box::new(detail)),
        ),
        (
            CatalogSource::MusicBrainz,
            Operation::Similar(link),
            Payload::Search(Vec::new()),
        ),
        (
            CatalogSource::ITunes,
            Operation::Search(ObjectKind::Track, query),
            Payload::Search(Vec::new()),
        ),
    ] {
        perform(source, &market, op, &stop, || Ok(data)).unwrap();
    }
}

pub(super) fn detail(
    source: CatalogSource,
    link: &PublicLink,
    market: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    match perform(
        source,
        market,
        Operation::Detail(link.clone()),
        stop,
        || {
            let (detail, limit) = if source == CatalogSource::MusicBrainz
                && matches!(link.kind, ObjectKind::Artist | ObjectKind::Album)
                && let Ok(store) = super::Store::open_default()
            {
                (
                    super::native::detail(&store, link, stop)?,
                    crate::storage::native_catalog::MAX_ITEMS + 64,
                )
            } else {
                (
                    source.detail(link, market, stop)?,
                    super::pages::DETAIL_LIMIT,
                )
            };
            clean_detail(detail, source, link, limit).map(|page| Payload::Detail(Box::new(page)))
        },
    )? {
        Payload::Detail(detail) => Ok(*detail),
        _ => Err(CatalogError::Unavailable),
    }
}

fn clean_detail(
    detail: CatalogDetail,
    source: CatalogSource,
    link: &PublicLink,
    limit: usize,
) -> CatalogResult<CatalogDetail> {
    if !detail.item.link.same_address(link)
        || (source == CatalogSource::MusicBrainz && detail.item.link.url != link.url)
    {
        return Err(CatalogError::Missing);
    }
    let raw_titles = detail.item.tracklist.len();
    let raw_related = detail.related.len();
    let item = rank::clean_with_tracklist_limit(detail.item, source, limit)
        .ok_or(CatalogError::Missing)?;
    let related: Vec<_> = detail
        .related
        .into_iter()
        .take(limit)
        .filter_map(|x| rank::clean(x, source))
        .collect();
    let partial =
        detail.partial || related.len() < raw_related || item.tracklist.len() < raw_titles;
    Ok(CatalogDetail {
        item,
        related,
        partial,
    })
}

#[cfg(test)]
#[path = "tests/cache.rs"]
mod tests;
