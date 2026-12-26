use std::sync::atomic::AtomicBool;

use url::Url;

use crate::{
    model::{ObjectKind, PublicLink},
    music::{
        identity::normalize_mbid,
        independent::{CatalogError, CatalogHit, CatalogResult},
        links::http,
    },
};

const ALGORITHM: &str =
    "session_based_days_9000_session_300_contribution_5_threshold_15_limit_50_skip_30";

pub(in crate::music) fn similar(
    seed: &PublicLink,
    stop: &AtomicBool,
) -> CatalogResult<Vec<CatalogHit>> {
    let id = normalize_mbid(&seed.id).ok_or(CatalogError::Missing)?;
    let (api, param) = match seed.kind {
        ObjectKind::Artist => (
            "https://labs.api.listenbrainz.org/similar-artists/json",
            "artist_mbids",
        ),
        ObjectKind::Track => (
            "https://labs.api.listenbrainz.org/similar-recordings/json",
            "recording_mbids",
        ),
        _ => return Err(CatalogError::Missing),
    };
    let url = Url::parse_with_params(api, [(param, id.as_str()), ("algorithm", ALGORITHM)])
        .map_err(|_| CatalogError::Unavailable)?;
    let rows = http::json(&http::client(), url.as_str(), stop).map_err(|error| match error {
        http::LookupError::Cancelled => CatalogError::Cancelled,
        http::LookupError::Temporary(delay) => CatalogError::Temporary(delay),
        http::LookupError::Missing => CatalogError::Missing,
        http::LookupError::Unsupported => CatalogError::Unavailable,
    })?;
    parse(&rows, seed.kind, &id)
}

fn parse(
    rows: &serde_json::Value,
    kind: ObjectKind,
    reference: &str,
) -> CatalogResult<Vec<CatalogHit>> {
    let (entity, key, title) = if kind == ObjectKind::Artist {
        ("artist", "artist_mbid", "name")
    } else {
        ("recording", "recording_mbid", "recording_name")
    };
    let mut seen = std::collections::BTreeSet::new();
    Ok(rows
        .as_array()
        .ok_or(CatalogError::Unavailable)?
        .iter()
        .filter_map(|row| {
            let id = normalize_mbid(row[key].as_str()?)?;
            let name = row[title].as_str()?.trim();
            if name.is_empty()
                || name.len() > 1024
                || id == reference
                || normalize_mbid(row["reference_mbid"].as_str()?)? != reference
                || !seen.insert(id.clone())
            {
                return None;
            }
            let mut hit = CatalogHit::new(
                PublicLink {
                    platform: "musicbrainz".into(),
                    kind,
                    url: format!("https://musicbrainz.org/{entity}/{id}"),
                    id,
                },
                name.to_owned(),
            );
            if kind == ObjectKind::Track {
                hit.artists = super::metadata::text(&row["artist_credit_name"])
                    .into_iter()
                    .collect();
                hit.album = super::metadata::text(&row["release_name"]);
                hit.artwork = row["caa_release_mbid"]
                    .as_str()
                    .and_then(normalize_mbid)
                    .map(|id| format!("https://coverartarchive.org/release/{id}/front-250"));
            }
            Some(hit)
        })
        .take(8)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn discovery_neighbors_require_the_correct_seed() {
        let seed = "494e8d09-f85b-4543-892f-a5096aed1cd4";
        let other = "611700cf-27f0-4dc9-ae80-c513a767853e";
        let good = json!({"artist_mbid":other,"reference_mbid":seed,"name":"Michael"});
        let rows = json!([{"artist_mbid":seed,"reference_mbid":seed,"name":"Self"},
        {"artist_mbid":other,"reference_mbid":other,"name":"Wrong"},good,good]);
        let hits = parse(&rows, ObjectKind::Artist, seed).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Michael");
        assert!(
            parse(&json!([]), ObjectKind::Artist, seed)
                .unwrap()
                .is_empty()
        );
        let recordings = json!([{"reference_mbid":seed,"recording_mbid":other,"artist_credit_name":"Band","recording_name":"Song","caa_release_mbid":other}]);
        let tracks = parse(&recordings, ObjectKind::Track, seed).unwrap();
        assert_eq!(tracks[0].artists, ["Band"]);
        assert_eq!(tracks[0].artwork_source(), Some("Cover Art Archive"));
    }
}
