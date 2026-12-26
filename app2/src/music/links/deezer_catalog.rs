use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use serde_json::Value;
use ureq::Agent;
use url::Url;

use super::{
    http::{self, LookupError},
    metadata::{self, PublicMetadata},
};
use crate::{
    model::{ObjectKind, PublicLink, public_link, qualified_track_title},
    music::{
        identity::{IdentityScheme, normalize_identity_value},
        independent::{CatalogDetail, CatalogError, CatalogHit, CatalogResult, pages},
    },
};

const BASE: &str = "https://api.deezer.com/";
const SEARCH_LIMIT: usize = 25;
const PAGE_SIZE: usize = 100;

fn path(kind: ObjectKind) -> CatalogResult<&'static str> {
    match kind {
        ObjectKind::Album => Ok("album"),
        ObjectKind::Artist => Ok("artist"),
        ObjectKind::Track => Ok("track"),
        _ => Err(CatalogError::Unavailable),
    }
}

fn lookup_error(error: LookupError) -> CatalogError {
    match error {
        LookupError::Cancelled => CatalogError::Cancelled,
        LookupError::Missing => CatalogError::Missing,
        LookupError::Temporary(delay) => CatalogError::Temporary(delay),
        LookupError::Unsupported => CatalogError::Unavailable,
    }
}

fn check_response(value: Value) -> CatalogResult<Value> {
    if let Some(error) = value.get("error") {
        return Err(match error["code"].as_u64() {
            Some(4) => CatalogError::Temporary(Duration::from_secs(60)),
            Some(300) => CatalogError::Temporary(Duration::from_secs(30)),
            Some(100 | 200) => CatalogError::CredentialRequired,
            Some(800) => CatalogError::Missing,
            _ => CatalogError::Unavailable,
        });
    }
    Ok(value)
}

fn get(agent: &Agent, url: &Url, stop: &AtomicBool) -> CatalogResult<Value> {
    let value = http::json(agent, url.as_str(), stop).map_err(lookup_error)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    check_response(value)
}

fn hit(kind: ObjectKind, row: &Value) -> Option<CatalogHit> {
    let path = path(kind).ok()?;
    if row["type"].as_str()? != path {
        return None;
    }
    let id = row["id"].as_u64().filter(|id| *id != 0)?;
    let link = public_link(&format!("https://www.deezer.com/{path}/{id}"))?;
    let PublicMetadata {
        title,
        version,
        artists,
        album,
        year,
        isrc,
        barcode,
        ..
    } = metadata::deezer_metadata(row, kind)?;
    let title = qualified_track_title(&title, version.as_deref());
    let mut item = CatalogHit::new(link, title);
    item.artwork = metadata::artwork_url(
        [
            "cover_xl",
            "cover_big",
            "cover_medium",
            "picture_xl",
            "picture_big",
            "picture_medium",
        ]
        .into_iter()
        .find_map(|field| metadata::text(&row[field])),
        &["dzcdn.net", "deezer.com"],
    );
    if kind == ObjectKind::Track && item.artwork.is_none() {
        item.artwork = metadata::artwork_url(
            ["cover_big", "cover_medium", "cover"]
                .into_iter()
                .find_map(|field| metadata::text(&row["album"][field])),
            &["dzcdn.net", "deezer.com"],
        );
    }
    item.artists = artists;
    item.album = album;
    item.year = year;
    if kind == ObjectKind::Album {
        item.edition = metadata::text(&row["record_type"]);
        item.release_kind = item
            .edition
            .as_deref()
            .and_then(crate::model::ReleaseKind::from_catalog_type);
    }
    if kind == ObjectKind::Track {
        item.disc_track = metadata::number(&row["disk_number"])
            .filter(|n| *n > 0)
            .zip(metadata::number(&row["track_position"]).filter(|n| *n > 0));
    }
    if let Some((scheme, code)) = match kind {
        ObjectKind::Track => isrc.map(|code| (IdentityScheme::Isrc, code)),
        ObjectKind::Album => barcode.map(|code| (IdentityScheme::Upc, code)),
        _ => None,
    } && normalize_identity_value(scheme, &code).is_some()
    {
        item.identities.push((scheme, code));
    }
    Some(item)
}

fn object_url(link: &PublicLink) -> CatalogResult<Url> {
    let path = path(link.kind)?;
    if link.platform != "deezer"
        || !link
            .id
            .parse::<u64>()
            .ok()
            .is_some_and(|id| id != 0 && id.to_string() == link.id)
        || !public_link(&link.url).is_some_and(|canonical| canonical.same_address(link))
    {
        return Err(CatalogError::Unavailable);
    }
    Url::parse(&format!("{BASE}{path}/{}", link.id)).map_err(|_| CatalogError::Unavailable)
}

pub(crate) fn top_tracks(artist: &PublicLink, stop: &AtomicBool) -> CatalogResult<Vec<CatalogHit>> {
    if artist.kind != ObjectKind::Artist {
        return Err(CatalogError::Missing);
    }
    let mut url = object_url(artist)?;
    url.path_segments_mut()
        .map_err(|_| CatalogError::Unavailable)?
        .push("top");
    url.query_pairs_mut().append_pair("limit", "10");
    let value = get(&http::client(), &url, stop)?;
    top_rows(&value, &artist.id)
}

fn top_rows(value: &Value, id: &str) -> CatalogResult<Vec<CatalogHit>> {
    let rows = value["data"].as_array().ok_or(CatalogError::Unavailable)?;
    let mut seen = std::collections::BTreeSet::new();
    Ok(rows
        .iter()
        .take(10)
        .filter(|row| {
            row["artist"]["id"]
                .as_u64()
                .is_some_and(|n| n.to_string() == id)
        })
        .filter_map(|row| hit(ObjectKind::Track, row))
        .filter(|row| seen.insert(row.link.id.clone()))
        .collect())
}

pub(crate) fn related_artists(
    artist_id: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let id = artist_id
        .parse::<u64>()
        .ok()
        .filter(|id| *id != 0)
        .map(|id| id.to_string())
        .ok_or(CatalogError::Missing)?;
    let endpoint =
        Url::parse(&format!("{BASE}artist/{id}/related")).map_err(|_| CatalogError::Unavailable)?;
    let value = get(&http::client(), &endpoint, stop)?;
    let rows = value["data"].as_array().ok_or(CatalogError::Unavailable)?;
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .take(SEARCH_LIMIT)
        .filter_map(|row| {
            let id = row["id"].as_u64().filter(|id| *id != 0)?;
            let link = public_link(&format!("https://www.deezer.com/artist/{id}"))?;
            let mut item = CatalogHit::new(link, metadata::text(&row["name"])?);
            item.artwork = metadata::artwork_url(
                [
                    "picture_xl",
                    "picture_big",
                    "picture_medium",
                    "cover_xl",
                    "cover_big",
                    "cover_medium",
                ]
                .into_iter()
                .find_map(|field| metadata::text(&row[field])),
                &["dzcdn.net", "deezer.com"],
            );
            Some(item)
        })
        .filter(|item| seen.insert(item.link.id.clone()))
        .collect())
}

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
        return Err(CatalogError::Unavailable);
    }
    let path = path(kind)?;
    let url = Url::parse_with_params(
        &format!("{BASE}search/{path}"),
        [("q", query), ("limit", &SEARCH_LIMIT.to_string())],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let response = get(&http::client(), &url, stop)?;
    let rows = response["data"]
        .as_array()
        .ok_or(CatalogError::Unavailable)?;
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .take(SEARCH_LIMIT)
        .filter_map(|row| hit(kind, row))
        .filter(|item| seen.insert(item.link.id.clone()))
        .collect())
}

pub(crate) fn detail(
    link: &PublicLink,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    let base = object_url(link)?;
    let agent = http::client();
    let value = get(&agent, &base, stop)?;
    let item = hit(link.kind, &value)
        .filter(|item| item.link.same_address(link))
        .ok_or(CatalogError::Missing)?;
    let (related, partial) = match link.kind {
        ObjectKind::Artist => related_pages(&agent, &base, "albums", ObjectKind::Album, stop)?,
        ObjectKind::Album => {
            let count = value["nb_tracks"].as_u64();
            let embedded = value["tracks"]["data"].as_array();
            let (mut tracks, partial) = if let Some(rows) = embedded
                && Some(rows.len() as u64) == count
            {
                let hits: Vec<_> = rows
                    .iter()
                    .take(pages::DETAIL_LIMIT)
                    .filter_map(|row| hit(ObjectKind::Track, row))
                    .collect();
                let partial = hits.len() != rows.len();
                (hits, partial)
            } else {
                related_pages(&agent, &base, "tracks", ObjectKind::Track, stop)?
            };
            for track in &mut tracks {
                track.album.get_or_insert_with(|| item.title.clone());
                if track.artwork.is_none() {
                    track.artwork = item.artwork.clone();
                }
            }
            let partial = partial || count.is_some_and(|n| tracks.len() as u64 != n);
            (tracks, partial)
        }
        ObjectKind::Track => (
            [
                hit(ObjectKind::Artist, &value["artist"]),
                hit(ObjectKind::Album, &value["album"]),
            ]
            .into_iter()
            .flatten()
            .collect(),
            false,
        ),
        _ => return Err(CatalogError::Unavailable),
    };
    Ok(CatalogDetail {
        item,
        related,
        partial,
    })
}

fn related_pages(
    agent: &Agent,
    base: &Url,
    relation: &str,
    kind: ObjectKind,
    stop: &AtomicBool,
) -> CatalogResult<(Vec<CatalogHit>, bool)> {
    let endpoint = format!("{}/{relation}", base.as_str());
    pages::read(stop, kind != ObjectKind::Track, PAGE_SIZE, |_, index| {
        let url = Url::parse_with_params(
            &endpoint,
            [
                ("index", index.to_string()),
                ("limit", PAGE_SIZE.to_string()),
            ],
        )
        .map_err(|_| CatalogError::Unavailable)?;
        let value = get(agent, &url, stop)?;
        let rows = value["data"].as_array().ok_or(CatalogError::Unavailable)?;
        Ok(pages::Page {
            hits: rows
                .iter()
                .take(PAGE_SIZE)
                .filter_map(|row| hit(kind, row))
                .collect(),
            received: rows.len(),
            total: value["total"].as_u64(),
            more: Some(value["next"].as_str().is_some()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_hits_are_typed_metadata_and_never_adopt_playback_or_remote_identifiers() {
        let row = json!({"type":"track","id":9,"title":"Roads","title_version":"(Live)",
            "artist":{"name":"Portishead"},"album":{"title":"Roseland"},
            "readable":false,"preview":"https://external.invalid/audio",
            "link":"https://external.invalid/id","cover_big":"https://external.invalid/image",
            "isrc":"GBUM70701042"});
        let track = hit(ObjectKind::Track, &row).unwrap();
        assert_eq!(track.link.url, "https://www.deezer.com/track/9");
        assert_eq!(track.title, "Roads (Live)");
        assert_eq!(track.artists, ["Portishead"]);
        assert!(track.artwork.is_none());
        assert_eq!(
            track.identities,
            [(IdentityScheme::Isrc, "GBUM70701042".into())]
        );
        assert!(hit(ObjectKind::Album, &row).is_none());
    }

    #[test]
    fn discovery_top_binds_artist_and_uses_album_art() {
        let row = json!({"id":9,"type":"track","title":"Creep","artist":{"id":65,"name":"Band"},"album":{"title":"First","cover_medium":"https://cdn-images.dzcdn.net/a.jpg"}});
        let mut other = row.clone();
        other["artist"]["id"] = json!(7);
        other["id"] = json!(8);
        let rows = top_rows(&json!({"data":[other,row,row]}), "65").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].link.id, "9");
        assert_eq!(rows[0].artwork_source(), Some("Deezer"));
        assert_eq!(
            check_response(json!({"error":{"code":200}})),
            Err(CatalogError::CredentialRequired)
        );
    }

    #[test]
    fn api_errors_are_not_empty_success_and_detail_never_follows_injected_ids() {
        assert!(matches!(
            check_response(json!({"error":{"code":4}})),
            Err(CatalogError::Temporary(_))
        ));
        assert!(matches!(
            check_response(json!({"error":{"code":800}})),
            Err(CatalogError::Missing)
        ));
        let mut link = public_link("https://www.deezer.com/artist/1069").unwrap();
        link.id = "../album/2?x".into();
        assert!(object_url(&link).is_err());
    }
}
