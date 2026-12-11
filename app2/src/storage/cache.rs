use std::{
    fs, io,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags};

use crate::{
    music::likes::LikeIdentity,
    playlist::{Media, PlaylistKey, PlaylistTrack},
};

use super::{
    BUSY_TIMEOUT, DATABASE, Result, Store, lyrics, music, playlists, sound_cache, unsigned_column,
};

#[derive(Clone, Copy, Default)]
pub(crate) enum MeasuredBytes {
    #[default]
    Unknown,
    Complete(u64),
    Partial(u64),
}

impl MeasuredBytes {
    pub(crate) fn is_complete(self) -> bool {
        matches!(self, Self::Complete(_))
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct OfflineStorageUsage {
    pub audio_downloads: MeasuredBytes,
    pub audio_cache: MeasuredBytes,
    pub catalog_details: MeasuredBytes,
    pub catalog_playlists: MeasuredBytes,
    pub other_catalog: MeasuredBytes,
    pub lyrics: MeasuredBytes,
    pub references: MeasuredBytes,
    pub local_tags: MeasuredBytes,
}

impl OfflineStorageUsage {
    pub(crate) const AUDIO_LIMIT: u64 = sound_cache::MAX_CACHE_BYTES as u64;
    pub(crate) const CATALOG_DETAILS_LIMIT: u64 = music::CATALOG_DISK_BYTES as u64;
    pub(crate) const CATALOG_PLAYLISTS_LIMIT: u64 = music::CATALOG_PLAYLIST_DISK_BYTES as u64;
    pub(crate) const LYRICS_LIMIT: u64 = lyrics::MAX_SNAPSHOT_BYTES as u64;
    pub(crate) const LOCAL_TAGS_LIMIT: u64 = playlists::TAG_CACHE_MAX_BYTES as u64;

    pub(crate) fn read(profile: &Path) -> Result<Self> {
        crate::runtime::assert_not_foreground("offline storage usage");
        let mut connection =
            Connection::open_with_flags(profile.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        let snapshot = connection.transaction()?;
        let (audio_downloads, audio_cache) = audio_usage(&snapshot, profile).unwrap_or_default();
        Ok(Self {
            audio_downloads,
            audio_cache,
            catalog_details: measure_payload(
                &snapshot,
                &format!(
                    "SELECT COALESCE(SUM(encoded_bytes), 0) FROM music_snapshot WHERE {}",
                    music::CATALOG_DETAIL_SLOTS,
                ),
            ),
            catalog_playlists: measure_payload(
                &snapshot,
                &format!(
                    "SELECT COALESCE(SUM(encoded_bytes), 0) FROM music_snapshot WHERE {}",
                    music::CATALOG_PLAYLIST_SLOTS,
                ),
            ),
            other_catalog: measure_payload(
                &snapshot,
                &format!(
                    "SELECT (SELECT COALESCE(SUM(encoded_bytes), 0) FROM music_snapshot
                              WHERE NOT ({}) AND NOT ({}))
                          + (SELECT COALESCE(SUM(octet_length(payload)), 0) FROM home_cache)",
                    music::CATALOG_DETAIL_SLOTS,
                    music::CATALOG_PLAYLIST_SLOTS,
                ),
            ),
            lyrics: measure_payload(
                &snapshot,
                "SELECT COALESCE(SUM(octet_length(payload)), 0) FROM lyrics_snapshot",
            ),
            references: measure_payload(
                &snapshot,
                "SELECT COALESCE(SUM(octet_length(payload)), 0) FROM genius_snapshot",
            ),
            local_tags: measure_payload(
                &snapshot,
                "SELECT used_bytes FROM local_tag_cache_budget WHERE singleton = 1",
            ),
        })
    }
}

fn measure_payload(connection: &Connection, sql: &str) -> MeasuredBytes {
    connection
        .query_row(sql, [], |row| unsigned_column(row, 0))
        .map_or(MeasuredBytes::Unknown, MeasuredBytes::Complete)
}

fn audio_usage(connection: &Connection, profile: &Path) -> Result<(MeasuredBytes, MeasuredBytes)> {
    let profile = fs::canonicalize(profile)?;
    let directory = profile.join("sound-cache");
    let missing_root = match directory.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => {
            if fs::canonicalize(&directory)? != directory {
                return Ok((MeasuredBytes::Unknown, MeasuredBytes::Unknown));
            }
            false
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        _ => return Ok((MeasuredBytes::Unknown, MeasuredBytes::Unknown)),
    };
    let mut query =
        connection.prepare("SELECT file_name, byte_count, retained FROM sound_cache")?;
    let mut rows = query.query([])?;
    let mut totals = [0_u64; 2];
    let mut incomplete = [false; 2];
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let bytes: u64 = unsigned_column(row, 1)?;
        let retained: bool = row.get(2)?;
        let category = usize::from(retained);
        if missing_root || !sound_cache::valid_name(&name) {
            incomplete[category] = true;
            continue;
        }
        match directory.join(name).symlink_metadata() {
            Ok(metadata) if metadata.is_file() && metadata.len() == bytes => {
                totals[category] = totals[category].saturating_add(bytes);
            }
            _ => incomplete[category] = true,
        }
    }
    let result = |i: usize| {
        if incomplete[i] {
            MeasuredBytes::Partial(totals[i])
        } else {
            MeasuredBytes::Complete(totals[i])
        }
    };
    Ok((result(1), result(0)))
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CacheUsage {
    pub audio_bytes: u64,
    pub artwork_bytes: u64,
    pub metadata_bytes: u64,
    pub local_bytes: u64,
}

impl CacheUsage {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn total(self) -> u64 {
        self.audio_bytes
            .saturating_add(self.artwork_bytes)
            .saturating_add(self.metadata_bytes)
            .saturating_add(self.local_bytes)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrackAvailability {
    Original,
    Download,
    Cache,
    Metadata,
    Missing,
}

impl Store {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn cache_usage(&self) -> Result<CacheUsage> {
        let connection = self.connect()?;
        let audio_bytes: i64 = connection.query_row(
            "SELECT COALESCE(SUM(byte_count), 0) FROM sound_cache",
            [],
            |row| row.get(0),
        )?;
        let metadata_bytes: i64 = connection.query_row(
            "SELECT
                (SELECT COALESCE(SUM(encoded_bytes), 0) FROM music_snapshot)
              + (SELECT COALESCE(SUM(octet_length(payload)), 0) FROM home_cache)
              + (SELECT COALESCE(SUM(octet_length(payload)), 0) FROM lyrics_snapshot)
              + (SELECT COALESCE(SUM(octet_length(payload)), 0) FROM genius_snapshot)",
            [],
            |row| row.get(0),
        )?;
        let local_bytes: i64 = connection.query_row(
            "SELECT
                (SELECT COALESCE(SUM(bytes), 0) FROM local_tag_cache)
              + (SELECT COALESCE(SUM(
                    octet_length(path) + octet_length(title) + octet_length(artist)
                    + COALESCE(octet_length(album), 0)
                 ), 0) FROM local_playlist_track)",
            [],
            |row| row.get(0),
        )?;
        Ok(CacheUsage {
            audio_bytes: audio_bytes.max(0) as u64,
            artwork_bytes: directory_bytes(&self.directory().join("artwork")),
            metadata_bytes: metadata_bytes.max(0) as u64,
            local_bytes: local_bytes.max(0) as u64,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn track_availability(
        &self,
        playlist: &PlaylistKey,
        track: &PlaylistTrack,
    ) -> Result<TrackAvailability> {
        match &track.media {
            Some(Media::File(path)) if path.is_file() => return Ok(TrackAvailability::Original),
            Some(Media::File(_)) => return Ok(TrackAvailability::Missing),
            _ => {}
        }
        let Some(identity) = LikeIdentity::from_track(playlist, track) else {
            return Ok(TrackAvailability::Missing);
        };
        let slot = crate::model::scoped_key(crate::model::ObjectKind::Track, &identity.id);
        let provider = identity
            .provider
            .map(|provider| provider.as_str())
            .unwrap_or("");
        let profile = identity.profile.as_deref().unwrap_or("");
        match self.cached_audio_retention(&identity)? {
            Some(true) => return Ok(TrackAvailability::Download),
            Some(false) => return Ok(TrackAvailability::Cache),
            None => {}
        }
        if provider.is_empty() {
            return Ok(TrackAvailability::Missing);
        }
        let region = crate::model::region();
        if self.has_catalog_slot(&slot, provider, profile, &region)? {
            Ok(TrackAvailability::Metadata)
        } else {
            Ok(TrackAvailability::Missing)
        }
    }

    fn has_catalog_slot(
        &self,
        slot: &str,
        provider: &str,
        profile: &str,
        region: &str,
    ) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM music_snapshot
             WHERE slot = ?1 AND provider = ?2 AND profile_id = ?3 AND region = ?4
               AND (?3 = '' OR EXISTS (
                 SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
                 WHERE provider = ?2 AND profile_id = ?3 AND NOT EXISTS (
                     SELECT 1 FROM music_revoked
                     WHERE provider = ?2 AND profile_id = ?3
                       AND credential_ref = account.credential_ref
                 )
               )))",
            rusqlite::params![slot, provider, profile, region],
            |row| row.get(0),
        )?)
    }
}

fn directory_bytes(directory: &Path) -> u64 {
    let mut pending = vec![PathBuf::from(directory)];
    let mut total = 0_u64;
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata().map_or(0, |metadata| metadata.len()));
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::{
        providers::ProviderId,
        storage::{LocalChange, LocalChangeState},
    };

    use super::*;

    fn track(id: &str, media: Option<Media>) -> PlaylistTrack {
        PlaylistTrack {
            id: id.into(),
            title: "Track".into(),
            artist: "Artist".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            duration: None,
            added: None,
            artwork: None,
            media,
        }
    }

    #[test]
    fn usage_counts_metadata_audio_artwork_and_local_indexes_separately() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, quality)
                 VALUES ('{}\"x\"', 'x.flac', 1024, 0, 'flac')",
                [],
            )
            .unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO home_cache (kind, provider, profile_id, received_at_ms, payload)
                 VALUES ('guest', 'youtube-music', '', 0, ?1)",
                ["x".repeat(2048)],
            )
            .unwrap();
        let artwork = directory.path().join("artwork").join("spotify");
        fs::create_dir_all(&artwork).unwrap();
        fs::write(artwork.join("cover"), vec![0; 4096]).unwrap();
        let usage = store.cache_usage().unwrap();
        assert_eq!(usage.audio_bytes, 1024);
        assert_eq!(usage.artwork_bytes, 4096);
        assert!(usage.metadata_bytes >= 2048);
        assert_eq!(
            usage.total(),
            usage.audio_bytes + usage.artwork_bytes + usage.metadata_bytes + usage.local_bytes
        );
    }

    #[test]
    fn availability_distinguishes_originals_downloads_cache_and_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let original = directory.path().join("original.flac");
        fs::write(&original, b"audio").unwrap();
        let playlist = PlaylistKey::Local(1);
        assert_eq!(
            store
                .track_availability(&playlist, &track("original", Some(Media::File(original))))
                .unwrap(),
            TrackAvailability::Original
        );
        assert_eq!(
            store
                .track_availability(
                    &playlist,
                    &track(
                        "missing",
                        Some(Media::File(directory.path().join("gone.flac")))
                    )
                )
                .unwrap(),
            TrackAvailability::Missing
        );
        let identity = LikeIdentity::from_track(
            &playlist,
            &track("cached", Some(Media::Url("https://example.test".into()))),
        )
        .unwrap();
        let cache_dir = directory.path().join("sound-cache");
        fs::create_dir_all(&cache_dir).unwrap();
        fs::write(cache_dir.join("audio-cached"), b"x").unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, quality)
                 VALUES (?1, 'audio-cached', 1, 0, 'flac')",
                [serde_json::to_string(&identity).unwrap()],
            )
            .unwrap();
        assert_eq!(
            store
                .track_availability(
                    &playlist,
                    &track("cached", Some(Media::Url("https://example.test".into())))
                )
                .unwrap(),
            TrackAvailability::Cache
        );
    }

    #[test]
    fn catalog_clear_preserves_audio_and_download_preference_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path();
        let store = Store::open(profile).unwrap();
        let provider = ProviderId::YandexMusic;
        let source = PlaylistKey::Source {
            provider,
            profile: None,
            id: "guest".into(),
        };
        let local = PlaylistKey::Local(1);
        let original = profile.join("original.flac");
        fs::write(&original, b"original").unwrap();
        let local_track = track("original", Some(Media::File(original.clone())));
        let remote_track = |id: &str| {
            track(
                id,
                Some(Media::Provider {
                    provider,
                    id: id.into(),
                }),
            )
        };
        let (retained, cached, metadata) = (
            remote_track("101"),
            remote_track("102"),
            remote_track("103"),
        );
        let cache_dir = store.audio_directory();
        fs::create_dir_all(&cache_dir).unwrap();
        let retained_file = cache_dir.join("audio-retained");
        let cached_file = cache_dir.join("audio-temporary");
        for (track, path, keep, bytes) in [
            (&retained, &retained_file, true, b"retained".as_slice()),
            (&cached, &cached_file, false, b"temporary".as_slice()),
        ] {
            fs::write(path, bytes).unwrap();
            let identity = LikeIdentity::from_track(&source, track).unwrap();
            store
                .connect()
                .unwrap()
                .execute(
                    "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, retained, quality)
                     VALUES (?1, ?2, ?3, 0, ?4, 'flac')",
                    rusqlite::params![
                        serde_json::to_string(&identity).unwrap(),
                        path.file_name().unwrap().to_str().unwrap(),
                        bytes.len() as i64,
                        keep,
                    ],
                )
                .unwrap();
        }
        assert!(
            store
                .save_music_snapshot(
                    provider,
                    None,
                    &crate::model::region(),
                    "track:103",
                    &"info"
                )
                .unwrap()
        );
        assert!(store.sound_download_enabled(provider).unwrap());
        assert!(matches!(
            store
                .write_local_change(LocalChange::SoundDownload(provider, false))
                .unwrap(),
            LocalChangeState::Applied
        ));

        let availability = |store: &Store| {
            [
                store.track_availability(&local, &local_track).unwrap(),
                store.track_availability(&source, &retained).unwrap(),
                store.track_availability(&source, &cached).unwrap(),
                store.track_availability(&source, &metadata).unwrap(),
            ]
        };
        let mut expected = [
            TrackAvailability::Original,
            TrackAvailability::Download,
            TrackAvailability::Cache,
            TrackAvailability::Metadata,
        ];
        assert_eq!(availability(&store), expected);

        assert_eq!(store.clear_catalog_snapshots().unwrap().0, 1);
        expected[3] = TrackAvailability::Missing;
        assert_eq!(availability(&store), expected);
        drop(store);

        let reopened = Store::open(profile).unwrap();
        assert_eq!(availability(&reopened), expected);
        assert!(!reopened.sound_download_enabled(provider).unwrap());
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert_eq!(fs::read(retained_file).unwrap(), b"retained");
        assert_eq!(fs::read(cached_file).unwrap(), b"temporary");
    }
}
