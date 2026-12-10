use std::sync::atomic::AtomicBool;

use serde_json::Value;
use ureq::Agent;
use url::Url;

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
    let mut seen = std::collections::HashSet::new();
    let mut duplicate_slot = false;
    let mut tracks: Vec<_> = items(results)
        .filter(|row| {
            row["wrapperType"] == "track"
                && row["kind"] == "song"
                && number_string(&row["collectionId"]).as_ref() == Some(&link.id)
        })
        .filter_map(|row| {
            let order = (
                number(&row["discNumber"]).filter(|n| *n > 0)?,
                number(&row["trackNumber"]).filter(|n| *n > 0)?,
            );
            let track = track_row(
                number_string(&row["trackId"])?,
                text(&row["trackName"])?,
                text(&row["artistName"])?,
                Vec::new(),
                number(&row["trackTimeMillis"]).map(|value| value / 1_000),
            );
            if !seen.insert(order) {
                duplicate_slot = true;
                return None;
            }
            Some((order, track))
        })
        .collect();
    tracks.sort_by_key(|(order, _)| *order);
    let partial =
        duplicate_slot || number(&album["trackCount"]).is_none_or(|n| n as usize != tracks.len());
    let (positions, tracks) = tracks.into_iter().unzip();
    let parents = apple_parents(album, region, false);
    Some(AppleCatalogDetail {
        meta: PublicMetadata {
            single: title.ends_with(" - Single"),
            title,
            artists: text(&album["artistName"]).into_iter().collect(),
            year: year(&album["releaseDate"]),
            barcode: text(&album["upc"]),
            artwork: text(&album["artworkUrl100"]),
            tracks,
            ..PublicMetadata::default()
        },
        positions,
        partial,
        parents,
    })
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
}
