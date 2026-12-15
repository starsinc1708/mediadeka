use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

use tokio::time::timeout;

use crate::model::SpotifyDiscographyProgress;

use super::{
    ArtistDetails, ArtistReleaseMetadata, AtomicBool, Credentials, ErrorKind, HomeItem, MusicPage,
    ObjectKind, ObjectRef, PROVIDER, ProviderError, Value, artist_release, bound_artist_overview,
    invalid_response, pathfinder, with_session,
};

const PAGES_PER_BATCH: usize = 3;
const BATCH_TIMEOUT: Duration = Duration::from_secs(12);

pub(in crate::providers) fn extend_artist_releases(
    page: &mut MusicPage,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let Some(Credentials::Spotify {
        client_id,
        librespot: Some(saved),
        ..
    }) = credentials
    else {
        return Err(super::catalog::missing_access(PROVIDER));
    };
    if page.reference.provider != PROVIDER || page.reference.kind != ObjectKind::Artist {
        return Err(super::catalog::invalid_id(PROVIDER));
    }
    let id = page.reference.id.clone();
    with_session(client_id, saved, cancelled, async |session| {
        timeout(
            BATCH_TIMEOUT,
            extend_with(page, async |offset| {
                pathfinder::artist_discography_page(session, &id, offset).await
            }),
        )
        .await
        .map_err(|_| {
            ProviderError::new(
                ErrorKind::Network,
                crate::tr!("provider.spotify.catalog-item-timeout"),
            )
        })?
    })
}

pub(super) async fn extend_with(
    page: &mut MusicPage,
    mut load: impl AsyncFnMut(usize) -> Result<Value, ProviderError>,
) -> Result<(), ProviderError> {
    for _ in 0..PAGES_PER_BATCH {
        if progress(page).is_some_and(|cursor| cursor.next_offset == cursor.total_groups) {
            break;
        }
        let response = load(progress(page).map_or(0, |cursor| cursor.next_offset)).await?;
        apply_page(page, &response)?;
    }
    Ok(())
}

pub(in crate::providers) fn can_continue_artist_releases(
    previous: &MusicPage,
    latest: &MusicPage,
) -> bool {
    let start = progress(previous).map_or(0, |cursor| cursor.next_offset);
    progress(latest).is_some_and(|cursor| {
        cursor.next_offset < cursor.total_groups
            && cursor.next_offset
                >= start.saturating_add(PAGES_PER_BATCH * pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE)
    })
}

fn progress(page: &MusicPage) -> Option<&SpotifyDiscographyProgress> {
    page.artist_details.as_ref()?.spotify_discography.as_ref()
}

fn apply_page(page: &mut MusicPage, response: &Value) -> Result<(), ProviderError> {
    let artist = &response["artistUnion"];
    if bound_artist_overview(response, &page.reference).is_none()
        && !(artist["__typename"] == "Artist" && artist["id"].is_null() && artist["uri"].is_null())
    {
        return Err(invalid_response(PROVIDER));
    }
    let all = &artist["discography"]["all"];
    let total_groups = count(all).ok_or_else(|| invalid_response(PROVIDER))?;
    let groups = all["items"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let prior = progress(page);
    let offset = prior.map_or(0, |cursor| cursor.next_offset);
    let end = offset.saturating_add(groups.len());
    if all
        .get("offset")
        .is_some_and(|value| value.as_u64() != Some(offset as u64))
        || prior.is_some_and(|cursor| cursor.total_groups != total_groups)
        || end > total_groups
        || (end < total_groups && groups.len() != pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE)
        || groups.len() > pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE
        || (total_groups == 0 && !page.releases.is_empty())
    {
        return Err(invalid_response(PROVIDER));
    }
    let mut group_ids = BTreeSet::new();
    let mut release_ids = BTreeSet::new();
    let mut releases = Vec::new();
    let mut incomplete = prior.is_some_and(|cursor| cursor.incomplete_releases);
    for group in groups {
        let editions = &group["releases"];
        let items = editions["items"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        if let Some(total) = editions.get("totalCount") {
            let total = total.as_u64().ok_or_else(|| invalid_response(PROVIDER))?;
            if total < items.len() as u64 {
                return Err(invalid_response(PROVIDER));
            }
            incomplete |= total > items.len() as u64;
        }
        incomplete |= editions.get("next").is_some_and(|next| !next.is_null());
        let mut ids = BTreeSet::new();
        for item in items {
            let (card, metadata) =
                artist_release(item, &page.title).ok_or_else(|| invalid_response(PROVIDER))?;
            if !ids.insert(card.id.clone()) {
                return Err(invalid_response(PROVIDER));
            }
            if release_ids.insert(card.id.clone()) {
                releases.push((card, metadata));
            }
        }
        let group_id = ids
            .into_iter()
            .next()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        if prior.is_some_and(|cursor| cursor.group_ids.contains(&group_id))
            || !group_ids.insert(group_id)
        {
            return Err(invalid_response(PROVIDER));
        }
    }
    let details = page
        .artist_details
        .get_or_insert_with(ArtistDetails::default);
    let cursor = details
        .spotify_discography
        .get_or_insert_with(|| SpotifyDiscographyProgress {
            total_groups,
            ..Default::default()
        });
    cursor.next_offset = end;
    cursor.group_ids.append(&mut group_ids);
    cursor.release_ids.append(&mut release_ids);
    cursor.incomplete_releases = incomplete;
    let mut present: HashSet<_> = page.releases.iter().map(|card| card.id.clone()).collect();
    for (card, metadata) in releases {
        merge_metadata(&mut details.release_metadata, &card, metadata);
        if let Some(kind) = details.release_metadata[&card.id].kind {
            details
                .release_is_single
                .insert(card.id.clone(), kind == crate::model::ReleaseKind::Single);
        }
        if present.insert(card.id.clone()) {
            page.releases.push(card);
        }
    }
    details.releases_extended = end == total_groups && !incomplete;
    if details.releases_extended {
        let ids = &cursor.release_ids;
        page.releases.retain(|card| ids.contains(&card.id));
        details.release_metadata.retain(|id, _| ids.contains(id));
        details.release_is_single.retain(|id, _| ids.contains(id));
        details.release_preview_ids = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

fn count(value: &Value) -> Option<usize> {
    value["totalCount"].as_u64()?.try_into().ok()
}

fn merge_metadata(
    metadata: &mut std::collections::BTreeMap<String, ArtistReleaseMetadata>,
    card: &HomeItem,
    mut latest: ArtistReleaseMetadata,
) {
    if let Some(saved) = metadata.remove(&card.id) {
        latest.kind = latest.kind.or(saved.kind);
        latest.date = latest.date.or(saved.date);
        latest.barcode = latest.barcode.or(saved.barcode);
        latest.version = latest.version.or(saved.version);
        latest.musicbrainz_release_id = latest
            .musicbrainz_release_id
            .or(saved.musicbrainz_release_id);
    }
    metadata.insert(card.id.clone(), latest);
}
