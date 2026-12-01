use std::{collections::BTreeMap, sync::Arc};

use crate::music::{CatalogBinding, service::release_has_address};

use super::{
    AlternateStream, MusicPage, ObjectKind, ObjectRef, PageQuery, PlaylistKey, PlaylistTrack,
    STREAM_PROVIDERS, Store, recording, region,
};

#[cfg(test)]
mod tests;

pub(crate) fn album_streams(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
    index: usize,
) -> Result<Vec<AlternateStream>, String> {
    let PlaylistKey::Source {
        provider,
        profile,
        id,
    } = playlist
    else {
        return Ok(Vec::new());
    };
    let Some((ObjectKind::Album, id)) = crate::model::parse_scoped_key(id) else {
        return Ok(Vec::new());
    };
    let Some(native) = ObjectRef::native(*provider, ObjectKind::Album, id.to_owned()) else {
        return Ok(Vec::new());
    };
    let Some(owner) = CatalogBinding::new(native, profile.clone(), None) else {
        return Ok(Vec::new());
    };
    let Some(entity) = store
        .get_catalog_binding(&owner)
        .map_err(|error| error.to_string())?
    else {
        return Ok(Vec::new());
    };
    let Some(entity) = store
        .catalog_entity(&entity)
        .map_err(|error| error.to_string())?
    else {
        return Ok(Vec::new());
    };
    let region = region();
    let Some(source) = cached_page(store, &region, &owner)? else {
        return Ok(Vec::new());
    };
    let Some(queued) =
        recording(playlist, track).filter(|recording| recording.provider == *provider)
    else {
        return Ok(Vec::new());
    };
    let Some(source_row) = source.tracks.get(index).filter(|row| {
        row.id == track.id
            && recording(playlist, row).as_ref() == Some(&queued)
            && super::matching_album_track(row, track)
    }) else {
        return Ok(Vec::new());
    };

    let mut streams = BTreeMap::<_, Option<String>>::new();
    for candidate in entity.bindings.iter().filter(|candidate| {
        candidate.object.provider != *provider
            && STREAM_PROVIDERS.contains(&candidate.object.provider)
    }) {
        let Some(profile) = &candidate.profile else {
            continue;
        };
        let Some(page) = cached_page(store, &region, candidate)? else {
            continue;
        };
        if !super::validated_album_peer(&source, &page) {
            continue;
        }
        let variant_key = PlaylistKey::Source {
            provider: candidate.object.provider,
            profile: Some(profile.clone()),
            id: format!("album:{}", candidate.object.id),
        };
        let Some(variant) = page
            .tracks
            .get(index)
            .filter(|row| super::matching_album_track(source_row, row))
            .and_then(|track| recording(&variant_key, track))
            .filter(|recording| recording.provider == candidate.object.provider)
        else {
            continue;
        };
        streams
            .entry((variant.provider, profile.clone()))
            .and_modify(|previous| {
                if previous.as_ref() != Some(&variant.id) {
                    *previous = None;
                }
            })
            .or_insert(Some(variant.id));
    }
    Ok(streams
        .into_iter()
        .filter_map(|((provider, profile), id)| {
            Some(AlternateStream {
                provider,
                profile,
                id: id?,
                evidence: "Запись в подтверждённом издании",
            })
        })
        .collect())
}

fn cached_page(
    store: &Store,
    region: &str,
    binding: &CatalogBinding,
) -> Result<Option<Arc<MusicPage>>, String> {
    let account = if let Some(profile) = &binding.profile {
        let Some(account) = store
            .account(binding.object.provider, profile)
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        if store
            .account_revoked(&account)
            .map_err(|error| error.to_string())?
        {
            return Ok(None);
        }
        Some(account)
    } else {
        None
    };
    let query = PageQuery::for_account(store, &binding.object, account, region);
    let page = query.cached().map_err(|error| error.to_string())?;
    Ok(page
        .filter(|page| release_has_address(&page.data, &binding.object))
        .map(|page| page.data))
}
