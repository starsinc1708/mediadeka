use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use url::Url;

use super::metadata::items;
use crate::{
    model::{ObjectKind, PublicLink},
    music::independent::{CatalogDetail, CatalogError, CatalogHit, CatalogResult, pages},
};

mod client;
mod rows;

const PAGE: usize = 50;
const ORIGIN: &str = "https://api.discogs.com";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Entity {
    Artist,
    Release,
    Master,
}

impl Entity {
    fn name(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Master => "master",
        }
    }

    fn kind(self) -> ObjectKind {
        match self {
            Self::Artist => ObjectKind::Artist,
            Self::Release | Self::Master => ObjectKind::Album,
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "artist" => Some(Self::Artist),
            "release" => Some(Self::Release),
            "master" => Some(Self::Master),
            _ => None,
        }
    }

    fn link(self, id: u64) -> PublicLink {
        let entity = self.name();
        PublicLink {
            platform: "discogs".into(),
            kind: self.kind(),
            id: format!("{entity}:{id}"),
            url: format!("https://www.discogs.com/{entity}/{id}"),
        }
    }

    fn identify(link: &PublicLink) -> Option<(Self, u64)> {
        let (prefix, id) = link.id.split_once(':')?;
        let entity = Self::parse(prefix)?;
        let id = id.parse::<u64>().ok().filter(|id| *id != 0)?;
        (entity.link(id) == *link).then_some((entity, id))
    }
}

pub(crate) fn verify_token(token: &str) -> CatalogResult<()> {
    if !crate::storage::discogs::valid_token(token) {
        return Err(CatalogError::CredentialRequired);
    }
    let url = Url::parse_with_params(
        "https://api.discogs.com/database/search",
        [
            ("q", "Bach"),
            ("type", "artist"),
            ("page", "1"),
            ("per_page", "1"),
        ],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let result = client::json(&url, token, &AtomicBool::new(false))?;
    result["results"]
        .is_array()
        .then_some(())
        .ok_or(CatalogError::Unavailable)
}

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let entity = match kind {
        ObjectKind::Album => Entity::Release,
        ObjectKind::Artist => Entity::Artist,
        _ => return Ok(Vec::new()),
    };
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let query = query.trim();
    if query.is_empty() || query.len() > 1024 || query.chars().any(char::is_control) {
        return Ok(Vec::new());
    }
    let token = client::required_token()?;
    let url = Url::parse_with_params(
        "https://api.discogs.com/database/search",
        [
            ("q", query),
            ("type", entity.name()),
            ("page", "1"),
            ("per_page", "50"),
        ],
    )
    .map_err(|_| CatalogError::Unavailable)?;
    let data = client::json(&url, &token, stop)?;
    let hits = data["results"]
        .as_array()
        .ok_or(CatalogError::Unavailable)?;
    Ok(hits
        .iter()
        .take(PAGE)
        .filter_map(|row| rows::search(row, entity))
        .collect())
}

pub(crate) fn detail(
    link: &PublicLink,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    detail_with(link, stop, client::required_token, client::json)
}

fn detail_with(
    link: &PublicLink,
    stop: &AtomicBool,
    token: impl FnOnce() -> CatalogResult<String>,
    mut json: impl FnMut(&Url, &str, &AtomicBool) -> CatalogResult<Value>,
) -> CatalogResult<CatalogDetail> {
    let (entity, id) = Entity::identify(link).ok_or(CatalogError::Missing)?;
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let token = token()?;
    let base = format!("{ORIGIN}/{}s/{id}", entity.name());
    let data = json(
        &Url::parse(&base).map_err(|_| CatalogError::Unavailable)?,
        &token,
        stop,
    )?;
    let item = rows::detail(&data, entity, id).ok_or(CatalogError::Missing)?;
    let mut related = Vec::new();
    let mut partial = rows::tracklist_partial(&data, entity, item.tracklist.len());
    if entity != Entity::Artist {
        related.extend(items(&data["artists"]).take(32).filter_map(rows::artist));
    }
    match entity {
        Entity::Release => {
            if let Some(master) = data["master_id"].as_u64().filter(|id| *id != 0) {
                related.push(CatalogHit::new(
                    Entity::Master.link(master),
                    item.title.clone(),
                ));
            }
        }
        Entity::Artist | Entity::Master => {
            let field = if entity == Entity::Master {
                "versions"
            } else {
                "releases"
            };
            let (relations, incomplete) = pages::read(stop, true, PAGE, |page, _| {
                let url = Url::parse_with_params(
                    &format!("{base}/{field}"),
                    [("page", page.to_string()), ("per_page", PAGE.to_string())],
                )
                .map_err(|_| CatalogError::Unavailable)?;
                let list = json(&url, &token, stop)?;
                let paging = &list["pagination"];
                if paging["page"].as_u64() != Some(page as u64) {
                    return Err(CatalogError::Unavailable);
                }
                let rows = list[field].as_array().ok_or(CatalogError::Unavailable)?;
                Ok(pages::Page {
                    hits: rows
                        .iter()
                        .take(PAGE)
                        .filter_map(|row| rows::relation(row, entity))
                        .collect(),
                    received: rows.len(),
                    total: paging["items"].as_u64(),
                    more: paging["pages"].as_u64().map(|n| n > page as u64),
                })
            })?;
            related.extend(relations);
            partial |= incomplete;
        }
    }
    Ok(CatalogDetail {
        item,
        related,
        partial,
    })
}

#[cfg(test)]
mod tests;
