mod artist;
pub(crate) mod catalog_identity;
pub(crate) mod entity_relations;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod identity;
pub(crate) mod independent;
pub(crate) mod library;
pub(crate) mod likes;
pub(crate) mod links;
pub(crate) mod lyrics;
mod matching;
mod negative_cache;
mod page_cache;
pub(crate) mod recommendations;
pub(crate) mod recording;
pub(crate) mod search;
pub(crate) mod search_cache;
pub(crate) mod search_identity;
mod service;
pub(crate) mod shared_reads;
pub(crate) mod sound;
pub(crate) mod spotify_access;
mod spotify_creation;
pub(crate) mod spotify_playlists;
pub(crate) mod station;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub(crate) use crate::model::{
    ArtistDetails, MusicPage, ReleaseKind, SearchInput, SearchQuery, normalized,
    qualified_track_title, region, search_url,
};
#[cfg(test)]
pub(crate) use crate::model::{ArtistReleaseMetadata, ReleaseDetails};

pub use crate::model::{ObjectKind, ObjectRef};
pub(crate) use artist::{ArtistProfile, ArtistRelease, ArtistReleaseSource};
pub(crate) use catalog_identity::{CatalogBinding, CatalogEntity, CatalogId};
pub(crate) use page_cache::{PageReceipt, clear_catalog_cache};

pub(crate) fn clear_page_failure(object: &ObjectRef) {
    page_cache::clear_negative_for(object);
}

pub(crate) fn invalidate_account_cache(provider: crate::providers::ProviderId, profile_id: &str) {
    recommendations::forget_skips(provider, profile_id);
    page_cache::invalidate_account(provider, profile_id);
    search_cache::invalidate_account(provider, profile_id);
    library::invalidate_playlist_account(provider, profile_id);
}
pub(crate) use service::confirmed_music_pairs;
#[cfg(test)]
pub(crate) use service::load_page;
pub(crate) use service::{
    CATALOG_PAGE_EVIDENCE, PageSpace, PageUpdate, PublicInput, ReleaseProfile, ScopedPage,
    is_soundcloud_set, load_catalog_page, load_spaced_page, prefetch_page, resolve_public_input,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ConfirmedLink {
    pub platform: String,
    pub id: String,
    pub url: String,
    pub evidence: String,
    pub checked_at: u64,
}

pub(crate) fn artist_names(names: &[String]) -> Vec<String> {
    let mut names: Vec<_> = names.iter().map(|name| normalized(name)).collect();
    names.retain(|name| !name.is_empty());
    names.sort_unstable();
    names.dedup();
    names
}

fn recording_title(page: &MusicPage) -> String {
    normalized(&qualified_track_title(&page.title, page.version.as_deref()))
}

fn isrc(value: Option<&str>) -> Option<String> {
    let value = value?.replace('-', "").to_ascii_uppercase();
    let bytes = value.as_bytes();
    (bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit))
    .then_some(value)
}

fn barcode(value: Option<&str>) -> Option<&str> {
    let value = value?.trim();
    (matches!(value.len(), 12..=14) && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.trim_start_matches('0'))
        .filter(|value| !value.is_empty())
}

fn same_track_list(wanted: &MusicPage, found: &MusicPage) -> bool {
    !wanted.tracks.is_empty()
        && wanted.tracks.len() == found.tracks.len()
        && wanted.tracks.iter().zip(&found.tracks).all(|(a, b)| {
            normalized(&a.title) == normalized(&b.title)
                && !a.artist.is_empty()
                && normalized(&a.artist) == normalized(&b.artist)
                && a.duration
                    .zip(b.duration)
                    .is_some_and(|(a, b)| a.abs_diff(b) <= 3)
        })
}

pub(crate) fn same_object(wanted: &MusicPage, found: &MusicPage) -> Option<&'static str> {
    if wanted.reference.kind == ObjectKind::Artist && found.reference.kind == ObjectKind::Artist {
        return artist::identity(wanted, found).map(artist::IdentityEvidence::label);
    }
    if wanted.reference.kind != found.reference.kind
        || recording_title(wanted) != recording_title(found)
        || wanted.title.trim().is_empty()
    {
        return None;
    }
    let artists = artist_names(&wanted.artists);
    let matching_artists = !artists.is_empty() && artists == artist_names(&found.artists);
    match wanted.reference.kind {
        ObjectKind::Track if matching_artists => {
            let durations = wanted.duration.zip(found.duration);
            if durations.is_some_and(|(a, b)| a.abs_diff(b) > 3_000) {
                return None;
            }
            match isrc(wanted.isrc.as_deref()).zip(isrc(found.isrc.as_deref())) {
                Some((a, b)) => (a == b).then_some("ISRC, исполнители и версия"),
                None => durations.map(|_| "Название, исполнители, версия и длительность"),
            }
        }
        ObjectKind::Album if matching_artists => {
            let codes = barcode(wanted.barcode.as_deref()).zip(barcode(found.barcode.as_deref()));
            if codes.is_some_and(|(a, b)| a != b)
                || wanted.year.zip(found.year).is_some_and(|(a, b)| a != b)
                || (!wanted.tracks.is_empty()
                    && !found.tracks.is_empty()
                    && wanted.tracks.len() != found.tracks.len())
            {
                return None;
            }
            if same_track_list(wanted, found)
                && (codes.is_some() || wanted.year.zip(found.year).is_some())
            {
                Some(if codes.is_some() {
                    "UPC/EAN и треклист"
                } else {
                    "Издание и треклист"
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}
