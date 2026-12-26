use std::collections::HashSet;

use serde_json::Value;

use super::{CatalogError, CatalogHit, CatalogResult, Entity};
use crate::music::identity::{IdentityScheme, normalize_isrc, normalize_upc};

fn text(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.len() <= 1024).then(|| value.to_owned())
}

fn credits(row: &Value) -> Vec<String> {
    row["artist-credit"]
        .as_array()
        .into_iter()
        .flatten()
        .take(CREDIT_LIMIT)
        .filter_map(|credit| text(&credit["name"]).or_else(|| text(&credit["artist"]["name"])))
        .collect()
}

const CREDIT_LIMIT: usize = 64;

pub(super) fn append_credited_artists(
    raw: &Value,
    related: &mut Vec<CatalogHit>,
    limit: usize,
) -> bool {
    let Some(credits) = raw["artist-credit"].as_array() else {
        return false;
    };
    let mut seen = HashSet::new();
    for credit in credits.iter().take(CREDIT_LIMIT) {
        let artist = &credit["artist"];
        let Some(link) = artist["id"].as_str().and_then(|id| Entity::Artist.link(id)) else {
            continue;
        };
        let Some(title) = text(&credit["name"]).or_else(|| text(&artist["name"])) else {
            continue;
        };
        if !seen.insert(link.id.clone()) {
            continue;
        }
        if related.len() >= limit {
            return true;
        }
        let mbid = link.id.clone();
        let mut hit = CatalogHit::new(link, title);
        hit.identities.push((IdentityScheme::ArtistMbid, mbid));
        related.push(hit);
    }
    credits.len() > CREDIT_LIMIT
}

fn valid_release_date(date: &str) -> bool {
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() > 3
        || parts[0].len() != 4
        || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    let Some(year) = parts[0]
        .parse::<u32>()
        .ok()
        .filter(|n| (1000..=9999).contains(n))
    else {
        return false;
    };
    let Some(month) = parts.get(1) else {
        return true;
    };
    let Some(month) = month
        .parse::<u32>()
        .ok()
        .filter(|n| month.len() == 2 && (1..=12).contains(n))
    else {
        return false;
    };
    let Some(day) = parts.get(2) else { return true };
    let max = match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || year.is_multiple_of(4) && !year.is_multiple_of(100) => 29,
        2 => 28,
        _ => 31,
    };
    day.len() == 2 && day.parse::<u32>().is_ok_and(|d| (1..=max).contains(&d))
}

pub(super) fn hit(entity: Entity, row: &Value) -> Option<CatalogHit> {
    let link = entity.link(row["id"].as_str()?)?;
    let title = text(
        &row[if entity == Entity::Artist {
            "name"
        } else {
            "title"
        }],
    )?;
    let mut item = CatalogHit::new(link, title);
    item.artists = credits(row);
    if entity == Entity::Artist {
        for relation in row["relations"].as_array().into_iter().flatten() {
            if relation["target-type"] == "url"
                && relation["ended"] == false
                && matches!(
                    relation["type"].as_str(),
                    Some(
                        "free streaming"
                            | "streaming"
                            | "streaming music"
                            | "purchase for download"
                    )
                )
                && let Some(link) = relation["url"]["resource"]
                    .as_str()
                    .and_then(crate::model::public_link)
                && matches!(link.platform.as_str(), "deezer" | "apple-music")
                && link.kind == crate::model::ObjectKind::Artist
                && link
                    .id
                    .parse::<u64>()
                    .is_ok_and(|id| id > 0 && id.to_string() == link.id)
                && !item.sources.iter().any(|other| other.same_address(&link))
            {
                item.sources.push(link);
            }
        }
    }
    item.release_kind = match entity {
        Entity::Group => row["primary-type"].as_str(),
        Entity::Release => row["release-group"]["primary-type"].as_str(),
        _ => None,
    }
    .and_then(crate::model::ReleaseKind::from_catalog_type);
    let source_date = match entity {
        Entity::Release => row["date"].as_str(),
        Entity::Group | Entity::Recording => row["first-release-date"].as_str(),
        Entity::Artist => None,
    };
    item.release_date = source_date
        .filter(|s| valid_release_date(s))
        .map(str::to_owned);
    item.year = item
        .release_date
        .as_deref()
        .and_then(|date| date.get(..4)?.parse().ok());
    item.identities
        .push((entity.scheme(), item.link.id.clone()));
    item.edition = match entity {
        Entity::Release => {
            let mut fields = Vec::new();
            for key in ["disambiguation", "date", "country"] {
                if let Some(value) = text(&row[key]) {
                    fields.push(value);
                }
            }
            for format in row["media"]
                .as_array()
                .into_iter()
                .flatten()
                .take(8)
                .filter_map(|medium| text(&medium["format"]))
            {
                if !fields.contains(&format) {
                    fields.push(format);
                }
            }
            (!fields.is_empty()).then(|| fields.join(" · "))
        }
        Entity::Group
            if row["secondary-types"]
                .as_array()
                .is_some_and(|types| types.iter().any(|kind| kind == "Compilation")) =>
        {
            Some("Compilation".into())
        }
        Entity::Group => text(&row["primary-type"]),
        _ => text(&row["disambiguation"]),
    };
    if entity == Entity::Release
        && let Some(code) = row["barcode"].as_str().and_then(normalize_upc)
    {
        item.identities.push((IdentityScheme::Upc, code));
    }
    if entity == Entity::Recording {
        for isrc in row["isrcs"]
            .as_array()
            .into_iter()
            .flatten()
            .take(30)
            .filter_map(Value::as_str)
            .filter_map(normalize_isrc)
        {
            if !item
                .identities
                .iter()
                .any(|(scheme, id)| *scheme == IdentityScheme::Isrc && id == &isrc)
            {
                item.identities.push((IdentityScheme::Isrc, isrc));
            }
        }
        let releases = row["releases"].as_array();
        if let Some([one]) = releases.map(Vec::as_slice) {
            item.album = text(&one["title"]);
        }
    }
    if entity == Entity::Group {
        item.artwork = Some(format!(
            "https://coverartarchive.org/release-group/{}/front-250",
            item.link.id
        ));
    }
    if entity == Entity::Release && row["cover-art-archive"]["front"].as_bool() == Some(true) {
        item.artwork = Some(format!(
            "https://coverartarchive.org/release/{}/front-250",
            item.link.id
        ));
    }
    Some(item)
}

pub(super) fn list(entity: Entity, raw: &Value, limit: usize) -> CatalogResult<Vec<CatalogHit>> {
    let rows = raw[entity.key()]
        .as_array()
        .ok_or(CatalogError::Unavailable)?;
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .iter()
        .take(limit)
        .filter_map(|row| hit(entity, row))
        .filter(|item| seen.insert(item.link.id.clone()))
        .collect())
}

fn disc_tracks(
    disc: &Value,
    n: u32,
    records: &[Value],
    release: &Value,
) -> Option<Vec<CatalogHit>> {
    if disc["track-count"].as_u64() != Some(records.len() as u64) {
        return None;
    }
    let mut tracks = std::collections::BTreeMap::new();
    for row in records {
        let pos = u32::try_from(row["position"].as_u64()?)
            .ok()
            .filter(|&p| p > 0)?;
        let mut item = hit(Entity::Recording, &row["recording"])?;
        if let Some(title) = text(&row["title"]) {
            item.title = title;
        }
        let track_credits = credits(row);
        if !track_credits.is_empty() {
            item.artists = track_credits;
        }
        item.album = text(&release["title"]);
        item.disc_track = Some((n, pos));
        if let Some(id) = row["id"]
            .as_str()
            .and_then(crate::music::identity::normalize_mbid)
        {
            item.identities.push((IdentityScheme::ReleaseTrackMbid, id));
        }
        if tracks.insert(pos, item).is_some() {
            return None;
        }
    }
    Some(tracks.into_values().collect())
}

pub(super) fn tracks(raw: &Value) -> (Vec<CatalogHit>, bool) {
    use std::collections::{BTreeMap, btree_map::Entry};
    let Some(media) = raw["media"].as_array() else {
        return (Vec::new(), true);
    };
    let mut discs = BTreeMap::new();
    let mut partial = false;
    let mut count = 0usize;
    for disc in media {
        let records = disc["tracks"].as_array();
        count = count.saturating_add(records.map_or(0, Vec::len));
        if count > 10_000 {
            return (Vec::new(), true);
        }
        let Some(n) = disc["position"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&n| n > 0)
        else {
            partial = true;
            continue;
        };
        match discs.entry(n) {
            Entry::Occupied(mut entry) => {
                entry.insert(None);
                partial = true;
            }
            Entry::Vacant(entry) => {
                let tracks = records.and_then(|rows| disc_tracks(disc, n, rows, raw));
                partial |= tracks.is_none();
                entry.insert(tracks);
            }
        }
    }
    (discs.into_values().flatten().flatten().collect(), partial)
}

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn discovery_uses_current_artist_links_and_group_cover() {
        let id = "494e8d09-f85b-4543-892f-a5096aed1cd4";
        let artist=hit(Entity::Artist,&json!({"id":id,"name":"Mariah Carey","relations":[
            {"type":"free streaming","target-type":"url","ended":false,"url":{"resource":"https://www.deezer.com/artist/65"}},
            {"type":"streaming","target-type":"url","ended":false,"url":{"resource":"https://music.apple.com/au/artist/123"}},
            {"type":"streaming","target-type":"url","ended":false,"url":{"resource":"https://music.apple.com/us/artist/123"}},
            {"type":"streaming","target-type":"url","ended":false,"url":{"resource":"https://music.apple.com/us/artist/0"}},
            {"type":"free streaming","target-type":"url","ended":true,"url":{"resource":"https://www.deezer.com/artist/66"}},
            {"type":"free streaming","target-type":"url","ended":false,"url":{"resource":"https://www.deezer.com/track/67"}}
        ]})).unwrap();
        assert_eq!(artist.sources.len(), 2);
        assert_eq!(artist.sources[1].id, "123");
        assert_eq!(artist.sources[0].id, "65");
        let group=hit(Entity::Group,&json!({"id":id,"title":"Collection","primary-type":"Album","secondary-types":["Compilation"]})).unwrap();
        assert_eq!(group.edition.as_deref(), Some("Compilation"));
        assert_eq!(group.artwork_source(), Some("Cover Art Archive"));
    }
}
