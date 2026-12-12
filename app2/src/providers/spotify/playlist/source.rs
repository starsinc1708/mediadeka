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
    if usize::try_from(content.pos()) != Ok(offset)
        || offset + content.items.len() > total
        || content.items.len() != content.meta_items.len()
        || content
            .items
            .iter()
            .zip(&content.meta_items)
            .any(|(item, meta)| {
                item.uri().starts_with("spotify:playlist:")
                    && (!matches!(
                        SpotifyUri::from_uri(item.uri()),
                        Ok(SpotifyUri::Playlist { .. })
                    ) || nonempty(meta.attributes.name()).is_none())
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

pub(in crate::providers::spotify) async fn read(
    session: &Session,
    id: &str,
) -> Result<PlaylistContent, ProviderError> {
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_response(PROVIDER))?;
    let first = page(session, &playlist_id, 0).await?;
    let mut result = PlaylistContent {
        playlist: TransferPlaylist {
            id: id.to_owned(),
            title: nonempty(first.attributes.name()).ok_or_else(|| invalid_response(PROVIDER))?,
            description: nonempty(first.attributes.description()),
            artwork: playlist_artwork(&first.attributes),
            private: None,
            owned: first.owner_username() == session.username(),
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
    let mut cache = HashMap::new();
    walk(session, &playlist_id, first, async |items, _, _, _| {
        let ids = items
            .iter()
            .map(|item| track_id(item.uri()))
            .collect::<Vec<_>>();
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
    Ok(result)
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
