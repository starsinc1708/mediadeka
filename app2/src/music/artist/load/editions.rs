use std::collections::{BTreeMap, HashSet};

use crate::{
    music::{
        MusicPage, ObjectRef, ScopedPage, barcode, normalized, page_cache::PageQuery,
        qualified_track_title, service::stable_cached_edition,
    },
    storage::Account,
};

use super::{
    super::{
        ArtistReleaseSource, compatible, edition_match, edition_title, has_address, release_sources,
    },
    Request,
};

// Artist pages can contain hundreds of releases. Try only unambiguous title
// pairs near the front of the catalogues, using the ordinary album cache.
const PAIR_LIMIT: usize = 6;
const REQUIRED_EDITIONS: usize = 2;

pub(super) fn corroborates(
    request: &Request<'_>,
    origin: &ScopedPage,
    origin_account: Option<&Account>,
    other: &ScopedPage,
    other_account: &Account,
) -> bool {
    let mut edition_ids = HashSet::new();
    for (left, right) in candidates(origin, other) {
        let Some((a, b)) = albums(request, &left, origin_account, &right, other_account) else {
            continue;
        };
        if let Some(id) = verified_id(&a, &b)
            && exact_credit(&a, &origin.page)
            && exact_credit(&b, &other.page)
        {
            edition_ids.insert(id);
            if edition_ids.len() >= REQUIRED_EDITIONS {
                return true;
            }
        }
    }
    false
}

pub(super) fn confirmed(
    request: &Request<'_>,
    origin: &ScopedPage,
    origin_account: Option<&Account>,
    other: &ScopedPage,
    other_account: &Account,
) -> Vec<(ObjectRef, ObjectRef)> {
    candidates(origin, other)
        .into_iter()
        .filter(|(a, b)| !edition_match(a, b, &[]))
        .filter_map(|(left, right)| {
            let (a, b) = albums(request, &left, origin_account, &right, other_account)?;
            stable_cached_edition(&a, &b).then_some((left.object, right.object))
        })
        .collect()
}

fn candidates(a: &ScopedPage, b: &ScopedPage) -> Vec<(ArtistReleaseSource, ArtistReleaseSource)> {
    let left: Vec<_> = release_sources(a).collect();
    let mut counts = BTreeMap::<_, usize>::new();
    for candidate in &left {
        *counts.entry(edition_title(candidate)).or_default() += 1;
    }
    let mut right = BTreeMap::new();
    for candidate in release_sources(b) {
        let title = edition_title(&candidate);
        right
            .entry(title)
            .and_modify(|value| *value = None)
            .or_insert(Some(candidate));
    }
    left.into_iter()
        .filter_map(|left| {
            let title = edition_title(&left);
            if title.is_empty() || counts[&title] != 1 {
                return None;
            }
            let right = right.remove(&title).flatten()?;
            compatible(&left, &right).then_some((left, right))
        })
        .take(PAIR_LIMIT)
        .collect()
}

fn albums(
    request: &Request<'_>,
    left: &ArtistReleaseSource,
    left_account: Option<&Account>,
    right: &ArtistReleaseSource,
    right_account: &Account,
) -> Option<(std::sync::Arc<MusicPage>, std::sync::Arc<MusicPage>)> {
    let read = |object: &ObjectRef, account: Option<&Account>| {
        if request.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let query = PageQuery::for_account(request.store, object, account.cloned(), request.region);
        let found = match query.cached() {
            Ok(Some(page)) => page.data,
            _ => query.refresh(request.cancelled).ok()?,
        };
        has_address(&found, object).then_some(found)
    };
    Some((
        read(&left.object, left_account)?,
        read(&right.object, Some(right_account))?,
    ))
}

fn verified_id(a: &MusicPage, b: &MusicPage) -> Option<String> {
    let (left, right) = barcode(a.barcode.as_deref()).zip(barcode(b.barcode.as_deref()))?;
    let edition =
        |page: &MusicPage| normalized(&qualified_track_title(&page.title, page.version.as_deref()));
    let title = edition(a);
    (left == right
        && !title.is_empty()
        && title == edition(b)
        && a.year.zip(b.year).is_none_or(|(a, b)| a == b)
        && (a.tracks.is_empty() || b.tracks.is_empty() || a.tracks.len() == b.tracks.len()))
    .then(|| left.to_owned())
}

fn exact_credit(album: &MusicPage, artist: &MusicPage) -> bool {
    let name = normalized(&artist.title);
    let mut candidates = album
        .artist_credits
        .iter()
        .filter(|credit| normalized(&credit.name) == name);
    !name.is_empty()
        && candidates
            .next()
            .and_then(|credit| credit.reference.as_ref())
            == Some(&artist.reference)
        && candidates.all(|credit| credit.reference.as_ref() == Some(&artist.reference))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{music::ObjectKind, providers::ProviderId};

    #[test]
    fn a_barcode_cannot_merge_different_editions() {
        let mut left = MusicPage::new(
            ObjectRef {
                provider: ProviderId::YandexMusic,
                kind: ObjectKind::Album,
                id: "11".into(),
            },
            "Диск".into(),
        );
        left.barcode = Some("0781234567800".into());
        let mut right = left.clone();
        right.reference.provider = ProviderId::YouTubeMusic;
        assert!(verified_id(&left, &right).is_some());
        right.version = Some("Deluxe".into());
        assert!(verified_id(&left, &right).is_none());
        right.version = Some("Концертная запись".into());
        assert!(verified_id(&left, &right).is_none());
    }
}
