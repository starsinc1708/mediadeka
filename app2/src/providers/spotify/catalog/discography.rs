use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

use tokio::time::timeout;

use crate::model::{SpotifyDiscographyProgress, SpotifyEditionProgress};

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
    extend_observed(page, credentials, cancelled, |_, _| {})
}

pub(super) fn extend_observed(
    page: &mut MusicPage,
    credentials: Option<&Credentials>,
    cancelled: &AtomicBool,
    mut observe: impl FnMut(Option<usize>, &Value),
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
        timeout(BATCH_TIMEOUT, async {
            let total = if let Some(cursor) = progress(page) {
                cursor.total_groups
            } else {
                let data = pathfinder::artist_discography_overview(session, &id).await?;
                observe(None, &data);
                overview_total(&page.reference, &data)?
            };
            extend_with(page, total, async |offset| {
                let data = pathfinder::artist_discography_page(session, &id, offset).await?;
                observe(Some(offset), &data);
                Ok(data)
            })
            .await
        })
        .await
        .map_err(|_| {
            ProviderError::new(
                ErrorKind::Network,
                crate::tr!("provider.spotify.catalog-item-timeout"),
            )
        })?
    })
}

async fn extend_with(
    page: &mut MusicPage,
    total_groups: usize,
    mut load: impl AsyncFnMut(usize) -> Result<Value, ProviderError>,
) -> Result<(), ProviderError> {
    if let Some(cursor) = progress(page).filter(|cursor| cursor.next_offset == cursor.total_groups)
    {
        let next = cursor
            .incomplete_pages
            .keys()
            .copied()
            .find(|offset| cursor.last_retried_offset.is_none_or(|last| *offset > last))
            .or_else(|| cursor.incomplete_pages.keys().next().copied());
        if let Some(offset) = next {
            let response = load(offset).await?;
            apply_page(page, total_groups, offset, &response)?;
        }
        return Ok(());
    }
    for _ in 0..PAGES_PER_BATCH {
        if progress(page).is_some_and(|cursor| cursor.next_offset == cursor.total_groups) {
            break;
        }
        let offset = progress(page).map_or(0, |cursor| cursor.next_offset);
        let response = load(offset).await?;
        apply_page(page, total_groups, offset, &response)?;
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

fn bound_all<'a>(reference: &ObjectRef, response: &'a Value) -> Result<&'a Value, ProviderError> {
    let artist = &response["artistUnion"];
    if bound_artist_overview(response, reference).is_none()
        && !(artist["__typename"] == "Artist" && artist["id"].is_null() && artist["uri"].is_null())
    {
        return Err(invalid_response(PROVIDER));
    }
    Ok(&artist["discography"]["all"])
}

fn count(value: &Value) -> Option<usize> {
    value.as_u64()?.try_into().ok()
}

fn overview_total(reference: &ObjectRef, response: &Value) -> Result<usize, ProviderError> {
    count(&bound_all(reference, response)?["totalCount"]).ok_or_else(|| invalid_response(PROVIDER))
}

fn apply_page(
    page: &mut MusicPage,
    total_groups: usize,
    offset: usize,
    response: &Value,
) -> Result<(), ProviderError> {
    let all = bound_all(&page.reference, response)?;
    let groups = all["items"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let prior = progress(page);
    let rereading = prior
        .and_then(|cursor| cursor.incomplete_pages.get(&offset))
        .filter(|_| prior.is_some_and(|cursor| cursor.next_offset == total_groups));
    let end = offset.saturating_add(groups.len());
    if all
        .get("totalCount")
        .is_some_and(|value| count(value) != Some(total_groups))
        || all
            .get("offset")
            .is_some_and(|value| value.as_u64() != Some(offset as u64))
        || prior.is_some_and(|cursor| cursor.total_groups != total_groups)
        || rereading.is_some_and(|previous| previous.len() != groups.len())
        || end > total_groups
        || (end < total_groups && groups.len() != pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE)
        || groups.len() > pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE
        || (total_groups == 0 && !page.releases.is_empty())
    {
        return Err(invalid_response(PROVIDER));
    }
    let mut page_groups = Vec::new();
    let mut release_ids = BTreeSet::new();
    let mut releases = Vec::new();
    let mut incomplete = false;
    for (index, group) in groups.iter().enumerate() {
        let editions = &group["releases"];
        let items = editions["items"]
            .as_array()
            .ok_or_else(|| invalid_response(PROVIDER))?;
        let previous_group = rereading.map(|previous| &previous[index]);
        let total = editions
            .get("totalCount")
            .map(|value| {
                count(value)
                    .filter(|total| *total >= items.len())
                    .ok_or_else(|| invalid_response(PROVIDER))
            })
            .transpose()?;
        let minimum = previous_group.map_or(0, |previous| previous.lower_bound);
        let lower_bound = minimum.max(total.unwrap_or(items.len()));
        let needs_terminal_marker = match editions.get("next") {
            Some(marker) => !marker.is_null(),
            None => {
                previous_group.is_some_and(|previous| previous.needs_terminal_marker)
                    && !total.is_some_and(|total| total >= minimum && total == items.len())
            }
        };
        incomplete |= items.len() < lower_bound || needs_terminal_marker;
        let mut ids = BTreeSet::new();
        for item in items {
            let (card, metadata) =
                artist_release(item, &page.title).ok_or_else(|| invalid_response(PROVIDER))?;
            if prior.is_some_and(|cursor| cursor.release_ids.contains(&card.id))
                && !previous_group.is_some_and(|previous| previous.ids.contains(&card.id))
            {
                return Err(invalid_response(PROVIDER));
            }
            if !release_ids.insert(card.id.clone()) {
                return Err(invalid_response(PROVIDER));
            }
            ids.insert(card.id.clone());
            releases.push((card, metadata));
        }
        if ids.is_empty() || previous_group.is_some_and(|previous| !previous.ids.is_subset(&ids)) {
            return Err(invalid_response(PROVIDER));
        }
        page_groups.push(SpotifyEditionProgress {
            ids,
            lower_bound,
            needs_terminal_marker,
        });
    }
    let rereading = rereading.is_some();
    let details = page
        .artist_details
        .get_or_insert_with(ArtistDetails::default);
    let cursor = details
        .spotify_discography
        .get_or_insert_with(|| SpotifyDiscographyProgress {
            total_groups,
            ..Default::default()
        });
    if rereading {
        cursor.last_retried_offset = Some(offset);
    } else {
        cursor.next_offset = end;
    }
    cursor.release_ids.append(&mut release_ids);
    if incomplete {
        cursor.incomplete_pages.insert(offset, page_groups);
    } else {
        cursor.incomplete_pages.remove(&offset);
    }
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
    details.releases_extended =
        cursor.next_offset == total_groups && cursor.incomplete_pages.is_empty();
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
