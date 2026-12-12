use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
};

use serde_json::{Value, json};

use crate::{
    model::{
        qualified_track_title,
        reference::{valid_playlist_id, yandex_track_id, yandex_valid_track_id},
    },
    providers::{
        Credentials, ErrorKind, ProviderError, Session, playlist_edit,
        transfer::{self, PlaylistContent, TransferPlaylist, TransferTrack},
        transport::{agent, field, invalid_response},
    },
};

use super::{
    PROVIDER, api_endpoint, check_access, landing::cover, likes, numeric_id,
    playlists::playlist_endpoint,
};

const METADATA_BATCH_SIZE: usize = 100;

pub(in crate::providers) fn playlists(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferPlaylist>, ProviderError> {
    let user = user(session)?;
    let owned = get(
        session,
        &format!("/users/{user}/playlists/list"),
        &[],
        cancelled,
    )?;
    let liked = get(
        session,
        &format!("/users/{user}/likes/playlists"),
        &[],
        cancelled,
    )?;
    let owned = owned["result"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let liked = liked["result"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let mut seen = HashSet::new();
    Ok(owned
        .iter()
        .filter(|row| numeric_id(&row["kind"]).as_deref() != Some("3"))
        .filter_map(|row| playlist_row(row, user, Some(user), None))
        .chain(
            liked
                .iter()
                .filter_map(|row| playlist_row(&row["playlist"], user, None, None)),
        )
        .filter(|row| seen.insert(row.id.clone()))
        .collect())
}

pub(in crate::providers) fn likes(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferTrack>, ProviderError> {
    let user = user(session)?;
    let data = get(
        session,
        &format!("/users/{user}/likes/tracks"),
        &[],
        cancelled,
    )?;
    let rows = data["result"]["library"]["tracks"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    hydrate(session, rows, cancelled)
}

pub(in crate::providers) fn playlist(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<PlaylistContent, ProviderError> {
    let user = user(session)?;
    let path = playlist_endpoint(id).ok_or_else(|| transfer::invalid_input(PROVIDER))?;
    let requested_owner =
        crate::model::reference::yandex_user_playlist_parts(id).map(|(owner, _)| owner);
    let query = if requested_owner.is_some() {
        &[("richTracks", "false")][..]
    } else {
        &[]
    };
    let data = get(session, &path, query, cancelled)?;
    let result = data.get("result").unwrap_or(&data);
    let mut playlist = playlist_row(result, user, requested_owner, Some(id))
        .ok_or_else(|| invalid_response(PROVIDER))?;
    if requested_owner.is_some_and(|owner| owner.bytes().all(|byte| byte.is_ascii_digit()))
        && playlist.id != id
    {
        return Err(invalid_response(PROVIDER));
    }
    let revision = numeric_id(&result["revision"]);
    let total = playlist
        .track_count
        .or_else(|| count(&result["pager"]["total"]));
    let mut rows = playlist_rows(result, total)?.to_vec();
    if let Some(total) = total {
        let mut page: usize = 0;
        let pager = &result["pager"];
        while rows.len() < total {
            let page_size = count(&pager["perPage"]).filter(|size| *size > 0);
            let page_size = page_size.ok_or_else(|| invalid_response(PROVIDER))?;
            if revision.is_none() || (page + 1).checked_mul(page_size) != Some(rows.len()) {
                return Err(invalid_response(PROVIDER));
            }
            page += 1;
            let data = get(
                session,
                &path,
                &[
                    ("page", &page.to_string()),
                    ("perPage", &page_size.to_string()),
                ],
                cancelled,
            )?;
            let next = data.get("result").unwrap_or(&data);
            if count(&next["pager"]["page"]) != Some(page)
                || count(&next["pager"]["total"]) != Some(total)
                || numeric_id(&next["revision"]) != revision
            {
                return Err(invalid_response(PROVIDER));
            }
            let page_rows = playlist_rows(next, Some(total))?;
            if page_rows.is_empty()
                || page_rows.len() > page_size
                || rows.len().saturating_add(page_rows.len()) > total
            {
                return Err(invalid_response(PROVIDER));
            }
            rows.extend_from_slice(page_rows);
        }
        if rows.len() != total {
            return Err(invalid_response(PROVIDER));
        }
    }
    let tracks = hydrate(session, &rows, cancelled)?;
    playlist.track_count = Some(tracks.len());
    Ok(PlaylistContent {
        playlist,
        tracks,
        revision,
    })
}

pub(in crate::providers) fn search(
    session: &Session,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<TransferTrack>, ProviderError> {
    let data = get(
        session,
        "/search",
        &[("text", query), ("type", "track"), ("page", "0")],
        cancelled,
    )?;
    let result = &data["result"];
    if result["tracks"].is_null() && result.is_object() {
        return Ok(Vec::new());
    }
    let rows = result["tracks"]["results"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    Ok(rows
        .iter()
        .map(|row| track_row(row, row))
        .filter(|track| track.id.as_deref().is_some_and(|id| id.contains(':')))
        .collect())
}

pub(in crate::providers) fn create_playlist(
    session: &Session,
    title: &str,
    cancelled: &AtomicBool,
) -> Result<String, ProviderError> {
    let user = user(session)?;
    let authorization = write_authorization(session, cancelled)?;
    let data = post(
        &format!("/users/{user}/playlists/create"),
        &authorization,
        &[("title", title), ("visibility", "private")],
        cancelled,
    )?;
    let playlist = playlist_row(&data["result"], user, Some(user), None)
        .filter(|row| row.owned)
        .ok_or_else(|| invalid_response(PROVIDER))?;
    Ok(playlist.id)
}

pub(in crate::providers) fn set_playlist_title(
    session: &Session,
    id: &str,
    title: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let playlist = update_playlist(session, id, "name", title, cancelled)?;
    if field(&playlist, "title").as_deref() != Some(title.trim()) {
        return Err(invalid_response(PROVIDER));
    }
    Ok(())
}

pub(in crate::providers) fn set_playlist_description(
    session: &Session,
    id: &str,
    description: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    update_playlist(session, id, "description", description, cancelled).map(|_| ())
}

fn update_playlist(
    session: &Session,
    id: &str,
    detail: &str,
    value: &str,
    cancelled: &AtomicBool,
) -> Result<Value, ProviderError> {
    let path = editable_path(session, id)?;
    let authorization = write_authorization(session, cancelled)?;
    let mut data = post(
        &format!("{path}/{detail}"),
        &authorization,
        &[("value", value)],
        cancelled,
    )?;
    let playlist = data["result"].take();
    let kind = id.split_once(':').map(|(_, kind)| kind);
    if numeric_id(&playlist["kind"]).as_deref() != kind {
        return Err(invalid_response(PROVIDER));
    }
    Ok(playlist)
}

pub(in crate::providers) fn append(
    session: &Session,
    id: &str,
    tracks: &[String],
    revision: Option<&str>,
    position: usize,
    cancelled: &AtomicBool,
) -> Result<Option<String>, ProviderError> {
    let path = editable_path(session, id)?;
    let revision = revision
        .filter(|r| r.parse::<u64>().is_ok())
        .ok_or_else(|| transfer::invalid_input(PROVIDER))?;
    let diff = append_diff(tracks, position)?;
    let authorization = write_authorization(session, cancelled)?;
    let data = post(
        &format!("{path}/change-relative"),
        &authorization,
        &[("revision", revision), ("diff", &diff)],
        cancelled,
    )?;
    numeric_id(&data["result"]["revision"])
        .filter(|after| after != revision)
        .map(Some)
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(in crate::providers) fn save_likes(
    session: &Session,
    tracks: &[String],
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if tracks.iter().any(|id| !yandex_valid_track_id(id)) {
        return Err(transfer::invalid_input(PROVIDER));
    }
    let user = user(session)?;
    let ids = tracks
        .iter()
        .map(|id| yandex_track_id(id))
        .collect::<Vec<_>>()
        .join(",");
    let authorization = write_authorization(session, cancelled)?;
    let data = post(
        &format!("/users/{user}/likes/tracks/add-multiple"),
        &authorization,
        &[("track-ids", &ids)],
        cancelled,
    )?;
    likes::confirm_revision(&data)
}

#[cfg(test)]
pub(in crate::providers) fn remove_temporary_playlist(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let path = editable_path(session, id)?;
    let authorization = write_authorization(session, cancelled)?;
    let data = post(&format!("{path}/delete"), &authorization, &[], cancelled)?;
    (data["result"] == "ok")
        .then_some(())
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn editable_path(session: &Session, id: &str) -> Result<String, ProviderError> {
    let user = user(session)?;
    let kind = playlist_edit::yandex_kind(user, id)
        .filter(|kind| *kind != "0")
        .ok_or_else(playlist_edit::write_denied)?;
    Ok(format!("/users/{user}/playlists/{kind}"))
}

fn append_diff(tracks: &[String], position: usize) -> Result<String, ProviderError> {
    let tracks = tracks
        .iter()
        .map(|id| {
            let (track, album) = id
                .split_once(':')
                .filter(|_| yandex_valid_track_id(id))
                .ok_or_else(|| transfer::invalid_input(PROVIDER))?;
            Ok(json!({"id": track, "albumId": album}))
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    Ok(json!([{"op": "insert", "at": position, "tracks": tracks}]).to_string())
}

fn get(
    session: &Session,
    path: &str,
    query: &[(&str, &str)],
    cancelled: &AtomicBool,
) -> Result<Value, ProviderError> {
    let authorization = authorization(session)?;
    transfer::read_json(PROVIDER, cancelled, || {
        agent()
            .get(api_endpoint(path))
            .query_pairs(query.iter().copied())
            .header("Authorization", authorization)
            .call()
    })
}

fn post(
    path: &str,
    authorization: &str,
    form: &[(&str, &str)],
    cancelled: &AtomicBool,
) -> Result<Value, ProviderError> {
    transfer::write_json(PROVIDER, cancelled, || {
        agent()
            .post(api_endpoint(path))
            .header("Authorization", authorization)
            .send_form(form.iter().copied())
    })
}

fn authorization(session: &Session) -> Result<String, ProviderError> {
    let Credentials::YandexMusic { access_token, .. } = &session.credentials else {
        return Err(transfer::invalid_input(PROVIDER));
    };
    check_access(access_token)?;
    Ok(format!("OAuth {access_token}"))
}

fn write_authorization(session: &Session, cancelled: &AtomicBool) -> Result<String, ProviderError> {
    let data = get(session, "/account/status", &[], cancelled)?;
    let actual =
        numeric_id(&data["result"]["account"]["uid"]).ok_or_else(|| invalid_response(PROVIDER))?;
    if actual != user(session)? {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.yandex.other-profile"),
        ));
    }
    authorization(session)
}

fn user(session: &Session) -> Result<&str, ProviderError> {
    let user = session.profile.id.as_str();
    if !user.contains(':') && yandex_valid_track_id(user) {
        Ok(user)
    } else {
        Err(transfer::invalid_input(PROVIDER))
    }
}

fn playlist_row(
    row: &Value,
    user: &str,
    assumed_owner: Option<&str>,
    fallback_id: Option<&str>,
) -> Option<TransferPlaylist> {
    let kind = numeric_id(&row["kind"]);
    let owner = numeric_id(&row["owner"]["uid"]).or_else(|| numeric_id(&row["uid"]));
    let owner = owner.as_deref().or(assumed_owner);
    let id = owner
        .zip(kind.as_deref())
        .map(|(owner, kind)| format!("{owner}:{kind}"))
        .or_else(|| field(row, "playlistUuid"))
        .or_else(|| fallback_id.map(str::to_owned))?;
    valid_playlist_id(PROVIDER, &id).then_some(())?;
    let owned = owner == Some(user)
        && row["generatedPlaylistType"].is_null()
        && row["madeFor"].is_null()
        && row["madeForUser"].is_null()
        && row["isPremiere"] != true
        && kind
            .as_deref()
            .is_some_and(|kind| !matches!(kind, "0" | "3"));
    Some(TransferPlaylist {
        id,
        title: field(row, "title")?,
        description: field(row, "description").or_else(|| field(row, "descriptionFormatted")),
        artwork: cover(row),
        track_count: count(&row["trackCount"]),
        private: row["visibility"].as_str().map(|value| value == "private"),
        owned,
    })
}

fn playlist_rows(result: &Value, total: Option<usize>) -> Result<&[Value], ProviderError> {
    result["tracks"]
        .as_array()
        .map(Vec::as_slice)
        .or_else(|| (total == Some(0)).then_some(&[][..]))
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn hydrate(
    session: &Session,
    rows: &[Value],
    cancelled: &AtomicBool,
) -> Result<Vec<TransferTrack>, ProviderError> {
    let mut tracks = Vec::with_capacity(rows.len());
    for batch in rows.chunks(METADATA_BATCH_SIZE) {
        crate::providers::check_cancelled(cancelled)?;
        let ids = batch
            .iter()
            .filter_map(|row| {
                let track = embedded_track(row);
                if track["title"].is_string() {
                    return None;
                }
                let id = numeric_id(&row["id"]).or_else(|| numeric_id(&track["id"]))?;
                Some(
                    numeric_id(&row["albumId"])
                        .map_or_else(|| id.clone(), |album| format!("{id}:{album}")),
                )
            })
            .collect::<Vec<_>>();
        if ids.is_empty() {
            tracks.extend(batch.iter().map(|row| track_row(row, embedded_track(row))));
            continue;
        }
        let data = get(
            session,
            "/tracks",
            &[("track-ids", &ids.join(","))],
            cancelled,
        )?;
        let full = data["result"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        let by_id = full
            .iter()
            .filter_map(|row| Some((numeric_id(&row["id"])?, row)))
            .collect::<HashMap<_, _>>();
        for row in batch {
            let track = embedded_track(row);
            let full = numeric_id(&row["id"])
                .or_else(|| numeric_id(&track["id"]))
                .and_then(|id| by_id.get(&id).copied())
                .unwrap_or(track);
            tracks.push(track_row(
                row,
                if track["title"].is_string() {
                    track
                } else {
                    full
                },
            ));
        }
    }
    Ok(tracks)
}

fn embedded_track(row: &Value) -> &Value {
    row.get("track").unwrap_or(row)
}

fn track_row(row: &Value, track: &Value) -> TransferTrack {
    let id = numeric_id(&track["id"]).or_else(|| numeric_id(&row["id"]));
    let entry_album = numeric_id(&row["albumId"]);
    let mut albums = track["albums"].as_array().into_iter().flatten();
    let album = match entry_album.as_ref() {
        Some(id) => albums.find(|album| numeric_id(&album["id"]).as_ref() == Some(id)),
        None => albums.next(),
    };
    let album_id = entry_album.or_else(|| album.and_then(|album| numeric_id(&album["id"])));
    let title = field(track, "title");
    let available =
        track["available"] != false && field(track, "error").is_none() && title.is_some();
    TransferTrack {
        id: id.filter(|_| available).map(|id| match album_id {
            Some(album) => format!("{id}:{album}"),
            None => id,
        }),
        explicit: track["explicit"]
            .as_bool()
            .or_else(|| match track["contentWarning"].as_str() {
                Some("explicit") => Some(true),
                Some("clean") => Some(false),
                None if title.is_some() => Some(false),
                _ => None,
            }),
        title: title.map_or_else(transfer::unavailable_title, |title| {
            qualified_track_title(&title, field(track, "version").as_deref())
        }),
        artists: super::catalog::artist_credits(track)
            .map(|credit| credit.name)
            .collect(),
        album: album.and_then(|album| field(album, "title")),
        duration_ms: track["durationMs"].as_u64(),
        artwork: cover(track).or_else(|| album.and_then(cover)),
        isrc: field(track, "isrc"),
        ..Default::default()
    }
}

fn count(value: &Value) -> Option<usize> {
    numeric_id(value)?.parse().ok()
}

#[cfg(test)]
mod tests;
