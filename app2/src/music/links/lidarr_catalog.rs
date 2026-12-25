use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use chrono::{Datelike, NaiveDate};

use crate::{
    model::{ObjectKind, SearchQuery, musicbrainz_query, normalized_search},
    music::{
        identity::IdentityScheme,
        independent::{CatalogError, CatalogHit, CatalogResult},
    },
    providers::{
        ErrorKind, ProviderError,
        lidarr::{Album, Artist, Client},
    },
};

const MAX_HITS: usize = 50;

pub(in crate::music) fn configured_epoch(kind: ObjectKind) -> Option<i64> {
    if !matches!(kind, ObjectKind::Artist | ObjectKind::Album) {
        return None;
    }
    crate::storage::Store::open_default()
        .ok()?
        .lidarr_config()
        .ok()?
        .map(|config| config.epoch)
}

pub(in crate::music) fn configured_search(
    kind: ObjectKind,
    query: &str,
    epoch: Option<i64>,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let store = crate::storage::Store::open_default().map_err(|_| CatalogError::Unavailable)?;
    let session = store
        .lidarr_session()
        .map_err(|_| CatalogError::Unavailable)?
        .filter(|s| Some(s.epoch) == epoch)
        .ok_or(CatalogError::Cancelled)?;
    let client = Client::new(&session.server, &session.api_key).map_err(catalog_error)?;
    let hits = search(&client, kind, query, stop);
    if stop.load(Ordering::Acquire)
        || !store
            .lidarr_epoch_current(session.epoch)
            .map_err(|_| CatalogError::Unavailable)?
    {
        return Err(CatalogError::Cancelled);
    }
    hits
}

pub(crate) fn search(
    client: &Client,
    kind: ObjectKind,
    query: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(18);
    let lookup_deadline = started + Duration::from_secs(12);
    match kind {
        ObjectKind::Artist => lookup_or_managed(
            || client.before(lookup_deadline).lookup_artists(query, stop),
            || client.before(deadline).artists(stop),
            artist_hit,
            query,
            stop,
        ),
        ObjectKind::Album => lookup_or_managed(
            || client.before(lookup_deadline).lookup_albums(query, stop),
            || client.before(deadline).managed_albums(stop),
            album_hit,
            query,
            stop,
        ),
        _ => Ok(Vec::new()),
    }
}

fn lookup_or_managed<T>(
    lookup: impl FnOnce() -> Result<Vec<T>, ProviderError>,
    managed: impl FnOnce() -> Result<Vec<T>, ProviderError>,
    map: fn(T) -> Option<CatalogHit>,
    query: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    match lookup() {
        Ok(rows) => Ok(collect(rows, map)),
        Err(error) if matches!(error.kind, ErrorKind::Network | ErrorKind::Unavailable) => {
            if stop.load(Ordering::Acquire) {
                return Err(CatalogError::Cancelled);
            }
            let failure = catalog_error(error);
            let terms = SearchQuery::parse(query).ok_or_else(|| failure.clone())?;
            let rows = managed().map_err(catalog_error)?;
            let hits = collect_managed(rows, map, &terms, stop)?;
            if hits.is_empty() {
                Err(failure)
            } else {
                Ok(hits)
            }
        }
        Err(error) => Err(catalog_error(error)),
    }
}

fn collect_managed<T>(
    rows: Vec<T>,
    map: fn(T) -> Option<CatalogHit>,
    terms: &SearchQuery,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let mut exact: Vec<CatalogHit> = Vec::new();
    let mut relevant: Vec<CatalogHit> = Vec::new();
    for row in rows {
        if stop.load(Ordering::Acquire) {
            return Err(CatalogError::Cancelled);
        }
        let Some(mut item) = map(row) else {
            continue;
        };
        let bucket =
            if SearchQuery::parse(&item.title).is_some_and(|title| title.key() == terms.key()) {
                &mut exact
            } else if terms.matches_index(&normalized_search(&format!(
                "{} {}",
                item.title,
                item.artists.join(" ")
            ))) {
                &mut relevant
            } else {
                continue;
            };
        if bucket.len() < MAX_HITS && !bucket.iter().any(|hit| hit.link.same_address(&item.link)) {
            item.lidarr_managed = true;
            bucket.push(item);
        }
        if exact.len() == MAX_HITS {
            break;
        }
    }
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    exact.extend(relevant);
    Ok(collect(exact, Some))
}

fn catalog_error(error: ProviderError) -> CatalogError {
    match error.kind {
        ErrorKind::Cancelled => CatalogError::Cancelled,
        ErrorKind::Rejected | ErrorKind::Expired | ErrorKind::Revoked => {
            CatalogError::CredentialRequired
        }
        ErrorKind::RateLimited { retry_at } => {
            CatalogError::Temporary(retry_at.saturating_duration_since(std::time::Instant::now()))
        }
        _ => CatalogError::Unavailable,
    }
}

fn collect<T>(rows: Vec<T>, map: impl FnMut(T) -> Option<CatalogHit>) -> Vec<CatalogHit> {
    let mut seen = HashSet::new();
    rows.into_iter()
        .filter_map(map)
        .filter(|hit| seen.insert(hit.link.url.clone()))
        .take(MAX_HITS)
        .collect()
}

fn label(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn typed_hit(
    kind: ObjectKind,
    namespace: &str,
    id: &str,
    title: &str,
    scheme: IdentityScheme,
) -> Option<CatalogHit> {
    let link = musicbrainz_query(kind, &format!("mbid:{namespace}:{id}"))?.ok()?;
    let mbid = link.id.clone();
    let mut item = CatalogHit::new(link, label(title)?);
    item.identities.push((scheme, mbid));
    item.via_lidarr = true;
    Some(item)
}

fn artist_hit(artist: Artist) -> Option<CatalogHit> {
    typed_hit(
        ObjectKind::Artist,
        "artist",
        artist.foreign_artist_id.as_deref()?,
        &artist.artist_name,
        IdentityScheme::ArtistMbid,
    )
}

fn album_hit(album: Album) -> Option<CatalogHit> {
    let mut item = typed_hit(
        ObjectKind::Album,
        "release-group",
        album.foreign_album_id.as_deref()?,
        &album.title,
        IdentityScheme::ReleaseGroupMbid,
    )?;
    if let Some(artist) = album.artist
        && (album.artist_id == 0 || artist.id == 0 || artist.id == album.artist_id)
        && let Some(name) = label(&artist.artist_name)
    {
        item.artists.push(name);
    }
    item.year = album
        .release_date
        .as_deref()
        .and_then(|date| date.split('T').next())
        .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        .and_then(|date| u32::try_from(date.year()).ok())
        .filter(|year| (1000..=9999).contains(year));
    Some(item)
}

#[cfg(test)]
mod tests;
