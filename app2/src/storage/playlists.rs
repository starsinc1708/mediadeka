mod acquired;
mod exports;
mod folders;
mod imports;
mod lidarr;
pub(super) mod membership;

use crate::tr;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::SystemTime,
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::sync::atomic::Ordering;

use crate::{
    model::SearchQuery,
    music::likes::LikeIdentity,
    playlist::{Media, Playlist, PlaylistTrack},
    providers::ProviderId,
};

use super::{Result, Store, StoreError, unsigned_column};
pub(super) use folders::upsert_staged;
pub(crate) use folders::{FolderChange, FolderScan};
pub(super) use folders::{LOCAL_FOLDERS_MIGRATION, OfflineFolderQueue};
pub(crate) use imports::{ImportProgress, is_m3u_path};
pub(super) use imports::{
    TAG_CACHE_BUDGET_MIGRATION, TAG_CACHE_MAX_BYTES, install_tag_cache_budget,
};
pub(super) use imports::{display_path, is_audio_path, stage_manifest};

pub(super) const TAG_CACHE_MIGRATION: &str = imports::TAG_CACHE_MIGRATION;
pub(super) const EMBEDDED_COVER_MIGRATION: &str =
    "ALTER TABLE local_playlist_track ADD COLUMN embedded_cover_sha256 TEXT
     CHECK (embedded_cover_sha256 IS NULL OR
            (length(embedded_cover_sha256) = 64 AND embedded_cover_sha256 NOT GLOB '*[^0-9a-f]*'));";
pub(super) const LIBRARY_LOOKUP_MIGRATION: &str =
    "CREATE INDEX local_playlist_track_path ON local_playlist_track(path);";
pub(super) const LOCAL_PATH_NOCASE_MIGRATION: &str =
    "CREATE INDEX local_playlist_track_path_nocase ON local_playlist_track(path COLLATE NOCASE);";
pub(super) const LIBRARY_ORDER_MIGRATION: &str =
    "CREATE INDEX local_playlist_track_added ON local_playlist_track(added, playlist_id, ordinal);";
pub(super) const LOCAL_PLAYLIST_REVISION_MIGRATION: &str = "ALTER TABLE local_playlist ADD COLUMN revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0);";

const M3U_BYTES_LIMIT: usize = 8 * 1024 * 1024;
const M3U_TRACK_METADATA_PREFIX: &str = "#MEDIADEKA-TRACK-V1:";

#[derive(Deserialize, Serialize)]
struct M3uTrackMetadata {
    title: String,
    artist: String,
    album: Option<String>,
    duration: Option<u32>,
}

pub(super) const MIGRATION: &str = "CREATE TABLE local_playlist (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL CHECK (length(trim(name)) > 0)
    ) STRICT;
    CREATE TABLE local_playlist_track (
        playlist_id INTEGER NOT NULL REFERENCES local_playlist(id) ON DELETE CASCADE,
        ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
        path TEXT NOT NULL CHECK (length(path) > 0),
        title TEXT NOT NULL,
        artist TEXT NOT NULL,
        album TEXT,
        duration INTEGER CHECK (duration > 0),
        added TEXT NOT NULL,
        PRIMARY KEY (playlist_id, ordinal)
    ) STRICT;
    CREATE TABLE favorite_track (
        kind TEXT NOT NULL,
        provider TEXT NOT NULL,
        profile_id TEXT NOT NULL,
        track_id TEXT NOT NULL CHECK (length(track_id) > 0),
        CHECK ((kind = 'local' AND provider = '' AND profile_id = '') OR
               (kind = 'guest' AND provider <> '' AND profile_id = '') OR
               (kind = 'account' AND provider <> '' AND profile_id <> '')),
        PRIMARY KEY (kind, provider, profile_id, track_id)
    ) STRICT;";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LocalPlaylistSummary {
    pub id: i64,
    pub name: String,
    pub track_count: usize,
    pub added: Option<String>,
    pub has_files: bool,
}

#[derive(Debug)]
pub(crate) struct LocalPlaylistSnapshot {
    pub(crate) playlist: Playlist,
    pub(crate) revision: Option<u64>,
    pub(crate) folder_online: Option<bool>,
}

pub(crate) struct LocalTrackRemoval {
    pub(crate) snapshot: LocalPlaylistSnapshot,
    pub(crate) unlisted_file: Option<String>,
}

pub(super) fn library_has_local_file(connection: &Connection, path: &str) -> Result<bool> {
    let identity = serde_json::to_string(&LikeIdentity {
        provider: None,
        profile: None,
        id: path.to_owned(),
    })?;
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM local_playlist_track WHERE path = ?1)
                 OR EXISTS(SELECT 1 FROM liked_local_record WHERE identity = ?2)",
        )?
        .query_row(params![path, identity], |row| row.get(0))?)
}

#[derive(Eq, PartialEq)]
pub(crate) struct PlaylistOriginal {
    path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
}

impl PlaylistOriginal {
    pub(crate) fn matches_path(&self, path: &Path) -> bool {
        self.path == path
    }
}

enum PlaylistImport<'a> {
    General(&'a [PathBuf]),
    Originals(&'a [PlaylistOriginal]),
}

enum ImportDestination<'a> {
    Create(&'a str),
    Append(i64),
}

#[derive(Clone, Copy)]
pub(crate) enum FavoriteScope<'a> {
    Local,
    Guest(ProviderId),
    Account(ProviderId, &'a str),
}

impl<'a> FavoriteScope<'a> {
    pub(super) fn key(self) -> (&'static str, &'static str, &'a str) {
        match self {
            Self::Local => ("local", "", ""),
            Self::Guest(provider) => ("guest", provider.as_str(), ""),
            Self::Account(provider, profile) => ("account", provider.as_str(), profile),
        }
    }
}

impl Store {
    pub(crate) fn local_playlists(&self) -> Result<Vec<LocalPlaylistSummary>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT playlist.id, playlist.name, track.path, track.added, folder.path
             FROM local_playlist playlist
             LEFT JOIN local_playlist_track track ON track.playlist_id = playlist.id
             LEFT JOIN local_playlist_folder folder ON folder.playlist_id = playlist.id
             ORDER BY playlist.id DESC, track.ordinal",
        )?;
        let mut rows = statement.query([])?;
        let mut playlists: Vec<LocalPlaylistSummary> = Vec::new();
        let mut offline_folder = None;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            if playlists.last().is_none_or(|playlist| playlist.id != id) {
                offline_folder = row
                    .get::<_, Option<String>>(4)?
                    .map(PathBuf::from)
                    .filter(|root| !root.is_dir());
                playlists.push(LocalPlaylistSummary {
                    id,
                    name: row.get(1)?,
                    track_count: 0,
                    added: None,
                    has_files: false,
                });
            }
            let playlist = playlists.last_mut().ok_or(StoreError::InvalidData)?;
            if let Some(path) = row.get::<_, Option<String>>(2)? {
                playlist.track_count += 1;
                let path = Path::new(&path);
                if !playlist.has_files
                    && offline_folder
                        .as_ref()
                        .is_none_or(|root| !path.starts_with(root))
                {
                    playlist.has_files = path.is_file();
                }
                let added: String = row.get(3)?;
                if playlist
                    .added
                    .as_ref()
                    .is_none_or(|previous| &added < previous)
                {
                    playlist.added = Some(added);
                }
            }
        }
        Ok(playlists)
    }

    pub(crate) fn recommendation_files(
        &self,
        seed: u64,
        fallback: bool,
    ) -> Result<Vec<(i64, usize, PlaylistTrack)>> {
        let connection = self.connect()?;
        let snapshot = connection.unchecked_transaction()?;
        let count: u64 =
            snapshot.query_row("SELECT COUNT(*) FROM local_playlist_track", [], |row| {
                unsigned_column(row, 0)
            })?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let offset = seed.wrapping_mul(6_364_136_223_846_793_005) % count;
        let window_limit = 384_u64;
        let window = window_limit.min(count);
        let recent = 96_u64.min(count);

        let windows = if fallback {
            let start = (offset + window) % count;
            let remaining = count - window;
            let tail = remaining.min(count - start);
            let head = remaining - tail;
            let start_after_recent = start.max(recent);
            let tail_limit = (start + tail)
                .saturating_sub(start_after_recent)
                .min(window_limit);
            let head_limit = head.saturating_sub(recent).min(window_limit - tail_limit);
            [
                (start_after_recent, tail_limit),
                (recent, head_limit),
                (0, 0),
            ]
        } else {
            let tail = window.min(count - offset);
            [(0, recent), (offset, tail), (0, window - tail)]
        };
        let tracks = {
            let mut query = snapshot.prepare(
                "SELECT path, title, artist, album, duration, added, playlist_id, ordinal, embedded_cover_sha256
                 FROM local_playlist_track ORDER BY added DESC, playlist_id DESC, ordinal DESC LIMIT ?1 OFFSET ?2"
            )?;
            let mut tracks = Vec::new();
            let mut seen = HashSet::new();
            for (start, limit) in windows {
                if limit == 0 {
                    continue;
                }
                let limit = i64::try_from(limit).map_err(|_| StoreError::InvalidData)?;
                let start = i64::try_from(start).map_err(|_| StoreError::InvalidData)?;
                let mut rows = query.query(params![limit, start])?;
                while let Some(row) = rows.next()? {
                    let path: String = row.get(0)?;
                    if seen.insert(path.clone()) {
                        tracks.push((
                            row.get(6)?,
                            unsigned_column(row, 7)?,
                            file_track_with_path(row, path)?,
                        ));
                    }
                }
            }
            tracks
        };
        snapshot.commit()?;
        Ok(tracks)
    }

    pub(crate) fn recently_added_library_files(
        &self,
        oldest: &str,
        newest: &str,
        limit: usize,
    ) -> Result<Vec<(i64, usize, PlaylistTrack)>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT track.path, track.title, track.artist, track.album, track.duration,
                    track.added, track.playlist_id, track.ordinal, track.embedded_cover_sha256
             FROM local_playlist_track track
             WHERE track.added BETWEEN ?1 AND ?2 AND NOT EXISTS (
                 SELECT 1 FROM local_playlist_track prior
                 WHERE prior.path = track.path
                   AND (prior.added, prior.playlist_id, prior.ordinal) <
                       (track.added, track.playlist_id, track.ordinal)
             )
             ORDER BY track.added DESC, track.playlist_id DESC, track.ordinal DESC
             LIMIT ?3",
        )?;
        let limit = i64::try_from(limit).map_err(|_| StoreError::InvalidData)?;
        let mut rows = statement.query(params![oldest, newest, limit])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            tracks.push((row.get(6)?, unsigned_column(row, 7)?, file_track(row)?));
        }
        Ok(tracks)
    }

    pub(crate) fn local_favorite_artist_files(
        &self,
        limit: usize,
    ) -> Result<Vec<(i64, usize, PlaylistTrack, String)>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "WITH liked AS MATERIALIZED (
                 SELECT track_id AS path FROM favorite_track WHERE kind = 'local'
                 UNION
                 SELECT json_extract(identity, '$.id') FROM liked_local_record
                 WHERE json_type(identity, '$.provider') = 'null'
                   AND json_type(identity, '$.profile') = 'null'
             ), hidden AS MATERIALIZED (
                 SELECT json_extract(identity, '$.id') AS path FROM recommendation_reaction
                 WHERE reaction = 'hide' AND json_type(identity, '$.provider') = 'null'
                   AND json_type(identity, '$.profile') = 'null'
             ), artist_likes AS MATERIALIZED (
                 SELECT TRIM(track.artist) AS artist, COUNT(*) AS likes
                 FROM liked JOIN local_playlist_track track ON track.path = liked.path
                 WHERE TRIM(track.artist) <> ''
                   AND NOT EXISTS (SELECT 1 FROM hidden WHERE hidden.path = track.path)
                   AND NOT EXISTS (
                     SELECT 1 FROM local_playlist_track prior
                     WHERE prior.path = track.path
                       AND (prior.added, prior.playlist_id, prior.ordinal) <
                           (track.added, track.playlist_id, track.ordinal)
                 )
                 GROUP BY TRIM(track.artist)
             ), matches AS (
                 SELECT track.path, track.title, track.artist, track.album, track.duration,
                        track.added, track.playlist_id, track.ordinal, artist_likes.likes,
                        artist_likes.artist AS matched_artist, track.embedded_cover_sha256,
                        ROW_NUMBER() OVER (PARTITION BY artist_likes.artist
                            ORDER BY track.added DESC, track.path) AS by_artist
                 FROM local_playlist_track track
                 JOIN artist_likes ON artist_likes.artist = TRIM(track.artist)
                 WHERE NOT EXISTS (SELECT 1 FROM liked WHERE liked.path = track.path)
                   AND NOT EXISTS (SELECT 1 FROM hidden WHERE hidden.path = track.path)
                   AND NOT EXISTS (
                     SELECT 1 FROM local_playlist_track prior
                     WHERE prior.path = track.path
                       AND (prior.added, prior.playlist_id, prior.ordinal) <
                           (track.added, track.playlist_id, track.ordinal)
                 )
             )
             SELECT path, title, artist, album, duration, added, playlist_id, ordinal, matched_artist, embedded_cover_sha256
             FROM matches ORDER BY by_artist, likes DESC, matched_artist, path LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).map_err(|_| StoreError::InvalidData)?;
        let mut rows = statement.query([limit])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            tracks.push((
                row.get(6)?,
                unsigned_column(row, 7)?,
                file_track(row)?,
                row.get(8)?,
            ));
        }
        Ok(tracks)
    }

    pub(crate) fn local_library_tracks(&self) -> Result<Vec<(i64, PlaylistTrack)>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(&format!(
            "{LIBRARY_RANKED} SELECT {LIBRARY_COLUMNS} FROM ranked
             WHERE occurrence = 1
             ORDER BY added, playlist_id, ordinal"
        ))?;
        let mut rows = statement.query([])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            tracks.push((row.get(6)?, file_track_with_path(row, path)?));
        }
        Ok(tracks)
    }

    pub(crate) fn local_library_matches(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<(i64, PlaylistTrack)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        if let Some(tracks) = self.local_library_fts_matches(query, limit)? {
            return Ok(tracks);
        }
        let connection = self.connect()?;
        let mut sql =
            format!("{LIBRARY_RANKED} SELECT {LIBRARY_COLUMNS} FROM ranked WHERE occurrence = 1");
        let mut parameters = Vec::new();
        for term in query.terms() {
            sql.push_str(" AND (");
            for (index, variant) in term.variants().enumerate() {
                if index > 0 {
                    sql.push_str(" OR ");
                }
                sql.push_str(
                    "instr(' ' || mediadeka_search_normalize(title || ' ' || artist || ' ' || COALESCE(album, '')), ' ' || ?) > 0",
                );
                parameters.push(variant.to_owned());
            }
            sql.push(')');
        }
        sql.push_str(&format!(
            " ORDER BY added, playlist_id, ordinal LIMIT {limit}"
        ));
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(parameters.iter()))?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            tracks.push((row.get(6)?, file_track_with_path(row, path)?));
        }
        Ok(tracks)
    }

    pub(crate) fn indexed_offline_path(
        profile: &Path,
        path: &Path,
        original_path: &Path,
        managed: Option<&Path>,
    ) -> Result<bool> {
        crate::runtime::assert_not_foreground("SQLite");
        let canonical = imports::display_path(path);
        let original = imports::display_path(original_path);
        if canonical != original {
            return Ok(false);
        }
        let canonical = canonical.to_str().ok_or(StoreError::InvalidData)?;
        if canonical.starts_with(r"\") || canonical.starts_with("//") {
            return Ok(false);
        }
        let db_path = profile.join(super::DATABASE);
        match std::fs::symlink_metadata(&db_path) {
            Ok(m) if m.is_file() => (),
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
        let db = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(super::BUSY_TIMEOUT)?;
        if let Some(root) = managed {
            let root = root.to_str().ok_or(StoreError::InvalidData)?;
            return Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_playlist_folder AS folder
                    JOIN local_playlist_track AS track USING (playlist_id)
                    WHERE folder.path=?1 AND track.path=?2)",
                params![root, canonical],
                |row| row.get(0),
            )?);
        }
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_playlist_track WHERE path=?1)",
            [canonical],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn local_library_track(&self, path: &str) -> Result<Option<(i64, PlaylistTrack)>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT path, title, artist, album, duration, added, playlist_id, embedded_cover_sha256
             FROM local_playlist_track WHERE path = ?1
             ORDER BY added, playlist_id, ordinal LIMIT 1",
                [path],
                |row| Ok((row.get(6)?, file_track(row)?)),
            )
            .optional()?)
    }

    pub(crate) fn local_playlist(&self, id: i64) -> Result<Option<Playlist>> {
        Ok(self
            .local_playlist_snapshot(id)?
            .map(|record| record.playlist))
    }

    pub(crate) fn local_playlist_snapshot(&self, id: i64) -> Result<Option<LocalPlaylistSnapshot>> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction()?;
        Self::local_playlist_snapshot_in(&transaction, id)
    }

    fn local_playlist_snapshot_in(
        connection: &Connection,
        id: i64,
    ) -> Result<Option<LocalPlaylistSnapshot>> {
        let row = connection
            .query_row(
                "SELECT playlist.name, playlist.revision, folder.path
                 FROM local_playlist playlist
                 LEFT JOIN local_playlist_folder folder ON folder.playlist_id = playlist.id
                 WHERE playlist.id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((name, revision, folder)) = row else {
            return Ok(None);
        };
        let mut statement = connection.prepare(
            "SELECT path, title, artist, album, duration, added, embedded_cover_sha256
             FROM local_playlist_track WHERE playlist_id = ?1 ORDER BY ordinal",
        )?;
        let tracks = statement
            .query_map([id], file_track)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(LocalPlaylistSnapshot {
            playlist: Playlist {
                name,
                owner: None,
                artwork: None,
                link: None,
                source_revision: None,
                tracks,
            },
            revision: (revision != 0).then_some(revision as u64),
            folder_online: folder.map(|path| std::path::Path::new(&path).is_dir()),
        }))
    }

    #[cfg(any(test, feature = "capture"))]
    pub(crate) fn create_local_playlist(&self, name: &str, files: &[PathBuf]) -> Result<i64> {
        self.import_local_playlist(name, files, &AtomicBool::new(false), |_| {})
    }

    pub(crate) fn import_local_playlist(
        &self,
        name: &str,
        files: &[PathBuf],
        cancelled: &AtomicBool,
        progress: impl FnMut(ImportProgress),
    ) -> Result<i64> {
        self.write_local_playlist(
            ImportDestination::Create(playlist_name(name)?),
            PlaylistImport::General(files),
            cancelled,
            progress,
            |_, id| Ok(id),
        )?
        .ok_or(StoreError::InvalidData)
    }

    pub(crate) fn freeze_local_playlist(
        &self,
        name: &str,
        files: &[PlaylistOriginal],
        cancelled: &AtomicBool,
    ) -> Result<i64> {
        if files.is_empty() {
            return Err(StoreError::PlaylistInput(
                tr!("smart-playlist.freeze-empty").into(),
            ));
        }
        self.write_local_playlist(
            ImportDestination::Create(playlist_name(name)?),
            PlaylistImport::Originals(files),
            cancelled,
            |_| {},
            |_, id| Ok(id),
        )?
        .ok_or(StoreError::InvalidData)
    }

    pub(crate) fn playlist_original_checker(
        &self,
    ) -> impl Fn(&Path) -> Option<PlaylistOriginal> + use<> {
        let cache = self.audio_directory();
        let cache = cache.canonicalize().unwrap_or(cache);
        move |path| {
            if !path.is_absolute() || path.to_str().is_none() || !imports::is_audio_path(path) {
                return None;
            }
            let resolved = path.canonicalize().ok()?;
            if !imports::is_audio_path(&resolved) || resolved.starts_with(&cache) {
                return None;
            }
            let metadata = resolved.metadata().ok()?;
            if !metadata.is_file() || metadata.len() == 0 || std::fs::File::open(&resolved).is_err()
            {
                return None;
            }
            let display = imports::display_path(&resolved);
            display.to_str()?;
            Some(PlaylistOriginal {
                path: display.into_owned(),
                modified: metadata.modified().ok(),
                size: metadata.len(),
            })
        }
    }

    pub(crate) fn append_local_playlist(
        &self,
        id: i64,
        files: &[PathBuf],
        cancelled: &AtomicBool,
        progress: impl FnMut(ImportProgress),
    ) -> Result<Option<LocalPlaylistSnapshot>> {
        self.write_local_playlist(
            ImportDestination::Append(id),
            PlaylistImport::General(files),
            cancelled,
            progress,
            |transaction, id| {
                Self::local_playlist_snapshot_in(transaction, id)?.ok_or(StoreError::InvalidData)
            },
        )
    }

    fn write_local_playlist<T>(
        &self,
        destination: ImportDestination<'_>,
        input: PlaylistImport<'_>,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(ImportProgress),
        read_result: impl FnOnce(&Connection, i64) -> Result<T>,
    ) -> Result<Option<T>> {
        imports::check_cancelled(cancelled)?;
        let mut connection = self.connect()?;
        let staged = match input {
            PlaylistImport::Originals(files) => imports::stage_original_tracks(
                &mut connection,
                files,
                cancelled,
                &mut progress,
                self.playlist_original_checker(),
            )?,
            PlaylistImport::General(files) => {
                imports::stage_tracks(&mut connection, files, cancelled, &mut progress)?
            }
        };
        if matches!(destination, ImportDestination::Append(_)) && staged.count != 0 {
            progress(ImportProgress::Appending {
                count: staged.count,
                titles: staged.preview,
            });
        }
        imports::check_cancelled(cancelled)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        let (id, offset) = match destination {
            ImportDestination::Create(name) => {
                transaction.execute("INSERT INTO local_playlist (name) VALUES (?1)", [name])?;
                (transaction.last_insert_rowid(), 0)
            }
            ImportDestination::Append(id) => {
                require_manual_playlist(&transaction, id)?;
                let offset = transaction
                    .query_row(
                        "SELECT COALESCE((SELECT MAX(ordinal) + 1
                         FROM local_playlist_track WHERE playlist_id = ?1), 0)
                         FROM local_playlist WHERE id = ?1",
                        [id],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?;
                let Some(offset) = offset else {
                    return Ok(None);
                };
                if staged.count == 0 {
                    return Err(StoreError::PlaylistInput(
                        tr!("playlist-backend.files-empty").into(),
                    ));
                }
                (id, offset)
            }
        };
        if staged.count != 0 {
            transaction.execute(
                "INSERT INTO local_playlist_track
                    (playlist_id, ordinal, path, title, artist, album, duration, added)
                 SELECT ?1, ordinal + ?2, path, title, artist, album, duration, ?3
                 FROM temp.import_track",
                params![id, offset, date_added()],
            )?;
        }
        let result = read_result(&transaction, id)?;
        imports::check_cancelled(cancelled)?;
        transaction.commit()?;
        Ok(Some(result))
    }

    pub(crate) fn rename_local_playlist(&self, id: i64, name: &str) -> Result<bool> {
        let changed = self.connect()?.execute(
            "UPDATE local_playlist SET name = ?1 WHERE id = ?2",
            params![playlist_name(name)?, id],
        )?;
        Ok(changed != 0)
    }

    pub(crate) fn delete_local_playlist(&self, id: i64) -> Result<bool> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let root: Option<String> = transaction
            .query_row(
                "SELECT path FROM local_playlist_folder WHERE playlist_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let paths = transaction
            .prepare(
                "SELECT DISTINCT path COLLATE NOCASE
                 FROM local_playlist_track WHERE playlist_id = ?1",
            )?
            .query_map([id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let changed = transaction.execute("DELETE FROM local_playlist WHERE id = ?1", [id])?;
        if let Some(root) = root {
            transaction.execute(
                folders::folder_path_sql!(
                    "DELETE FROM local_tag_cache
                 WHERE path = ?1"
                        + "
                    OR substr(path, 1, length(?1) + 1) = ?1 || ?2"
                        + ""
                ),
                params![root, std::path::MAIN_SEPARATOR_STR],
            )?;
        }
        prune_unreferenced_tags(&transaction, paths.iter().map(String::as_str))?;
        transaction.commit()?;
        Ok(changed != 0)
    }

    #[cfg(any(test, feature = "capture"))]
    pub(crate) fn clear_local_capture_state(&self) -> Result<()> {
        let ids = self
            .local_playlists()?
            .into_iter()
            .map(|playlist| playlist.id)
            .collect::<Vec<_>>();
        for id in ids {
            self.delete_local_playlist(id)?;
        }
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM liked_local_record", [])?;
        transaction.execute("DELETE FROM favorite_track WHERE kind = 'local'", [])?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn remove_local_playlist_track(
        &self,
        id: i64,
        index: usize,
        path: &str,
        revision: Option<u64>,
    ) -> Result<Option<LocalTrackRemoval>> {
        let index = i64::try_from(index).map_err(|_| StoreError::InvalidData)?;
        let revision = i64::try_from(revision.unwrap_or(0)).map_err(|_| StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manual_playlist(&transaction, id)?;
        let changed = transaction.execute(
            "DELETE FROM local_playlist_track WHERE playlist_id = ?1 AND path = ?3
             AND ordinal = (SELECT ordinal FROM local_playlist_track WHERE playlist_id = ?1
                            ORDER BY ordinal LIMIT 1 OFFSET ?2)
             AND (SELECT revision FROM local_playlist WHERE id = ?1) = ?4",
            params![id, index, path, revision],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        transaction.execute(
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
        prune_unreferenced_tags(&transaction, [path])?;
        let snapshot =
            Self::local_playlist_snapshot_in(&transaction, id)?.ok_or(StoreError::InvalidData)?;
        let unlisted_file = (!library_has_local_file(&transaction, path)?).then(|| path.to_owned());
        transaction.commit()?;
        Ok(Some(LocalTrackRemoval {
            snapshot,
            unlisted_file,
        }))
    }

    pub(crate) fn favorite_tracks(&self, scope: FavoriteScope<'_>) -> Result<HashSet<String>> {
        Self::favorite_tracks_in(&self.connect()?, scope)
    }

    pub(super) fn favorite_tracks_in(
        connection: &Connection,
        scope: FavoriteScope<'_>,
    ) -> Result<HashSet<String>> {
        let (kind, provider, profile_id) = scope.key();
        let mut statement = connection.prepare(
            "SELECT track_id FROM favorite_track
             WHERE kind = ?1 AND provider = ?2 AND profile_id = ?3 AND (
                 ?1 <> 'account' OR EXISTS (
                    SELECT 1 FROM account_source WHERE provider = ?2 AND profile_id = ?3
                 )
             )",
        )?;
        let tracks = statement
            .query_map(params![kind, provider, profile_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tracks)
    }

    #[cfg(test)]
    pub(crate) fn set_track_favorite(
        &self,
        scope: FavoriteScope<'_>,
        track_id: &str,
        favorite: bool,
        cancelled: &AtomicBool,
    ) -> Result<bool> {
        if track_id.is_empty() {
            return Err(StoreError::PlaylistInput(
                tr!("playlist-backend.unknown-track").into(),
            ));
        }
        let (kind, provider, profile_id) = scope.key();
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // A write that passes this check before disconnect starts is ordered
        // before the transaction that removes the account's marks.
        if cancelled.load(Ordering::SeqCst) {
            return Ok(false);
        }
        if let FavoriteScope::Account(..) = scope {
            let account_exists: bool = transaction.query_row(
                "SELECT EXISTS (SELECT 1 FROM account_source WHERE provider = ?1 AND profile_id = ?2)",
                params![provider, profile_id],
                |row| row.get(0),
            )?;
            if !account_exists {
                return Err(StoreError::PlaylistInput(
                    tr!("playlist-backend.account-disconnected").into(),
                ));
            }
        }
        let sql = if favorite {
            "INSERT INTO favorite_track (kind, provider, profile_id, track_id)
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM favorite_track WHERE kind = ?1 AND provider = ?2 AND profile_id = ?3
             AND track_id = ?4"
        };
        transaction.execute(sql, params![kind, provider, profile_id, track_id])?;
        transaction.commit()?;
        Ok(true)
    }
}

const LIBRARY_COLUMNS: &str =
    "path, title, artist, album, duration, added, playlist_id, embedded_cover_sha256";
const LIBRARY_RANKED: &str = "WITH ranked AS (
        SELECT path, title, artist, album, duration, added, playlist_id, ordinal, embedded_cover_sha256,
               ROW_NUMBER() OVER (
                   PARTITION BY path ORDER BY added, playlist_id, ordinal
               ) AS occurrence
        FROM local_playlist_track
    )";

fn file_track(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlaylistTrack> {
    file_track_with_path(row, row.get(0)?)
}

pub(super) fn file_track_with_path(
    row: &rusqlite::Row<'_>,
    path: String,
) -> rusqlite::Result<PlaylistTrack> {
    let media = PathBuf::from(&path);
    let artwork = row
        .get::<_, Option<String>>("embedded_cover_sha256")?
        .and_then(|digest| crate::acquisition::import::cover_locator(&media, &digest));
    Ok(PlaylistTrack {
        media: (!path.starts_with("missing:native:")).then_some(Media::File(media)),
        id: path,
        title: row.get(1)?,
        artist: row.get(2)?,
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: row.get(3)?,
        duration: row.get(4)?,
        added: row.get(5)?,
        artwork,
    })
}

fn date_added() -> String {
    DateTime::<Utc>::from(SystemTime::now())
        .format("%Y-%m-%d")
        .to_string()
}

fn require_manual_playlist(connection: &Connection, id: i64) -> Result<()> {
    let follows_folder: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM local_playlist_folder WHERE playlist_id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if follows_folder {
        return Err(StoreError::PlaylistInput(
            tr!("playlist-backend.update-folder").into(),
        ));
    }
    Ok(())
}

const PRUNE_UNREFERENCED_TAG: &str = "DELETE FROM local_tag_cache
     WHERE path = ?1 COLLATE NOCASE AND NOT EXISTS (
         SELECT 1 FROM local_playlist_track AS track
         WHERE track.path = ?1 COLLATE NOCASE
     )";

fn prune_unreferenced_tags<'a>(
    connection: &Connection,
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let roots = connection
        .prepare("SELECT path FROM local_playlist_folder")?
        .query_map([], |row| {
            let path: String = row.get(0)?;
            let display = imports::display_path(Path::new(&path));
            Ok(PathBuf::from(
                display.to_string_lossy().to_ascii_lowercase(),
            ))
        })?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut prune = connection.prepare_cached(PRUNE_UNREFERENCED_TAG)?;
    for path in paths {
        let lower = path.to_ascii_lowercase();
        if !Path::new(&lower)
            .ancestors()
            .any(|part| roots.contains(part))
        {
            prune.execute([path])?;
        }
    }
    Ok(())
}

pub(super) fn delete_account_favorites(
    connection: &Connection,
    provider: ProviderId,
    profile_id: &str,
) -> Result<()> {
    connection.execute(
        "DELETE FROM favorite_track WHERE kind = 'account' AND provider = ?1 AND profile_id = ?2",
        params![provider.as_str(), profile_id],
    )?;
    Ok(())
}

pub(crate) fn playlist_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.contains('\0') {
        return Err(StoreError::PlaylistInput(
            tr!("playlist-backend.name-required").into(),
        ));
    }
    Ok(name)
}

#[cfg(test)]
mod tests;
