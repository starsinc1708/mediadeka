use serde_json::Value;

use super::{CatalogHit, Entity, items};
use crate::music::identity::IdentityScheme;

fn label(value: &Value) -> Option<String> {
    let v = value.as_str()?.trim();
    (!v.is_empty() && v.len() <= 2048 && !v.chars().any(char::is_control)).then(|| v.to_owned())
}

fn id(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n != 0)
}

fn year(value: &Value) -> Option<u32> {
    let n = value
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .or_else(|| {
            let v = value.as_str()?.trim();
            if v.len() != 4 && v.as_bytes().get(4) != Some(&b'-') {
                return None;
            }
            v.get(..4)?.parse().ok()
        })?;
    (1000..=9999).contains(&n).then_some(n)
}

fn release_kind(row: &Value) -> Option<crate::model::ReleaseKind> {
    let mut kinds = items(&row["format"])
        .chain(items(&row["formats"]).flat_map(|format| items(&format["descriptions"])))
        .filter_map(Value::as_str)
        .filter_map(crate::model::ReleaseKind::from_catalog_type);
    let first = kinds.next()?;
    kinds.all(|kind| kind == first).then_some(first)
}

fn edition(row: &Value) -> Option<String> {
    let mut parts = Vec::new();
    let mut add = |value: &Value| {
        if let Some(s) = label(value).filter(|s| s.len() <= 128)
            && !parts.contains(&s)
            && parts.len() < 12
        {
            parts.push(s)
        }
    };
    add(&row["country"]);
    add(&row["format"]);
    for item in items(&row["format"]).take(12) {
        add(item);
    }
    for format in items(&row["formats"]).take(12) {
        add(&format["name"]);
        for d in items(&format["descriptions"]).take(12) {
            add(d);
        }
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn upc(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    if s.len() > 32 {
        return None;
    }
    let digits: String = s.chars().filter(|c| *c != ' ' && *c != '-').collect();
    if !(12..=14).contains(&digits.len())
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.bytes().all(|b| b == b'0')
    {
        return None;
    }
    let sum: u16 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u16::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    sum.is_multiple_of(10).then_some(digits)
}

fn barcode(row: &Value, hit: &mut CatalogHit) {
    let codes = items(&row["barcode"]).chain(
        items(&row["identifiers"])
            .filter(|v| v["type"] == "Barcode")
            .map(|v| &v["value"]),
    );
    let mut codes = codes.filter_map(upc);
    if let Some(first) = codes.next()
        && codes.all(|next| next.trim_start_matches('0') == first.trim_start_matches('0'))
    {
        hit.identities.push((IdentityScheme::Upc, first));
    }
}

pub(super) fn search(row: &Value, entity: Entity) -> Option<CatalogHit> {
    if Entity::parse(row["type"].as_str()?) != Some(entity) {
        return None;
    }
    let link = entity.link(id(&row["id"])?);
    let title = label(&row["title"])?;
    if entity == Entity::Artist {
        return Some(CatalogHit::new(link, title));
    }
    let (artist, title) = title
        .split_once(" - ")
        .map_or((None, title.as_str()), |(a, t)| (Some(a.trim()), t.trim()));
    if title.is_empty() {
        return None;
    }
    let mut hit = CatalogHit::new(link, title.to_string());
    hit.artists
        .extend(artist.filter(|a| !a.is_empty()).map(str::to_string));
    hit.year = year(&row["year"]);
    hit.edition = edition(row);
    hit.release_kind = release_kind(row);
    if entity == Entity::Release {
        barcode(row, &mut hit);
    }
    Some(hit)
}

pub(super) fn artist(row: &Value) -> Option<CatalogHit> {
    Some(CatalogHit::new(
        Entity::Artist.link(id(&row["id"])?),
        label(&row["name"])?,
    ))
}

pub(super) fn relation(row: &Value, parent: Entity) -> Option<CatalogHit> {
    let entity = match parent {
        Entity::Master if row["type"].is_null() || row["type"] == "release" => Entity::Release,
        Entity::Artist => Entity::parse(row["type"].as_str()?).filter(|e| *e != Entity::Artist)?,
        _ => return None,
    };
    let mut hit = CatalogHit::new(entity.link(id(&row["id"])?), label(&row["title"])?);
    hit.artists.extend(label(&row["artist"]));
    hit.year = year(&row["year"]).or_else(|| year(&row["released"]));
    hit.edition = edition(row);
    hit.release_kind = release_kind(row);
    Some(hit)
}

fn track(row: &Value) -> Option<String> {
    if row["type_"] != "track" {
        return None;
    }
    let title = label(&row["title"])?;
    Some(match label(&row["position"]) {
        Some(pos) => format!("{pos}  {title}"),
        None => title,
    })
}

pub(super) fn tracklist_partial(row: &Value, entity: Entity, shown: usize) -> bool {
    if entity == Entity::Artist {
        return false;
    }
    let Some(rows) = row["tracklist"].as_array() else {
        return true;
    };
    let expected = rows
        .iter()
        .map(|r| match r["type_"].as_str() {
            Some("heading") => 0,
            Some("index") => r["sub_tracks"].as_array().map_or(1, |children| {
                children.iter().filter(|c| c["type_"] != "heading").count()
            }),
            _ => 1,
        })
        .sum::<usize>();
    shown != expected
}

pub(super) fn detail(row: &Value, entity: Entity, expected: u64) -> Option<CatalogHit> {
    if id(&row["id"])? != expected {
        return None;
    }
    if entity == Entity::Artist {
        return artist(row);
    }
    let mut hit = CatalogHit::new(entity.link(expected), label(&row["title"])?);
    hit.artists = items(&row["artists"])
        .take(32)
        .filter_map(|a| label(&a["name"]))
        .collect();
    hit.year = year(&row["year"]);
    hit.edition = edition(row);
    hit.release_kind = release_kind(row);
    if entity == Entity::Release {
        barcode(row, &mut hit);
    }
    for item in items(&row["tracklist"]).take(512) {
        if hit.tracklist.len() >= 512 {
            break;
        }
        if let Some(title) = track(item) {
            hit.tracklist.push(title);
        } else if item["type_"] == "index" {
            let room = 512 - hit.tracklist.len();
            hit.tracklist
                .extend(items(&item["sub_tracks"]).take(room).filter_map(track));
        }
    }
    Some(hit)
}
