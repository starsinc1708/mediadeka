use super::{CatalogHit, CatalogSource};
use crate::{
    model::{ObjectKind, PublicLink, SearchQuery, normalized_search},
    music::{
        artist::edition_title_markers,
        identity::{IdentityScheme, VersionMarker, normalize_identity_value, version_markers},
    },
};

pub(super) fn clean(item: CatalogHit, source: CatalogSource) -> Option<CatalogHit> {
    clean_with_tracklist_limit(item, source, super::pages::DETAIL_LIMIT)
}
pub(super) fn clean_with_tracklist_limit(
    mut item: CatalogHit,
    source: CatalogSource,
    limit: usize,
) -> Option<CatalogHit> {
    if CatalogSource::from_link(&item.link) != Some(source)
        || item.title.trim().is_empty()
        || item.title.len() > 1024
    {
        return None;
    }
    item.canonical = None;
    item.artists.truncate(32);
    item.artists.retain(|v| !v.is_empty() && v.len() <= 1024);
    item.identities.truncate(24);
    item.identities = item
        .identities
        .into_iter()
        .filter_map(|(scheme, v)| normalize_identity_value(scheme, &v).map(|id| (scheme, id)))
        .collect();
    item.identities.sort();
    item.identities.dedup();
    item.sources.truncate(12);
    item.sources
        .retain(|link| link.kind == item.link.kind && CatalogSource::from_link(link).is_some());
    item.tracklist.truncate(limit);
    item.tracklist.retain(|v| !v.is_empty() && v.len() <= 1024);
    item.album = item.album.filter(|v| v.len() <= 1024);
    item.edition = item.edition.filter(|v| v.len() <= 1024);
    item.artwork = item.artwork.filter(|v| {
        if v.len() > 2048 {
            return false;
        }
        let Some(url) = crate::model::parse_https(v, None) else {
            return false;
        };
        if url.query().is_some() {
            return false;
        }
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        let allowed: &[&str] = match source {
            CatalogSource::MusicBrainz => &["coverartarchive.org"],
            CatalogSource::ITunes => &["mzstatic.com"],
            CatalogSource::Deezer => &["dzcdn.net", "deezer.com"],
            CatalogSource::Discogs => &[],
            CatalogSource::Lidarr => &["coverartarchive.org"],
        };
        allowed
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
    });
    Some(item)
}

pub(super) fn grouped(link: &PublicLink) -> bool {
    (link.platform == "musicbrainz"
        && link
            .url
            .starts_with("https://musicbrainz.org/release-group/"))
        || (link.platform == "discogs" && link.id.starts_with("master:"))
}

pub(super) fn same(a: &CatalogHit, b: &CatalogHit) -> bool {
    if a.link.kind != b.link.kind || grouped(&a.link) != grouped(&b.link) {
        return false;
    }
    if a.sources.is_empty()
        && b.sources.is_empty()
        && !a.link.same_address(&b.link)
        && (a.canonical.is_none() || b.canonical.is_none())
        && (a.identities.is_empty() || b.identities.is_empty())
    {
        return false;
    }
    if a.link.kind != ObjectKind::Artist {
        let version = |hit: &CatalogHit| {
            let mut markers = edition_title_markers(&hit.title);
            if let Some(edition) = &hit.edition {
                markers.extend(version_markers(edition));
            }
            markers
        };
        let left = version(a);
        if left != version(b)
            || (left.contains(&VersionMarker::Clean) && left.contains(&VersionMarker::Explicit))
        {
            return false;
        }
    }
    if a.canonical
        .as_ref()
        .zip(b.canonical.as_ref())
        .is_some_and(|(x, y)| x != y)
    {
        return false;
    }
    let scheme = match a.link.kind {
        ObjectKind::Artist => IdentityScheme::ArtistMbid,
        ObjectKind::Track => IdentityScheme::RecordingMbid,
        ObjectKind::Album if grouped(&a.link) => IdentityScheme::ReleaseGroupMbid,
        ObjectKind::Album => IdentityScheme::ReleaseMbid,
        _ => return false,
    };
    let ids = |h: &CatalogHit, scheme: IdentityScheme| {
        h.identities
            .iter()
            .filter(|(k, _)| *k == scheme)
            .map(|(_, v)| v.clone())
            .collect::<Vec<_>>()
    };
    let (aids, bids) = (ids(a, scheme), ids(b, scheme));
    let same_mbid = !aids.is_empty() && aids == bids && aids.len() == 1;
    if !aids.is_empty() && !bids.is_empty() && !same_mbid {
        return false;
    }
    if a.link.kind == ObjectKind::Track {
        let left = ids(a, IdentityScheme::Isrc);
        let right = ids(b, IdentityScheme::Isrc);
        if !left.is_empty() && !right.is_empty() {
            if !left.iter().any(|id| right.contains(id)) {
                return false;
            }
            let matches = |x: &str, y: &str| {
                let key = normalized_search(x);
                !key.is_empty() && key == normalized_search(y)
            };
            if left.len() == 1
                && right.len() == 1
                && matches(&a.title, &b.title)
                && a.artists
                    .first()
                    .zip(b.artists.first())
                    .is_some_and(|(x, y)| matches(x, y))
                && a.album
                    .as_deref()
                    .zip(b.album.as_deref())
                    .is_some_and(|(x, y)| matches(x, y))
                && a.year.zip(b.year).is_none_or(|(x, y)| x == y)
            {
                return true;
            }
        }
    }
    same_mbid
        || (a.canonical.is_some() && a.canonical == b.canonical)
        || std::iter::once(&a.link).chain(a.sources.iter()).any(|x| {
            std::iter::once(&b.link)
                .chain(b.sources.iter())
                .any(|y| x.same_address(y) && grouped(x) == grouped(y))
        })
}

pub(super) fn merge(winner: &mut CatalogHit, other: CatalogHit) {
    if winner.artwork.is_none() {
        winner.artwork = other.artwork;
    }
    winner.year = winner.year.or(other.year);
    winner.release_kind = winner.release_kind.or(other.release_kind);
    winner.via_lidarr |= other.via_lidarr;
    winner.lidarr_managed |= other.lidarr_managed;
    for link in std::iter::once(other.link).chain(other.sources) {
        if !winner.link.same_address(&link) && !winner.sources.iter().any(|x| x.same_address(&link))
        {
            winner.sources.push(link);
        }
    }
    winner.canonical = winner.canonical.take().or(other.canonical);
    for id in other.identities {
        if !winner.identities.contains(&id) {
            winner.identities.push(id);
        }
    }
}

pub(super) fn aggregate(rows: Vec<(usize, CatalogHit)>, terms: &SearchQuery) -> Vec<CatalogHit> {
    let mut ranked: Vec<_> = rows
        .into_iter()
        .map(|(index, item)| {
            let title = SearchQuery::parse(&item.title);
            let exact = title.as_ref().is_some_and(|t| {
                t.key() == terms.key()
                    || item.link.kind == ObjectKind::Artist
                        && t.key().replace(' ', "") == terms.key().replace(' ', "")
            });
            let index_text =
                normalized_search(&format!("{} {}", item.title, item.artists.join(" ")));
            let relevance = if exact {
                0
            } else if terms.matches_index(&index_text) {
                1
            } else {
                2
            };
            ((relevance, item.via_lidarr, index), item)
        })
        .collect();
    let mut owners = std::collections::BTreeMap::new();
    for (_, hit) in &ranked {
        if hit.link.kind == ObjectKind::Artist && hit.link.platform == "musicbrainz" {
            for link in &hit.sources {
                let owner = owners
                    .entry((link.platform.clone(), link.id.clone()))
                    .or_insert(Some(hit.link.id.clone()));
                if owner.as_ref() != Some(&hit.link.id) {
                    *owner = None;
                }
            }
        }
    }
    for (_, hit) in &mut ranked {
        if hit.link.kind == ObjectKind::Artist {
            hit.sources.retain(|link| {
                !matches!(
                    owners.get(&(link.platform.clone(), link.id.clone())),
                    Some(None)
                )
            });
        }
    }
    ranked.sort_by_key(|(score, item)| {
        (
            item.link.kind == ObjectKind::Artist && item.link.platform != "musicbrainz",
            *score,
        )
    });
    let mut result = Vec::new();
    for (score, item) in ranked {
        if let Some((best, row)) = result.iter_mut().find(|(_, row)| same(row, &item)) {
            *best = std::cmp::min(*best, score);
            merge(row, item);
        } else {
            result.push((score, item));
        }
    }
    result.sort_by_key(|(score, hit)| {
        let linked_artist = hit.link.kind == ObjectKind::Artist && !hit.sources.is_empty();
        (score.0, !linked_artist, score.1, score.2)
    });
    result.into_iter().take(80).map(|(_, item)| item).collect()
}
