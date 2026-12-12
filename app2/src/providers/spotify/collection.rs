use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
    time::Duration,
};

use chrono::Datelike;
use librespot_core::Session;
use protobuf::{CodedInputStream, CodedOutputStream, rt::skip_field_for_tag};
use tokio::time::timeout;
use ureq::http::header::{ACCEPT, CONTENT_TYPE};

use crate::{
    model::PlaylistTrack,
    providers::{
        Credentials, ErrorKind, Profile, ProviderError,
        collections::{Collection, CollectionKind, MAX_PAGES},
        transport::invalid_response,
    },
};

use super::{
    PROVIDER,
    librespot::with_session,
    playlist::{library_cards, metadata_for_page, track_id, unavailable_recording},
};

mod saved;
pub(super) mod tracks;

const COLLECTION_PATH: &str = "/collection/v2/paging";
const CONTENT: &str = "application/vnd.collection-v2.spotify.proto";
const COLLECTION_SET: &str = "collection";
const ARTIST_SET: &str = "artist";
const PAGE_SIZE: i32 = 300;
const METADATA_BATCH: usize = 30;
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);
const SPOTIFY_FOUNDING_YEAR: i32 = 2006;

pub(in crate::providers) fn read_collection(
    credentials: &Credentials,
    profile: &Profile,
    kind: CollectionKind,
    cancelled: &AtomicBool,
) -> Result<Collection, ProviderError> {
    let Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    } = credentials
    else {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.spotify.reconnect"),
        ));
    };
    if saved.username != profile.id {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.spotify.other-profile"),
        ));
    }
    with_session(client_id, saved, cancelled, async |session| match kind {
        CollectionKind::Liked => liked(session).await.map(Collection::Liked),
        CollectionKind::Albums => saved::albums(session).await.map(Collection::Albums),
        CollectionKind::Artists => saved::artists(session).await.map(Collection::Artists),
        CollectionKind::Playlists => library_cards(session, None)
            .await
            .map(Collection::Playlists),
    })
}

async fn liked(session: &Session) -> Result<Vec<PlaylistTrack>, ProviderError> {
    let entries = entries(session, COLLECTION_SET, |uri| track_id(uri).is_some()).await?;
    let mut rows = Vec::new();
    for batch in entries.chunks(METADATA_BATCH) {
        let mut metadata = HashMap::new();
        metadata_for_page(
            session,
            batch.iter().map(|entry| entry.uri.as_str()),
            &mut metadata,
        )
        .await?;
        rows.extend(batch.iter().map(|entry| {
            let track = metadata
                .remove(&entry.uri)
                .flatten()
                .unwrap_or_else(|| unavailable_recording(&entry.uri));
            PlaylistTrack {
                added: entry.added(),
                ..track
            }
        }));
    }
    Ok(rows)
}

async fn entries(
    session: &Session,
    set: &str,
    accepts: impl Fn(&str) -> bool,
) -> Result<Vec<Entry>, ProviderError> {
    let mut entries = Vec::new();
    let mut seen_uris = HashSet::new();
    let mut seen_tokens = HashSet::new();
    let mut revision = None;
    let mut token = String::new();
    for _ in 0..MAX_PAGES {
        let result = page(session, set, &token).await?;
        if !result.sync_token.is_empty() {
            if revision
                .as_ref()
                .is_some_and(|previous| previous != &result.sync_token)
            {
                return Err(ProviderError::new(
                    ErrorKind::InvalidResponse,
                    crate::tr!("provider.spotify.collection-changed"),
                ));
            }
            revision = Some(result.sync_token);
        }
        entries.extend(result.items.into_iter().filter(|entry| {
            !entry.is_removed && accepts(&entry.uri) && seen_uris.insert(entry.uri.clone())
        }));
        token = result.next_page_token;
        if token.is_empty() {
            return Ok(entries);
        }
        if !seen_tokens.insert(token.clone()) {
            return Err(invalid_response(PROVIDER));
        }
    }
    Err(invalid_response(PROVIDER))
}

async fn page(session: &Session, set: &str, cursor: &str) -> Result<Page, ProviderError> {
    let payload =
        encode_request(&session.username(), set, cursor).map_err(|_| invalid_response(PROVIDER))?;
    let bytes = post(session, COLLECTION_PATH, payload).await?;
    decode_page(&bytes).map_err(|_| invalid_response(PROVIDER))
}

async fn post(session: &Session, path: &str, payload: Vec<u8>) -> Result<Vec<u8>, ProviderError> {
    use super::rate_limit::{COLLECTION, Step};
    use http_body_util::{BodyExt, Limited};
    use ureq::http::{Request, header};
    COLLECTION.check_collection()?;
    let write = path != COLLECTION_PATH;
    let service_error = |e| {
        super::service_error(
            e,
            super::ServiceFailure {
                unavailable: if write {
                    crate::tr!("provider.spotify.like-write-rejected")
                } else {
                    crate::tr!("provider.spotify.collection-unavailable")
                },
                limited: crate::tr!("provider.spotify.collection-rate-limited"),
                other: crate::tr!("provider.spotify.collection-read-error"),
            },
        )
    };
    let timed_out = |_| {
        ProviderError::new(
            ErrorKind::Network,
            crate::tr!("provider.spotify.collection-timeout"),
        )
    };
    timeout(PAGE_TIMEOUT, async {
        let sp = session.spclient();
        let base = sp.base_url().await.map_err(service_error)?;
        let token = session.login5().auth_token().await.map_err(service_error)?;
        let client = sp.client_token().await.ok();
        let request = Request::post(format!("{base}{path}"))
            .header(CONTENT_TYPE, CONTENT)
            .header(ACCEPT, CONTENT)
            .header(
                header::AUTHORIZATION,
                format!("{} {}", token.token_type, token.access_token),
            );
        let request = if let Some(token) = client {
            request.header(librespot_core::spclient::CLIENT_TOKEN, token)
        } else {
            request
        };
        let request = request
            .body(payload.into())
            .map_err(|_| invalid_response(PROVIDER))?;
        COLLECTION.check_collection()?;
        let response = session
            .http_client()
            .request_fut(request)
            .map_err(service_error)?
            .await
            .map_err(|e| service_error(e.into()))?;
        let status = response.status();
        #[cfg(test)]
        eprintln!(
            "collection {path} {status} {:?}",
            response.headers().get("Retry-After")
        );
        if let Some(e) = COLLECTION.limited(
            if write {
                Step::LikeWrite
            } else {
                Step::Library
            },
            status,
            response.headers(),
        ) {
            COLLECTION.check_collection()?;
            return Err(e);
        }
        if !status.is_success() {
            return Err(match status.as_u16() {
                401 => {
                    ProviderError::new(ErrorKind::Expired, crate::tr!("provider.spotify.reconnect"))
                }
                403 | 404 => ProviderError::new(
                    ErrorKind::Rejected,
                    crate::tr!("provider.spotify.collection-unavailable"),
                ),
                _ => ProviderError::new(
                    ErrorKind::Network,
                    crate::tr!("provider.spotify.collection-read-error"),
                ),
            });
        }
        if write {
            return Ok(Vec::new());
        }
        let bytes = Limited::new(response.into_body(), 4 * 1024 * 1024)
            .collect()
            .await
            .map_err(|_| invalid_response(PROVIDER))?
            .to_bytes();
        Ok(bytes.to_vec())
    })
    .await
    .map_err(timed_out)?
}

// The pinned librespot contains collection2v2.proto but does not generate its Rust module.
#[derive(Default)]
struct Page {
    items: Vec<Entry>,
    next_page_token: String,
    sync_token: String,
}

#[derive(Default)]
struct Entry {
    uri: String,
    added_at: i32,
    is_removed: bool,
}

impl Entry {
    fn added(&self) -> Option<String> {
        chrono::DateTime::from_timestamp(i64::from(self.added_at), 0)
            .filter(|date| date.year() >= SPOTIFY_FOUNDING_YEAR)
            .map(|date| date.to_rfc3339())
    }
}

fn encode_request(username: &str, set: &str, cursor: &str) -> protobuf::Result<Vec<u8>> {
    let mut payload = Vec::new();
    let mut writer = CodedOutputStream::vec(&mut payload);
    writer.write_string(1, username)?;
    writer.write_string(2, set)?;
    writer.write_string(3, cursor)?;
    writer.write_int32(4, PAGE_SIZE)?;
    writer.flush()?;
    drop(writer);
    Ok(payload)
}

fn decode_page(bytes: &[u8]) -> protobuf::Result<Page> {
    let mut page = Page::default();
    let mut reader = CodedInputStream::from_bytes(bytes);
    while let Some(tag) = reader.read_raw_tag_or_eof()? {
        match tag {
            10 => page.items.push(decode_entry(&reader.read_bytes()?)?),
            18 => page.next_page_token = reader.read_string()?,
            26 => page.sync_token = reader.read_string()?,
            _ => skip_field_for_tag(tag, &mut reader)?,
        }
    }
    Ok(page)
}

fn decode_entry(bytes: &[u8]) -> protobuf::Result<Entry> {
    let mut entry = Entry::default();
    let mut reader = CodedInputStream::from_bytes(bytes);
    while let Some(tag) = reader.read_raw_tag_or_eof()? {
        match tag {
            10 => entry.uri = reader.read_string()?,
            16 => entry.added_at = reader.read_int32()?,
            24 => entry.is_removed = reader.read_bool()?,
            _ => skip_field_for_tag(tag, &mut reader)?,
        }
    }
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_collection_ignores_dates_before_spotify_existed() {
        let mut entry = Entry {
            added_at: 882_057_600,
            ..Entry::default()
        };
        assert!(entry.added().is_none());
        entry.added_at = 1_700_000_000;
        assert!(entry.added().is_some());
    }

    #[test]
    fn collection_wire_retains_cursor_revision_and_removal() {
        let mut entry = Vec::new();
        {
            let mut writer = CodedOutputStream::vec(&mut entry);
            writer
                .write_string(1, "spotify:track:75UGzVK6Obcgg4TToPEJHk")
                .unwrap();
            writer.write_int32(2, 42).unwrap();
            writer.write_bool(3, true).unwrap();
            writer.write_string(4, "ignored context").unwrap();
            writer.flush().unwrap();
        }
        let mut page = Vec::new();
        {
            let mut writer = CodedOutputStream::vec(&mut page);
            writer.write_bytes(1, &entry).unwrap();
            writer.write_string(2, "next").unwrap();
            writer.write_string(3, "revision").unwrap();
            writer.flush().unwrap();
        }
        let parsed = decode_page(&page).unwrap();
        assert_eq!(parsed.next_page_token, "next");
        assert_eq!(parsed.sync_token, "revision");
        assert_eq!(parsed.items[0].added_at, 42);
        assert!(parsed.items[0].is_removed);
        assert_eq!(
            track_id(&parsed.items[0].uri).as_deref(),
            Some("75UGzVK6Obcgg4TToPEJHk")
        );
        assert!(decode_page(&page[..page.len() - 2]).is_err());
    }
}
