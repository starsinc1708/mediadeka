use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::model::reference::valid_login;
use crate::model::{Media, ObjectKind, ObjectRef, Playlist, PlaylistTrack};
use crate::providers::{
    ProviderError, catalog,
    collections::MAX_PAGES,
    playlists::{PlaylistPage, PlaylistProgress, unavailable_track},
    transport::*,
};

pub(crate) use crate::model::reference::{
    yandex_playlist_url as playlist_url, yandex_valid_track_id as valid_track_id,
};

use super::landing::{cover, valid_uuid};
use super::{PROVIDER, api_endpoint, check_access, numeric_id};

pub(crate) fn playlist(
    token: Option<&str>,
    id: &str,
    cancelled: &AtomicBool,
    progress: &mut PlaylistProgress<'_>,
) -> Result<Playlist, ProviderError> {
    check_cancelled(cancelled)?;
    if let Some(token) = token {
        check_access(token)?;
    }
    let endpoint = playlist_endpoint(id).ok_or_else(|| catalog::invalid_id(PROVIDER))?;
    let endpoint = api_endpoint(&endpoint);
    let agent = agent();
    let read = |page: Option<(usize, usize)>| -> Result<Value, ProviderError> {
        fetch(PROVIDER, Some(cancelled), || {
            let mut request = agent.get(&endpoint);
            if let Some(token) = token {
                request = request.header("Authorization", format!("OAuth {token}"));
            }
            if let Some((index, size)) = page {
                request = request
                    .query("page", index.to_string())
                    .query("perPage", size.to_string());
            }
            request.call()
        })
    };
    let first = read(None)?;
    let first = first.get("result").unwrap_or(&first);
    let mut playlist = header(first, id)?;
    walk_playlist_rows(
        first,
        |index, size| read(Some((index, size))),
        |rows, offset, total, last| {
            check_cancelled(cancelled)?;
            playlist
                .tracks
                .extend(rows.iter().enumerate().map(|(index, entry)| {
                    let mut row = track(entry, offset + index);
                    if token.is_none() {
                        row.media = None;
                    }
                    row
                }));
            if !last {
                progress(PlaylistPage {
                    playlist: &playlist,
                    tracks: &playlist.tracks[offset..],
                    offset,
                    total,
                })?;
            }
            Ok(())
        },
    )?;
    Ok(playlist)
}

pub(super) fn playlist_endpoint(id: &str) -> Option<String> {
    if let Some((owner, kind)) = crate::model::reference::yandex_user_playlist_parts(id) {
        Some(format!("/users/{owner}/playlists/{kind}"))
    } else {
        valid_uuid(id).then(|| format!("/playlist/{id}?richTracks=true"))
    }
}

pub(super) fn playlist_id(row: &Value, assumed_owner: Option<&str>) -> Option<String> {
    let kind = numeric_id(&row["kind"]);
    let owner = numeric_id(&row["owner"]["uid"])
        .or_else(|| numeric_id(&row["uid"]))
        .or_else(|| field(&row["owner"], "login").filter(|login| valid_login(login)));
    owner
        .as_deref()
        .or(assumed_owner)
        .zip(kind.as_deref())
        .map(|(owner, kind)| format!("{owner}:{kind}"))
        .filter(|id| crate::model::reference::yandex_user_playlist_parts(id).is_some())
        .or_else(|| field(row, "playlistUuid").filter(|id| valid_uuid(id)))
}

fn header(value: &Value, id: &str) -> Result<Playlist, ProviderError> {
    let name = field(value, "title").ok_or_else(|| invalid_response(PROVIDER))?;
    let link = field(value, "playlistUuid")
        .filter(|id| valid_uuid(id))
        .and_then(|uuid| playlist_url(&uuid))
        .or_else(|| {
            let (_, kind) = crate::model::reference::yandex_user_playlist_parts(id)?;
            let owner = field(&value["owner"], "login")?;
            playlist_url(&format!("{owner}:{kind}"))
        })
        .or_else(|| playlist_url(id));
    Ok(Playlist {
        name,
        owner: field(&value["owner"], "displayName")
            .or_else(|| field(&value["owner"], "name"))
            .or_else(|| field(&value["owner"], "login"))
            .map(crate::model::PlaylistOwner::Named),
        link,
        artwork: cover(value),
        source_revision: numeric_id(&value["revision"]),
        tracks: Vec::new(),
    })
}

pub(super) fn walk_playlist_rows(
    first: &Value,
    mut read: impl FnMut(usize, usize) -> Result<Value, ProviderError>,
    mut visit: impl FnMut(&[Value], usize, Option<usize>, bool) -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    let count = playlist_count(&first["trackCount"])?;
    let pager = &first["pager"];
    let pager_total = playlist_count(&pager["total"])?;
    let total = count.or(pager_total);
    if playlist_count(&pager["page"])?.is_some_and(|page| page != 0)
        || (!pager.is_null() && (!pager.is_object() || total.is_none()))
    {
        return Err(invalid_response(PROVIDER));
    }
    let revision = numeric_id(&first["revision"]);
    let size = playlist_count(&pager["perPage"])?.filter(|size| *size > 0);
    let rows = playlist_rows(first, total)?;
    if let Some((count, pager_total)) = count
        .zip(pager_total)
        .filter(|(count, total)| count != total)
        && (rows.len() != count
            || rows.is_empty()
            || count >= pager_total
            || size.is_none_or(|size| size < pager_total)
            || !has_ordered_original_indices(rows, pager_total))
    {
        return Err(invalid_response(PROVIDER));
    }
    if total.is_none_or(|total| total == rows.len()) {
        return visit(rows, 0, total, true);
    }
    let (Some(total), Some(size), Some(revision)) = (total, size, revision) else {
        return Err(invalid_response(PROVIDER));
    };
    if rows.len() != size || rows.len() > total || total.div_ceil(size) > MAX_PAGES {
        return Err(invalid_response(PROVIDER));
    }
    visit(rows, 0, Some(total), false)?;
    for index in 1..total.div_ceil(size) {
        let response = read(index, size)?;
        let page = response.get("result").unwrap_or(&response);
        let pager = &page["pager"];
        if playlist_count(&pager["page"])? != Some(index)
            || playlist_count(&pager["perPage"])?.is_some_and(|page_size| page_size != size)
            || playlist_count(&pager["total"])? != Some(total)
            || playlist_count(&page["trackCount"])?.is_some_and(|count| count != total)
            || numeric_id(&page["revision"]).as_deref() != Some(&revision)
        {
            return Err(invalid_response(PROVIDER));
        }
        let offset = index * size;
        let rows = playlist_rows(page, Some(total))?;
        if rows.len() != size.min(total - offset) {
            return Err(invalid_response(PROVIDER));
        }
        visit(rows, offset, Some(total), offset + rows.len() == total)?;
    }
    Ok(())
}

fn has_ordered_original_indices(rows: &[Value], total: usize) -> bool {
    let mut previous = None;
    for row in rows {
        let Ok(Some(index)) = playlist_count(&row["originalIndex"]) else {
            return false;
        };
        if index >= total || previous.is_some_and(|previous| index <= previous) {
            return false;
        }
        previous = Some(index);
    }
    true
}

fn playlist_count(value: &Value) -> Result<Option<usize>, ProviderError> {
    if value.is_null() {
        return Ok(None);
    }
    numeric_id(value)
        .and_then(|value| value.parse().ok())
        .map(Some)
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn playlist_rows(page: &Value, total: Option<usize>) -> Result<&[Value], ProviderError> {
    page["tracks"]
        .as_array()
        .map(Vec::as_slice)
        .or_else(|| (page["tracks"].is_null() && total == Some(0)).then_some(&[][..]))
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(super) fn track(entry: &Value, position: usize) -> PlaylistTrack {
    let track = entry.get("track").unwrap_or(entry);
    let track_id = numeric_id(&track["id"]).or_else(|| numeric_id(&entry["id"]));
    let entry_album = numeric_id(&entry["albumId"]);
    let mut albums = track["albums"].as_array().into_iter().flatten();
    let album = match entry_album.as_ref() {
        Some(id) => albums.find(|album| numeric_id(&album["id"]).as_ref() == Some(id)),
        None => albums.next(),
    };
    let album_id = entry_album.or_else(|| album.and_then(|album| numeric_id(&album["id"])));
    let id = track_id
        .as_deref()
        .zip(album_id.as_deref())
        .map(|(track, album)| format!("{track}:{album}"))
        .or(track_id)
        .unwrap_or_else(|| format!("missing:{position}"));
    let added = field(entry, "timestamp");
    let Some(title) = field(track, "title") else {
        return PlaylistTrack {
            added,
            ..unavailable_track(id)
        };
    };
    let artist_credits = super::catalog::artist_credits(track).collect::<Vec<_>>();
    let artists: Vec<_> = artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    PlaylistTrack {
        media: (valid_track_id(&id)
            && track["available"] != false
            && field(track, "error").is_none())
        .then(|| Media::Provider {
            provider: PROVIDER,
            id: id.clone(),
        }),
        id,
        title: crate::model::qualified_track_title(&title, field(track, "version").as_deref()),
        artist: artists.join(", "),
        artists,
        artist_credits,
        album_ref: album_id.and_then(|id| ObjectRef::native(PROVIDER, ObjectKind::Album, id)),
        album: album.and_then(|album| field(album, "title")),
        artwork: cover(track).or_else(|| album.and_then(cover)),
        added,
        duration: track["durationMs"]
            .as_u64()
            .and_then(|ms| u32::try_from(ms / 1000).ok()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn page(index: usize, total: usize, rows: Vec<Value>) -> Value {
        json!({
            "title": "Collection",
            "revision": 8,
            "trackCount": total,
            "pager": {"page": index, "perPage": 100, "total": total},
            "tracks": rows
        })
    }

    #[test]
    fn playlist_walk_keeps_all_positions_across_pages_and_repeated_reads() {
        const TOTAL: usize = 1003;
        let rows = |index: usize| {
            ((index * 100)..((index + 1) * 100).min(TOTAL))
                .map(|position| match position {
                    100 => Value::Null,
                    999 => json!({"id": 1, "albumId": 2, "title": "Same title"}),
                    _ => json!({"id": position + 1, "albumId": 2, "title": "Same title"}),
                })
                .collect()
        };
        let mut first = page(0, TOTAL, rows(0));
        first["revision"] = json!("8");
        first["trackCount"] = json!("1003");
        first["pager"] = json!({"perPage": "100", "total": "1003"});
        let mut previous = None;
        for page_index in [Value::Null, json!("0")] {
            first["pager"]["page"] = page_index;
            let mut playlist = header(&first, "5:1000").unwrap();
            let mut requested = Vec::new();
            walk_playlist_rows(
                &first,
                |index, size| {
                    assert_eq!(size, 100);
                    requested.push(index);
                    let mut data = page(index, TOTAL, rows(index));
                    data["pager"]["page"] = json!(index.to_string());
                    data["pager"]["total"] = json!("1003");
                    Ok(json!({"result": data}))
                },
                |rows, offset, total, last| {
                    assert_eq!(playlist.tracks.len(), offset);
                    assert_eq!(total, Some(TOTAL));
                    assert_eq!(last, offset + rows.len() == TOTAL);
                    playlist.tracks.extend(
                        rows.iter()
                            .enumerate()
                            .map(|(index, row)| track(row, offset + index)),
                    );
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(requested, (1..=10).collect::<Vec<_>>());
            assert_eq!(playlist.tracks.len(), TOTAL);
            assert_eq!(playlist.tracks[0], playlist.tracks[999]);
            assert_eq!(playlist.tracks[1].id, "2:2");
            assert_eq!(playlist.tracks[100].id, "missing:100");
            assert!(playlist.tracks[100].media.is_none());
            assert_eq!(playlist.tracks[101].id, "102:2");
            assert_eq!(playlist.tracks[1002].id, "1003:2");
            if let Some(previous) = &previous {
                assert_eq!(&playlist, previous);
            }
            previous = Some(playlist);
        }
    }

    #[test]
    fn playlist_walk_never_finishes_on_failed_or_inconsistent_pages() {
        let empty = json!({"trackCount": 0});
        walk_playlist_rows(
            &empty,
            |_, _| unreachable!(),
            |rows, offset, total, last| {
                assert!(rows.is_empty() && offset == 0 && total == Some(0) && last);
                Ok(())
            },
        )
        .unwrap();

        let incomplete = json!({
            "trackCount": 2,
            "pager": {"page": 0, "perPage": 2, "total": 8},
            "tracks": [{"id": 1}, {"id": 2}]
        });
        assert_eq!(
            walk_playlist_rows(
                &incomplete,
                |_, _| unreachable!(),
                |_, _, _, _| unreachable!(),
            )
            .unwrap_err()
            .kind,
            crate::providers::ErrorKind::InvalidResponse,
        );
        let filtered = json!({
            "trackCount": 2,
            "pager": {"page": 0, "perPage": 4, "total": 4},
            "tracks": [{"id": 1, "originalIndex": 1}, {"id": 2, "originalIndex": 3}]
        });
        walk_playlist_rows(
            &filtered,
            |_, _| unreachable!(),
            |rows, _, total, last| {
                assert!(rows.len() == 2 && total == Some(2) && last);
                Ok(())
            },
        )
        .unwrap();
        let mut unordered = filtered;
        unordered["tracks"][1]["originalIndex"] = json!(1);
        assert_eq!(
            walk_playlist_rows(
                &unordered,
                |_, _| unreachable!(),
                |_, _, _, _| unreachable!()
            )
            .unwrap_err()
            .kind,
            crate::providers::ErrorKind::InvalidResponse,
        );

        let first = page(0, 101, vec![Value::Null; 100]);
        let mut malformed = first.clone();
        malformed["trackCount"] = json!("unknown");
        malformed["pager"]["total"] = json!(-1);
        assert_eq!(
            walk_playlist_rows(
                &malformed,
                |_, _| unreachable!(),
                |_, _, _, _| unreachable!()
            )
            .unwrap_err()
            .kind,
            crate::providers::ErrorKind::InvalidResponse,
        );
        let mut changed = page(1, 101, vec![Value::Null]);
        changed["revision"] = json!(9);
        for (next, expected) in [
            (
                Err(ProviderError::new(
                    crate::providers::ErrorKind::Network,
                    "offline",
                )),
                crate::providers::ErrorKind::Network,
            ),
            (Ok(changed), crate::providers::ErrorKind::InvalidResponse),
            (
                Ok(page(1, 101, Vec::new())),
                crate::providers::ErrorKind::InvalidResponse,
            ),
            (
                Ok(page(0, 101, vec![Value::Null])),
                crate::providers::ErrorKind::InvalidResponse,
            ),
        ] {
            let mut published = Vec::new();
            let result = walk_playlist_rows(
                &first,
                |_, _| next.clone(),
                |rows, offset, total, last| {
                    published.push((rows.len(), offset, total, last));
                    Ok(())
                },
            );
            assert_eq!(result.unwrap_err().kind, expected);
            assert_eq!(published, [(100, 0, Some(101), false)]);
        }
    }
}
