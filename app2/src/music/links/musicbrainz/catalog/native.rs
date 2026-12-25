use super::*;
use crate::storage::native_catalog::NativePage;

const PAGE: usize = 100;

pub(crate) fn fetch_native_page(
    link: &PublicLink,
    cached: Option<CatalogHit>,
    offset: usize,
    appearances: bool,
    stop: &AtomicBool,
) -> CatalogResult<NativePage> {
    fetch_with(link, cached, offset, appearances, stop, read)
}

fn fetch_with(
    link: &PublicLink,
    cached: Option<CatalogHit>,
    offset: usize,
    appearances: bool,
    stop: &AtomicBool,
    mut fetch: impl FnMut(&str, &[(&str, &str)], &AtomicBool) -> CatalogResult<Value>,
) -> CatalogResult<NativePage> {
    let entity = Entity::from_link(link).ok_or(CatalogError::Missing)?;
    if entity == Entity::Recording || appearances && entity != Entity::Artist {
        return Err(CatalogError::Unavailable);
    }
    let (item, raw) = if let Some(item) =
        cached.filter(|i| i.link == *link && offset > 0 && entity != Entity::Release)
    {
        (item, None)
    } else {
        let inc = match entity {
            Entity::Artist => "url-rels",
            Entity::Group => "artist-credits+url-rels",
            Entity::Release => "recordings+artist-credits+release-groups+isrcs+url-rels",
            Entity::Recording => unreachable!(),
        };
        let raw = fetch(
            &format!("{}/{}", entity.route(), link.id),
            &[("inc", inc)],
            stop,
        )?;
        let mut item = rows::hit(entity, &raw)
            .filter(|i| i.link == *link)
            .ok_or(CatalogError::Unavailable)?;
        if let Some(other) = discogs::exact_link(entity, &raw) {
            item.sources.push(other);
        }
        if entity == Entity::Group {
            item.artwork = Some(format!(
                "https://coverartarchive.org/release-group/{}/front-250",
                link.id
            ));
        }
        (item, Some(raw))
    };
    let mut entries = Vec::new();
    if let Some(raw) = raw.as_ref().filter(|_| entity != Entity::Artist) {
        let mut credits = Vec::new();
        if rows::append_credited_artists(raw, &mut credits, 128) {
            return Err(CatalogError::Unavailable);
        }
        entries.extend(credits.into_iter().map(|r| ("artist", r)));
    }
    if entity == Entity::Release {
        let (tracks, partial) = rows::tracks(raw.as_ref().ok_or(CatalogError::Unavailable)?);
        let media = raw.as_ref().and_then(|r| r["media"].as_array());
        if partial
            || media.is_none_or(|discs| {
                discs.is_empty()
                    || discs.iter().any(|d| {
                        d["track-offset"].as_u64().unwrap_or(0) != 0
                            || d["data-tracks"].as_array().is_some_and(|r| !r.is_empty())
                            || d["pregap"].is_object()
                    })
            })
        {
            return Err(CatalogError::Unavailable);
        }
        if let Some(group) = raw
            .as_ref()
            .and_then(|r| rows::hit(Entity::Group, &r["release-group"]))
        {
            entries.push(("parent_group", group));
        }
        let total = tracks.len();
        let mut slots: Vec<_> = tracks.into_iter().map(|r| ("slot", r)).collect();
        slots.append(&mut entries);
        return Ok(NativePage {
            item,
            entries: slots,
            total,
            received: total,
        });
    }
    let child = if entity == Entity::Artist && !appearances {
        Entity::Group
    } else {
        Entity::Release
    };
    let inc = if child == Entity::Release {
        "release-groups+artist-credits"
    } else {
        "artist-credits"
    };
    let raw = fetch(
        child.route(),
        &[
            (
                if appearances {
                    "track_artist"
                } else {
                    entity.route()
                },
                &link.id,
            ),
            ("inc", inc),
            ("limit", &PAGE.to_string()),
            ("offset", &offset.to_string()),
        ],
        stop,
    )?;
    let (mut children, total) = browse(entity, child, link, &raw, offset)?;
    let received = children.len();
    children.append(&mut entries);
    Ok(NativePage {
        item,
        entries: children,
        total,
        received,
    })
}

fn browse(
    entity: Entity,
    child: Entity,
    parent: &PublicLink,
    raw: &Value,
    offset: usize,
) -> CatalogResult<(Vec<(&'static str, CatalogHit)>, usize)> {
    let start = format!("{}-offset", child.route());
    let count = format!("{}-count", child.route());
    if raw[&start].as_u64() != Some(offset as u64) {
        return Err(CatalogError::Unavailable);
    }
    let total = raw[&count]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n <= crate::storage::native_catalog::MAX_ITEMS)
        .ok_or(CatalogError::Unavailable)?;
    let rows = raw[child.key()]
        .as_array()
        .filter(|rows| rows.len() <= PAGE)
        .ok_or(CatalogError::Unavailable)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let hit = rows::hit(child, row).ok_or(CatalogError::Unavailable)?;
        let relation = match entity {
            Entity::Artist => {
                let credited: Vec<_> = row["artist-credit"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| c["artist"]["id"].as_str().and_then(normalize_mbid))
                    .collect();
                let has_artist = credited.iter().flatten().any(|id| id == &parent.id);
                if child == Entity::Release {
                    if has_artist {
                        return Err(CatalogError::Unavailable);
                    }
                    "appearance"
                } else if has_artist {
                    "credited_group"
                } else {
                    "unverified_group"
                }
            }
            Entity::Group => {
                if row["release-group"]["id"]
                    .as_str()
                    .and_then(normalize_mbid)
                    .as_ref()
                    != Some(&parent.id)
                {
                    return Err(CatalogError::Unavailable);
                }
                "edition"
            }
            _ => return Err(CatalogError::Unavailable),
        };
        out.push((relation, hit));
    }
    Ok((out, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn more_reuses_parent_and_guest_browse_is_a_separate_explicit_query() {
        let id = "00000000-0000-4000-8000-000000000001";
        let parent = Entity::Artist.link(id).unwrap();
        let cached = CatalogHit::new(parent.clone(), "Artist".into());
        let stop = AtomicBool::new(false);
        let mut routes = Vec::new();
        let result=fetch_with(&parent,Some(cached.clone()),100,false,&stop,|route,params,_|{
            routes.push(route.to_string());
            assert!(params.contains(&("artist",id)) && params.contains(&("offset","100")));
            Ok(json!({"release-group-count":100,"release-group-offset":100,"release-groups":[]}))
        }).unwrap();
        assert_eq!(routes, ["release-group"]);
        assert_eq!(result.total, 100);
        routes.clear();
        let guest = fetch_with(
            &parent,
            Some(cached),
            100,
            true,
            &stop,
            |route, params, _| {
                routes.push(route.to_string());
                assert!(
                    params.contains(&("track_artist", id))
                        && !params.iter().any(|(k, _)| *k == "artist")
                );
                Ok(json!({"release-count":100,"release-offset":100,"releases":[]}))
            },
        )
        .unwrap();
        assert_eq!(routes, ["release"]);
        assert_eq!(guest.total, 100);
    }
    #[test]
    fn exact_slot_has_two_distinct_identity_namespaces_and_date_precision() {
        let recording = "00000000-0000-4000-8000-000000000022";
        let track = "00000000-0000-4000-8000-000000000033";
        let release = "00000000-0000-4000-8000-000000000044";
        let raw = json!({"id":release,"title":"Edition","date":"2026-03","media":[
            {"position":2,"track-count":1,"tracks":[{"position":1,"id":track,"title":"Track name","recording":{"title":"Recording name","id":recording}}]}]});
        let (slots, partial) = rows::tracks(&raw);
        assert!(!partial);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].disc_track, Some((2, 1)));
        assert_eq!(slots[0].link.id, recording);
        assert!(
            slots[0]
                .identities
                .contains(&(IdentityScheme::ReleaseTrackMbid, track.into()))
        );
        assert_eq!(
            rows::hit(Entity::Release, &raw)
                .unwrap()
                .release_date
                .as_deref(),
            Some("2026-03")
        );
        let mut bad = raw;
        bad["date"] = json!("2026-02-31");
        assert!(
            rows::hit(Entity::Release, &bad)
                .unwrap()
                .release_date
                .is_none()
        );
    }
    #[test]
    fn only_artist_credit_makes_a_group_part_of_the_main_discography() {
        let id = "00000000-0000-4000-8000-000000000001";
        let other = "00000000-0000-4000-8000-000000000002";
        let parent = Entity::Artist.link(id).unwrap();
        let data = json!({"release-group-count":3,"release-group-offset":0,"release-groups":[
            {"id":id,"title":"As credited", "artist-credit":[{"artist":{"id":id}}]},
            {"id":other,"title":"Collaboration", "artist-credit":[{"artist":{"id":other}}]},
            {"id":"00000000-0000-4000-8000-000000000003","title":"Missing credit"}]});
        let (rows, total) = browse(Entity::Artist, Entity::Group, &parent, &data, 0).unwrap();
        assert_eq!(total, 3);
        assert_eq!(
            rows.iter()
                .map(|(relation, _)| *relation)
                .collect::<Vec<_>>(),
            ["credited_group", "unverified_group", "unverified_group"]
        );
        assert!(browse(Entity::Artist, Entity::Group, &parent, &data, 2).is_err());
        let appeared = json!({"release-count":1,"release-offset":0,"releases":[
            {"id":other,"title":"Various artists compilation","artist-credit":[{"artist":{"id":other}}]}]});
        assert_eq!(
            browse(Entity::Artist, Entity::Release, &parent, &appeared, 0)
                .unwrap()
                .0[0]
                .0,
            "appearance"
        );
    }
}
