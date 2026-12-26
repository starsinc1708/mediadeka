use std::collections::HashMap;

use librespot_core::{Session, SpotifyUri};
use librespot_protocol::{
    entity_extension_data::EntityExtensionData,
    extension_kind::ExtensionKind,
    metadata::{Album, Artist},
};
use protobuf::Message;

use crate::providers::{
    ErrorKind, HomeItem, ProviderError,
    collections::{SavedItem, incomplete},
};

use super::{
    super::{catalog, metadata},
    ARTIST_SET, COLLECTION_SET, Entry, entries,
};

const BATCH_SIZE: usize = 50;

pub(super) async fn albums(session: &Session) -> Result<Vec<SavedItem>, ProviderError> {
    let saved = entries(session, COLLECTION_SET, is_album).await?;
    cards(session, &saved, ExtensionKind::ALBUM_V4, album_card).await
}

pub(super) async fn artists(session: &Session) -> Result<Vec<SavedItem>, ProviderError> {
    let saved = match entries(session, ARTIST_SET, is_artist).await {
        Ok(saved) if !saved.is_empty() => saved,
        Ok(_) => entries(session, COLLECTION_SET, is_artist).await?,
        Err(error) if error.kind == ErrorKind::Rejected => {
            entries(session, COLLECTION_SET, is_artist).await?
        }
        Err(error) => return Err(error),
    };
    cards(session, &saved, ExtensionKind::ARTIST_V4, artist_card).await
}

fn is_album(uri: &str) -> bool {
    matches!(SpotifyUri::from_uri(uri), Ok(SpotifyUri::Album { .. }))
}

fn is_artist(uri: &str) -> bool {
    matches!(SpotifyUri::from_uri(uri), Ok(SpotifyUri::Artist { .. }))
}

async fn cards(
    session: &Session,
    entries: &[Entry],
    extension: ExtensionKind,
    card: impl Fn(&str, &[u8]) -> Option<(HomeItem, Option<u32>)>,
) -> Result<Vec<SavedItem>, ProviderError> {
    let mut cards = Vec::with_capacity(entries.len());
    for batch in entries.chunks(BATCH_SIZE) {
        let metadata = metadata::read_batch(
            session,
            batch.iter().map(|entry| entry.uri.as_str()),
            extension,
        )
        .await?;
        cards.extend(batch_cards(batch, metadata, &card)?);
    }
    Ok(cards)
}

fn batch_cards(
    batch: &[Entry],
    metadata: impl Iterator<Item = EntityExtensionData>,
    card: impl Fn(&str, &[u8]) -> Option<(HomeItem, Option<u32>)>,
) -> Result<Vec<SavedItem>, ProviderError> {
    let mut cards = Vec::with_capacity(batch.len());
    let mut metadata = metadata
        .map(|entry| (entry.entity_uri.clone(), entry))
        .collect::<HashMap<_, _>>();
    for entry in batch {
        let data = metadata.remove(&entry.uri).ok_or_else(incomplete)?;
        if matches!(data.header.status_code, 404 | 410) {
            return Err(incomplete());
        }
        if data.header.status_code >= 400 {
            return Err(ProviderError::new(
                ErrorKind::Network,
                crate::tr!("provider.spotify.collection-metadata-missing"),
            ));
        }
        let (item, year) = card(&entry.uri, &data.extension_data.value).ok_or_else(incomplete)?;
        cards.push(SavedItem {
            item,
            added: entry.added(),
            year,
        });
    }
    Ok(cards)
}

fn album_card(uri: &str, bytes: &[u8]) -> Option<(HomeItem, Option<u32>)> {
    let SpotifyUri::Album { id } = SpotifyUri::from_uri(uri).ok()? else {
        return None;
    };
    let album = Album::parse_from_bytes(bytes).ok()?;
    let title = album.name().trim();
    (!title.is_empty()).then(|| {
        (
            HomeItem {
                id: uri.to_owned(),
                title: title.to_owned(),
                subtitle: catalog::artists(&album.artist).join(", "),
                url: Some(format!("https://open.spotify.com/album/{}", id.to_base62())),
                artwork: catalog::album_artwork(&album),
            },
            catalog::album_year(&album),
        )
    })
}

fn artist_card(uri: &str, bytes: &[u8]) -> Option<(HomeItem, Option<u32>)> {
    let SpotifyUri::Artist { id } = SpotifyUri::from_uri(uri).ok()? else {
        return None;
    };
    let artist = Artist::parse_from_bytes(bytes).ok()?;
    let title = artist.name().trim();
    (!title.is_empty()).then(|| {
        (
            HomeItem {
                id: uri.to_owned(),
                title: title.to_owned(),
                subtitle: String::new(),
                url: Some(format!(
                    "https://open.spotify.com/artist/{}",
                    id.to_base62()
                )),
                artwork: catalog::artist_artwork(&artist),
            },
            None,
        )
    })
}

#[test]
fn missing_second_spotify_card_rejects_the_entire_batch() {
    let batch = ["A", "B"].map(|uri| Entry {
        uri: uri.into(),
        ..Default::default()
    });
    let metadata = |id: &str| EntityExtensionData {
        entity_uri: id.into(),
        ..Default::default()
    };
    let card = |id: &str, _: &[u8]| {
        Some((
            HomeItem {
                id: id.into(),
                title: id.into(),
                subtitle: String::new(),
                artwork: None,
                url: None,
            },
            None,
        ))
    };
    let missing = batch_cards(&batch, std::iter::once(metadata("A")), card);
    assert_eq!(missing.unwrap_err(), incomplete());
    let full = batch_cards(&batch, [metadata("B"), metadata("A")].into_iter(), card).unwrap();
    assert_eq!(
        full.iter()
            .map(|row| row.item.id.as_str())
            .collect::<Vec<_>>(),
        ["A", "B"]
    );
}
