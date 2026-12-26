mod cache;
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
    model::{ObjectKind, PublicLink, SearchQuery, valid_mbid},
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
    #[serde(default)]
    pub(crate) lidarr_managed: bool,
    pub(crate) canonical: Option<CatalogId>,
    pub(crate) tracklist: Vec<String>,
    pub(crate) edition: Option<String>,
    #[serde(default)]
    pub(crate) disc_track: Option<(u32, u32)>,
}

impl CatalogHit {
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
    let source = CatalogSource::from_link(link).ok_or(CatalogError::Missing)?;
    let market = region_key(region);
    let mut page = cache::detail(source, link, &market, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    enrich_artwork(&mut page, &market, stop);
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
        ObjectKind::Artist => enrich_artist(page, market, stop),
        ObjectKind::Album => enrich_album(page, market, stop),
        ObjectKind::Track => enrich_track(page, market, stop),
        _ => {}
    }
}

fn enrich_artist(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    let artist = page.item.title.clone();
    let artist_key = norm_title(&artist);
    let artist_rows = cache::search(
        CatalogSource::ITunes,
        ObjectKind::Artist,
        &artist,
        market,
        stop,
    )
    .unwrap_or_default();
    let exact_artist = artist_rows
        .iter()
        .find(|row| row.link.kind == ObjectKind::Artist && norm_title(&row.title) == artist_key)
        .cloned();
    if page.item.artwork.is_none() {
        page.item.artwork = artist_rows
            .iter()
            .find(|row| {
                row.link.kind == ObjectKind::Artist
                    && row.artwork.is_some()
                    && norm_title(&row.title) == artist_key
            })
            .and_then(|row| row.artwork.clone())
            .or_else(|| exact_artist.as_ref().and_then(|row| row.artwork.clone()));
    }
    let mut seen_albums: std::collections::BTreeSet<String> = page
        .related
        .iter()
        .filter(|row| row.link.kind == ObjectKind::Album)
        .map(|row| norm_title(&row.title))
        .filter(|key| !key.is_empty())
        .collect();
    let mut album_added = 0usize;
    if let Some(artist_hit) = exact_artist.as_ref()
        && let Ok(rows) =
            crate::music::links::itunes_catalog::artist_albums(&artist_hit.link.id, market, stop)
    {
        for mut row in rows {
            let key = norm_title(&row.title);
            if key.is_empty() {
                continue;
            }
            if let Some(existing) = page.related.iter_mut().find(|existing| {
                existing.link.kind == ObjectKind::Album
                    && (existing.link.url == row.link.url || norm_title(&existing.title) == key)
            }) {
                if existing.artwork.is_none() {
                    existing.artwork = row.artwork.clone();
                }
                if existing.release_kind.is_none() {
                    existing.release_kind = row.release_kind;
                }
                if existing.year.is_none() {
                    existing.year = row.year;
                }
                if existing.artists.is_empty() {
                    existing.artists = vec![artist.clone()];
                }
                continue;
            }
            if seen_albums.insert(key) {
                if row.artists.is_empty() {
                    row.artists = vec![artist.clone()];
                }
                page.related.push(row);
                album_added += 1;
            }
            if page.related.len() >= pages::DETAIL_LIMIT {
                break;
            }
        }
    }
    if album_added == 0
        && !page
            .related
            .iter()
            .any(|row| row.link.kind == ObjectKind::Album)
        && let Ok(rows) = cache::search(
            CatalogSource::ITunes,
            ObjectKind::Album,
            &artist,
            market,
            stop,
        )
    {
        for mut row in rows
            .into_iter()
            .filter(|row| row.link.kind == ObjectKind::Album)
        {
            let key = norm_title(&row.title);
            if !key.is_empty() && seen_albums.insert(key) {
                if row.artists.is_empty() {
                    row.artists = vec![artist.clone()];
                }
                page.related.push(row);
                album_added += 1;
            }
            if page.related.len() >= pages::DETAIL_LIMIT {
                break;
            }
        }
    }
    if album_added > 0 {
        page.partial = false;
    }
    let has_tracks = page
        .related
        .iter()
        .any(|row| row.link.kind == ObjectKind::Track);
    if !has_tracks
        && let Ok(rows) = cache::search(
            CatalogSource::ITunes,
            ObjectKind::Track,
            &artist,
            market,
            stop,
        )
    {
        let mut seen = std::collections::BTreeSet::new();
        let mut added = 0usize;
        for mut row in rows
            .into_iter()
            .filter(|row| row.link.kind == ObjectKind::Track)
        {
            if !row.artists.is_empty()
                && !row
                    .artists
                    .iter()
                    .any(|value| norm_title(value) == artist_key)
            {
                continue;
            }
            let key = row.link.id.clone();
            if row.title.trim().is_empty() || !seen.insert(key) {
                continue;
            }
            if row.artwork.is_none() {
                row.artwork = page.item.artwork.clone();
            }
            page.related.push(row);
            added += 1;
            if added >= 10 || page.related.len() >= pages::DETAIL_LIMIT {
                break;
            }
        }
        if added > 0 {
            page.partial = false;
        }
    }
    let has_artists = page
        .related
        .iter()
        .any(|row| row.link.kind == ObjectKind::Artist);
    if !has_artists {
        let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        seen.insert(artist_key.clone());
        let mut added = 0usize;
        let direct_mbid = valid_mbid(&page.item.link.id).then(|| page.item.link.id.clone());
        if let Some(id) = direct_mbid {
            for similar in crate::music::links::listenbrainz_similar::similar_artists(&id, 8, stop)
            {
                let key = norm_title(&similar.name);
                if key.is_empty() || !seen.insert(key) {
                    continue;
                }
                let link = PublicLink {
                    platform: "musicbrainz".to_owned(),
                    kind: ObjectKind::Artist,
                    url: format!("https://musicbrainz.org/artist/{}", similar.mbid),
                    id: similar.mbid.clone(),
                };
                let mut hit = CatalogHit::new(link, similar.name.clone());
                if let Ok(rows) = cache::search(
                    CatalogSource::ITunes,
                    ObjectKind::Artist,
                    &similar.name,
                    market,
                    stop,
                ) {
                    hit.artwork = rows
                        .iter()
                        .filter(|row| row.link.kind == ObjectKind::Artist)
                        .find(|row| {
                            row.artwork.is_some()
                                && norm_title(&row.title) == norm_title(&similar.name)
                        })
                        .or_else(|| {
                            rows.iter().find(|row| {
                                row.link.kind == ObjectKind::Artist && row.artwork.is_some()
                            })
                        })
                        .and_then(|row| row.artwork.clone());
                }
                page.related.push(hit);
                added += 1;
                if added >= 8 || page.related.len() >= pages::DETAIL_LIMIT {
                    break;
                }
            }
        }
        if added < 8 {
            let deezer_id = if page.item.link.platform == "deezer" {
                page.item
                    .link
                    .id
                    .parse::<u64>()
                    .ok()
                    .filter(|id| *id != 0)
                    .map(|id| id.to_string())
            } else {
                crate::music::links::deezer_catalog::search(
                    ObjectKind::Artist,
                    &artist,
                    market,
                    stop,
                )
                .ok()
                .and_then(|rows| {
                    rows.into_iter()
                        .find(|row| {
                            row.link.kind == ObjectKind::Artist
                                && norm_title(&row.title) == artist_key
                        })
                        .map(|row| row.link.id)
                })
            };
            if let Some(id) = deezer_id
                && let Ok(rows) = crate::music::links::deezer_catalog::related_artists(&id, stop)
            {
                for row in rows {
                    let key = norm_title(&row.title);
                    if key.is_empty() || !seen.insert(key) {
                        continue;
                    }
                    page.related.push(row);
                    added += 1;
                    if added >= 8 || page.related.len() >= pages::DETAIL_LIMIT {
                        break;
                    }
                }
            }
        }
        if added == 0 {
            let mbid = if page.item.link.platform == "musicbrainz" {
                valid_mbid(&page.item.link.id).then(|| page.item.link.id.clone())
            } else {
                cache::search(
                    CatalogSource::MusicBrainz,
                    ObjectKind::Artist,
                    &artist,
                    market,
                    stop,
                )
                .ok()
                .and_then(|rows| {
                    rows.into_iter()
                        .find(|row| {
                            row.link.kind == ObjectKind::Artist
                                && norm_title(&row.title) == artist_key
                        })
                        .map(|row| row.link.id)
                })
            };
            if let Some(id) = mbid {
                for similar in
                    crate::music::links::listenbrainz_similar::similar_artists(&id, 8, stop)
                {
                    let key = norm_title(&similar.name);
                    if key.is_empty() || !seen.insert(key) {
                        continue;
                    }
                    let link = PublicLink {
                        platform: "musicbrainz".to_owned(),
                        kind: ObjectKind::Artist,
                        url: format!("https://musicbrainz.org/artist/{}", similar.mbid),
                        id: similar.mbid.clone(),
                    };
                    let mut hit = CatalogHit::new(link, similar.name.clone());
                    if let Ok(rows) = cache::search(
                        CatalogSource::ITunes,
                        ObjectKind::Artist,
                        &similar.name,
                        market,
                        stop,
                    ) {
                        hit.artwork = rows
                            .iter()
                            .filter(|row| row.link.kind == ObjectKind::Artist)
                            .find(|row| {
                                row.artwork.is_some()
                                    && norm_title(&row.title) == norm_title(&similar.name)
                            })
                            .or_else(|| {
                                rows.iter().find(|row| {
                                    row.link.kind == ObjectKind::Artist && row.artwork.is_some()
                                })
                            })
                            .and_then(|row| row.artwork.clone());
                    }
                    page.related.push(hit);
                    added += 1;
                    if added >= 8 || page.related.len() >= pages::DETAIL_LIMIT {
                        break;
                    }
                }
            }
        }
        if added == 0 {
            let similar: Vec<CatalogHit> = artist_rows
                .clone()
                .into_iter()
                .filter(|row| row.link.kind == ObjectKind::Artist)
                .filter(|row| row.artwork.is_some())
                .filter(|row| {
                    let key = norm_title(&row.title);
                    !key.is_empty() && key != artist_key && seen.insert(key)
                })
                .take(8)
                .collect();
            if !similar.is_empty() {
                page.related.extend(similar);
                added = 1;
            }
        }
        if added > 0 {
            page.partial = false;
        }
    }
    let missing_album_art = page
        .related
        .iter()
        .any(|row| row.link.kind == ObjectKind::Album && row.artwork.is_none());
    if missing_album_art
        && let Ok(rows) = cache::search(
            CatalogSource::ITunes,
            ObjectKind::Album,
            &artist,
            market,
            stop,
        )
    {
        let covers: std::collections::BTreeMap<String, Option<String>> = rows
            .iter()
            .filter(|row| row.link.kind == ObjectKind::Album && row.artwork.is_some())
            .map(|row| (norm_title(&row.title), row.artwork.clone()))
            .collect();
        for related in page.related.iter_mut() {
            if related.link.kind != ObjectKind::Album || related.artwork.is_some() {
                continue;
            }
            let key = norm_title(&related.title);
            if let Some(artwork) = covers.get(&key).cloned() {
                related.artwork = artwork;
            } else if let Some((_, artwork)) = covers.iter().find(|(title, _)| {
                !title.is_empty()
                    && related.title.len() >= 4
                    && (title.contains(&key) || key.contains(title.as_str()))
            }) {
                related.artwork = artwork.clone();
            }
        }
    }
}

fn enrich_album(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    let artist = page.item.artists.first().cloned().unwrap_or_default();
    if page
        .related
        .iter()
        .all(|row| row.link.kind != ObjectKind::Track)
    {
        let query = format!("{artist} {}", page.item.title);
        if let Ok(rows) = cache::search(
            CatalogSource::ITunes,
            ObjectKind::Track,
            query.trim(),
            market,
            stop,
        ) {
            let mut seen = std::collections::BTreeSet::new();
            for mut row in rows
                .into_iter()
                .filter(|row| row.link.kind == ObjectKind::Track)
            {
                if row
                    .album
                    .as_deref()
                    .is_some_and(|album| norm_title(album) != norm_title(&page.item.title))
                {
                    continue;
                }
                if seen.insert(row.title.to_lowercase()) {
                    let position = seen.len() as u32;
                    row.disc_track = row.disc_track.or(Some((1, position)));
                    row.artists = if row.artists.is_empty() && !artist.is_empty() {
                        vec![artist.clone()]
                    } else {
                        row.artists
                    };
                    page.related.push(row);
                }
                if page.related.len() >= pages::DETAIL_LIMIT {
                    break;
                }
            }
            if page
                .related
                .iter()
                .any(|row| row.link.kind == ObjectKind::Track)
            {
                page.partial = false;
            }
        }
    }
    if page.item.artwork.is_none() {
        let query = format!("{artist} {}", page.item.title);
        if let Ok(rows) = cache::search(
            CatalogSource::ITunes,
            ObjectKind::Album,
            query.trim(),
            market,
            stop,
        ) && let Some(found) = rows
            .iter()
            .find(|row| {
                row.artwork.is_some() && norm_title(&row.title) == norm_title(&page.item.title)
            })
            .or_else(|| rows.iter().find(|row| row.artwork.is_some()))
        {
            page.item.artwork = found.artwork.clone();
        }
    }
    if let Some(artwork) = page.item.artwork.clone() {
        for related in page.related.iter_mut() {
            if related.link.kind == ObjectKind::Track && related.artwork.is_none() {
                related.artwork = Some(artwork.clone());
            }
        }
    }
}

fn enrich_track(page: &mut CatalogDetail, market: &str, stop: &AtomicBool) {
    if page.item.artwork.is_some() {
        return;
    }
    let artist = page.item.artists.first().cloned().unwrap_or_default();
    let album = page.item.album.clone().unwrap_or_default();
    let query = format!("{artist} {album}");
    if let Ok(rows) = cache::search(
        CatalogSource::ITunes,
        ObjectKind::Track,
        query.trim(),
        market,
        stop,
    ) && let Some(found) = rows.iter().find(|row| {
        row.link.kind == ObjectKind::Track
            && row.artwork.is_some()
            && norm_title(&row.title) == norm_title(&page.item.title)
    }) {
        page.item.artwork = found.artwork.clone();
    }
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
