mod publish;
pub(super) mod staging;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{music::likes::LikeIdentity, providers::ProviderId};

use super::{ACTIVE_ACCOUNT, Result, Store, parse_provider};

pub(super) const MAX_CACHE_BYTES: i64 = 2 * 1024 * 1024 * 1024;

pub(super) const MIGRATION: &str = "CREATE TABLE sound_cache (
    identity TEXT PRIMARY KEY NOT NULL,
    file_name TEXT NOT NULL UNIQUE,
    byte_count INTEGER NOT NULL CHECK (byte_count > 0),
    last_played INTEGER NOT NULL,
    retained INTEGER NOT NULL DEFAULT 0 CHECK (retained IN (0,1)),
    quality TEXT NOT NULL
) STRICT;
CREATE TABLE sound_cache_garbage (file_name TEXT PRIMARY KEY NOT NULL) STRICT;
CREATE TABLE sound_cache_origin (
    identity TEXT NOT NULL REFERENCES sound_cache(identity) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    playlist_id TEXT NOT NULL,
    PRIMARY KEY (identity, provider, profile_id, playlist_id)
) STRICT;
CREATE TABLE sound_download_disabled (provider TEXT PRIMARY KEY NOT NULL) STRICT;";

pub(super) const PROVENANCE_MIGRATION: &str = "
ALTER TABLE sound_cache ADD COLUMN audio_provider TEXT;
ALTER TABLE sound_cache ADD COLUMN audio_profile_id TEXT CHECK (
    (audio_provider IS NULL AND audio_profile_id IS NULL) OR
    (audio_provider IS NOT NULL AND audio_profile_id IS NOT NULL
     AND length(audio_provider) > 0 AND length(audio_profile_id) > 0)
);";

pub(crate) struct CachedAudio {
    pub path: PathBuf,
    #[cfg(windows)]
    pub byte_count: u64,
    pub quality: crate::playback::AudioQuality,
    pub owner: Option<(ProviderId, String)>,
}

impl Store {
    pub(super) fn audio_directory(&self) -> PathBuf {
        self.database.with_file_name("sound-cache")
    }

    pub(crate) fn sound_partial_directory(&self) -> Result<PathBuf> {
        let directory = self.audio_directory().join("partial");
        std::fs::create_dir_all(&directory)?;
        Ok(directory)
    }

    pub(crate) fn sound_download_enabled(&self, provider: ProviderId) -> Result<bool> {
        Ok(!self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM sound_download_disabled WHERE provider=?1)",
            [provider.as_str()],
            |row| row.get::<_, bool>(0),
        )?)
    }

    pub(super) fn set_sound_download_enabled_in(
        connection: &Connection,
        provider: ProviderId,
        enabled: bool,
    ) -> Result<()> {
        let sql = if enabled {
            "DELETE FROM sound_download_disabled WHERE provider=?1"
        } else {
            "INSERT OR IGNORE INTO sound_download_disabled (provider) VALUES (?1)"
        };
        connection.execute(sql, [provider.as_str()])?;
        Ok(())
    }

    pub(crate) fn cached_recordings(&self) -> Result<HashSet<LikeIdentity>> {
        Ok(self.cached_recording_retention(None)?.into_keys().collect())
    }

    pub(crate) fn cached_recording_retention(
        &self,
        owner: Option<(ProviderId, &str)>,
    ) -> Result<HashMap<LikeIdentity, bool>> {
        let directory = self.audio_directory();
        let connection = self.connect()?;
        let (provider, profile_id) = owner
            .map(|(provider, profile_id)| (Some(provider.as_str()), Some(profile_id)))
            .unwrap_or_default();
        let mut rows = connection.prepare(&format!(
            "SELECT identity, file_name, byte_count, retained FROM sound_cache
             WHERE ?1 IS NULL OR (
                 audio_provider = ?1 AND audio_profile_id = ?2 AND EXISTS (
                     SELECT 1 FROM ({ACTIVE_ACCOUNT}) WHERE provider = ?1 AND profile_id = ?2
                 )
             )"
        ))?;
        let mut recordings = HashMap::new();
        for row in rows.query_map(params![provider, profile_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })? {
            let (identity, name, size, retained) = row?;
            if existing_file(&directory, &name, size) {
                let identity: LikeIdentity = serde_json::from_str(&identity)?;
                if owner.is_none_or(|(provider, profile_id)| {
                    identity.provider == Some(provider)
                        && identity.profile.as_deref() == Some(profile_id)
                }) {
                    recordings.insert(identity, retained);
                }
            }
        }
        Ok(recordings)
    }

    pub(super) fn cached_audio_retention(&self, identity: &LikeIdentity) -> Result<Option<bool>> {
        let identity = serde_json::to_string(identity)?;
        let cached = self
            .connect()?
            .query_row(
                "SELECT file_name, byte_count, retained FROM sound_cache WHERE identity=?1",
                [&identity],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(cached.and_then(|(name, size, retained)| {
            existing_file(&self.audio_directory(), &name, size).then_some(retained)
        }))
    }

    pub(crate) fn cached_audio(
        &self,
        entry: &crate::playback::QueueEntry,
    ) -> Result<Option<CachedAudio>> {
        let Some(identity) = LikeIdentity::from_track(&entry.playlist, &entry.track) else {
            return Ok(None);
        };
        let identity = serde_json::to_string(&identity)?;
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT file_name, byte_count, quality, audio_provider, audio_profile_id
                 FROM sound_cache WHERE identity=?1",
                [&identity],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((name, size, quality, provider, profile)) = row else {
            return Ok(None);
        };
        let directory = self.audio_directory();
        if !existing_file(&directory, &name, size) {
            connection.execute(
                "DELETE FROM sound_cache WHERE identity=?1 AND file_name=?2",
                (&identity, &name),
            )?;
            return Ok(None);
        }
        Ok(Some(CachedAudio {
            path: directory.join(name),
            #[cfg(windows)]
            byte_count: u64::try_from(size).map_err(|_| super::StoreError::InvalidData)?,
            quality: serde_json::from_str(&quality)?,
            owner: provider
                .as_deref()
                .and_then(parse_provider)
                .zip(profile.filter(|profile| !profile.is_empty())),
        }))
    }

    pub(crate) fn touch_cached_audio(&self, path: &Path) -> Result<()> {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            self.connect()?.execute(
                "UPDATE sound_cache SET last_played=CAST(unixepoch('subsec') * 1000 AS INTEGER) WHERE file_name=?1",
                [name],
            )?;
        }
        Ok(())
    }
}

pub(super) fn abandoned_sound_cutoff() -> SystemTime {
    SystemTime::now()
        .checked_sub(Duration::from_secs(7 * 24 * 60 * 60))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn existing_file(directory: &Path, name: &str, size: i64) -> bool {
    // The index accepts only cache-owned filenames. A profile database is
    // never allowed to resolve an arbitrary path for playback.
    valid_name(name)
        && directory
            .join(name)
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file() && i64::try_from(metadata.len()) == Ok(size))
}

pub(super) fn valid_name(name: &str) -> bool {
    name.starts_with("audio-")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
