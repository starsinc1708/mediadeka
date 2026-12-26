use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use crate::model::reference::{valid_id, valid_playlist_id};
use crate::providers::transfer::{self, TransferPlaylist};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageReader, Limits, codecs::jpeg::JpegEncoder, imageops::FilterType};
use librespot_core::{Error, Session, SpotifyId, SpotifyUri};
use librespot_protocol::{
    entity_extension_data::EntityExtensionData,
    extension_kind::ExtensionKind,
    metadata::Track,
    playlist4_external::{Item, ListAttributes, SelectedListContent},
};
use protobuf::Message;
use std::io::Cursor;
use tokio::time::timeout;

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

pub(super) mod adapter;
mod changes;
mod native;
mod source;
pub(super) mod web;

const MAX_COVER_BYTES: usize = 256_000;

fn validate_playlist(id: &str) -> Result<(), ProviderError> {
    valid_playlist_id(PROVIDER, id)
        .then_some(())
        .ok_or_else(|| transfer::invalid_input(PROVIDER))
}

pub(super) fn track_uris(tracks: &[String]) -> Result<Vec<String>, ProviderError> {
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

fn cover_payload(bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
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
        let resized = image
            .resize_to_fill(size, size, FilterType::Triangle)
            .into_rgb8();
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(&resized)
            .map_err(|_| invalid_response(PROVIDER))?;
        if bytes.len().div_ceil(3) * 4 <= MAX_COVER_BYTES {
            return Ok(bytes);
        }
    }
    Err(invalid_response(PROVIDER))
}

const PAGE_SIZE: usize = 100;
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);

impl adapter::PlaylistAdapter<'_> {
    pub(super) async fn library_cards(
        session: &Session,
        limit: Option<usize>,
    ) -> Result<Vec<HomeItem>, ProviderError> {
        Ok(root(session, limit)
            .await?
            .cards()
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
}

struct RootEntry {
    card: TransferPlaylist,
    position: i32,
    editable: bool,
    published: bool,
}

struct Root {
    entries: Vec<RootEntry>,
    revision: Vec<u8>,
}

impl Root {
    fn cards(self) -> Vec<TransferPlaylist> {
        let mut seen = HashSet::new();
        self.entries
            .into_iter()
            .map(|e| e.card)
            .filter(|card| seen.insert(card.id.clone()))
            .collect()
    }

    fn find(&self, id: &str) -> Option<&RootEntry> {
        self.entries.iter().find(|row| row.card.id == id)
    }
}

fn root_path(session: &Session) -> String {
    let name: String =
        url::form_urlencoded::byte_serialize(session.username().as_bytes()).collect();
    format!("/playlist/v2/user/{name}/rootlist")
}

async fn root(session: &Session, limit: Option<usize>) -> Result<Root, ProviderError> {
    let username = session.username();
    let mut snapshot = None;
    let mut entries = Vec::new();
    let mut offset = 0;
    for _ in 0..MAX_PAGES {
        let path = format!(
            "{}?decorate=revision,attributes,length,owner,capabilities,status_code&from={offset}&length={PAGE_SIZE}",
            root_path(session)
        );
        let list = get(session, &path).await?;
        source::validate_root(&list, offset, &mut snapshot)?;
        for (index, (entry, meta)) in list
            .contents
            .items
            .iter()
            .zip(&list.contents.meta_items)
            .enumerate()
        {
            let Ok(SpotifyUri::Playlist { id, .. }) = SpotifyUri::from_uri(entry.uri()) else {
                continue;
            };
            let title = nonempty(meta.attributes.name())
                .ok_or_else(crate::providers::collections::incomplete)?;
            let owned = meta.owner_username() == username;
            entries.push(RootEntry {
                position: i32::try_from(offset + index).map_err(|_| invalid_response(PROVIDER))?,
                published: entry.attributes.public(),
                editable: meta.capabilities.can_edit_items.unwrap_or(owned),
                card: TransferPlaylist {
                    id: id.to_base62(),
                    title,
                    description: nonempty(meta.attributes.description()),
                    artwork: playlist_artwork(&meta.attributes),
                    track_count: meta.length.and_then(|n| usize::try_from(n).ok()),
                    private: None,
                    owned,
                },
            });
            if limit == Some(entries.len()) {
                break;
            }
        }
        let count = list.contents.items.len();
        offset += count;
        if limit == Some(entries.len())
            || (!list.contents.truncated() && usize::try_from(list.length()) == Ok(offset))
        {
            return Ok(Root {
                entries,
                revision: list.revision().to_vec(),
            });
        }
        if count == 0 {
            return Err(invalid_response(PROVIDER));
        }
    }
    Err(invalid_response(PROVIDER))
}

pub(super) fn conflict() -> ProviderError {
    ProviderError::new(
        ErrorKind::Rejected,
        crate::tr!("provider.spotify.playlist-changed"),
    )
}

async fn get(session: &Session, path: &str) -> Result<SelectedListContent, ProviderError> {
    let read = || {
        super::client::request(
            session,
            super::client::Request::Playlist {
                path,
                payload: None,
            },
        )
    };
    let bytes = match timeout(PAGE_TIMEOUT, read()).await {
        Ok(result) => result?,
        Err(_) => {
            session.spclient().flush_accesspoint().await;
            timeout(PAGE_TIMEOUT, read())
                .await
                .map_err(|_| timed_out())??
        }
    };
    SelectedListContent::parse_from_bytes(&bytes).map_err(|_| invalid_response(PROVIDER))
}

impl adapter::PlaylistAdapter<'_> {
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
            source_revision: (!first.revision().is_empty())
                .then(|| STANDARD.encode(first.revision())),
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
}

async fn walk(
    session: &Session,
    playlist_id: &SpotifyId,
    mut first: SelectedListContent,
    mut visit: impl AsyncFnMut(Vec<Item>, usize, usize, bool) -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    let revision = first.revision().to_vec();
    let expected_length = first.length.ok_or_else(|| invalid_response(PROVIDER))?;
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
        if first.multiple_heads()
            || first.changes_require_resync()
            || content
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
            || first.length != Some(expected_length)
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
        "/playlist/v2/playlist/{}?decorate=revision,attributes,length,owner,capabilities&from={offset}&length={PAGE_SIZE}",
        id.to_base62()
    );
    get(session, &endpoint).await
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
    let response =
        metadata::read_batch(session, missing.iter().copied(), ExtensionKind::TRACK_V4).await?;
    let mut rows = HashMap::new();
    for entry in response.filter(|entry| missing.contains(entry.entity_uri.as_str())) {
        if let Some(track) = decode_metadata_track(&entry)? {
            rows.insert(entry.entity_uri, track);
        }
    }
    for uri in missing {
        cache.insert(uri.to_owned(), rows.remove(uri));
    }
    Ok(())
}

fn decode_metadata_track(
    entry: &EntityExtensionData,
) -> Result<Option<PlaylistTrack>, ProviderError> {
    let (kind, message) = match entry.header.status_code {
        401 => (ErrorKind::Expired, crate::tr!("provider.spotify.reconnect")),
        403 | 404 | 410 => return Ok(None),
        429 => (
            ErrorKind::Network,
            crate::tr!("provider.spotify.metadata-rate-limited"),
        ),
        400..=599 => (
            ErrorKind::Network,
            crate::tr!("provider.spotify.metadata-read-error"),
        ),
        _ => {
            return Ok(entry.extension_data.as_ref().and_then(|data| {
                let track = Track::parse_from_bytes(&data.value).ok()?;
                metadata_track(&entry.entity_uri, &track)
            }));
        }
    };
    Err(ProviderError::new(kind, message))
}

fn added_at(entry: &Item) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(entry.attributes.timestamp())
        .filter(|_| entry.attributes.timestamp() > 0)
        .map(|date| date.to_rfc3339())
}

fn playlist_track(
    entry: &Item,
    metadata: &HashMap<String, Option<PlaylistTrack>>,
) -> PlaylistTrack {
    let added = added_at(entry);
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
    use librespot_protocol::entity_extension_data::EntityExtensionDataHeader;
    use librespot_protocol::playlist4_external::{ItemAttributes, ListItems};
    use protobuf::{CodedOutputStream, MessageField};

    use super::*;

    #[test]
    fn metadata_batch_distinguishes_removed_tracks_from_temporary_failures() {
        let response = |status_code| EntityExtensionData {
            entity_uri: "spotify:track:0000000000000000000001".into(),
            header: MessageField::some(EntityExtensionDataHeader {
                status_code,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(decode_metadata_track(&response(404)).unwrap().is_none());
        assert!(decode_metadata_track(&response(410)).unwrap().is_none());
        for status in [408, 429, 503] {
            assert_eq!(
                decode_metadata_track(&response(status)).unwrap_err().kind,
                ErrorKind::Network,
            );
        }
        assert_eq!(
            decode_metadata_track(&response(401)).unwrap_err().kind,
            ErrorKind::Expired,
        );
    }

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
