use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::model::{
    ArtistCredit, ArtistDetails, ArtistReleaseMetadata, Home, HomeItem, HomeSection,
    HomeSectionStyle, Media, MusicPage, ObjectKind, ObjectRef, Playlist, PlaylistOwner,
    PlaylistTrack, ReleaseDetails, normalized, reference::valid_id, scoped_key, valid_mbid,
};

use super::{Client, PROVIDER, RequestKind};
use crate::providers::{
    Credentials, ProviderError,
    catalog::{SEARCH_LIMIT, invalid_id},
    collections::{Collection, CollectionKind, SavedItem},
    playlists::unavailable_track,
    transport::{HOME_LIMIT, check_cancelled, field, invalid_response},
};

pub(in crate::providers) fn home(
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<Home, ProviderError> {
    let client = Client::from_credentials(credentials)?;
    let limit = HOME_LIMIT.to_string();
    let albums = client.read(
        "getAlbumList2",
        &[("type", "newest"), ("size", &limit)],
        cancelled,
    )?;
    let album_items = rows(object(&albums, "albumList2")?, "album")?
        .iter()
        .filter_map(|row| page(row, ObjectKind::Album))
        .map(|page| card(&page))
        .collect();
    let playlists = list_playlists(&client, cancelled)?
        .iter()
        .take(HOME_LIMIT)
        .map(card)
        .collect();
    let mut home = Home {
        title: PROVIDER.display_name().into(),
        items: Vec::new(),
        sections: Vec::new(),
    };
    shelf(
        &mut home,
        crate::localization::text_for(
            crate::localization::Locale::Russian,
            "home.opensubsonic-recent",
        ),
        HomeSectionStyle::Releases,
        album_items,
    );
    shelf(
        &mut home,
        crate::localization::text_for(crate::localization::Locale::Russian, "library.playlists"),
        HomeSectionStyle::Collections,
        playlists,
    );
    check_cancelled(cancelled)?;
    Ok(home)
}

fn shelf(home: &mut Home, title: &str, style: HomeSectionStyle, items: Vec<HomeItem>) {
    if !items.is_empty() {
        home.sections.push(HomeSection {
            title: title.into(),
            start: home.items.len(),
            len: items.len(),
            style,
            ..HomeSection::default()
        });
        home.items.extend(items);
    }
}

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    read_page(reference, credentials, cancelled, RequestKind::Read)
}

pub(in crate::providers) fn read_bound_song(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
    has_access: &dyn Fn() -> bool,
) -> Result<MusicPage, ProviderError> {
    if reference.kind != ObjectKind::Track {
        return Err(invalid_id(PROVIDER));
    }
    read_page(
        reference,
        credentials,
        cancelled,
        RequestKind::BoundRead(has_access),
    )
}

fn read_page(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
    kind: RequestKind<'_>,
) -> Result<MusicPage, ProviderError> {
    let id = reference.id.as_str();
    if reference.provider != PROVIDER || !valid_id(PROVIDER, reference.kind, id) {
        return Err(invalid_id(PROVIDER));
    }
    let (endpoint, key) = match reference.kind {
        ObjectKind::Album => ("getAlbum", "album"),
        ObjectKind::Artist => ("getArtist", "artist"),
        ObjectKind::Track => ("getSong", "song"),
        _ => return Err(invalid_id(PROVIDER)),
    };
    let client = Client::from_credentials(credentials)?;
    let data = client.json(endpoint, &[("id", id)], kind, cancelled)?;
    let row = selected(&data, key, id)?;
    let mut result = page(row, reference.kind).ok_or_else(|| invalid_response(PROVIDER))?;
    match reference.kind {
        ObjectKind::Album => {
            result.tracks = tracks(row, "song")?;
            if let Some(details) = &mut result.release_details {
                details.track_count.get_or_insert(result.tracks.len());
            }
            result.fill_missing_track_albums();
        }
        ObjectKind::Artist => {
            let details = result
                .artist_details
                .get_or_insert_with(ArtistDetails::default);
            for release in rows(row, "album")?
                .iter()
                .filter_map(|row| page(row, ObjectKind::Album))
            {
                let item = card(&release);
                let metadata = release.release_details.unwrap_or_default();
                details.release_metadata.insert(
                    item.id.clone(),
                    ArtistReleaseMetadata {
                        date: metadata.date,
                        musicbrainz_release_id: metadata.musicbrainz_release_id,
                        ..ArtistReleaseMetadata::default()
                    },
                );
                result.releases.push(item);
            }
        }
        _ => {}
    }
    check_cancelled(cancelled)?;
    Ok(result)
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    let client = Client::from_credentials(credentials)?;
    let result = if kind == ObjectKind::Playlist {
        let query = normalized(query);
        list_playlists(&client, cancelled)?
            .into_iter()
            .filter(|playlist| !query.is_empty() && normalized(&playlist.title).contains(&query))
            .take(SEARCH_LIMIT)
            .collect()
    } else {
        let (key, counts) = match kind {
            ObjectKind::Artist => ("artist", ["artistCount", "albumCount", "songCount"]),
            ObjectKind::Album => ("album", ["albumCount", "artistCount", "songCount"]),
            ObjectKind::Track => ("song", ["songCount", "artistCount", "albumCount"]),
            _ => return Err(invalid_id(PROVIDER)),
        };
        let limit = SEARCH_LIMIT.to_string();
        let data = client.read(
            "search3",
            &[
                ("query", query),
                (counts[0], &limit),
                (counts[1], "0"),
                (counts[2], "0"),
            ],
            cancelled,
        )?;
        rows(object(&data, "searchResult3")?, key)?
            .iter()
            .filter_map(|row| page(row, kind))
            .take(SEARCH_LIMIT)
            .collect()
    };
    check_cancelled(cancelled)?;
    Ok(result)
}

pub(in crate::providers) fn playlist(
    credentials: &Credentials,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<Playlist, ProviderError> {
    if !valid_id(PROVIDER, ObjectKind::Playlist, id) {
        return Err(invalid_id(PROVIDER));
    }
    let client = Client::from_credentials(credentials)?;
    let data = client.read("getPlaylist", &[("id", id)], cancelled)?;
    let row = selected(&data, "playlist", id)?;
    let playlist = Playlist {
        name: field(row, "name").ok_or_else(|| invalid_response(PROVIDER))?,
        owner: field(row, "owner").map(PlaylistOwner::Named),
        artwork: None,
        link: None,
        source_revision: None,
        tracks: tracks(row, "entry")?,
    };
    if row
        .get("songCount")
        .is_some_and(|count| count.as_u64() != Some(playlist.tracks.len() as u64))
    {
        return Err(crate::providers::collections::incomplete());
    }
    check_cancelled(cancelled)?;
    Ok(playlist)
}

pub(in crate::providers) fn read_collection(
    credentials: &Credentials,
    profile: &str,
    kind: CollectionKind,
    cancelled: &AtomicBool,
) -> Result<Collection, ProviderError> {
    let client = Client::from_credentials(credentials)?;
    if super::profile_id(client.server.as_str(), &client.username) != profile {
        return Err(ProviderError::new(
            crate::providers::ErrorKind::Expired,
            crate::tr!("provider.opensubsonic.other-user"),
        ));
    }
    if kind == CollectionKind::Playlists {
        return Ok(Collection::Playlists(
            list_playlists(&client, cancelled)?
                .iter()
                .map(card)
                .collect(),
        ));
    }
    let data = client.read("getStarred2", &[], cancelled)?;
    let starred = object(&data, "starred2")?;
    let collection = match kind {
        CollectionKind::Liked => Collection::Liked(
            rows(starred, "song")?
                .iter()
                .filter(|row| music_row(row))
                .map(|row| {
                    track(row, field(row, "starred"))
                        .ok_or_else(crate::providers::collections::incomplete)
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        CollectionKind::Albums => Collection::Albums(saved(starred, "album", ObjectKind::Album)?),
        CollectionKind::Artists => {
            Collection::Artists(saved(starred, "artist", ObjectKind::Artist)?)
        }
        CollectionKind::Playlists => unreachable!(),
    };
    check_cancelled(cancelled)?;
    Ok(collection)
}

fn saved(data: &Value, key: &str, kind: ObjectKind) -> Result<Vec<SavedItem>, ProviderError> {
    rows(data, key)?
        .iter()
        .map(|row| {
            let page = page(row, kind).ok_or_else(crate::providers::collections::incomplete)?;
            Ok(SavedItem {
                item: card(&page),
                added: field(row, "starred"),
                year: page.year,
            })
        })
        .collect()
}

fn list_playlists(
    client: &Client,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    let data = client.read("getPlaylists", &[], cancelled)?;
    let result = rows(object(&data, "playlists")?, "playlist")?
        .iter()
        .map(|row| {
            page(row, ObjectKind::Playlist).ok_or_else(crate::providers::collections::incomplete)
        })
        .collect::<Result<Vec<_>, _>>()?;
    check_cancelled(cancelled)?;
    Ok(result)
}

fn card(page: &MusicPage) -> HomeItem {
    HomeItem {
        id: scoped_key(page.reference.kind, &page.reference.id),
        title: page.title.clone(),
        subtitle: page.artists.join(", "),
        url: None,
        artwork: None,
    }
}

fn object<'a>(data: &'a Value, key: &str) -> Result<&'a Value, ProviderError> {
    data.get(key)
        .filter(|row| row.is_object())
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn selected<'a>(data: &'a Value, key: &str, id: &str) -> Result<&'a Value, ProviderError> {
    let row = object(data, key)?;
    if row["id"].as_str() == Some(id) {
        Ok(row)
    } else {
        Err(invalid_response(PROVIDER))
    }
}

fn rows<'a>(data: &'a Value, key: &str) -> Result<&'a [Value], ProviderError> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err(invalid_response(PROVIDER)),
    }
}

fn reference(row: &Value, key: &str, kind: ObjectKind) -> Option<ObjectRef> {
    ObjectRef::native(PROVIDER, kind, row[key].as_str()?.to_owned())
}

fn page(row: &Value, kind: ObjectKind) -> Option<MusicPage> {
    let reference = reference(row, "id", kind)?;
    let title = match kind {
        ObjectKind::Track => field(row, "title"),
        _ => field(row, "name"),
    }?;
    let mut page = MusicPage::new(reference, title);
    match kind {
        ObjectKind::Artist => {
            page.artist_details = Some(ArtistDetails {
                identity_ids: musicbrainz_id(row).into_iter().collect(),
                ..ArtistDetails::default()
            });
        }
        ObjectKind::Album => {
            page.artist_credits = credits(row);
            page.artists = artist_names(&page.artist_credits);
            page.year = positive_number(row, "year");
            page.duration =
                positive_number(row, "duration").and_then(|seconds| seconds.checked_mul(1000));
            page.release_details = Some(ReleaseDetails {
                date: page.year.map(|year| year.to_string()),
                genres: field(row, "genre").into_iter().collect(),
                musicbrainz_release_id: musicbrainz_id(row),
                track_count: row["songCount"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok()),
                ..ReleaseDetails::default()
            });
        }
        ObjectKind::Playlist => page.artists.extend(field(row, "owner")),
        ObjectKind::Track => {
            let track = track(row, None)?;
            page.artist_credits.clone_from(&track.artist_credits);
            page.artists.clone_from(&track.artists);
            page.album_ref.clone_from(&track.album_ref);
            page.album.clone_from(&track.album);
            page.duration = track.duration.and_then(|seconds| seconds.checked_mul(1000));
            page.year = positive_number(row, "year");
            page.tracks.push(track);
        }
        _ => return None,
    }
    Some(page)
}

fn tracks(data: &Value, key: &str) -> Result<Vec<PlaylistTrack>, ProviderError> {
    Ok(rows(data, key)?
        .iter()
        .enumerate()
        .map(|(position, row)| {
            track(row, None).unwrap_or_else(|| unavailable_track(format!("missing:{position}")))
        })
        .collect())
}

fn music_row(row: &Value) -> bool {
    row["isDir"] != true
        && row["isVideo"] != true
        && (row["type"].is_null() || row["type"] == "music")
        && (row["mediaType"].is_null() || row["mediaType"] == "song")
}

fn track(row: &Value, added: Option<String>) -> Option<PlaylistTrack> {
    if !music_row(row) {
        return None;
    }
    let id = row["id"]
        .as_str()
        .filter(|id| valid_id(PROVIDER, ObjectKind::Track, id))?;
    let artist_credits = credits(row);
    let artists = artist_names(&artist_credits);
    Some(PlaylistTrack {
        id: id.into(),
        title: field(row, "title")?,
        artist: artists.join(", "),
        artists,
        artist_credits,
        album: field(row, "album"),
        album_ref: reference(row, "albumId", ObjectKind::Album),
        artwork: None,
        added,
        duration: positive_number(row, "duration"),
        media: Some(Media::Provider {
            provider: PROVIDER,
            id: id.into(),
        }),
    })
}

fn credits(row: &Value) -> Vec<ArtistCredit> {
    let mut credits: Vec<_> = row["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| {
            let name = field(artist, "name")?;
            let reference = reference(artist, "id", ObjectKind::Artist);
            Some(ArtistCredit { name, reference })
        })
        .collect();
    if credits.is_empty()
        && let Some(name) = field(row, "artist")
    {
        credits.push(ArtistCredit {
            name,
            reference: reference(row, "artistId", ObjectKind::Artist),
        });
    }
    credits
}

fn artist_names(credits: &[ArtistCredit]) -> Vec<String> {
    credits.iter().map(|credit| credit.name.clone()).collect()
}

fn positive_number(row: &Value, key: &str) -> Option<u32> {
    row[key]
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .filter(|&number| number > 0)
}

fn musicbrainz_id(row: &Value) -> Option<String> {
    field(row, "musicBrainzId").filter(|id| valid_mbid(id))
}
