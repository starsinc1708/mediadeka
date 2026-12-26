use std::sync::atomic::AtomicBool;

use url::Url;

use crate::music::{identity::normalize_mbid, links::http};

const API: &str = "https://labs.api.listenbrainz.org/similar-artists/json";
const ALGORITHM: &str =
    "session_based_days_9000_session_300_contribution_5_threshold_15_limit_50_skip_30";

pub(in crate::music) struct SimilarArtist {
    pub(in crate::music) mbid: String,
    pub(in crate::music) name: String,
}

pub(in crate::music) fn similar_artists(
    mbid: &str,
    limit: usize,
    stop: &AtomicBool,
) -> Vec<SimilarArtist> {
    let Some(reference) = normalize_mbid(mbid) else {
        return Vec::new();
    };
    let Ok(url) = Url::parse_with_params(
        API,
        [
            ("artist_mbids", reference.as_str()),
            ("algorithm", ALGORITHM),
        ],
    ) else {
        return Vec::new();
    };
    let Ok(rows) = http::json(&http::client(), url.as_str(), stop) else {
        return Vec::new();
    };
    let mut seen = std::collections::BTreeSet::new();
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let artist_mbid = normalize_mbid(row["artist_mbid"].as_str()?)?;
            let name = row["name"].as_str()?.trim();
            if name.is_empty()
                || artist_mbid == reference
                || row["reference_mbid"]
                    .as_str()
                    .and_then(normalize_mbid)
                    .is_some_and(|value| value != reference)
                || !seen.insert(artist_mbid.clone())
            {
                return None;
            }
            Some(SimilarArtist {
                mbid: artist_mbid,
                name: name.to_owned(),
            })
        })
        .take(limit)
        .collect()
}
