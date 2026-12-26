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
mod native;
mod rows;
pub(crate) use native::fetch_native_page;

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

fn artist_key(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(crate) fn search(
    kind: ObjectKind,
    query: &str,
    _region: &str,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let wanted = (kind == ObjectKind::Artist).then(|| artist_key(query));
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
    if let Some(key) = wanted.filter(|key| !key.is_empty()) {
        artist_relations(&mut hits, &key, |id| {
            read(&format!("artist/{id}"), &[("inc", "url-rels")], stop)
        })?;
    }
    Ok(hits)
}

fn artist_relations(
    hits: &mut [CatalogHit],
    key: &str,
    mut fetch: impl FnMut(&str) -> CatalogResult<Value>,
) -> CatalogResult<()> {
    for hit in hits
        .iter_mut()
        .filter(|hit| artist_key(&hit.title) == key)
        .take(2)
    {
        match fetch(&hit.link.id) {
            Ok(raw) => {
                if let Some(detail) = rows::hit(Entity::Artist, &raw)
                    && detail.link == hit.link
                {
                    hit.sources = detail.sources;
                }
            }
            Err(CatalogError::Cancelled) => return Err(CatalogError::Cancelled),
            Err(_) => {}
        }
    }
    Ok(())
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
    let (mut related, mut partial) = match entity {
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
    if entity != Entity::Artist {
        partial |= rows::append_credited_artists(&raw, &mut related, pages::DETAIL_LIMIT);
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
    fn first_namesake_without_links_does_not_mask_the_second_artist() {
        let mut hits = [ALBUM, TRACK, "644e4490-9751-4ad0-88ce-569b836a00b6"]
            .map(|id| CatalogHit::new(Entity::Artist.link(id).unwrap(), "A/B".into()));
        let mut calls = Vec::new();
        artist_relations(&mut hits, "ab", |id| {
            calls.push(id.to_owned());
            if id == ALBUM {
                return Err(CatalogError::Missing);
            }
            Ok(json!({"id":id,"name":"A/B","relations":[
                {"type":"streaming","target-type":"url","ended":false,"url":{"resource":"https://music.apple.com/us/artist/123"}}
            ]}))
        }).unwrap();
        assert_eq!(calls, [ALBUM, TRACK]);
        assert!(hits[0].sources.is_empty());
        assert_eq!(hits[1].sources[0].id, "123");
        assert!(hits[2].sources.is_empty());
    }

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
        let release = json!({"title":"Set","id": ALBUM, "cover-art-archive":{"front":true}, "date":"2025-03", "first-release-date":"1994", "release-group":{"primary-type":"Single"},
            "media":[{"position":2, "track-count":1, "tracks":[{"position":1,"id":ALBUM, "title":"B", "recording":{"id":TRACK,"title":"Recording B"}}]},
                {"position":1,"track-count":1,"tracks":[{"position":1, "title":"A","recording":{"id":TRACK,"title":"Recording A","isrcs":["GBAYE0601498"]}}]}]});
        let item = rows::hit(Entity::Release, &release).unwrap();
        assert_eq!(item.release_kind, Some(crate::model::ReleaseKind::Single));
        assert_eq!(item.release_date.as_deref(), Some("2025-03"));
        assert_eq!(item.year, Some(2025));
        let mut legacy = serde_json::to_value(&item).unwrap();
        legacy.as_object_mut().unwrap().remove("release_kind");
        assert_eq!(
            serde_json::from_value::<CatalogHit>(legacy)
                .unwrap()
                .release_kind,
            None
        );
        let group = rows::hit(
            Entity::Group,
            &json!({"id": ALBUM, "title": "EP", "primary-type": "EP"}),
        )
        .unwrap();
        assert_eq!(group.release_kind, Some(crate::model::ReleaseKind::Ep));
        assert_eq!(
            rows::hit(
                Entity::Release,
                &json!({"id": ALBUM, "title": "Single", "track-count": 1})
            )
            .unwrap()
            .release_kind,
            None
        );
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
    fn musicbrainz_credited_artists_add_exact_links_without_replacing_track_slots() {
        use crate::music::independent::CatalogSource;

        const FIRST: &str = "194bb82a-a94e-45bd-a688-6d666137b377";
        const SECOND: &str = "99c9a5f4-4c50-4a47-a05c-071b1351416d";
        let release = json!({
            "title": "Set",
            "id": ALBUM,
            "artist-credit": [
                {"name": "Same name", "artist": {"id": FIRST, "name": "First canonical"}},
                {"name": "Duplicate", "artist": {"id": FIRST.to_ascii_uppercase(), "name": "Duplicate"}},
                {"artist": {"id": SECOND, "name": "Same name"}},
                {"name": "Invalid ID", "artist": {"id": "not-an-mbid"}},
                {"id": "4d731fac-9527-486c-bce5-b53c7ef4c9e6", "name": "No nested artist ID"}
            ],
            "media": [
                {"position": 2, "track-count": 1, "tracks": [
                    {"position": 1, "recording": {"id": TRACK, "title": "Second disc"}}
                ]},
                {"position": 1, "track-count": 1, "tracks": [
                    {"position": 1, "recording": {"id": TRACK, "title": "First disc"}}
                ]}
            ]
        });
        let (tracks, partial) = rows::tracks(&release);
        assert!(!partial);
        assert_eq!(
            tracks.iter().map(|row| row.disc_track).collect::<Vec<_>>(),
            [Some((1, 1)), Some((2, 1))]
        );
        let mut related = tracks.clone();
        assert!(!rows::append_credited_artists(
            &release,
            &mut related,
            pages::DETAIL_LIMIT
        ));
        assert_eq!(&related[..2], &tracks);
        let artists = &related[2..];
        assert_eq!(artists.len(), 2);
        for (row, id) in artists.iter().zip([FIRST, SECOND]) {
            assert_eq!(row.link, Entity::Artist.link(id).unwrap());
            assert_eq!(
                CatalogSource::from_link(&row.link),
                Some(CatalogSource::MusicBrainz)
            );
            assert_eq!(row.title, "Same name");
            assert_eq!(
                row.identities,
                [(IdentityScheme::ArtistMbid, id.to_owned())]
            );
            assert!(row.disc_track.is_none());
        }

        let mut full = vec![tracks[0].clone(); pages::DETAIL_LIMIT - 2];
        full.extend(tracks.clone());
        assert!(rows::append_credited_artists(
            &release,
            &mut full,
            pages::DETAIL_LIMIT
        ));
        assert_eq!(full.len(), pages::DETAIL_LIMIT);
        assert_eq!(&full[pages::DETAIL_LIMIT - 2..], &tracks);

        let mut one_remaining = vec![tracks[0].clone(); pages::DETAIL_LIMIT - 1];
        assert!(rows::append_credited_artists(
            &release,
            &mut one_remaining,
            pages::DETAIL_LIMIT
        ));
        assert_eq!(one_remaining.len(), pages::DETAIL_LIMIT);
        assert_eq!(one_remaining.last().unwrap().link.id, FIRST);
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
