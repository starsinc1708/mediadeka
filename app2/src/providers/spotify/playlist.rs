use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use librespot_core::{Error, Session, SpotifyId, SpotifyUri};
use librespot_protocol::{
    extension_kind::ExtensionKind,
    metadata::Track,
    playlist4_external::{Item, ListAttributes, SelectedListContent},
};
use protobuf::Message;
use tokio::time::timeout;
use ureq::http::Method;

use crate::model::{Media, ObjectKind, ObjectRef, Playlist, PlaylistOwner, PlaylistTrack};
use crate::providers::{
    ErrorKind, HomeItem, ProviderError,
    collections::MAX_PAGES,
    playlists::{PlaylistPage, PlaylistProgress, unavailable_track},
    transport::*,
};

use super::{
    PROVIDER,
    catalog::{artist_credits, catalog_gid},
    metadata,
};

pub(super) mod source;

const PAGE_SIZE: usize = 100;
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) async fn library_cards(
    session: &Session,
    limit: Option<usize>,
) -> Result<Vec<HomeItem>, ProviderError> {
    Ok(root_cards(session, limit, false)
        .await?
        .into_iter()
        .map(|entry| HomeItem {
            id: format!("spotify:playlist:{}", entry.id),
            title: entry.title,
            subtitle: String::new(),
            url: Some(format!("https://open.spotify.com/playlist/{}", entry.id)),
            artwork: entry.artwork,
        })
        .collect())
}

pub(super) async fn root_cards(
    session: &Session,
    limit: Option<usize>,
    strict: bool,
) -> Result<Vec<crate::providers::transfer::TransferPlaylist>, ProviderError> {
    let username = session.username();
    let mut snapshot = None;
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut seen = HashSet::new();
    for _ in 0..crate::providers::collections::MAX_PAGES {
        let bytes = timeout(
            PAGE_TIMEOUT,
            session.spclient().get_rootlist(offset, Some(PAGE_SIZE)),
        )
        .await
        .map_err(|_| timed_out())?
        .map_err(service_error)?;
        let list = SelectedListContent::parse_from_bytes(&bytes)
            .map_err(|_| invalid_response(PROVIDER))?;
        if strict {
            source::validate_root(&list, offset, &mut snapshot)?;
        }
        let playlist_cards = list
            .contents
            .items
            .iter()
            .zip(&list.contents.meta_items)
            .filter_map(|(entry, meta)| {
                let SpotifyUri::Playlist { id, .. } = SpotifyUri::from_uri(entry.uri()).ok()?
                else {
                    return None;
                };
                let id = id.to_base62();
                let title = nonempty(meta.attributes.name())?;
                Some(crate::providers::transfer::TransferPlaylist {
                    id,
                    title,
                    description: nonempty(meta.attributes.description()),
                    artwork: playlist_artwork(&meta.attributes),
                    track_count: meta.length.and_then(|n| usize::try_from(n).ok()),
                    private: None,
                    owned: meta.owner_username() == username,
                })
            });
        let remaining = limit.map_or(usize::MAX, |limit| limit.saturating_sub(entries.len()));
        entries.extend(
            playlist_cards
                .filter(|card| seen.insert(card.id.clone()))
                .take(remaining),
        );
        let count = list.contents.items.len();
        offset += count;
        if limit == Some(entries.len())
            || (!list.contents.truncated()
                && usize::try_from(list.length()).is_ok_and(|length| offset >= length))
        {
            return Ok(entries);
        }
        if count == 0 {
            return Err(invalid_response(PROVIDER));
        }
    }
    Err(invalid_response(PROVIDER))
}

pub(super) async fn load(session: &Session, id: &str) -> Result<Playlist, ProviderError> {
    load_with_progress(session, id, &mut |_| Ok(())).await
}

pub(super) async fn load_with_progress(
    session: &Session,
    id: &str,
    progress: &mut PlaylistProgress<'_>,
) -> Result<Playlist, ProviderError> {
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_response(PROVIDER))?;
    let first = page(session, &playlist_id, 0).await?;
    let mut list = Playlist {
        name: nonempty(first.attributes.name()).ok_or_else(|| invalid_response(PROVIDER))?,
        owner: nonempty(first.owner_username()).map(PlaylistOwner::Named),
        artwork: playlist_artwork(&first.attributes),
        link: Some(format!("https://open.spotify.com/playlist/{id}")),
        tracks: Vec::new(),
    };
    let mut metadata = HashMap::new();
    walk(
        session,
        &playlist_id,
        first,
        async |items, offset, total, last| {
            metadata_for_page(session, items.iter().map(Item::uri), &mut metadata).await?;
            list.tracks
                .extend(items.iter().map(|entry| playlist_track(entry, &metadata)));
            if !last && list.tracks.len() < total {
                progress(PlaylistPage {
                    playlist: &list,
                    tracks: &list.tracks[offset..],
                    offset,
                    total: Some(total),
                })?;
            }
            Ok(())
        },
    )
    .await?;
    Ok(list)
}

async fn walk(
    session: &Session,
    playlist_id: &SpotifyId,
    mut first: SelectedListContent,
    mut visit: impl AsyncFnMut(Vec<Item>, usize, usize, bool) -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    let revision = first.revision().to_vec();
    let mut offset = 0;
    let mut pages = 0usize;
    loop {
        pages += 1;
        if pages > MAX_PAGES {
            return Err(ProviderError::new(
                ErrorKind::InvalidResponse,
                crate::tr!("provider.spotify.playlist-too-long"),
            ));
        }

        let total = usize::try_from(first.length()).map_err(|_| invalid_response(PROVIDER))?;
        let content = first
            .contents
            .take()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        let next = offset + content.items.len();
        if content
            .pos
            .is_some_and(|p| usize::try_from(p) != Ok(offset))
            || next > total
            || (next == offset && (content.truncated() || next < total))
        {
            return Err(invalid_response(PROVIDER));
        }
        let last = !content.truncated() && next == total;
        visit(content.items, offset, total, last).await?;
        if last {
            return Ok(());
        }
        offset = next;
        first = page(session, playlist_id, next).await?;
        if revision.is_empty()
            || first.revision() != revision
            || usize::try_from(first.length()) != Ok(total)
        {
            return Err(ProviderError::new(
                ErrorKind::InvalidResponse,
                crate::tr!("provider.spotify.playlist-changed"),
            ));
        }
    }
}

async fn page(
    session: &Session,
    id: &SpotifyId,
    offset: usize,
) -> Result<SelectedListContent, ProviderError> {
    let endpoint = format!(
        "/playlist/v2/playlist/{}?decorate=revision,attributes,length,owner&from={offset}&length={PAGE_SIZE}",
        id.to_base62()
    );
    let bytes = timeout(
        PAGE_TIMEOUT,
        session
            .spclient()
            .request(&Method::GET, &endpoint, None, None),
    )
    .await
    .map_err(|_| timed_out())?
    .map_err(service_error)?;
    SelectedListContent::parse_from_bytes(&bytes).map_err(|_| invalid_response(PROVIDER))
}

pub(super) async fn metadata_for_page<'a>(
    session: &Session,
    uris: impl Iterator<Item = &'a str>,
    cache: &mut HashMap<String, Option<PlaylistTrack>>,
) -> Result<(), ProviderError> {
    let missing = uris
        .filter(|uri| !cache.contains_key(*uri) && track_id(uri).is_some())
        .collect::<HashSet<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    let mut rows = metadata::read_batch(session, missing.iter().copied(), ExtensionKind::TRACK_V4)
        .await?
        .filter_map(|entry| {
            let track = Track::parse_from_bytes(&entry.extension_data.as_ref()?.value).ok()?;
            Some((
                entry.entity_uri.clone(),
                metadata_track(&entry.entity_uri, &track)?,
            ))
        })
        .collect::<HashMap<_, _>>();
    for uri in missing {
        cache.insert(uri.to_owned(), rows.remove(uri));
    }
    Ok(())
}

fn playlist_track(
    entry: &Item,
    metadata: &HashMap<String, Option<PlaylistTrack>>,
) -> PlaylistTrack {
    let added = chrono::DateTime::from_timestamp_millis(entry.attributes.timestamp())
        .filter(|_| entry.attributes.timestamp() > 0)
        .map(|date| date.to_rfc3339());
    let track = metadata
        .get(entry.uri())
        .and_then(Option::as_ref)
        .cloned()
        .unwrap_or_else(|| unavailable_recording(entry.uri()));
    PlaylistTrack { added, ..track }
}

pub(super) fn track_id(uri: &str) -> Option<String> {
    match SpotifyUri::from_uri(uri).ok()? {
        SpotifyUri::Track { id } => Some(id.to_base62()),
        _ => None,
    }
}

pub(super) fn unavailable_recording(uri: &str) -> PlaylistTrack {
    unavailable_track(track_id(uri).unwrap_or_else(|| uri.to_owned()))
}

pub(super) fn metadata_track(uri: &str, track: &Track) -> Option<PlaylistTrack> {
    let id = track_id(uri)?;
    let playable = (!track.file.is_empty() || !track.alternative.is_empty())
        .then(|| track_id(track.canonical_uri()).unwrap_or_else(|| id.clone()));
    let album_art = track
        .album
        .cover_group
        .image
        .iter()
        .chain(&track.album.cover)
        .find_map(|image| cdn_image(image.file_id()));
    let artist_credits = artist_credits(&track.artist).collect::<Vec<_>>();
    let artists: Vec<_> = artist_credits
        .iter()
        .map(|credit| credit.name.clone())
        .collect();
    Some(PlaylistTrack {
        id,
        title: nonempty(track.name())?,
        artist: artists.join(", "),
        artists,
        artist_credits,
        album_ref: catalog_gid(track.album.gid())
            .and_then(|id| ObjectRef::native(PROVIDER, ObjectKind::Album, id)),
        album: nonempty(track.album.name()),
        artwork: album_art,
        added: None,
        duration: u32::try_from(track.duration())
            .ok()
            .filter(|ms| *ms > 0)
            .map(|ms| ms / 1000),
        media: playable.map(|id| Media::Provider {
            provider: PROVIDER,
            id,
        }),
    })
}

fn nonempty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn playlist_artwork(attributes: &ListAttributes) -> Option<String> {
    attributes
        .picture_size
        .iter()
        .find_map(|image| artwork_url(PROVIDER, image.url()))
        .or_else(|| cdn_image(attributes.picture()))
}

pub(super) fn cdn_image(bytes: &[u8]) -> Option<String> {
    use std::fmt::Write;
    if bytes.len() != 20 || bytes.iter().all(|byte| *byte == 0) {
        return None;
    }
    let mut url = String::with_capacity(64);
    url.push_str("https://i.scdn.co/image/");
    for byte in bytes {
        write!(url, "{byte:02x}").expect("writing to a String is infallible");
    }
    Some(url)
}

pub(super) fn timed_out() -> ProviderError {
    ProviderError::new(
        ErrorKind::Network,
        crate::tr!("provider.spotify.playlist-timeout"),
    )
}

pub(super) fn service_error(error: Error) -> ProviderError {
    super::service_error(
        error,
        super::ServiceFailure {
            unavailable: crate::tr!("provider.spotify.playlist-unavailable"),
            limited: crate::tr!("provider.spotify.playlist-rate-limited"),
            other: crate::tr!("provider.spotify.playlist-read-error"),
        },
    )
}

#[cfg(test)]
mod tests {
    use librespot_protocol::playlist4_external::{ItemAttributes, ListItems};
    use protobuf::{CodedOutputStream, MessageField};

    use super::*;

    #[test]
    fn playlist_rows_keep_non_catalog_positions_unplayable() {
        const ID: &str = "0000000000000000000001";
        const URI: &str = "spotify:track:0000000000000000000001";
        const LOCAL: &str = "spotify:local:Fixture+artist:Fixture+album:Fixture+track:180";

        let first = 1_767_225_600_000;
        let last = first + 1_000;
        let item = |uri: &str, timestamp| Item {
            uri: Some(uri.into()),
            attributes: MessageField::some(ItemAttributes {
                timestamp: Some(timestamp),
                ..Default::default()
            }),
            ..Default::default()
        };
        let page = SelectedListContent {
            length: Some(4),
            contents: MessageField::some(ListItems {
                pos: Some(0),
                truncated: Some(false),
                items: vec![
                    item(URI, first),
                    item(LOCAL, first),
                    item("", first),
                    item(URI, last),
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut page =
            SelectedListContent::parse_from_bytes(&page.write_to_bytes().unwrap()).unwrap();

        let mut track = Track::new();
        track.set_name("Fixture recording".into());
        track.file.push(Default::default());
        let metadata = HashMap::from([(URI.to_owned(), metadata_track(URI, &track))]);
        let rows: Vec<_> = page
            .contents
            .items
            .iter()
            .map(|entry| playlist_track(entry, &metadata))
            .collect();

        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            [ID, LOCAL, "", ID]
        );
        assert_eq!(
            page.contents
                .items
                .iter()
                .filter_map(|entry| track_id(entry.uri()))
                .collect::<Vec<_>>(),
            [ID, ID]
        );
        assert!(rows[1..3].iter().all(|row| row.media.is_none()));
        for index in [0, 3] {
            assert_eq!(rows[index].title, "Fixture recording");
            assert!(matches!(
                &rows[index].media,
                Some(Media::Provider { provider: PROVIDER, id }) if id == ID
            ));
        }
        assert_eq!(rows[0].added.as_deref(), Some("2026-01-01T00:00:00+00:00"));
        assert_eq!(rows[3].added.as_deref(), Some("2026-01-01T00:00:01+00:00"));

        page.contents.as_mut().unwrap().items[2].uri = None;
        let mut malformed = Vec::new();
        page.compute_size();
        let mut output = CodedOutputStream::vec(&mut malformed);
        page.write_to_with_cached_sizes(&mut output).unwrap();
        output.flush().unwrap();
        drop(output);
        assert!(SelectedListContent::parse_from_bytes(&malformed).is_err());
    }
}
