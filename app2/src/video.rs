mod file_identity;
pub(crate) mod folder_watch;
mod identity;
mod model;
mod navigation;
mod progress;
mod scan;
mod schema;

pub(crate) use scan::cache_poster_bytes;
pub use schema::MIGRATION;

pub use identity::{
    ConflictReason, DuplicateResolution, EpisodeKey, EpisodeMatch, MatchEvidence, TitleKey,
    TitleMatch, compare_episodes, compare_titles, resolve_duplicates,
};
pub use model::{
    Artwork, Collection, CollectionItem, CollectionKind, Episode, ExternalId, ExternalScheme,
    Movie, ProbeState, ProfileScope, Season, Series, Source, SourceKind, Title, TitleKind, Video,
    VideoAvailability, VideoModelError,
};
pub use navigation::{VideoRoute, VideoSection};
pub use progress::{
    ContinueEntry, PlaybackState, Progress, ProgressPolicy, WatchEvent, WatchHistory,
    continue_watching, next_episode, progress,
};
pub use scan::{
    FolderScan, POSTER_URI_PREFIX, ParsedName, ScanError, ScannedVideo, cache_posters, now_ms,
    parse_name, parse_name_with_folders, prune_posters, scan_folder, valid_poster_key,
};

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, de};
use sha2::{Digest, Sha256};

use crate::model::reference::jellyfin_item_id;

const JELLYFIN_LOCATOR_PREFIX: &str = "jellyfin-item:";

macro_rules! video_id {
    ($name:ident, $label:literal) => {
        #[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(#[serde(deserialize_with = "deserialize_id")] String);

        impl $name {
            pub fn parse(value: impl Into<String>) -> Result<Self, VideoModelError> {
                let value = value.into();
                if !valid_id(&value) {
                    return Err(VideoModelError::InvalidId);
                }
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub(crate) fn stable(parts: &[&str]) -> Self {
                Self(stable_hex($label, parts))
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

video_id!(SourceId, "source");
video_id!(TitleId, "title");
video_id!(SeasonId, "season");
video_id!(EpisodeId, "episode");
video_id!(VideoId, "video");
video_id!(CollectionId, "collection");

impl SourceId {
    pub(crate) fn for_jellyfin(profile: &str) -> Self {
        Self::stable(&["jellyfin-account-v1", profile])
    }
}

pub(crate) fn jellyfin_locator(source: &SourceId, item: &str) -> String {
    format!("{JELLYFIN_LOCATOR_PREFIX}{source}:{item}")
}

pub(crate) fn has_jellyfin_locator_prefix(value: &str) -> bool {
    value.starts_with(JELLYFIN_LOCATOR_PREFIX)
}

pub(crate) fn jellyfin_locator_item<'a>(profile: &str, value: &'a str) -> Option<&'a str> {
    let (source, item) = value
        .strip_prefix(JELLYFIN_LOCATOR_PREFIX)?
        .split_once(':')?;
    (source == SourceId::for_jellyfin(profile).as_str() && jellyfin_item_id(item)).then_some(item)
}

pub fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn deserialize_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    if !valid_id(&value) {
        return Err(de::Error::custom("invalid video library ID"));
    }
    Ok(value)
}

fn stable_hex(label: &str, parts: &[&str]) -> String {
    let mut digest = Sha256::new();
    digest.update(label.as_bytes());
    for part in parts {
        digest.update([0]);
        digest.update(part.as_bytes());
    }
    let digest = digest.finalize();
    digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ResumeKey([u8; 32]);

impl ResumeKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn parse_hex(value: &str) -> Result<Self, VideoModelError> {
        if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(VideoModelError::InvalidResumeKey);
        }
        let mut bytes = [0; 32];
        for (index, chunk) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let chunk =
                std::str::from_utf8(chunk).map_err(|_| VideoModelError::InvalidResumeKey)?;
            bytes[index] =
                u8::from_str_radix(chunk, 16).map_err(|_| VideoModelError::InvalidResumeKey)?;
        }
        Ok(Self(bytes))
    }
}

impl Serialize for ResumeKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ResumeKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::parse_hex(&value).map_err(de::Error::custom)
    }
}

pub fn file_resume_key(canonical: &Path, size: u64, modified_nanos: u128) -> ResumeKey {
    let mut digest = Sha256::new();
    digest.update(size.to_le_bytes());
    digest.update(modified_nanos.to_le_bytes());
    digest.update(canonical.as_os_str().as_encoded_bytes());
    ResumeKey(digest.finalize().into())
}

#[cfg(test)]
mod tests;
