use std::{collections::HashSet, sync::atomic::AtomicBool};

use chrono::{DateTime, Datelike};
use serde_json::Value;
use url::form_urlencoded::Serializer;

use crate::{
    model::{
        ArtistDetails, ArtistReleaseMetadata, MusicPage, ObjectKind, ObjectRef, ReleaseDetails,
        ReleaseKind, musicbrainz_artist_from_url,
    },
    providers::{Credentials, ErrorKind, HomeItem, ProviderError, catalog, transport::*},
};

use super::{PROVIDER, collection, get_with_cancelled, item, playlist, valid_track_id};

const ARTIST_RELEASE_MAX_PAGES: usize = 4;

pub(in crate::providers) fn resolve_set(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<ObjectRef, ProviderError> {
    let Credentials::SoundCloud { token, client_id } = credentials else {
        return Err(catalog::missing_access(PROVIDER));
    };
    let url = item::permalink(&reference.id, reference.kind)
        .ok_or_else(|| catalog::invalid_id(PROVIDER))?;
    let value = super::resolve(&agent(), &url, token, client_id, Some(cancelled))?;
    check_cancelled(cancelled)?;
    if value["kind"] != "playlist" {
        return Err(invalid_response(PROVIDER));
    }
    let id = value["id"]
        .as_u64()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    Ok(ObjectRef {
        provider: PROVIDER,
        kind: if item::is_album(&value) {
            ObjectKind::Album
        } else {
            ObjectKind::Playlist
        },
        id: id.to_string(),
    })
}

pub(in crate::providers) fn read(
    reference: &ObjectRef,
    credentials: &Credentials,
    cancelled: &AtomicBool,
) -> Result<MusicPage, ProviderError> {
    let Credentials::SoundCloud { token, client_id } = credentials else {
        return Err(catalog::missing_access(PROVIDER));
    };
    let agent = agent();
    let fetch = |path: &str| get_with_cancelled(&agent, path, token, client_id, Some(cancelled));
    let id = reference.id.as_str();
    let value = if reference.kind == ObjectKind::Track {
        super::stream::track_snapshot(&agent, id, token, client_id, Some(cancelled))?
    } else if valid_track_id(id) {
        let resource = match reference.kind {
            ObjectKind::Artist => "users",
            ObjectKind::Album | ObjectKind::Playlist => "playlists",
            ObjectKind::Track | ObjectKind::Collection | ObjectKind::Station => {
                return Err(catalog::invalid_id(PROVIDER));
            }
        };
        fetch(&format!("/{resource}/{id}?representation=full"))?
    } else {
        let url =
            item::permalink(id, reference.kind).ok_or_else(|| catalog::invalid_id(PROVIDER))?;
        super::resolve(&agent, &url, token, client_id, Some(cancelled))?
    };
    check_cancelled(cancelled)?;
    let mut page = from_entry(&value, reference.kind).ok_or_else(|| invalid_response(PROVIDER))?;
    if valid_track_id(id) && page.reference.id != id {
        return Err(invalid_response(PROVIDER));
    }
    match reference.kind {
        ObjectKind::Album => {
            let (playlist, counts) =
                playlist::from_response(&agent, &value, token, client_id, cancelled)?;
            page.tracks = playlist.tracks;
            page.track_play_counts = counts;
            page.fill_missing_track_albums();
        }
        ObjectKind::Artist => {
            let user = page.reference.id.clone();
            let releases = fetch(&format!(
                "/users/{user}/playlists?limit={}",
                catalog::SEARCH_LIMIT
            ))?;
            add_artist_releases(
                &mut page,
                entries(&releases)?.iter().filter_map(artist_release),
            );
            check_cancelled(cancelled)?;
            let tracks = fetch(&format!(
                "/users/{user}/tracks?limit={}",
                catalog::SEARCH_LIMIT
            ))?;
            page.tracks = entries(&tracks)?
                .iter()
                .filter_map(|row| {
                    let id = row["id"].as_u64()?.to_string();
                    if let Some(count) = playlist::playback_count(row) {
                        page.track_play_counts.insert(id.clone(), count);
                    }
                    Some(playlist::track(row, id, None))
                })
                .collect();
        }
        _ => {}
    }
    Ok(page)
}

pub(in crate::providers) fn extend_artist_releases(
    page: &mut MusicPage,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let Some(Credentials::SoundCloud { token, client_id }) = credentials else {
        return Err(catalog::missing_access(PROVIDER));
    };
    let client = agent();
    extend_releases(page, cancelled, |path| {
        get_with_cancelled(&client, path, token, client_id, Some(cancelled))
    })
}

fn extend_releases(
    page: &mut MusicPage,
    cancelled: &AtomicBool,
    fetch: impl FnMut(&str) -> Result<Value, ProviderError>,
) -> Result<(), ProviderError> {
    if page.reference.kind != ObjectKind::Artist
        || page.reference.provider != PROVIDER
        || !valid_track_id(&page.reference.id)
    {
        return Err(catalog::invalid_id(PROVIDER));
    }
    let path = format!("/users/{}/playlists", page.reference.id);
    let previous_count = page.releases.len();
    let mut records = Vec::new();
    let result = collection::scan_pages(&path, ARTIST_RELEASE_MAX_PAGES, cancelled, fetch, |row| {
        records.extend(artist_release(row));
    });
    check_cancelled(cancelled)?;
    add_artist_releases(page, records);
    match result {
        Ok(_) => {
            page.artist_details
                .get_or_insert_with(ArtistDetails::default)
                .releases_extended = true;
            Ok(())
        }
        Err(error) if error.kind == ErrorKind::Network && page.releases.len() > previous_count => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn artist_release(row: &Value) -> Option<(HomeItem, ArtistReleaseMetadata)> {
    if !item::is_album(row) {
        return None;
    }
    Some((item::card(row)?, release_metadata(row)))
}

fn add_artist_releases(
    page: &mut MusicPage,
    rows: impl IntoIterator<Item = (HomeItem, ArtistReleaseMetadata)>,
) {
    let details = page
        .artist_details
        .get_or_insert_with(ArtistDetails::default);
    let mut seen = page
        .releases
        .iter()
        .map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    page.releases
        .extend(rows.into_iter().filter_map(|(card, metadata)| {
            if let Some(kind) = metadata.kind {
                details
                    .release_is_single
                    .insert(card.id.clone(), kind == ReleaseKind::Single);
            }
            if let Some(previous) = details.release_metadata.get_mut(&card.id) {
                previous.kind = previous.kind.or(metadata.kind);
                previous.date = previous.date.take().or(metadata.date);
                previous.barcode = previous.barcode.take().or(metadata.barcode);
                previous.version = previous.version.take().or(metadata.version);
            } else {
                details.release_metadata.insert(card.id.clone(), metadata);
            }
            seen.insert(card.id.clone()).then_some(card)
        }));
}

pub(in crate::providers) fn search(
    credentials: &Credentials,
    kind: ObjectKind,
    query: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<MusicPage>, ProviderError> {
    let Credentials::SoundCloud { token, client_id } = credentials else {
        return Err(catalog::missing_access(PROVIDER));
    };
    let search = match kind {
        ObjectKind::Track => "tracks",
        ObjectKind::Album | ObjectKind::Playlist => "playlists",
        ObjectKind::Artist => "users",
        ObjectKind::Collection | ObjectKind::Station => return Err(catalog::invalid_id(PROVIDER)),
    };
    let params = Serializer::new(String::new())
        .append_pair("q", query)
        .append_pair("limit", &catalog::SEARCH_LIMIT.to_string())
        .finish();
    let data = get_with_cancelled(
        &agent(),
        &format!("/search/{search}?{params}"),
        token,
        client_id,
        Some(cancelled),
    )?;
    check_cancelled(cancelled)?;
    Ok(entries(&data)?
        .iter()
        .filter_map(|row| from_entry(row, kind))
        .collect())
}

fn entries(value: &Value) -> Result<&[Value], ProviderError> {
    value
        .as_array()
        .or_else(|| value["collection"].as_array())
        .map(Vec::as_slice)
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn from_entry(value: &Value, kind: ObjectKind) -> Option<MusicPage> {
    let actual = match value["kind"].as_str()? {
        "track" => ObjectKind::Track,
        "user" => ObjectKind::Artist,
        "playlist" if item::is_album(value) => ObjectKind::Album,
        "playlist" => ObjectKind::Playlist,
        _ => return None,
    };
    if actual != kind {
        return None;
    }
    let card = item::card(value)?;
    let id = value["id"].as_u64()?.to_string();
    let reference = ObjectRef {
        provider: PROVIDER,
        kind,
        id: id.clone(),
    };
    let mut page = MusicPage::new(reference, card.title);
    page.url = card.url;
    page.artwork = card.artwork;
    if kind == ObjectKind::Artist {
        page.artist_details = Some(artist_details(value));
    }
    if matches!(
        kind,
        ObjectKind::Album | ObjectKind::Track | ObjectKind::Playlist
    ) {
        let publisher = &value["publisher_metadata"];
        page.artist_credits = item::artist_credit(value).into_iter().collect();
        page.artists = page
            .artist_credits
            .iter()
            .map(|credit| credit.name.clone())
            .collect();
        let date = release_date(value);
        page.year = date.as_ref().and_then(|date| date.year().try_into().ok());
        page.album = field(publisher, "album_title");
        page.isrc = field(publisher, "isrc");
        page.barcode = field(publisher, "upc");
        page.version = field(value, "version");
        if kind == ObjectKind::Album {
            let kind = release_kind(value);
            page.single = kind == Some(ReleaseKind::Single);
            page.release_details = Some(ReleaseDetails {
                kind,
                date: date.map(|date| date.date_naive().to_string()),
                genres: field(value, "genre").into_iter().collect(),
                track_count: value["track_count"]
                    .as_u64()
                    .and_then(|count| count.try_into().ok()),
                ..Default::default()
            });
        }
        page.duration = value["duration"].as_u64().and_then(|ms| ms.try_into().ok());
        if kind == ObjectKind::Track {
            page.tracks.push(playlist::track(value, id, None));
        }
    }
    Some(page)
}

fn artist_details(value: &Value) -> ArtistDetails {
    let urls = value["website"].as_str().into_iter().chain(
        value["web_profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| link["url"].as_str()),
    );
    ArtistDetails {
        biography: field(value, "description"),
        followers: value["followers_count"].as_u64(),
        identity_ids: urls
            .clone()
            .filter_map(musicbrainz_artist_from_url)
            .collect(),
        profile_links: urls
            .filter_map(ObjectRef::from_url)
            .filter(|reference| {
                reference.kind == ObjectKind::Artist && reference.provider != PROVIDER
            })
            .collect(),
        ..Default::default()
    }
}

fn release_metadata(row: &Value) -> ArtistReleaseMetadata {
    let publisher = &row["publisher_metadata"];
    ArtistReleaseMetadata {
        kind: release_kind(row),
        date: release_date(row).map(|date| date.date_naive().to_string()),
        barcode: field(publisher, "upc"),
        version: field(row, "version"),
        ..Default::default()
    }
}

fn release_kind(row: &Value) -> Option<ReleaseKind> {
    match row["set_type"].as_str() {
        Some("album" | "compilation") => Some(ReleaseKind::Album),
        Some("ep") => Some(ReleaseKind::Ep),
        Some("single") => Some(ReleaseKind::Single),
        _ => None,
    }
}

fn release_date(row: &Value) -> Option<DateTime<chrono::FixedOffset>> {
    field(row, "release_date").and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn soundcloud_artist_metadata_preserves_followers_and_direct_profile_links() {
        let details = artist_details(&json!({
            "description": "Profile biography", "followers_count": 98,
            "website": "https://open.spotify.com/artist/0000000000000000000001",
            "web_profiles": [{"url": "https://music.yandex.ru/album/15"}],
        }));
        assert_eq!(details.biography.as_deref(), Some("Profile biography"));
        assert_eq!(details.followers, Some(98));
        assert_eq!(details.monthly_listeners, None);
        assert_eq!(details.profile_links.len(), 1);
        assert_eq!(
            details.profile_links[0].provider,
            crate::providers::ProviderId::Spotify
        );
        assert_eq!(details.profile_links[0].kind, ObjectKind::Artist);
    }

    #[test]
    fn soundcloud_distinguishes_ep_album_routes_from_plain_sets() {
        let ep = json!({"kind": "playlist", "id": 12, "title": "EP", "set_type": "ep",
            "release_date": "2026-10-03T23:00:00-05:00", "genre": "Electronic",
            "track_count": 5, "publisher_metadata": {"upc": "123456789012"}});
        assert_eq!(item::card(&ep).unwrap().id, "album:12");
        let metadata = release_metadata(&ep);
        assert_eq!(metadata.kind, Some(ReleaseKind::Ep));
        assert_eq!(metadata.date.as_deref(), Some("2026-10-03"));
        let page = from_entry(&ep, ObjectKind::Album).unwrap();
        assert_eq!(page.reference.id, "12");
        assert_eq!(page.barcode.as_deref(), Some("123456789012"));
        assert!(!page.single);
        let details = page.release_details.unwrap();
        assert_eq!(details.kind, metadata.kind);
        assert_eq!(details.date, metadata.date);
        assert_eq!(details.genres, ["Electronic"]);
        assert_eq!(details.track_count, Some(5));
        assert!(!item::is_album(
            &json!({"kind": "playlist", "set_type": "playlist"})
        ));
    }

    #[test]
    fn soundcloud_retains_a_confirmed_page_when_the_next_artist_release_page_is_unavailable() {
        let artist = ObjectRef::native(PROVIDER, ObjectKind::Artist, "12".into()).unwrap();
        let mut page = MusicPage::new(artist, "Artist".into());
        let preview = json!({"kind":"playlist", "id":15, "title":"Preview", "set_type":"album"});
        add_artist_releases(&mut page, artist_release(&preview));
        let cancelled = AtomicBool::new(false);
        let mut requested = Vec::new();
        extend_releases(&mut page, &cancelled, |path| {
            requested.push(path.to_owned());
            if requested.len() == 1 {
                Ok(json!({
                    "collection":[preview, {"kind":"playlist", "id":17, "title":"EP", "set_type":"ep"}],
                    "next_href":"https://api-v2.soundcloud.com/users/12/playlists?offset=50&oauth_token=test"
                }))
            } else {
                Err(ProviderError::new(ErrorKind::Network, "Unavailable test endpoint"))
            }
        }).unwrap();
        assert_eq!(
            requested,
            [
                "/users/12/playlists?limit=50&linked_partitioning=1",
                "/users/12/playlists?offset=50"
            ]
        );
        assert_eq!(
            page.releases
                .iter()
                .map(|card| card.id.as_str())
                .collect::<Vec<_>>(),
            ["album:15", "album:17"]
        );
        let details = page.artist_details.unwrap();
        assert_eq!(
            details.release_metadata["album:17"].kind,
            Some(ReleaseKind::Ep)
        );
        assert!(!details.releases_extended);
    }
}
