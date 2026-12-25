use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use super::{ArtistCredit, ContentVersion, HomeItem, ObjectKind, ObjectRef, PlaylistTrack};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ReleaseKind {
    Album,
    Single,
    Ep,
}

impl ReleaseKind {
    pub(crate) fn from_catalog_type(kind: &str) -> Option<Self> {
        let kind = kind.trim();
        if kind.eq_ignore_ascii_case("album") {
            Some(Self::Album)
        } else if kind.eq_ignore_ascii_case("single") {
            Some(Self::Single)
        } else if kind.eq_ignore_ascii_case("ep") {
            Some(Self::Ep)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ArtistReleaseMetadata {
    pub kind: Option<ReleaseKind>,
    pub date: Option<String>,
    pub barcode: Option<String>,
    pub musicbrainz_release_id: Option<String>,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct MusicPage {
    pub reference: ObjectRef,
    pub title: String,
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_credits: Vec<ArtistCredit>,
    pub artwork: Option<String>,
    pub url: Option<String>,
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_ref: Option<ObjectRef>,
    pub year: Option<u32>,
    pub duration: Option<u32>,
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_version: Option<ContentVersion>,
    pub isrc: Option<String>,
    pub barcode: Option<String>,
    pub tracks: Vec<PlaylistTrack>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub track_play_counts: BTreeMap<String, u64>,
    pub releases: Vec<HomeItem>,
    pub single: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_details: Option<ArtistDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_details: Option<ReleaseDetails>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ReleaseDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ReleaseKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub musicbrainz_release_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profile_links: Vec<ObjectRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_count: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disc_lengths: Vec<usize>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ArtistDetails {
    pub banner: Option<String>,
    pub monthly_listeners: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_listeners_caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biography: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followers: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile_links: Vec<ObjectRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub release_metadata: BTreeMap<String, ArtistReleaseMetadata>,
    #[serde(default)]
    pub releases_extended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_preview_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_progress: Option<ArtistReleaseProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spotify_discography: Option<SpotifyDiscographyProgress>,
    pub related: Vec<HomeItem>,
    pub release_is_single: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ArtistReleaseProgress {
    pub next_page: usize,
    pub total: Option<usize>,
    pub page_size: Option<usize>,
    pub seen: BTreeSet<u64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpotifyDiscographyProgress {
    pub next_offset: usize,
    pub total_groups: usize,
    pub release_ids: BTreeSet<String>,
    pub incomplete_pages: BTreeMap<usize, Vec<SpotifyEditionProgress>>,
    pub last_retried_offset: Option<usize>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpotifyEditionProgress {
    pub ids: BTreeSet<String>,
    pub lower_bound: usize,
    pub needs_terminal_marker: bool,
}

impl ArtistDetails {
    const RELATED_PREVIEW_LIMIT: usize = 4;

    pub(crate) fn related_preview(
        origin: &ObjectRef,
        candidates: impl IntoIterator<Item = HomeItem>,
    ) -> Vec<HomeItem> {
        let mut seen = HashSet::new();
        candidates
            .into_iter()
            .filter(|item| {
                !item.title.trim().is_empty()
                    && ObjectRef::from_item(origin.provider, item).is_some_and(|reference| {
                        reference.kind == ObjectKind::Artist
                            && &reference != origin
                            && seen.insert(reference.id)
                    })
            })
            .take(Self::RELATED_PREVIEW_LIMIT)
            .collect()
    }
}

impl MusicPage {
    pub(crate) fn new(reference: ObjectRef, title: String) -> Self {
        Self {
            url: reference.url(),
            reference,
            title,
            artists: Vec::new(),
            artist_credits: Vec::new(),
            artwork: None,
            album: None,
            album_ref: None,
            year: None,
            duration: None,
            version: None,
            content_version: None,
            isrc: None,
            barcode: None,
            tracks: Vec::new(),
            track_play_counts: BTreeMap::new(),
            releases: Vec::new(),
            single: false,
            artist_details: None,
            release_details: None,
        }
    }

    pub(crate) fn content_version(&self) -> ContentVersion {
        self.content_version.unwrap_or_default()
    }

    pub(crate) fn fill_missing_track_albums(&mut self) {
        debug_assert_eq!(self.reference.kind, ObjectKind::Album);
        for track in &mut self.tracks {
            if track.album_ref.is_none() {
                track.album_ref = Some(self.reference.clone());
                track.album = Some(self.title.clone());
            }
        }
    }
}
