use super::{
    PROVIDER, api_url,
    collection::tracks,
    playlist::{
        track_uris,
        web::{authorization, get, pages, track_row},
    },
};
use crate::providers::{
    ProviderError, Session,
    transfer::{self, TransferTrack},
    transport::{agent, invalid_response},
};
use serde_json::Value;
use std::sync::atomic::AtomicBool;

pub(in crate::providers) fn likes(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferTrack>, ProviderError> {
    if tracks::enabled(&session.credentials) {
        return tracks::fresh_likes(&session.credentials, &session.profile, cancelled);
    }
    pages(session, "/v1/me/tracks", 50, cancelled, |row| {
        Ok(track_row(&row["track"], false))
    })
}

pub(in crate::providers) fn search(
    session: &Session,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferTrack>, ProviderError> {
    if tracks::enabled(&session.credentials) {
        return crate::providers::transport::with_budget(
            PROVIDER,
            crate::providers::transport::current_priority(),
            Some(cancelled),
            || {
                tracks::run(
                    &session.credentials,
                    &session.profile,
                    cancelled,
                    async |sp| {
                        let result = super::pathfinder::search(sp, query).await?;
                        let items = result["searchV2"]["tracksV2"]["items"]
                            .as_array()
                            .ok_or_else(|| invalid_response(PROVIDER))?;
                        let mut ids = Vec::new();
                        for entry in items {
                            if let Some(id) = entry
                                .pointer("/item/data/uri")
                                .or_else(|| entry.pointer("/data/uri"))
                                .and_then(Value::as_str)
                                .and_then(super::playlist::track_id)
                                && !ids.contains(&id)
                            {
                                ids.push(id)
                            }
                            if ids.len() == 10 {
                                break;
                            }
                        }
                        tracks::metadata(sp, &ids, false).await
                    },
                )
            },
        )?;
    }
    let data = get(
        session,
        "/v1/search",
        &[("q", query), ("type", "track"), ("limit", "10")],
        cancelled,
    )?;
    let tracks = data["tracks"]["items"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    Ok(tracks
        .iter()
        .map(|row| track_row(row, false))
        .filter(|track| track.id.is_some())
        .collect())
}

pub(in crate::providers) fn save_likes(
    session: &Session,
    tracks: &[String],
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if tracks::enabled(&session.credentials) {
        return tracks::change(
            &session.credentials,
            &session.profile,
            tracks,
            true,
            cancelled,
        );
    }
    let uris = track_uris(tracks)?.join(",");
    let authorization = authorization(session, cancelled)?;
    transfer::request(PROVIDER, cancelled, || {
        agent()
            .put(api_url("/v1/me/library"))
            .query("uris", uris)
            .header("Authorization", authorization)
            .send_empty()
    })?;
    Ok(())
}
