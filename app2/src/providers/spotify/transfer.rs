use std::{
    io::Cursor,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageReader, Limits, codecs::jpeg::JpegEncoder, imageops::FilterType};
use serde_json::{Value, json};

use crate::{
    model::{
        Media, ObjectKind,
        reference::{valid_id, valid_playlist_id},
    },
    providers::{
        ErrorKind, ProviderError, Session,
        transfer::{self, PlaylistContent, TransferPlaylist, TransferTrack},
        transport::{
            agent, artwork_url, check_cancelled, field, invalid_response, is_public_artwork_url,
        },
    },
};

use super::{PROVIDER, api_url, collection::tracks, library_access_token};

const PLAYLIST_FIELDS: &str =
    "id,name,description,images,public,owner(id),snapshot_id,items(total),tracks(total)";
const MAX_COVER_BYTES: usize = 256_000;

pub(in crate::providers) fn playlist_call<T>(
    cancelled: &AtomicBool,
    mut request: impl FnMut() -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut attempt = 0;
    loop {
        check_cancelled(cancelled)?;
        let result = request();
        #[cfg(test)]
        if let Err(ProviderError {
            kind: ErrorKind::RateLimited { retry_at },
            ..
        }) = &result
        {
            eprintln!(
                "Spotify Web API playlist attempt {} cooldown {:?}",
                attempt + 1,
                retry_at.saturating_duration_since(Instant::now())
            );
        }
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

fn check_source(cancelled: &AtomicBool) -> Result<(), ProviderError> {
    check_cancelled(cancelled)?;
    super::rate_limit::COLLECTION.check_collection()?;
    if let Some(seconds) = transfer::spotify_cooldown_seconds() {
        let retry_at = Instant::now() + Duration::from_secs(seconds);
        return Err(ProviderError::new(
            ErrorKind::RateLimited { retry_at },
            crate::trf!("transfer.spotify-cooldown", seconds),
        ));
    }
    Ok(())
}

pub(in crate::providers) fn source_playlists(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferPlaylist>, ProviderError> {
    if !tracks::enabled(&session.credentials) {
        return playlists(session, cancelled);
    }
    check_source(cancelled)?;
    tracks::run(
        &session.credentials,
        &session.profile,
        cancelled,
        async |sp| {
            check_source(cancelled)?;
            super::playlist::root_cards(sp, None, true).await
        },
    )
}

pub(in crate::providers) fn source_playlist(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<PlaylistContent, ProviderError> {
    if !tracks::enabled(&session.credentials) {
        return playlist(session, id, cancelled);
    }
    validate_playlist(id)?;
    check_source(cancelled)?;
    tracks::run(
        &session.credentials,
        &session.profile,
        cancelled,
        async |sp| {
            check_source(cancelled)?;
            super::playlist::source::read(sp, id).await
        },
    )
}

pub(in crate::providers) fn playlists(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferPlaylist>, ProviderError> {
    pages(session, "/v1/me/playlists", 50, cancelled, |row| {
        playlist_row(row, &session.profile.id)
    })
}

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

pub(in crate::providers) fn playlist(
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

pub(in crate::providers) fn create_playlist(
    session: &Session,
    title: &str,
    description: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<String, ProviderError> {
    let authorization = authorization(session, cancelled)?;
    if !super::playlist_write_scope(&session.credentials, Some(false))
        || !super::granted(&session.credentials, |scope| scope.read_private)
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

pub(in crate::providers) fn set_playlist_title(
    session: &Session,
    id: &str,
    title: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    update_playlist(session, id, json!({"name": title}), cancelled)
}

pub(in crate::providers) fn set_playlist_description(
    session: &Session,
    id: &str,
    description: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    update_playlist(session, id, json!({"description": description}), cancelled)
}

fn update_playlist(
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

pub(in crate::providers) fn set_playlist_cover(
    session: &Session,
    id: &str,
    url: &str,
    cancelled: &AtomicBool,
) -> Result<bool, ProviderError> {
    validate_playlist(id)?;
    if !super::granted(&session.credentials, |scope| scope.upload_image)
        || !is_public_artwork_url(url)
    {
        return Ok(false);
    }
    let authorization = authorization(session, cancelled)?;
    let mut response = transfer::request(PROVIDER, cancelled, || agent().get(url).call())?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(|error| crate::providers::transport::network(PROVIDER, error))?;
    check_cancelled(cancelled)?;
    let jpeg = cover_payload(&bytes)?;
    playlist_call(cancelled, || {
        transfer::request(PROVIDER, cancelled, || {
            agent()
                .put(api_url(&format!("/v1/playlists/{id}/images")))
                .header("Authorization", &authorization)
                .header("Content-Type", "image/jpeg")
                .send(jpeg.as_str())
        })
    })?;
    Ok(true)
}

pub(in crate::providers) fn append(
    session: &Session,
    id: &str,
    tracks: &[String],
    position: usize,
    cancelled: &AtomicBool,
) -> Result<Option<String>, ProviderError> {
    validate_playlist(id)?;
    let uris = track_uris(tracks)?;
    let authorization = authorization(session, cancelled)?;
    let data = playlist_call(cancelled, || {
        transfer::write_json(PROVIDER, cancelled, || {
            agent()
                .post(api_url(&format!("/v1/playlists/{id}/items")))
                .header("Authorization", &authorization)
                .send_json(json!({"uris": uris, "position": position}))
        })
    })?;
    field(&data, "snapshot_id")
        .map(Some)
        .ok_or_else(|| invalid_response(PROVIDER))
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

#[cfg(test)]
pub(in crate::providers) fn remove_temporary_playlist(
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

fn get(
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

fn pages<T>(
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
    loop {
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

fn track_row(row: &Value, is_local: bool) -> TransferTrack {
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

fn validate_playlist(id: &str) -> Result<(), ProviderError> {
    valid_playlist_id(PROVIDER, id)
        .then_some(())
        .ok_or_else(|| transfer::invalid_input(PROVIDER))
}

fn track_uris(tracks: &[String]) -> Result<Vec<String>, ProviderError> {
    tracks
        .iter()
        .map(|id| {
            if !valid_id(PROVIDER, ObjectKind::Track, id) {
                return Err(transfer::invalid_input(PROVIDER));
            }
            Ok(format!("spotify:track:{id}"))
        })
        .collect()
}

fn count(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

fn authorization(session: &Session, cancelled: &AtomicBool) -> Result<String, ProviderError> {
    let token = library_access_token(&session.credentials, &session.profile, cancelled)?;
    Ok(format!("Bearer {token}"))
}

fn cover_payload(bytes: &[u8]) -> Result<String, ProviderError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| invalid_response(PROVIDER))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| invalid_response(PROVIDER))?;
    for (size, quality) in [(640, 85), (480, 75), (320, 70)] {
        let resized = image.resize(size, size, FilterType::Triangle).into_rgb8();
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(&resized)
            .map_err(|_| invalid_response(PROVIDER))?;
        let payload = STANDARD.encode(bytes);
        if payload.len() <= MAX_COVER_BYTES {
            return Ok(payload);
        }
    }
    Err(invalid_response(PROVIDER))
}

#[cfg(test)]
mod tests;
