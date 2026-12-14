use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use serde_json::Value;
use ureq::Agent;
use url::Url;

use crate::{model::qualified_track_title, music::links::itunes_catalog::explicit_edition};

use super::{
    Album, Artist, LookupError, PublicLink, PublicMetadata, Result, Track, items, number,
    number_string, public_link, release, text, track_row, year,
};

pub(in crate::music::links) struct AppleCatalogDetail {
    pub(in crate::music::links) meta: PublicMetadata,
    pub(in crate::music::links) positions: Vec<(u32, u32)>,
    pub(in crate::music::links) partial: bool,
    pub(in crate::music::links) parents: Vec<(PublicLink, String)>,
}

impl AppleCatalogDetail {
    fn strict(mut self) -> PublicMetadata {
        if self.partial {
            self.meta.tracks.clear();
        }
        self.meta
    }
}

pub(in crate::music::links) fn apple_collection(
    agent: &Agent,
    link: &PublicLink,
    cancelled: &AtomicBool,
) -> Result<PublicMetadata> {
    apple_catalog_detail(agent, link, cancelled).map(AppleCatalogDetail::strict)
}

pub(in crate::music::links) fn apple_catalog_detail(
    agent: &Agent,
    link: &PublicLink,
    cancelled: &AtomicBool,
) -> Result<AppleCatalogDetail> {
    let url = Url::parse(&link.url).map_err(|_| LookupError::Unsupported)?;
    let region = url
        .path_segments()
        .and_then(|mut path| path.next())
        .ok_or(LookupError::Unsupported)?;
    let mut lookup = Url::parse_with_params(
        "https://itunes.apple.com/lookup",
        [
            ("id", link.id.as_str()),
            ("country", region),
            ("limit", "200"),
        ],
    )
    .map_err(|_| LookupError::Unsupported)?;
    let entity = match link.kind {
        Artist => Some("album"),
        Album => Some("song"),
        Track => None,
        _ => return Err(LookupError::Unsupported),
    };
    if let Some(entity) = entity {
        lookup.query_pairs_mut().append_pair("entity", entity);
    }
    let data = crate::music::links::itunes_catalog::request(agent, &lookup, cancelled)?;
    apple_catalog_result(&data, link, region).ok_or(LookupError::Missing)
}

fn apple_catalog_result(
    response: &Value,
    link: &PublicLink,
    region: &str,
) -> Option<AppleCatalogDetail> {
    let results = &response["results"];
    if link.kind == Track {
        let row = items(results).find(|row| {
            row["wrapperType"] == "track"
                && row["kind"] == "song"
                && number_string(&row["trackId"]).as_ref() == Some(&link.id)
        })?;
        let parents = apple_parents(row, region, true);
        return Some(AppleCatalogDetail {
            meta: PublicMetadata {
                title: text(&row["trackName"])?,
                artists: text(&row["artistName"]).into_iter().collect(),
                album: text(&row["collectionName"]),
                year: year(&row["releaseDate"]),
                duration: number(&row["trackTimeMillis"]),
                isrc: text(&row["isrc"]),
                version: explicit_edition(&row["trackExplicitness"]).map(str::to_owned),
                ..PublicMetadata::default()
            },
            positions: Vec::new(),
            parents,
            partial: false,
        });
    }
    if link.kind == Artist {
        let artist = items(results).find(|row| {
            row["wrapperType"] == "artist"
                && number_string(&row["artistId"]).as_ref() == Some(&link.id)
        })?;
        let mut ids = std::collections::HashSet::new();
        let releases: Vec<_> = items(results)
            .filter(|row| {
                row["wrapperType"] == "collection"
                    && row["collectionType"] == "Album"
                    && number_string(&row["artistId"]).as_ref() == Some(&link.id)
            })
            .filter_map(|row| {
                let id = number_string(&row["collectionId"])?;
                let url = format!("https://music.apple.com/{region}/album/{id}");
                if !ids.insert(id.clone()) {
                    return None;
                }
                Some(release(
                    "apple-music",
                    id,
                    url,
                    text(&row["collectionName"])?,
                    text(&row["artworkUrl100"]),
                ))
            })
            .collect();
        let returned = items(results)
            .filter(|row| row["wrapperType"] == "collection")
            .count();
        let partial = items(results).count() >= 200 || releases.len() != returned;
        return Some(AppleCatalogDetail {
            meta: PublicMetadata {
                title: text(&artist["artistName"])?,
                releases,
                ..PublicMetadata::default()
            },
            positions: Vec::new(),
            parents: Vec::new(),
            partial,
        });
    }
    let album = items(results).find(|row| {
        row["wrapperType"] == "collection"
            && row["collectionType"] == "Album"
            && number_string(&row["collectionId"]).as_ref() == Some(&link.id)
    })?;
    let title = text(&album["collectionName"])?;
    let mut slots = BTreeMap::new();
    let mut partial = false;
    let mut disc_count = number(&album["discCount"]);
    for row in items(results).filter(|row| {
        row["wrapperType"] == "track"
            && row["kind"] == "song"
            && number_string(&row["collectionId"]).as_ref() == Some(&link.id)
    }) {
        if let Some(declared) = number(&row["discCount"]) {
            partial |= *disc_count.get_or_insert(declared) != declared;
        }
        let Some(position) = number(&row["discNumber"])
            .filter(|n| *n > 0)
            .zip(number(&row["trackNumber"]).filter(|n| *n > 0))
        else {
            partial = true;
            continue;
        };
        let candidate = (|| {
            Some(track_row(
                row["trackId"].as_u64().filter(|id| *id != 0)?.to_string(),
                qualified_track_title(
                    &text(&row["trackName"])?,
                    explicit_edition(&row["trackExplicitness"]),
                ),
                text(&row["artistName"])?,
                Vec::new(),
                number(&row["trackTimeMillis"]).map(|value| value / 1_000),
            ))
        })();
        partial |= candidate.is_none();
        match slots.entry(position) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(candidate);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                partial = true;
                if slot.get() != &candidate {
                    slot.insert(None);
                }
            }
        }
    }
    let (positions, tracks): (Vec<_>, Vec<_>) = slots
        .into_iter()
        .filter_map(|(position, track)| Some((position, track?)))
        .unzip();
    partial |= number(&album["trackCount"]).is_none_or(|n| n as usize != tracks.len());
    partial |= !complete_positions(&positions, disc_count);
    let parents = apple_parents(album, region, false);
    Some(AppleCatalogDetail {
        meta: PublicMetadata {
            single: title.ends_with(" - Single"),
            title,
            artists: text(&album["artistName"]).into_iter().collect(),
            year: year(&album["releaseDate"]),
            barcode: text(&album["upc"]),
            version: explicit_edition(&album["collectionExplicitness"]).map(str::to_owned),
            artwork: text(&album["artworkUrl100"]),
            tracks,
            ..PublicMetadata::default()
        },
        positions,
        partial,
        parents,
    })
}

fn complete_positions(positions: &[(u32, u32)], declared_discs: Option<u32>) -> bool {
    let (mut disc, mut track) = (0u32, 0u32);
    for &(next_disc, next_track) in positions {
        let consecutive = if next_disc == disc {
            track.checked_add(1) == Some(next_track)
        } else {
            disc.checked_add(1) == Some(next_disc) && next_track == 1
        };
        if !consecutive {
            return false;
        }
        (disc, track) = (next_disc, next_track);
    }
    disc > 0 && declared_discs.is_none_or(|declared| declared == disc)
}

fn apple_parents(row: &Value, region: &str, album: bool) -> Vec<(PublicLink, String)> {
    let mut parents = Vec::new();
    for (path, id, label) in [
        ("artist", "artistId", "artistName"),
        ("album", "collectionId", "collectionName"),
    ] {
        if path == "album" && !album {
            continue;
        }
        if let Some(id) = row[id].as_u64().filter(|n| *n != 0)
            && let Some(title) = text(&row[label])
            && let Some(link) =
                public_link(&format!("https://music.apple.com/{region}/{path}/{id}"))
        {
            parents.push((link, title));
        }
    }
    parents
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn incomplete_disc_cannot_be_used_as_edition_evidence() {
        let link = public_link("https://music.apple.com/fr/album/1234").unwrap();
        let mut response = json!({"results": [
            {"wrapperType":"collection", "collectionType":"Album", "collectionId":1234,
                "collectionName":"Album", "artistName":"Artist", "trackCount":1},
            {"wrapperType":"track", "kind":"song", "collectionId":1234, "trackId":3,
                "discNumber":1, "trackNumber":1, "trackName":"Track", "artistName":"Artist",
                "trackTimeMillis":207900}
        ]});
        assert_eq!(
            apple_catalog_result(&response, &link, "fr")
                .unwrap()
                .strict()
                .tracks[0]
                .duration,
            Some(207)
        );
        response["results"][0]["trackCount"] = json!(3);
        response["results"][1]["discNumber"] = json!(2);
        let mut first = response["results"][1].clone();
        first["discNumber"] = json!(1);
        first["trackName"] = json!("Opening");
        response["results"].as_array_mut().unwrap().push(first);
        let detail = apple_catalog_result(&response, &link, "fr").unwrap();
        assert!(detail.partial);
        assert_eq!(detail.positions, [(1, 1), (2, 1)]);
        assert_eq!(detail.meta.tracks[0].title, "Opening");
        assert!(
            apple_catalog_result(&response, &link, "fr")
                .unwrap()
                .strict()
                .tracks
                .is_empty()
        );
    }

    #[test]
    fn ambiguous_apple_slots_never_choose_a_recording_by_response_order() {
        let link = public_link("https://music.apple.com/fr/album/1234").unwrap();
        let album = json!({"wrapperType":"collection", "collectionType":"Album",
            "collectionId":1234, "collectionName":"Set", "trackCount":3});
        let track = |id, disc, position| {
            json!({"wrapperType":"track", "kind":"song",
            "collectionId":1234, "trackId":id, "trackName":"Song", "artistName":"Artist",
            "discNumber":disc, "trackNumber":position})
        };
        let repeated = track(7, 1, 1);
        let mut malformed = track(8, 2, 1);
        malformed["trackName"] = Value::Null;
        for conflict in [track(99, 2, 1), malformed] {
            let mut rows = vec![
                album.clone(),
                repeated.clone(),
                repeated.clone(),
                track(8, 2, 1),
                conflict,
                track(8, 2, 1),
                track(7, 3, 1),
            ];
            for _ in 0..2 {
                let response = json!({"results":rows});
                let detail = apple_catalog_result(&response, &link, "fr").unwrap();
                assert!(detail.partial);
                assert_eq!(detail.positions, [(1, 1), (3, 1)]);
                assert_eq!(detail.meta.tracks.len(), 2);
                assert!(detail.meta.tracks.iter().all(|track| track.id == "7"));
                assert!(detail.strict().tracks.is_empty());
                rows.reverse();
            }
        }
    }

    #[test]
    fn apple_track_count_cannot_prove_missing_slots_or_discs() {
        let link = public_link("https://music.apple.com/fr/album/1234").unwrap();
        let response = |second: (u32, u32), discs: Option<u32>| {
            json!({"results": [
                {"wrapperType":"collection", "collectionType":"Album", "collectionId":1234,
                    "collectionName":"Set", "trackCount":2},
                {"wrapperType":"track", "kind":"song", "collectionId":1234, "trackId":7,
                    "trackName":"Opening", "artistName":"Artist", "discNumber":1, "trackNumber":1,
                    "discCount":discs},
                {"wrapperType":"track", "kind":"song", "collectionId":1234, "trackId":8,
                    "trackName":"Next", "artistName":"Artist", "discNumber":second.0,
                    "trackNumber":second.1}
            ]})
        };
        for (next_slot, declared_discs) in [((1, 3), None), ((3, 1), None), ((2, 1), Some(3))] {
            let detail =
                apple_catalog_result(&response(next_slot, declared_discs), &link, "fr").unwrap();
            assert!(detail.partial);
            assert_eq!(detail.positions, [(1, 1), next_slot]);
            assert_eq!(detail.meta.tracks.len(), 2);
            assert!(detail.strict().tracks.is_empty());
        }

        for declared_discs in [None, Some(2)] {
            let detail =
                apple_catalog_result(&response((2, 1), declared_discs), &link, "fr").unwrap();
            assert!(!detail.partial);
            assert_eq!(detail.strict().tracks.len(), 2);
        }
    }
}
