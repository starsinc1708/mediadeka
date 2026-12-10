use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use url::Url;

use super::{LookupError, configured_user_agent, http, request_as};
use crate::{
    model::{ObjectKind, PublicLink},
    music::{
        identity::{IdentityScheme, normalize_mbid},
        independent::{CatalogDetail, CatalogError, CatalogHit, CatalogResult, pages},
    },
};

mod discogs;
mod rows;

const API: &str = "https://musicbrainz.org/ws/2/";
const WEBSITE: &str = "https://musicbrainz.org";
const SEARCH_PAGE: usize = 20;
const PREVIEW_PAGE: usize = 100;
const PROJECT_AGENT: &str = concat!(
    "Mediadeka/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/starsinc1708/mediadeka)"
);

#[derive(Clone, Copy, Eq, PartialEq)]
enum Entity {
    Artist,
    Group,
    Release,
    Recording,
}

impl Entity {
    fn route(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Group => "release-group",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Artist => "artists",
            Self::Group => "release-groups",
            Self::Release => "releases",
            Self::Recording => "recordings",
        }
    }

    fn scheme(self) -> IdentityScheme {
        match self {
            Self::Artist => IdentityScheme::ArtistMbid,
            Self::Group => IdentityScheme::ReleaseGroupMbid,
            Self::Release => IdentityScheme::ReleaseMbid,
            Self::Recording => IdentityScheme::RecordingMbid,
        }
    }

    fn kind(self) -> ObjectKind {
        match self {
            Self::Artist => ObjectKind::Artist,
            Self::Group | Self::Release => ObjectKind::Album,
            Self::Recording => ObjectKind::Track,
        }
    }

    fn link(self, id: &str) -> Option<PublicLink> {
        let id = normalize_mbid(id)?;
        Some(PublicLink {
            platform: "musicbrainz".to_owned(),
            kind: self.kind(),
            url: format!("{WEBSITE}/{}/{id}", self.route()),
            id,
        })
    }

    fn from_link(link: &PublicLink) -> Option<Self> {
        [Self::Artist, Self::Group, Self::Release, Self::Recording]
            .into_iter()
            .find(|kind| kind.link(&link.id).as_ref() == Some(link))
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

fn read(route: &str, parameters: &[(&str, &str)], stop: &AtomicBool) -> CatalogResult<Value> {
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    let mut url = Url::parse_with_params(&format!("{API}{route}"), parameters)
        .map_err(|_| CatalogError::Unavailable)?;
    url.query_pairs_mut().append_pair("fmt", "json");
    let contact = configured_user_agent();
    request_as(
        &http::client(),
        &url,
        contact.as_deref().unwrap_or(PROJECT_AGENT),
        stop,
    )
    .map_err(lookup_error)
}

fn query_literal(query: &str) -> Option<String> {
    let query = query.trim();
    if query.is_empty() || query.len() > 512 || query.chars().any(char::is_control) {
        return None;
    }
    Some(
        query
            .split_whitespace()
            .map(|word| {
                let escaped = word.replace('\\', "\\\\").replace('"', "\\\"");
                format!("\"{escaped}\"")
            })
            .collect::<Vec<_>>()
            .join(" AND "),
    )
}

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let query = query_literal(query).ok_or(CatalogError::Unavailable)?;
    let entities: &[Entity] = match kind {
        ObjectKind::Artist => &[Entity::Artist],
        ObjectKind::Album => &[Entity::Group, Entity::Release],
        ObjectKind::Track => &[Entity::Recording],
        _ => return Ok(Vec::new()),
    };
    let mut hits = Vec::new();
    let mut first_error = None;
    let mut responded = false;
    for entity in entities {
        let result = read(
            entity.route(),
            &[("query", &query), ("limit", &SEARCH_PAGE.to_string())],
            stop,
        )
        .and_then(|raw| rows::list(*entity, &raw, SEARCH_PAGE));
        match result {
            Ok(rows) => {
                responded = true;
                hits.extend(rows);
            }
            Err(CatalogError::Cancelled) => return Err(CatalogError::Cancelled),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if !responded && let Some(error) = first_error {
        return Err(error);
    }
    Ok(hits)
}

pub(crate) fn detail(
    link: &PublicLink,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    let entity = Entity::from_link(link).ok_or(CatalogError::Unavailable)?;
    let includes = match entity {
        Entity::Artist => "url-rels",
        Entity::Group => "artist-credits+url-rels",
        Entity::Release => "recordings+artist-credits+release-groups+isrcs+url-rels",
        Entity::Recording => "artist-credits+isrcs",
    };
    let raw = read(
        &format!("{}/{}", entity.route(), link.id),
        &[("inc", includes)],
        stop,
    )?;
    let mut item = rows::hit(entity, &raw)
        .filter(|hit| &hit.link == link)
        .ok_or(CatalogError::Unavailable)?;
    let (related, partial) = match entity {
        Entity::Artist | Entity::Group | Entity::Recording => {
            let child = if entity == Entity::Artist {
                Entity::Group
            } else {
                Entity::Release
            };
            pages::read(stop, true, PREVIEW_PAGE, |_, offset| {
                let json = read(
                    child.route(),
                    &[
                        (entity.route(), &link.id),
                        ("inc", "artist-credits"),
                        ("limit", &PREVIEW_PAGE.to_string()),
                        ("offset", &offset.to_string()),
                    ],
                    stop,
                )?;
                let count = format!("{}-count", child.route());
                let start = format!("{}-offset", child.route());
                if json[start.as_str()].as_u64() != Some(offset as u64) {
                    return Err(CatalogError::Unavailable);
                }
                Ok(pages::Page {
                    hits: rows::list(child, &json, PREVIEW_PAGE)?,
                    received: json[child.key()]
                        .as_array()
                        .ok_or(CatalogError::Unavailable)?
                        .len(),
                    total: json[count.as_str()].as_u64(),
                    more: None,
                })
            })?
        }
        Entity::Release => rows::tracks(&raw),
    };
    if let Some(link) = discogs::exact_link(entity, &raw) {
        item.sources.push(link);
    }
    if entity == Entity::Release && !partial && related.len() <= pages::DETAIL_LIMIT {
        item.tracklist = related.iter().map(|track| track.title.clone()).collect();
    }
    if entity == Entity::Group {
        item.artwork = Some(format!(
            "https://coverartarchive.org/release-group/{}/front-250",
            link.id
        ));
    }
    if stop.load(Ordering::Relaxed) {
        return Err(CatalogError::Cancelled);
    }
    Ok(CatalogDetail {
        item,
        related,
        partial,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ALBUM: &str = "ca698173-cff6-4532-880a-2b0b704bd44f";
    const TRACK: &str = "92aac92e-120e-405d-b6cf-bdc81959ec8f";
    #[test]
    fn editions_do_not_become_groups_and_track_slots_are_not_recording_ids() {
        let group = Entity::Group.link(ALBUM).unwrap();
        let release = Entity::Release.link(ALBUM).unwrap();
        assert_ne!(group, release);
        assert!(Entity::from_link(&group) == Some(Entity::Group));
        let bad = PublicLink {
            url: format!("https://invalid.example/release/{ALBUM}"),
            ..release
        };
        assert!(Entity::from_link(&bad).is_none());
        let release = json!({"title":"Set","id": ALBUM, "cover-art-archive":{"front":true},
            "media":[{"position":2, "track-count":1, "tracks":[{"position":1,"id":ALBUM, "title":"B", "recording":{"id":TRACK,"title":"Recording B"}}]},
                {"position":1,"track-count":1,"tracks":[{"position":1, "title":"A","recording":{"id":TRACK,"title":"Recording A","isrcs":["GBAYE0601498"]}}]}]});
        let (rows, partial) = rows::tracks(&release);
        assert!(!partial);
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert!(rows.iter().all(|r| r.link.id == TRACK));
        assert_eq!(
            rows.iter().map(|r| r.disc_track).collect::<Vec<_>>(),
            [Some((1, 1)), Some((2, 1))]
        );
        assert_eq!(
            rows[0].identities[1],
            (IdentityScheme::Isrc, "GBAYE0601498".into())
        );
        let cover = rows::hit(Entity::Release, &release)
            .unwrap()
            .artwork
            .unwrap();
        assert_eq!(
            cover,
            format!("https://coverartarchive.org/release/{ALBUM}/front-250")
        );
        let mut broken = release;
        broken["media"][0]["track-count"] = json!(2);
        let (remaining, partial) = rows::tracks(&broken);
        assert!(partial);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].disc_track, Some((1, 1)));
        assert_eq!(remaining[0].title, "A");
        let duplicated = broken["media"][1].clone();
        broken["media"].as_array_mut().unwrap().push(duplicated);
        let (remaining, partial) = rows::tracks(&broken);
        assert!(remaining.is_empty() && partial);
    }
    #[test]
    fn search_tokens_are_literal_and_cancelled_detail_never_connects() {
        assert_eq!(
            query_literal("a: OR \""),
            Some("\"a:\" AND \"OR\" AND \"\\\"\"".into())
        );
        assert!(query_literal("empty\u{7}").is_none());
        assert!(matches!(
            detail(
                &Entity::Artist.link(ALBUM).unwrap(),
                "ZZ",
                &AtomicBool::new(true)
            ),
            Err(CatalogError::Cancelled)
        ));
    }
}
