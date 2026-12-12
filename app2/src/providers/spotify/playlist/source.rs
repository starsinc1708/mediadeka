use super::*;
use crate::providers::transfer::{
    PlaylistContent, TransferPlaylist, TransferTrack, unavailable_title,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};

pub(super) fn validate_root(
    list: &SelectedListContent,
    offset: usize,
    snapshot: &mut Option<(Vec<u8>, usize)>,
) -> Result<(), ProviderError> {
    let total = list
        .length
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let content = list
        .contents
        .as_ref()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    if list.multiple_heads()
        || list.changes_require_resync()
        || list.revision().is_empty()
        || usize::try_from(content.pos()) != Ok(offset)
        || offset + content.items.len() > total
        || content.items.len() != content.meta_items.len()
        || content.items.iter().any(|item| {
            item.uri().starts_with("spotify:playlist:")
                && !matches!(
                    SpotifyUri::from_uri(item.uri()),
                    Ok(SpotifyUri::Playlist { .. })
                )
        })
    {
        return Err(invalid_response(PROVIDER));
    }
    if let Some((revision, length)) = snapshot {
        if revision.is_empty() || revision.as_slice() != list.revision() || *length != total {
            return Err(ProviderError::new(
                ErrorKind::InvalidResponse,
                crate::tr!("provider.spotify.playlist-changed"),
            ));
        }
    } else {
        *snapshot = Some((list.revision().to_vec(), total));
    }
    Ok(())
}

pub(crate) type Occurrence = (String, Option<String>);

pub(super) enum Read {
    Header,
    Order,
    Tracks,
}

pub(super) async fn read(
    session: &Session,
    id: &str,
    mode: Read,
) -> Result<(PlaylistContent, Vec<Occurrence>), ProviderError> {
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_response(PROVIDER))?;
    let first = page(session, &playlist_id, 0).await?;
    let owned = first.owner_username() == session.username();
    let private = if owned {
        root(session, None)
            .await?
            .find(id)
            .and_then(|e| e.card.private)
    } else {
        None
    };
    let mut positions_seen = Vec::new();
    let mut result = PlaylistContent {
        playlist: TransferPlaylist {
            id: id.to_owned(),
            title: nonempty(first.attributes.name()).ok_or_else(|| invalid_response(PROVIDER))?,
            description: nonempty(first.attributes.description()),
            artwork: playlist_artwork(&first.attributes),
            private,
            owned,
            track_count: Some(
                first
                    .length
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| invalid_response(PROVIDER))?,
            ),
        },
        revision: (!first.revision().is_empty()).then(|| STANDARD.encode(first.revision())),
        tracks: vec![],
    };
    if matches!(mode, Read::Header) {
        return Ok((result, positions_seen));
    }
    let mut cache = HashMap::new();
    walk(session, &playlist_id, first, async |items, _, _, _| {
        let ids = items
            .iter()
            .map(|item| track_id(item.uri()))
            .collect::<Vec<_>>();
        if matches!(mode, Read::Order) {
            positions_seen.extend(
                items.iter().zip(ids).map(|(item, id)| {
                    (id.unwrap_or_else(|| item.uri().to_owned()), added_at(item))
                }),
            );
            return Ok(());
        }
        let mut missing = Vec::new();
        for id in ids.iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(id.clone()) {
                missing.push(id.clone());
                slot.insert(None);
            }
        }
        for row in super::super::collection::tracks::metadata(session, &missing, false).await? {
            if let Some(id) = row.id.clone() {
                cache.insert(id, Some(row));
            }
        }
        result.tracks.extend(positions(ids, &cache));
        Ok(())
    })
    .await?;
    Ok((result, positions_seen))
}

fn positions(
    ids: Vec<Option<String>>,
    cache: &HashMap<String, Option<TransferTrack>>,
) -> impl Iterator<Item = TransferTrack> {
    ids.into_iter().map(|id| {
        id.and_then(|id| cache.get(&id)?.clone())
            .unwrap_or_else(|| TransferTrack {
                title: unavailable_title(),
                ..Default::default()
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_positions_and_repeated_ids_survive() {
        let id = Some("a".to_owned());
        let cache = HashMap::from([
            (
                "a".into(),
                Some(TransferTrack {
                    id: id.clone(),
                    ..Default::default()
                }),
            ),
            ("b".into(), None),
        ]);
        let rows = positions(vec![id.clone(), None, id.clone(), Some("b".into())], &cache);
        assert_eq!(
            rows.map(|t| t.id).collect::<Vec<_>>(),
            [id.clone(), None, id, None]
        );
    }
    #[test]
    fn root_requires_aligned_metadata_and_stable_revision() {
        let mut first = SelectedListContent {
            length: Some(0),
            revision: Some(vec![1]),
            ..Default::default()
        };
        first.contents.mut_or_insert_default().set_pos(0);
        let mut snapshot = None;
        validate_root(&first, 0, &mut snapshot).unwrap();
        first.set_revision(vec![2]);
        assert!(validate_root(&first, 0, &mut snapshot).is_err());
        first.set_length(1);
        first
            .contents
            .mut_or_insert_default()
            .items
            .push(Item::default());
        assert!(validate_root(&first, 0, &mut None).is_err());
    }
}
