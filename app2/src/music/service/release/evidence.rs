use serde::{Deserialize, Serialize};

use crate::{
    model::valid_mbid,
    music::{
        MusicPage, ObjectKind, ObjectRef, ReleaseKind,
        artist::{compatible_edition_labels, release_date},
        artist_names, barcode, normalized, recording_title,
    },
    playlist::PlaylistTrack,
    providers::ProviderId,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum Evidence {
    CatalogueLink,
    KnownCatalog,
    MusicBrainzRelease,
    Barcode,
}

const LEGACY_BARCODE_LABEL: &str = "UPC/EAN и треклист";

impl Evidence {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::CatalogueLink => "Точная ссылка издания в каталоге",
            Self::KnownCatalog => "Подтверждённая привязка Mediadeka",
            Self::MusicBrainzRelease => "MusicBrainz Release ID",
            Self::Barcode => "UPC/EAN и совместимое издание",
        }
    }
}

pub(crate) fn is_barcode_proof(label: &str) -> bool {
    label == Evidence::Barcode.label() || label == LEGACY_BARCODE_LABEL
}

pub(super) fn is_release(object: &ObjectRef) -> bool {
    object.kind == ObjectKind::Album && object.is_valid()
}

pub(in crate::music) fn has_address(page: &MusicPage, address: &ObjectRef) -> bool {
    let reference = &page.reference;
    is_release(reference)
        && is_release(address)
        && reference.provider == address.provider
        && (reference == address
            || address.provider == ProviderId::Jellyfin
                && crate::providers::catalog::same_jellyfin_item_id(&reference.id, &address.id)
            || page
                .url
                .as_deref()
                .and_then(ObjectRef::from_url)
                .is_some_and(|link| {
                    link == *address
                        || address.provider == ProviderId::SoundCloud
                            && link.provider == address.provider
                            && link.kind == ObjectKind::Playlist
                            && link.id == address.id
                }))
}

pub(super) fn catalogue_links(
    page: &MusicPage,
    target: ProviderId,
) -> impl Iterator<Item = &ObjectRef> {
    page.release_details
        .iter()
        .flat_map(|details| &details.profile_links)
        .filter(move |link| link.provider == target && is_release(link))
}

pub(super) fn verify(left: &MusicPage, right: &MusicPage) -> Option<Evidence> {
    if !compatible(left, right) {
        return None;
    }
    if release_id(left)
        .zip(release_id(right))
        .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
    {
        return Some(Evidence::MusicBrainzRelease);
    }
    if barcode(left.barcode.as_deref())
        .zip(barcode(right.barcode.as_deref()))
        .is_some_and(|(left, right)| left == right)
        && !recording_title(left).is_empty()
        && recording_title(left) == recording_title(right)
        && !left
            .tracks
            .iter()
            .chain(&right.tracks)
            .any(unavailable_placeholder)
    {
        return Some(Evidence::Barcode);
    }
    (catalogue_links(left, right.reference.provider)
        .next()
        .is_some()
        || catalogue_links(right, left.reference.provider)
            .next()
            .is_some())
    .then_some(Evidence::CatalogueLink)
}

pub(in crate::music) fn stable_cached_edition(left: &MusicPage, right: &MusicPage) -> bool {
    match verify(left, right) {
        Some(Evidence::MusicBrainzRelease | Evidence::Barcode) => true,
        Some(Evidence::CatalogueLink) => {
            catalogue_links(left, right.reference.provider)
                .next()
                .is_some()
                && catalogue_links(right, left.reference.provider)
                    .next()
                    .is_some()
        }
        _ => false,
    }
}

pub(crate) fn verified_album_order(left: &MusicPage, right: &MusicPage) -> bool {
    !left.tracks.is_empty()
        && count(left) == Some(left.tracks.len())
        && count(right) == Some(right.tracks.len())
        && left.tracks.len() == right.tracks.len()
        && compatible(left, right)
        && left
            .tracks
            .iter()
            .zip(&right.tracks)
            .all(|(left, right)| strict_recording_name(left, right))
}

pub(crate) fn aligned_recording(left: &PlaylistTrack, right: &PlaylistTrack) -> bool {
    strict_recording_name(left, right)
        && left
            .duration
            .zip(right.duration)
            .is_some_and(|(a, b)| a > 0 && b > 0 && a.abs_diff(b) <= 2)
}

fn strict_recording_name(left: &PlaylistTrack, right: &PlaylistTrack) -> bool {
    let equal = |left: &str, right: &str| {
        let left = normalized(left);
        !left.is_empty() && left == normalized(right)
    };
    equal(&left.title, &right.title)
        && if left.artists.is_empty() || right.artists.is_empty() {
            equal(&left.artist, &right.artist)
        } else {
            let left = artist_names(&left.artists);
            !left.is_empty() && left == artist_names(&right.artists)
        }
}

pub(super) fn compatible(left: &MusicPage, right: &MusicPage) -> bool {
    is_release(&left.reference)
        && is_release(&right.reference)
        && left.reference.provider != right.reference.provider
        && kind(left).zip(kind(right)).is_none_or(|(a, b)| a == b)
        && year(left).zip(year(right)).is_none_or(|(a, b)| a == b)
        && count(left).zip(count(right)).is_none_or(|(a, b)| a == b)
        && barcode(left.barcode.as_deref())
            .zip(barcode(right.barcode.as_deref()))
            .is_none_or(|(a, b)| a == b)
        && release_id(left)
            .zip(release_id(right))
            .is_none_or(|(a, b)| a.eq_ignore_ascii_case(b))
        && compatible_edition_labels(
            &left.title,
            left.version.as_deref(),
            &right.title,
            right.version.as_deref(),
        )
        && same_credits(&left.artists, &right.artists)
        && matching_tracks(left, right)
        && catalogue_links(left, right.reference.provider).all(|link| has_address(right, link))
        && catalogue_links(right, left.reference.provider).all(|link| has_address(left, link))
}

fn kind(page: &MusicPage) -> Option<ReleaseKind> {
    page.release_details
        .as_ref()
        .and_then(|details| details.kind)
        .or(page.single.then_some(ReleaseKind::Single))
}

fn year(page: &MusicPage) -> Option<u32> {
    page.release_details
        .as_ref()
        .and_then(|details| details.date.as_deref())
        .and_then(release_date)
        .and_then(|date| date[..4].parse().ok())
        .or(page.year)
}

fn release_id(page: &MusicPage) -> Option<&str> {
    let value = page
        .release_details
        .as_ref()?
        .musicbrainz_release_id
        .as_deref()?
        .trim();
    valid_mbid(value).then_some(value)
}

fn count(page: &MusicPage) -> Option<usize> {
    page.release_details
        .as_ref()
        .and_then(|details| details.track_count)
        .or_else(|| (!page.tracks.is_empty()).then_some(page.tracks.len()))
}

fn matching_tracks(left: &MusicPage, right: &MusicPage) -> bool {
    let complete = |page: &MusicPage| count(page).is_some_and(|count| count == page.tracks.len());
    !complete(left)
        || !complete(right)
        || left.tracks.iter().zip(&right.tracks).all(|(a, b)| {
            unavailable_placeholder(a)
                || unavailable_placeholder(b)
                || (same_known_name(&a.title, &b.title)
                    && track_credits(a, b)
                    && a.duration
                        .zip(b.duration)
                        .is_none_or(|(a, b)| a == 0 || b == 0 || a.abs_diff(b) <= 3))
        })
}

fn unavailable_placeholder(track: &PlaylistTrack) -> bool {
    track.media.is_none()
        && track.duration.is_none()
        && track.artist.is_empty()
        && track.artists.is_empty()
        && track.artist_credits.is_empty()
        && track.title == crate::localization::base_text("catalog.unavailable-track-title")
}

fn track_credits(left: &PlaylistTrack, right: &PlaylistTrack) -> bool {
    if !left.artists.is_empty() && !right.artists.is_empty() {
        same_credits(&left.artists, &right.artists)
    } else {
        same_known_name(&left.artist, &right.artist)
    }
}

fn same_credits(left: &[String], right: &[String]) -> bool {
    let left = artist_names(left);
    let right = artist_names(right);
    left.is_empty() || right.is_empty() || left == right
}

fn same_known_name(left: &str, right: &str) -> bool {
    let left = normalized(left);
    let right = normalized(right);
    left.is_empty() || right.is_empty() || left == right
}
