use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use super::{track_uris, validate_playlist};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{
    model::{
        Media, ObjectKind,
        reference::{valid_id, valid_playlist_id},
    },
    providers::{
        ErrorKind, ProviderError, Session,
        transfer::{self, PlaylistContent, TransferPlaylist, TransferTrack},
        transport::{agent, artwork_url, check_cancelled, field, invalid_response},
    },
};

use super::super::{PROVIDER, api_url, library_access_token};

const PLAYLIST_FIELDS: &str =
    "id,name,description,images,public,owner(id),snapshot_id,items(total),tracks(total)";

pub(super) fn playlist_call<T>(
    cancelled: &AtomicBool,
    mut request: impl FnMut() -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut attempt = 0;
    loop {
        check_cancelled(cancelled)?;
        let result = request();
        match result {
            Err(error) if attempt < 2 => {
                let ErrorKind::RateLimited { retry_at } = error.kind else {
                    return Err(error);
                };
                let Some(resume) = retry_at.checked_add(Duration::from_millis(500)) else {
                    return Err(error);
                };
                if resume > deadline {
                    return Err(error);
                }
                attempt += 1;
                crate::providers::transport::wait_for(
                    Some(cancelled),
                    resume.saturating_duration_since(Instant::now()),
                )?;
            }
            result => return result,
        }
    }
}

pub(super) fn writable(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferPlaylist>, ProviderError> {
    let rows = pages(session, "/v1/me/playlists", 50, cancelled, |row| {
        Ok((
            playlist_row(row, &session.profile.id)?,
            row["collaborative"] == true,
        ))
    })?;
    let mut output = Vec::new();
    for (card, collaborative) in rows {
        if super::super::playlist_write_scope(&session.credentials, card.private.map(|v| !v))
            && (card.owned || (collaborative && can_write(session, &card.id, cancelled)?))
        {
            output.push(card);
        }
    }
    Ok(output)
}

pub(super) fn can_write(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    let data = match get(
        session,
        &format!("/v1/playlists/{id}"),
        &[("fields", "owner(id),public,collaborative,items(total)")],
        cancelled,
    ) {
        Err(err) if matches!(err.kind, ErrorKind::Rejected | ErrorKind::Unavailable) => {
            return Ok(false);
        }
        data => data?,
    };
    Ok(
        super::super::playlist_write_scope(&session.credentials, data["public"].as_bool())
            && (data["owner"]["id"].as_str() == Some(&session.profile.id)
                || (data["collaborative"] == true && data["items"]["total"].is_u64())),
    )
}

pub(super) fn playlists(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferPlaylist>, ProviderError> {
    pages(session, "/v1/me/playlists", 50, cancelled, |row| {
        playlist_row(row, &session.profile.id)
    })
}

pub(super) fn playlist(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<PlaylistContent, ProviderError> {
    validate_playlist(id)?;
    let path = format!("/v1/playlists/{id}");
    let meta = get(session, &path, &[("fields", PLAYLIST_FIELDS)], cancelled)?;
    let mut playlist = playlist_row(&meta, &session.profile.id)?;
    if playlist.id != id {
        return Err(invalid_response(PROVIDER));
    }
    let revision = field(&meta, "snapshot_id").ok_or_else(|| invalid_response(PROVIDER))?;
    if playlist.track_count == Some(0) {
        return Ok(PlaylistContent {
            playlist,
            tracks: Vec::new(),
            revision: Some(revision),
        });
    }
    let tracks = match pages(session, &format!("{path}/items"), 100, cancelled, |row| {
        let item = row
            .get("item")
            .or_else(|| row.get("track"))
            .unwrap_or(&Value::Null);
        Ok(track_row(item, row["is_local"] == true))
    }) {
        Ok(tracks) => {
            let after = get(session, &path, &[("fields", "snapshot_id")], cancelled)?;
            if field(&after, "snapshot_id").as_deref() != Some(&revision)
                || playlist
                    .track_count
                    .is_some_and(|count| count != tracks.len())
            {
                return Err(ProviderError::new(
                    ErrorKind::InvalidResponse,
                    crate::tr!("provider.spotify.playlist-changed"),
                ));
            }
            tracks
        }
        Err(error)
            if !playlist.owned
                && matches!(error.kind, ErrorKind::Rejected | ErrorKind::Unavailable) =>
        {
            let original = crate::providers::read_playlist(
                PROVIDER,
                Some(&session.credentials),
                id,
                cancelled,
            )?;
            playlist.artwork = playlist.artwork.or(original.artwork);
            original
                .tracks
                .into_iter()
                .map(|row| TransferTrack {
                    id: match row.media {
                        Some(Media::Provider { id, .. }) => Some(id),
                        _ => None,
                    },
                    title: row.title,
                    artists: row.artists,
                    album: row.album,
                    duration_ms: row.duration.map(|seconds| u64::from(seconds) * 1000),
                    artwork: row.artwork,
                    ..Default::default()
                })
                .collect()
        }
        Err(error) => return Err(error),
    };
    playlist.track_count = Some(tracks.len());
    Ok(PlaylistContent {
        playlist,
        tracks,
        revision: Some(revision),
    })
}

pub(super) fn create_playlist(
    session: &Session,
    title: &str,
    description: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<String, ProviderError> {
    let authorization = authorization(session, cancelled)?;
    if !super::super::playlist_write_scope(&session.credentials, Some(false))
        || !super::super::granted(&session.credentials, |scope| scope.read_private)
    {
        return Err(crate::providers::playlist_edit::write_denied());
    }
    let mut body = json!({"name": title, "public": false});
    if let Some(description) = description {
        body["description"] = json!(description);
    }
    let data = playlist_call(cancelled, || {
        transfer::write_json(PROVIDER, cancelled, || {
            agent()
                .post(api_url("/v1/me/playlists"))
                .header("Authorization", &authorization)
                .send_json(&body)
        })
    })?;
    playlist_id(&data).ok_or_else(|| invalid_response(PROVIDER))
}

pub(super) fn update_playlist(
    session: &Session,
    id: &str,
    body: Value,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    validate_playlist(id)?;
    let authorization = authorization(session, cancelled)?;
    playlist_call(cancelled, || {
        transfer::request(PROVIDER, cancelled, || {
            agent()
                .put(api_url(&format!("/v1/playlists/{id}")))
                .header("Authorization", &authorization)
                .send_json(&body)
        })
    })?;
    Ok(())
}

pub(super) fn upload(
    session: &Session,
    id: &str,
    jpeg: &[u8],
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let authorization = authorization(session, cancelled)?;
    let jpeg = STANDARD.encode(jpeg);
    playlist_call(cancelled, || {
        transfer::request(PROVIDER, cancelled, || {
            agent()
                .put(api_url(&format!("/v1/playlists/{id}/images")))
                .header("Authorization", &authorization)
                .header("Content-Type", "image/jpeg")
                .send(jpeg.as_str())
        })
    })?;
    Ok(())
}

pub(super) fn append(
    session: &Session,
    id: &str,
    tracks: &[String],
    position: usize,
    cancelled: &AtomicBool,
) -> Result<Option<String>, ProviderError> {
    validate_playlist(id)?;
    let uris = track_uris(tracks)?;
    let authorization = authorization(session, cancelled)?;
    let data = transfer::write_json(PROVIDER, cancelled, || {
        agent()
            .post(api_url(&format!("/v1/playlists/{id}/items")))
            .header("Authorization", &authorization)
            .send_json(json!({"uris": uris, "position": position}))
    })?;
    field(&data, "snapshot_id")
        .map(Some)
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(super) fn delete(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    validate_playlist(id)?;
    let authorization = authorization(session, cancelled)?;
    playlist_call(cancelled, || {
        transfer::request(PROVIDER, cancelled, || {
            agent()
                .delete(api_url("/v1/me/library"))
                .query("uris", format!("spotify:playlist:{id}"))
                .header("Authorization", &authorization)
                .call()
        })
    })?;
    Ok(())
}

pub(in crate::providers::spotify) fn get(
    session: &Session,
    path: &str,
    query: &[(&str, &str)],
    cancelled: &AtomicBool,
) -> Result<Value, ProviderError> {
    let authorization = authorization(session, cancelled)?;
    let request = || {
        transfer::read_json(PROVIDER, cancelled, || {
            agent()
                .get(api_url(path))
                .query_pairs(query.iter().copied())
                .header("Authorization", &authorization)
                .call()
        })
    };
    if path == "/v1/me/playlists" || path.starts_with("/v1/playlists/") {
        playlist_call(cancelled, request)
    } else {
        request()
    }
}

pub(in crate::providers::spotify) fn pages<T>(
    session: &Session,
    path: &str,
    limit: u32,
    cancelled: &AtomicBool,
    parse: impl Fn(&Value) -> Result<T, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let limit = limit.to_string();
    collect_pages(
        path,
        |offset| {
            get(
                session,
                path,
                &[("limit", &limit), ("offset", &offset.to_string())],
                cancelled,
            )
        },
        parse,
    )
}

fn collect_pages<T>(
    path: &str,
    mut read: impl FnMut(usize) -> Result<Value, ProviderError>,
    parse: impl Fn(&Value) -> Result<T, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let mut result = Vec::new();
    let mut total = None;
    for _ in 0..crate::providers::collections::MAX_PAGES {
        let offset = result.len();
        let data = read(offset)?;
        let page_total = count(&data["total"]).ok_or_else(|| invalid_response(PROVIDER))?;
        let rows = data["items"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        if count(&data["offset"]) != Some(offset)
            || total.is_some_and(|total| total != page_total)
            || offset.saturating_add(rows.len()) > page_total
        {
            return Err(invalid_response(PROVIDER));
        }
        total = Some(page_total);
        for row in rows {
            result.push(parse(row)?);
        }
        match data.get("next") {
            Some(Value::Null) if result.len() == page_total => return Ok(result),
            Some(Value::String(next))
                if !rows.is_empty()
                    && result.len() < page_total
                    && next_offset(next, path) == Some(result.len()) => {}
            _ => return Err(invalid_response(PROVIDER)),
        }
    }
    Err(invalid_response(PROVIDER))
}

fn next_offset(next: &str, path: &str) -> Option<usize> {
    let next = url::Url::parse(next).ok()?;
    if next.path() != path {
        return None;
    }
    next.query_pairs().find_map(|(key, value)| {
        if key == "offset" {
            value.parse().ok()
        } else {
            None
        }
    })
}

fn playlist_row(row: &Value, user: &str) -> Result<TransferPlaylist, ProviderError> {
    Ok(TransferPlaylist {
        id: playlist_id(row).ok_or_else(|| invalid_response(PROVIDER))?,
        title: field(row, "name").ok_or_else(|| invalid_response(PROVIDER))?,
        description: field(row, "description"),
        artwork: images(&row["images"]),
        track_count: count(&row["items"]["total"]).or_else(|| count(&row["tracks"]["total"])),
        private: row["public"].as_bool().map(|public| !public),
        owned: row["owner"]["id"].as_str() == Some(user),
    })
}

pub(in crate::providers::spotify) fn track_row(row: &Value, is_local: bool) -> TransferTrack {
    let title = field(row, "name");
    let available = title.is_some()
        && !is_local
        && row["is_local"] != true
        && row["is_playable"] != false
        && row["type"].as_str().is_none_or(|kind| kind == "track");
    TransferTrack {
        id: available
            .then(|| field(row, "id").filter(|id| valid_id(PROVIDER, ObjectKind::Track, id)))
            .flatten(),
        title: title.unwrap_or_else(transfer::unavailable_title),
        artists: row["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| field(row, "name"))
            .collect(),
        album: field(&row["album"], "name"),
        duration_ms: row["duration_ms"].as_u64(),
        isrc: field(&row["external_ids"], "isrc"),
        artwork: images(&row["album"]["images"]),
        explicit: row["explicit"].as_bool(),
        ..Default::default()
    }
}

fn images(images: &Value) -> Option<String> {
    images
        .as_array()?
        .iter()
        .find_map(|image| artwork_url(PROVIDER, image["url"].as_str()?))
}

fn playlist_id(data: &Value) -> Option<String> {
    field(data, "id").filter(|id| valid_playlist_id(PROVIDER, id))
}

fn count(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

pub(in crate::providers::spotify) fn authorization(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<String, ProviderError> {
    let token = library_access_token(&session.credentials, &session.profile, cancelled)?;
    Ok(format!("Bearer {token}"))
}

#[cfg(test)]
mod tests;
