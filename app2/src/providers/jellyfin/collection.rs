use std::{collections::HashSet, sync::atomic::AtomicBool};

use serde_json::Value;

use super::{
    PROVIDER, at, auth, me,
    playlist::{link, track},
    profile_user, server, valid_item_id,
};
use crate::providers::{
    ErrorKind, HomeItem, ProviderError,
    collections::{Collection, CollectionKind, MAX_PAGES, SavedItem},
    transport::{agent, check_cancelled, fetch, field, invalid_response},
};

const PAGE_SIZE: usize = 200;

pub(in crate::providers) fn read_collection(
    address: &str,
    device: &str,
    token: &str,
    profile_id: &str,
    kind: CollectionKind,
    cancelled: &AtomicBool,
) -> Result<Collection, ProviderError> {
    let server = server(address)?;
    let user = profile_user(&server, profile_id)?;
    if !me(&server, device, token, Some(cancelled))?
        .0
        .eq_ignore_ascii_case(user)
    {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.jellyfin.other-profile"),
        ));
    }
    let authorization = auth(device, Some(token))?;
    let agent = agent();
    let endpoint = at(&server, "Items");
    let mut liked = Vec::new();
    let mut playlists = Vec::new();
    let mut saved = Vec::new();
    let (item_type, prefix) = match kind {
        CollectionKind::Liked => ("Audio", "track"),
        CollectionKind::Albums => ("MusicAlbum", "album"),
        CollectionKind::Artists => ("MusicArtist", "artist"),
        CollectionKind::Playlists => ("Playlist", "playlist"),
    };
    let mut offset = 0;
    let mut expected_total = None;
    let mut seen = HashSet::new();
    for _ in 0..MAX_PAGES {
        check_cancelled(cancelled)?;
        let data: Value = fetch(PROVIDER, Some(cancelled), || {
            let mut request = agent
                .get(endpoint.as_str())
                .header("Authorization", &authorization)
                .query("UserId", user)
                .query("Recursive", "true")
                .query("StartIndex", offset.to_string())
                .query("Limit", PAGE_SIZE.to_string())
                .query("IncludeItemTypes", item_type)
                .query("SortBy", "SortName");
            if kind != CollectionKind::Playlists {
                request = request.query("Filters", "IsFavorite");
            }
            request.call()
        })?;
        let rows = data["Items"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        let total = data["TotalRecordCount"]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| invalid_response(PROVIDER))?;
        if expected_total.is_some_and(|expected| total != expected)
            || offset + rows.len() > total
            || (rows.is_empty() && offset < total)
        {
            return Err(invalid_response(PROVIDER));
        }
        expected_total = Some(total);
        for (index, row) in rows.iter().enumerate() {
            if kind == CollectionKind::Playlists
                && row["MediaType"]
                    .as_str()
                    .is_some_and(|kind| kind != "Audio" && kind != "Unknown")
            {
                continue;
            }
            let id = field(row, "Id")
                .filter(|id| valid_item_id(id) && seen.insert(id.to_ascii_lowercase()))
                .ok_or_else(crate::providers::collections::incomplete)?;
            let title = field(row, "Name").ok_or_else(crate::providers::collections::incomplete)?;
            if kind == CollectionKind::Liked {
                liked.push(track(row, offset + index));
                continue;
            }
            let item = HomeItem {
                id: format!("{prefix}:{id}"),
                title,
                subtitle: if kind == CollectionKind::Playlists {
                    "Плейлист".into()
                } else {
                    field(row, "AlbumArtist").unwrap_or_default()
                },
                url: Some(link(&server, &id)),
                artwork: None,
            };
            if kind == CollectionKind::Playlists {
                playlists.push(item);
            } else {
                saved.push(SavedItem {
                    item,
                    added: None,
                    year: row["ProductionYear"]
                        .as_u64()
                        .and_then(|year| u32::try_from(year).ok())
                        .filter(|&year| year > 0),
                });
            }
        }
        offset += rows.len();
        if offset == total {
            return Ok(match kind {
                CollectionKind::Liked => Collection::Liked(liked),
                CollectionKind::Albums => Collection::Albums(saved),
                CollectionKind::Artists => Collection::Artists(saved),
                CollectionKind::Playlists => Collection::Playlists(playlists),
            });
        }
    }
    Err(invalid_response(PROVIDER))
}
