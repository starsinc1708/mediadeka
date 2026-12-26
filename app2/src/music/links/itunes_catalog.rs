use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::Value;
use ureq::Agent;
use url::Url;

use super::{
    http::{self, LookupError},
    metadata::{self, text, year},
};
use crate::{
    model::{ObjectKind, PublicLink, ReleaseKind, public_link},
    music::{
        barcode,
        identity::IdentityScheme,
        independent::{CatalogDetail, CatalogError, CatalogHit, CatalogResult},
        isrc,
    },
};

const WINDOW: Duration = Duration::from_secs(60);
const REQUESTS: usize = 20;
const PAGE: usize = 25;

fn storefront(region: &str) -> String {
    if metadata::valid_region(region) {
        region.to_ascii_lowercase()
    } else {
        "us".into()
    }
}

fn lookup_error(error: LookupError) -> CatalogError {
    match error {
        LookupError::Cancelled => CatalogError::Cancelled,
        LookupError::Missing => CatalogError::Missing,
        LookupError::Unsupported => CatalogError::Unavailable,
        LookupError::Temporary(delay) => CatalogError::Temporary(delay),
    }
}

pub(super) fn request(agent: &Agent, url: &Url, stop: &AtomicBool) -> http::Result<Value> {
    static REQUEST_TIMES: OnceLock<Mutex<VecDeque<Instant>>> = OnceLock::new();
    if stop.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    {
        let mut times = REQUEST_TIMES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        times.retain(|t| now.duration_since(*t) < WINDOW);
        if times.len() >= REQUESTS
            && let Some(first) = times.front()
        {
            return Err(LookupError::Temporary(
                WINDOW.saturating_sub(now.duration_since(*first)),
            ));
        }
        times.push_back(now);
    }
    http::json(agent, url.as_str(), stop)
}

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 {
        return Ok(Vec::new());
    }
    let entity = match kind {
        ObjectKind::Artist => "musicArtist",
        ObjectKind::Album => "album",
        ObjectKind::Track => "song",
        _ => return Ok(Vec::new()),
    };
    let market = storefront(region);
    let limit = PAGE.to_string();
    let url = Url::parse_with_params(
        "https://itunes.apple.com/search",
        [
            ("media", "music"),
            ("entity", entity),
            ("country", market.as_str()),
            ("term", query),
            ("limit", limit.as_str()),
        ],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let json = request(&http::client(), &url, stop).map_err(lookup_error)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    parse_hits(&json, kind, &market)
}

fn link_for(kind: ObjectKind, id: &str, region: &str) -> Option<PublicLink> {
    let route = match kind {
        ObjectKind::Album => "album",
        ObjectKind::Artist => "artist",
        ObjectKind::Track => "song",
        _ => return None,
    };
    if id.parse::<u64>().ok().filter(|n| *n != 0)?.to_string() != id {
        return None;
    }
    public_link(&format!("https://music.apple.com/{region}/{route}/{id}"))
}

pub(super) fn explicit_edition(value: &Value) -> Option<&'static str> {
    match value.as_str()? {
        "explicit" => Some("Explicit"),
        "cleaned" => Some("Clean"),
        _ => None,
    }
}

fn parse_hits(data: &Value, kind: ObjectKind, market: &str) -> CatalogResult<Vec<CatalogHit>> {
    let rows = data["results"]
        .as_array()
        .ok_or(CatalogError::Unavailable)?;
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .take(PAGE)
        .filter_map(|row| {
            let (id, name) = match kind {
                ObjectKind::Artist if row["wrapperType"] == "artist" => ("artistId", "artistName"),
                ObjectKind::Album
                    if row["wrapperType"] == "collection" && row["collectionType"] == "Album" =>
                {
                    ("collectionId", "collectionName")
                }
                ObjectKind::Track if row["wrapperType"] == "track" && row["kind"] == "song" => {
                    ("trackId", "trackName")
                }
                _ => return None,
            };
            let id = row[id].as_u64()?;
            let link = link_for(kind, &id.to_string(), market)?;
            let mut hit = CatalogHit::new(link, text(&row[name])?);
            hit.artwork = metadata::artwork_url(
                text(&row["artworkUrl100"]).or_else(|| text(&row["artworkUrl60"])),
                &["mzstatic.com"],
            );
            if kind != ObjectKind::Artist {
                hit.artists = text(&row["artistName"]).into_iter().collect();
                hit.year = year(&row["releaseDate"]);
            }
            if kind == ObjectKind::Track {
                hit.album = text(&row["collectionName"]);
                hit.edition = explicit_edition(&row["trackExplicitness"]).map(str::to_owned);
                if let Some(isrc) = isrc(row["isrc"].as_str()) {
                    hit.identities.push((IdentityScheme::Isrc, isrc));
                }
            } else if kind == ObjectKind::Album {
                hit.edition = explicit_edition(&row["collectionExplicitness"]).map(str::to_owned);
                hit.release_kind = release_kind_from_row(row);
                if barcode(row["upc"].as_str()).is_some()
                    && let Some(upc) = text(&row["upc"])
                {
                    hit.identities.push((IdentityScheme::Upc, upc));
                }
            }
            seen.insert(id).then_some(hit)
        })
        .collect())
}

fn parent_hit(item: &CatalogHit, link: PublicLink, title: String) -> CatalogHit {
    let mut parent = CatalogHit::new(link, title);
    if item.link.kind == ObjectKind::Track && parent.link.kind == ObjectKind::Album {
        parent.artwork = item.artwork.clone();
    }
    parent
}

pub(crate) fn detail(
    link: &PublicLink,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    let market = storefront(region);
    if link.platform != "apple-music"
        || !public_link(&link.url).is_some_and(|parsed| parsed.same_address(link))
    {
        return Err(CatalogError::Missing);
    }
    let link = link_for(link.kind, &link.id, &market).ok_or(CatalogError::Missing)?;
    let lookup =
        metadata::apple_catalog_detail(&http::client(), &link, stop).map_err(lookup_error)?;
    let meta = lookup.meta;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let kind = link.kind;
    let mut item = CatalogHit::new(link, meta.title);
    item.artists = meta.artists;
    item.album = meta.album;
    item.year = meta.year;
    item.edition = meta.version;
    item.artwork = metadata::artwork_url(meta.artwork.clone(), &["mzstatic.com"]);
    if kind == ObjectKind::Album
        && barcode(meta.barcode.as_deref()).is_some()
        && let Some(upc) = meta.barcode
    {
        item.identities.push((IdentityScheme::Upc, upc));
    }
    if kind == ObjectKind::Track
        && let Some(isrc) = isrc(meta.isrc.as_deref())
    {
        item.identities.push((IdentityScheme::Isrc, isrc));
    }
    let mut related: Vec<_> = match kind {
        ObjectKind::Artist => meta
            .releases
            .into_iter()
            .filter_map(|row| {
                let mut hit = CatalogHit::new(public_link(row.url.as_deref()?)?, row.title);
                hit.artwork = metadata::artwork_url(row.artwork, &["mzstatic.com"]);
                Some(hit)
            })
            .collect(),
        ObjectKind::Album => meta
            .tracks
            .into_iter()
            .zip(lookup.positions)
            .filter_map(|(row, pos)| {
                let mut hit =
                    CatalogHit::new(link_for(ObjectKind::Track, &row.id, &market)?, row.title);
                if !row.artist.is_empty() {
                    hit.artists = vec![row.artist];
                }
                hit.disc_track = Some(pos);
                hit.album = Some(item.title.clone());
                hit.year = item.year;
                hit.artwork = item.artwork.clone();
                Some(hit)
            })
            .collect(),
        _ => Vec::new(),
    };
    related.extend(
        lookup
            .parents
            .into_iter()
            .map(|(link, title)| parent_hit(&item, link, title)),
    );
    Ok(CatalogDetail {
        item,
        related,
        partial: lookup.partial,
    })
}

fn release_kind_from_row(row: &Value) -> Option<ReleaseKind> {
    Some(match row["trackCount"].as_u64() {
        Some(1) => ReleaseKind::Single,
        Some(2..=6) => ReleaseKind::Ep,
        _ => ReleaseKind::Album,
    })
}

pub(crate) fn artist_tracks(
    id: &str,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let artist = id
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or(CatalogError::Missing)?;
    let market = storefront(region);
    let url = Url::parse_with_params(
        "https://itunes.apple.com/lookup",
        [
            ("id", id),
            ("entity", "song"),
            ("country", market.as_str()),
            ("limit", "10"),
        ],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let mut data = request(&http::client(), &url, stop).map_err(lookup_error)?;
    if let Some(rows) = data["results"].as_array_mut() {
        rows.retain(|row| row["artistId"].as_u64() == Some(artist));
    }
    parse_hits(&data, ObjectKind::Track, &market)
}

pub(crate) fn artist_albums(
    artist_id: &str,
    region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let id = artist_id
        .parse::<u64>()
        .ok()
        .filter(|value| *value != 0)
        .map(|value| value.to_string())
        .ok_or(CatalogError::Missing)?;
    let market = storefront(region);
    let url = Url::parse_with_params(
        "https://itunes.apple.com/lookup",
        [
            ("id", id.as_str()),
            ("entity", "album"),
            ("country", market.as_str()),
            ("limit", "200"),
        ],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let json = request(&http::client(), &url, stop).map_err(lookup_error)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let rows = json["results"]
        .as_array()
        .ok_or(CatalogError::Unavailable)?;
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .filter(|row| {
            row["wrapperType"] == "collection"
                && row["collectionType"] == "Album"
                && row["artistId"].as_u64().map(|value| value.to_string()) == Some(id.clone())
        })
        .filter_map(|row| {
            let collection = row["collectionId"].as_u64()?;
            let link = link_for(ObjectKind::Album, &collection.to_string(), &market)?;
            let mut hit = CatalogHit::new(link, text(&row["collectionName"])?);
            hit.artists = text(&row["artistName"]).into_iter().collect();
            hit.year = year(&row["releaseDate"]);
            hit.edition = explicit_edition(&row["collectionExplicitness"]).map(str::to_owned);
            hit.release_kind = release_kind_from_row(row);
            hit.artwork = metadata::artwork_url(
                text(&row["artworkUrl100"]).or_else(|| text(&row["artworkUrl60"])),
                &["mzstatic.com"],
            );
            seen.insert(collection).then_some(hit)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_collection_parent_inherits_the_song_cover() {
        let mut track = CatalogHit::new(
            link_for(ObjectKind::Track, "1438793640", "ru").unwrap(),
            "Broken Smile (My All)".into(),
        );
        track.artwork =
            Some("https://is1-ssl.mzstatic.com/image/thumb/Music128/cover/100x100bb.jpg".into());
        let album = parent_hit(
            &track,
            link_for(ObjectKind::Album, "1438793639", "ru").unwrap(),
            "Come Over When You're Sober, Pt. 2".into(),
        );
        let artist = parent_hit(
            &track,
            link_for(ObjectKind::Artist, "1077454941", "ru").unwrap(),
            "Lil Peep".into(),
        );
        assert_eq!(album.artwork, track.artwork);
        assert!(artist.artwork.is_none());
    }

    #[test]
    fn search_keeps_only_typed_storefront_rows_without_promotional_assets() {
        let response = json!({"results": [
            {"wrapperType":"track", "kind":"song", "trackId":203, "trackName":"Recording",
             "collectionName":"Original release", "artistName":"Группа", "releaseDate":"2016-01-02",
             "trackExplicitness":"explicit", "previewUrl":"https://example.invalid/audio",
             "artworkUrl100":"https://example.invalid/image", "isrc":"FR-ABC-16-01234"},
            {"wrapperType":"track", "kind":"song", "trackId":203, "trackName":"Duplicate"},
            {"wrapperType":"track", "kind":"music-video", "trackId":234, "trackName":"Video"},
            {"wrapperType":"artist", "artistId":7, "artistName":"Группа"},
            {"wrapperType":"collection", "collectionType":"Album", "collectionId":9, "collectionName":"Original release", "collectionExplicitness":"cleaned", "upc":"0123456789012"}
        ]});
        let rows = parse_hits(&response, ObjectKind::Track, "fr").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].link.url, "https://music.apple.com/fr/song/203");
        assert_eq!(rows[0].year, Some(2016));
        assert_eq!(rows[0].edition.as_deref(), Some("Explicit"));
        assert_eq!(explicit_edition(&json!("notExplicit")), None);
        assert_eq!(rows[0].artists, ["Группа"]);
        assert!(rows[0].artwork.is_none());
        assert_eq!(
            rows[0].identities,
            [(IdentityScheme::Isrc, "FRABC1601234".into())]
        );
        let albums = parse_hits(&response, ObjectKind::Album, "gb").unwrap();
        assert_eq!(albums[0].link.id, "9");
        assert_eq!(albums[0].edition.as_deref(), Some("Clean"));
        assert_eq!(
            parse_hits(&response, ObjectKind::Artist, "gb").unwrap()[0]
                .link
                .id,
            "7"
        );
        assert!(parse_hits(&json!({"error":"bad response"}), ObjectKind::Track, "us").is_err());
    }
}
