mod jellyfin;
mod reconcile;

use std::{collections::HashMap, path::PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::video::{
    EpisodeId, FolderScan, POSTER_URI_PREFIX, Progress, ProgressPolicy, ScannedVideo, SeasonId,
    Source, SourceId, SourceKind, TitleId, TitleKind, VideoAvailability, VideoId, now_ms,
    valid_poster_key,
};

use super::{Result, Store, StoreError};

const HISTORY_LIMIT: i64 = 200;
const POSTER_DIRECTORY: &str = "video-posters";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoSourceRow {
    pub id: SourceId,
    pub kind: SourceKind,
    pub name: String,
    pub location: String,
    pub enabled: bool,
    pub indexed_at_ms: Option<u64>,
    pub unreachable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoTitleRow {
    pub id: TitleId,
    pub kind: TitleKind,
    pub name: String,
    pub year: Option<u16>,
    pub poster_uri: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoEpisodeRow {
    pub id: EpisodeId,
    pub number: u16,
    pub name: String,
    pub runtime_ms: Option<u64>,
    pub video: Option<VideoId>,
    pub locator: Option<String>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoSeasonRow {
    pub id: SeasonId,
    pub number: u16,
    pub name: Option<String>,
    pub episodes: Vec<VideoEpisodeRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoPlaybackRow {
    pub video: VideoId,
    pub locator: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoDetail {
    pub id: TitleId,
    pub kind: TitleKind,
    pub name: String,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub poster_uri: Option<String>,
    pub backdrop_uri: Option<String>,
    pub seasons: Vec<VideoSeasonRow>,
    pub videos: Vec<VideoPlaybackRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ContinueRow {
    pub video: VideoId,
    pub title: TitleId,
    pub title_name: String,
    pub episode: Option<EpisodeId>,
    pub episode_name: Option<String>,
    pub season: Option<u16>,
    pub number: Option<u16>,
    pub poster_uri: Option<String>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoHistoryRow {
    pub id: i64,
    pub video: String,
    pub title: TitleId,
    pub title_name: String,
    pub episode: Option<EpisodeId>,
    pub episode_name: Option<String>,
    pub season: Option<u16>,
    pub number: Option<u16>,
    pub poster_uri: Option<String>,
    pub started_at_ms: u64,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct VideoScanOutcome {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub missing: usize,
}

impl Store {
    fn poster_directory(&self) -> PathBuf {
        self.directory().join(POSTER_DIRECTORY)
    }

    fn resolved_poster(&self, uri: Option<String>) -> Option<String> {
        let uri = uri?;
        let Some(key) = uri.strip_prefix(POSTER_URI_PREFIX) else {
            return Some(uri);
        };
        if !valid_poster_key(key) {
            return None;
        }
        let directory = self.poster_directory();
        let path = directory.join(key);
        if !path.starts_with(&directory) {
            return None;
        }
        path.is_file().then(|| path.to_string_lossy().into_owned())
    }

    pub(crate) fn video_poster_keys(&self) -> Result<Vec<String>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT poster_uri FROM video_title WHERE poster_uri LIKE 'video-poster://%'",
        )?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|uri| {
                uri.strip_prefix(POSTER_URI_PREFIX)
                    .filter(|key| valid_poster_key(key))
                    .map(str::to_owned)
            })
            .collect())
    }

    #[cfg(any(test, all(feature = "capture", windows)))]
    pub(crate) fn upsert_video_source(&self, source: &Source) -> Result<SourceId> {
        register_source(&self.connect()?, source)
    }

    pub(crate) fn video_sources(&self) -> Result<Vec<VideoSourceRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT s.id, s.kind, s.name, s.location, s.enabled, s.indexed_at_ms,
                    EXISTS(
                        SELECT 1 FROM video_item i
                        WHERE i.source_id = s.id AND i.availability = 'unreachable'
                    )
             FROM video_source s WHERE s.kind <> 'jellyfin' ORDER BY s.name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, bool>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(
                |(id, kind, name, location, enabled, indexed_at_ms, unreachable)| {
                    Ok(VideoSourceRow {
                        id: SourceId::parse(id).map_err(|_| StoreError::InvalidData)?,
                        kind: SourceKind::parse(&kind).ok_or(StoreError::InvalidData)?,
                        name,
                        location,
                        enabled,
                        indexed_at_ms: indexed_at_ms.and_then(|value| u64::try_from(value).ok()),
                        unreachable,
                    })
                },
            )
            .collect()
    }

    pub(crate) fn video_titles(&self, kind: TitleKind) -> Result<Vec<VideoTitleRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT t.id, t.name, t.year, t.poster_uri
             FROM video_title t
             WHERE t.kind = ?1 AND EXISTS (
                SELECT 1 FROM video_item i
                JOIN video_source source ON source.id=i.source_id AND source.kind <> 'jellyfin'
                WHERE i.title_id = t.id AND i.availability = 'available'
             )
             ORDER BY t.name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([kind.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, name, year, poster_uri)| {
                Ok(VideoTitleRow {
                    id: TitleId::parse(id).map_err(|_| StoreError::InvalidData)?,
                    kind,
                    name,
                    year: year.and_then(|value| u16::try_from(value).ok()),
                    poster_uri: self.resolved_poster(poster_uri),
                })
            })
            .collect()
    }

    pub(crate) fn video_continue(
        &self,
        provider: &str,
        profile_id: &str,
    ) -> Result<Vec<ContinueRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "WITH candidates AS (
                SELECT i.id AS video_id, i.title_id, i.episode_id, p.position_ms, p.duration_ms,
                       p.updated_at_ms, p.completed, 0 AS is_legacy
                FROM video_playback_state p
                JOIN video_item i ON i.id = p.video_id
                WHERE p.provider = ?1 AND p.profile_id = ?2
                  AND i.availability = 'available' AND i.title_id IS NOT NULL
                UNION ALL
                SELECT i.id, i.title_id, i.episode_id, r.position_ms, 0, r.saved_at_ms, 0, 1
                FROM local_video_resume r
                JOIN video_item i ON i.resume_key = r.file_key
                WHERE ?1 = '' AND ?2 = '' AND r.position_ms > 0
                  AND i.availability = 'available' AND i.title_id IS NOT NULL
             ), ranked AS (
                SELECT candidates.*, ROW_NUMBER() OVER (
                    PARTITION BY title_id, episode_id
                    ORDER BY is_legacy, updated_at_ms DESC, video_id DESC
                ) AS state_rank
                FROM candidates
             )
             SELECT p.video_id, p.title_id, t.name, p.episode_id, e.name,
                    s.number, e.number, t.poster_uri, p.position_ms, p.duration_ms,
                    p.updated_at_ms
             FROM ranked p
             JOIN video_title t ON t.id = p.title_id
             LEFT JOIN video_episode e ON e.id = p.episode_id
             LEFT JOIN video_season s ON s.id = e.season_id
             WHERE p.state_rank = 1 AND p.completed = 0 AND p.position_ms > 0
               AND (p.is_legacy = 1 OR p.duration_ms > 0)
             ORDER BY p.is_legacy, p.updated_at_ms DESC, p.video_id DESC",
        )?;
        let rows = statement
            .query_map([provider, profile_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let policy = ProgressPolicy::default();
        let mut result = Vec::new();
        for row in rows {
            let position_ms = u64::try_from(row.8).map_err(|_| StoreError::InvalidData)?;
            let duration_ms = u64::try_from(row.9).map_err(|_| StoreError::InvalidData)?;
            if policy.classify(position_ms, duration_ms, false) != Progress::InProgress {
                continue;
            }
            result.push(ContinueRow {
                video: VideoId::parse(row.0).map_err(|_| StoreError::InvalidData)?,
                title: TitleId::parse(row.1).map_err(|_| StoreError::InvalidData)?,
                title_name: row.2,
                episode: row
                    .3
                    .map(EpisodeId::parse)
                    .transpose()
                    .map_err(|_| StoreError::InvalidData)?,
                episode_name: row.4,
                season: row.5.and_then(|value| u16::try_from(value).ok()),
                number: row.6.and_then(|value| u16::try_from(value).ok()),
                poster_uri: self.resolved_poster(row.7),
                position_ms,
                duration_ms,
                updated_at_ms: u64::try_from(row.10).map_err(|_| StoreError::InvalidData)?,
            });
        }
        Ok(result)
    }

    pub(crate) fn video_history(
        &self,
        provider: &str,
        profile_id: &str,
    ) -> Result<Vec<VideoHistoryRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT w.id, w.video_id, COALESCE(i.title_id, w.title_id), t.name,
                    CASE WHEN i.title_id IS NULL THEN w.episode_id ELSE i.episode_id END,
                    e.name, s.number, e.number, t.poster_uri, w.started_at_ms, w.position_ms,
                    w.duration_ms, w.completed
             FROM video_watch_event w
             LEFT JOIN video_item i ON i.id = w.video_id
             JOIN video_title t ON t.id = COALESCE(i.title_id, w.title_id)
             LEFT JOIN video_episode e ON e.id = CASE
                WHEN i.title_id IS NULL THEN w.episode_id ELSE i.episode_id END
             LEFT JOIN video_season s ON s.id = e.season_id
             WHERE w.provider = ?1 AND w.profile_id = ?2
             ORDER BY w.started_at_ms DESC, w.id DESC
             LIMIT ?3",
        )?;
        let rows = statement
            .query_map(params![provider, profile_id, HISTORY_LIMIT], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, bool>(12)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|row| {
                Ok(VideoHistoryRow {
                    id: row.0,
                    video: row.1,
                    title: TitleId::parse(row.2).map_err(|_| StoreError::InvalidData)?,
                    title_name: row.3,
                    episode: row
                        .4
                        .map(EpisodeId::parse)
                        .transpose()
                        .map_err(|_| StoreError::InvalidData)?,
                    episode_name: row.5,
                    season: row.6.and_then(|value| u16::try_from(value).ok()),
                    number: row.7.and_then(|value| u16::try_from(value).ok()),
                    poster_uri: self.resolved_poster(row.8),
                    started_at_ms: u64::try_from(row.9).map_err(|_| StoreError::InvalidData)?,
                    position_ms: u64::try_from(row.10).map_err(|_| StoreError::InvalidData)?,
                    duration_ms: u64::try_from(row.11).map_err(|_| StoreError::InvalidData)?,
                    completed: row.12,
                })
            })
            .collect()
    }

    pub(crate) fn video_detail(
        &self,
        id: &TitleId,
        provider: &str,
        profile_id: &str,
    ) -> Result<Option<VideoDetail>> {
        let connection = self.connect()?;
        let title = connection
            .query_row(
                "SELECT kind, name, year, overview, poster_uri, backdrop_uri
                 FROM video_title t WHERE id = ?1 AND (
                    NOT EXISTS (SELECT 1 FROM video_item i JOIN video_source s ON s.id=i.source_id
                                WHERE i.title_id=t.id AND s.kind='jellyfin')
                    OR EXISTS (SELECT 1 FROM video_item i JOIN video_source s ON s.id=i.source_id
                               JOIN account_source a ON a.provider=s.provider AND a.profile_id=s.profile_id
                               WHERE i.title_id=t.id AND s.kind='jellyfin' AND s.provider=?2 AND s.profile_id=?3)
                 )",
                params![id.as_str(), provider, profile_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((kind, name, year, overview, poster_uri, backdrop_uri)) = title else {
            return Ok(None);
        };
        let kind = TitleKind::parse(&kind).ok_or(StoreError::InvalidData)?;
        let mut detail = VideoDetail {
            id: id.clone(),
            kind,
            name,
            year: year.and_then(|value| u16::try_from(value).ok()),
            overview,
            poster_uri: self.resolved_poster(poster_uri),
            backdrop_uri,
            seasons: Vec::new(),
            videos: Vec::new(),
        };
        if kind == TitleKind::Movie {
            detail.videos = movie_videos(&connection, id, provider, profile_id)?;
            return Ok(Some(detail));
        }
        let mut statement = connection.prepare(
            "SELECT id, number, name FROM video_season
             WHERE series_id = ?1 ORDER BY number",
        )?;
        let seasons = statement
            .query_map([id.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (season_id, number, season_name) in seasons {
            let season_id = SeasonId::parse(season_id).map_err(|_| StoreError::InvalidData)?;
            let number = u16::try_from(number).map_err(|_| StoreError::InvalidData)?;
            detail.seasons.push(VideoSeasonRow {
                id: season_id.clone(),
                number,
                name: season_name,
                episodes: season_episodes(&connection, &season_id, provider, profile_id)?,
            });
        }
        Ok(Some(detail))
    }

    #[cfg(any(test, all(feature = "capture", windows)))]
    pub(crate) fn apply_video_scan(
        &self,
        source: &SourceId,
        scan: &FolderScan,
    ) -> Result<VideoScanOutcome> {
        reconcile::apply(
            self,
            source,
            None,
            scan,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    pub(crate) fn apply_video_scan_cancellable(
        &self,
        source: &SourceId,
        register: Option<&Source>,
        scan: &FolderScan,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<VideoScanOutcome> {
        reconcile::apply(self, source, register, scan, cancelled)
    }

    pub(crate) fn mark_video_source_unreachable(&self, source: &SourceId) -> Result<bool> {
        let connection = self.connect()?;
        let present: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM video_source WHERE id = ?1)",
            [source.as_str()],
            |row| row.get(0),
        )?;
        if !present {
            return Ok(false);
        }
        connection.execute(
            "UPDATE video_item SET availability = 'unreachable', updated_at_ms = ?2
             WHERE source_id = ?1 AND availability = 'available'",
            params![source.as_str(), now_ms() as i64],
        )?;
        Ok(true)
    }
}

fn register_source(connection: &rusqlite::Connection, source: &Source) -> Result<SourceId> {
    let (provider, profile_id) = source.profile.as_ref().map_or((None, None), |profile| {
        (
            Some(profile.provider.as_str().to_owned()),
            Some(profile.profile_id.clone()),
        )
    });
    connection.execute(
        "INSERT INTO video_source
                (id, kind, provider, profile_id, dedup_key, location, name, enabled, indexed_at_ms,
                 created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(dedup_key) DO UPDATE SET
                name = excluded.name, enabled = excluded.enabled",
        params![
            source.id.as_str(),
            source.kind.as_str(),
            provider,
            profile_id,
            source.dedup_key(),
            source.location,
            source.name,
            source.enabled,
            source.indexed_at_ms.map(|value| value as i64),
            now_ms() as i64,
        ],
    )?;
    let id = connection.query_row(
        "SELECT id FROM video_source WHERE dedup_key = ?1",
        [source.dedup_key()],
        |row| row.get::<_, String>(0),
    )?;
    SourceId::parse(id).map_err(|_| StoreError::InvalidData)
}

fn movie_videos(
    connection: &rusqlite::Connection,
    id: &TitleId,
    provider: &str,
    profile_id: &str,
) -> Result<Vec<VideoPlaybackRow>> {
    let mut statement = connection.prepare(
        "SELECT i.id, i.locator, COALESCE(p.position_ms, 0), COALESCE(p.duration_ms, 0),
                COALESCE(p.completed, 0)
         FROM video_item i
         LEFT JOIN video_playback_state p
            ON p.video_id = i.id AND p.provider = ?2 AND p.profile_id = ?3
         WHERE i.title_id = ?1 AND i.season_id IS NULL AND i.availability = 'available'
         ORDER BY i.locator",
    )?;
    let rows = statement
        .query_map(params![id.as_str(), provider, profile_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, bool>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(video, locator, position_ms, duration_ms, completed)| {
            Ok(VideoPlaybackRow {
                video: VideoId::parse(video).map_err(|_| StoreError::InvalidData)?,
                locator,
                position_ms: u64::try_from(position_ms).map_err(|_| StoreError::InvalidData)?,
                duration_ms: u64::try_from(duration_ms).map_err(|_| StoreError::InvalidData)?,
                completed,
            })
        })
        .collect()
}

fn season_episodes(
    connection: &rusqlite::Connection,
    season: &SeasonId,
    provider: &str,
    profile_id: &str,
) -> Result<Vec<VideoEpisodeRow>> {
    let mut statement = connection.prepare(
        "SELECT e.id, e.number, e.name, e.runtime_ms, i.id, i.locator,
                COALESCE(p.position_ms, 0), COALESCE(p.duration_ms, 0), COALESCE(p.completed, 0)
         FROM video_episode e
         LEFT JOIN video_item i
            ON i.episode_id = e.id AND i.availability = 'available'
         LEFT JOIN video_playback_state p
            ON p.video_id = i.id AND p.provider = ?2 AND p.profile_id = ?3
         WHERE e.season_id = ?1
         ORDER BY e.number, i.id IS NULL, p.video_id IS NULL, p.updated_at_ms DESC,
                  p.video_id DESC, i.locator, i.id",
    )?;
    let rows = statement
        .query_map(params![season.as_str(), provider, profile_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, bool>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut episodes: Vec<VideoEpisodeRow> = Vec::new();
    for row in rows {
        let id = EpisodeId::parse(row.0).map_err(|_| StoreError::InvalidData)?;
        if episodes.iter().any(|episode| episode.id == id) {
            continue;
        }
        episodes.push(VideoEpisodeRow {
            id,
            number: u16::try_from(row.1).map_err(|_| StoreError::InvalidData)?,
            name: row.2,
            runtime_ms: row.3.and_then(|value| u64::try_from(value).ok()),
            video: row
                .4
                .map(VideoId::parse)
                .transpose()
                .map_err(|_| StoreError::InvalidData)?,
            locator: row.5,
            position_ms: u64::try_from(row.6).map_err(|_| StoreError::InvalidData)?,
            duration_ms: u64::try_from(row.7).map_err(|_| StoreError::InvalidData)?,
            completed: row.8,
        });
    }
    Ok(episodes)
}

fn sync_denormalized_links(transaction: &Transaction<'_>, source: &SourceId) -> Result<()> {
    transaction.execute(
        "UPDATE video_playback_state
         SET title_id = (
                SELECT i.title_id FROM video_item i
                WHERE i.id = video_playback_state.video_id
             ),
             episode_id = (
                SELECT i.episode_id FROM video_item i
                WHERE i.id = video_playback_state.video_id
             )
         WHERE video_id IN (
            SELECT id FROM video_item WHERE source_id = ?1 AND title_id IS NOT NULL
         )",
        [source.as_str()],
    )?;
    transaction.execute(
        "UPDATE video_watch_event
         SET title_id = (
                SELECT i.title_id FROM video_item i
                WHERE i.id = video_watch_event.video_id
             ),
             episode_id = (
                SELECT i.episode_id FROM video_item i
                WHERE i.id = video_watch_event.video_id
             )
         WHERE video_id IN (
            SELECT id FROM video_item WHERE source_id = ?1 AND title_id IS NOT NULL
         )",
        [source.as_str()],
    )?;
    Ok(())
}

fn migrate_missing_progress(transaction: &Transaction<'_>, source: &SourceId) -> Result<()> {
    let mut statement = transaction.prepare(
        "SELECT id, title_id, episode_id, locator FROM video_item
         WHERE source_id = ?1 AND availability = 'missing'
         ORDER BY updated_at_ms DESC, id",
    )?;
    let missing = statement
        .query_map([source.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for (old, title, episode, locator) in missing {
        if VideoId::for_video(source, &locator).as_str() != old {
            continue;
        }
        let targets = transaction
            .prepare(
                "SELECT id FROM video_item
                 WHERE source_id = ?1 AND availability = 'available'
                   AND title_id = ?2 AND episode_id IS ?3
                 ORDER BY id LIMIT 2",
            )?
            .query_map(params![source.as_str(), title, episode], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if targets.len() != 1 {
            continue;
        }
        transaction.execute(
            "UPDATE OR IGNORE video_playback_state SET video_id = ?2 WHERE video_id = ?1",
            params![old, targets[0]],
        )?;
    }
    Ok(())
}

struct ExistingItem {
    size_bytes: u64,
    modified_at_ms: u64,
    availability: VideoAvailability,
    resume_key: Vec<u8>,
    id: VideoId,
    title_id: Option<String>,
    season_id: Option<String>,
    episode_id: Option<String>,
}

fn existing_items(
    transaction: &Transaction<'_>,
    source: &SourceId,
) -> Result<HashMap<String, ExistingItem>> {
    let mut statement = transaction.prepare(
        "SELECT locator, size_bytes, modified_at_ms, availability, id,
                title_id, season_id, episode_id, resume_key
         FROM video_item WHERE source_id = ?1",
    )?;
    let rows = statement
        .query_map([source.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Vec<u8>>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut existing = HashMap::new();
    for (locator, size, modified, availability, id, title, season, episode, resume_key) in rows {
        existing.insert(
            locator,
            ExistingItem {
                resume_key,
                size_bytes: size
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or(0),
                modified_at_ms: modified
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or(0),
                availability: VideoAvailability::parse(&availability)
                    .ok_or(StoreError::InvalidData)?,
                id: VideoId::parse(id).map_err(|_| StoreError::InvalidData)?,
                title_id: title,
                season_id: season,
                episode_id: episode,
            },
        );
    }
    Ok(existing)
}

fn upsert_title(
    transaction: &Transaction<'_>,
    file: &ScannedVideo,
    titles: &mut HashMap<TitleId, bool>,
) -> Result<()> {
    let now = now_ms() as i64;
    let first = !titles.contains_key(&file.title_id);
    if first {
        titles.insert(file.title_id.clone(), file.poster_uri.is_some());
    }
    let poster = if first {
        true
    } else if file.poster_uri.is_some() && !titles[&file.title_id] {
        titles.insert(file.title_id.clone(), true);
        true
    } else {
        false
    };
    if poster {
        transaction.execute(
            "INSERT INTO video_title
                (id, kind, name, year, poster_uri, added_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                year = excluded.year,
                poster_uri = CASE
                    WHEN excluded.poster_uri IS NULL THEN video_title.poster_uri
                    WHEN video_title.poster_uri IS NULL
                      OR video_title.poster_uri LIKE 'video-poster://%'
                    THEN excluded.poster_uri
                    ELSE video_title.poster_uri
                END,
                updated_at_ms = excluded.updated_at_ms",
            params![
                file.title_id.as_str(),
                file.kind.as_str(),
                file.title,
                file.year.map(i64::from),
                file.poster_uri,
                now,
            ],
        )?;
    }
    Ok(())
}

fn upsert_video(
    transaction: &Transaction<'_>,
    source: &SourceId,
    file: &ScannedVideo,
    titles: &mut HashMap<TitleId, bool>,
) -> Result<()> {
    upsert_title(transaction, file, titles)?;
    let now = now_ms() as i64;
    if let (Some(season_id), Some(season), Some(episode_id), Some(episode)) =
        (&file.season_id, file.season, &file.episode_id, file.episode)
    {
        transaction.execute(
            "INSERT OR IGNORE INTO video_season (id, series_id, number)
             VALUES (?1, ?2, ?3)",
            params![season_id.as_str(), file.title_id.as_str(), season],
        )?;
        transaction.execute(
            "INSERT INTO video_episode (id, series_id, season_id, number, name, runtime_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name",
            params![
                episode_id.as_str(),
                file.title_id.as_str(),
                season_id.as_str(),
                episode,
                file.episode_name,
            ],
        )?;
    }
    transaction.execute(
        "INSERT INTO video_item
            (id, source_id, title_id, season_id, episode_id, locator, resume_key, size_bytes,
             modified_at_ms, probe, availability, added_at_ms, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', 'available', ?10, ?10)
         ON CONFLICT(id) DO UPDATE SET
            locator = excluded.locator,
            title_id = excluded.title_id,
            season_id = excluded.season_id,
            episode_id = excluded.episode_id,
            resume_key = excluded.resume_key,
            size_bytes = excluded.size_bytes,
            modified_at_ms = excluded.modified_at_ms,
            availability = 'available',
            updated_at_ms = excluded.updated_at_ms",
        params![
            file.id.as_str(),
            source.as_str(),
            file.title_id.as_str(),
            file.season_id.as_ref().map(SeasonId::as_str),
            file.episode_id.as_ref().map(EpisodeId::as_str),
            file.locator,
            &file.resume_key.as_bytes()[..],
            file.size_bytes as i64,
            file.modified_at_ms as i64,
            now,
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use rusqlite::params;

    use super::*;
    use crate::video::{Source, scan_folder};

    fn index_folder(profile: &Path, root: &Path) -> (Store, SourceId) {
        let source = Source::local_folder(SourceId::stable(&["local"]), root, "Library").unwrap();
        let store = Store::open(profile).unwrap();
        let id = store.upsert_video_source(&source).unwrap();
        let scan = scan_folder(&id, root).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        (store, id)
    }

    fn write_png(path: &Path, color: [u8; 4]) {
        image::RgbaImage::from_pixel(2, 3, image::Rgba(color))
            .save(path)
            .unwrap();
    }

    fn state_rows(store: &Store) -> Vec<(String, u64)> {
        let connection = store.connect().unwrap();
        let mut statement = connection
            .prepare("SELECT video_id, position_ms FROM video_playback_state")
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn catalog_survives_move_delete_and_reopen_with_progress() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let series = library.path().join("Северный ветер 2020");
        fs::create_dir_all(&series).unwrap();
        let episode = series.join("S01E01.mkv");
        let movie = library.path().join("Дорога домой 2019.mkv");
        fs::write(&episode, b"episode").unwrap();
        fs::write(&movie, b"movie").unwrap();

        let (store, id) = index_folder(profile.path(), library.path());
        let scan = scan_folder(&id, library.path()).unwrap();
        let episode_file = scan
            .files
            .iter()
            .find(|file| file.episode.is_some())
            .unwrap();
        let movie_file = scan
            .files
            .iter()
            .find(|file| file.episode.is_none())
            .unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO video_playback_state
                    (video_id, title_id, episode_id, position_ms, duration_ms, completed,
                     updated_at_ms)
                 VALUES (?1, ?2, ?3, 42000, 2400000, 0, 10)",
                params![
                    episode_file.id.as_str(),
                    episode_file.title_id.as_str(),
                    episode_file.episode_id.as_ref().unwrap().as_str()
                ],
            )
            .unwrap();
        store
            .save_video_position(movie_file.resume_key.as_bytes(), 9_000)
            .unwrap();

        let moved = series.join("Сезон 1");
        fs::create_dir_all(&moved).unwrap();
        fs::rename(&episode, moved.join("S01E01.mkv")).unwrap();
        fs::remove_file(&movie).unwrap();

        let scan = scan_folder(&id, library.path()).unwrap();
        let outcome = store.apply_video_scan(&id, &scan).unwrap();
        assert_eq!(outcome.added, 1);
        assert_eq!(outcome.missing, 2);

        let series_rows = store.video_titles(TitleKind::Series).unwrap();
        assert_eq!(series_rows.len(), 1);
        let detail = store
            .video_detail(&series_rows[0].id, "", "")
            .unwrap()
            .unwrap();
        let episode = &detail.seasons[0].episodes[0];
        assert_eq!(episode.position_ms, 42_000);
        assert!(
            episode
                .locator
                .as_deref()
                .is_some_and(|locator| locator.ends_with("S01E01.mkv"))
        );
        assert!(store.video_titles(TitleKind::Movie).unwrap().is_empty());
        let continuing = store.video_continue("", "").unwrap();
        assert_eq!(continuing.len(), 1);
        assert_eq!(continuing[0].position_ms, 42_000);

        let reopened = Store::open(profile.path()).unwrap();
        let series_rows = reopened.video_titles(TitleKind::Series).unwrap();
        assert_eq!(series_rows.len(), 1);
        let detail = reopened
            .video_detail(&series_rows[0].id, "", "")
            .unwrap()
            .unwrap();
        assert_eq!(detail.seasons[0].episodes[0].position_ms, 42_000);
        assert!(reopened.video_titles(TitleKind::Movie).unwrap().is_empty());
    }

    #[test]
    fn unavailable_source_marks_items_unreachable_and_recovers() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let root = library.path().join("media");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Дорога домой 2019.mkv"), b"movie").unwrap();
        let (store, id) = index_folder(profile.path(), &root);
        let movie = store.video_titles(TitleKind::Movie).unwrap()[0].id.clone();

        let offline = library.path().join("media-offline");
        fs::rename(&root, &offline).unwrap();
        let error = scan_folder(&id, &root).unwrap_err();
        assert!(error.is_root_unavailable());
        assert!(store.mark_video_source_unreachable(&id).unwrap());
        assert!(store.video_titles(TitleKind::Movie).unwrap().is_empty());
        let sources = store.video_sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert!(sources[0].unreachable);
        assert!(store.video_continue("", "").unwrap().is_empty());

        let reopened = Store::open(profile.path()).unwrap();
        assert!(reopened.video_titles(TitleKind::Movie).unwrap().is_empty());

        fs::rename(&offline, &root).unwrap();
        let scan = scan_folder(&id, &root).unwrap();
        reopened.apply_video_scan(&id, &scan).unwrap();
        let movies = reopened.video_titles(TitleKind::Movie).unwrap();
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].id, movie);
        assert!(!reopened.video_sources().unwrap()[0].unreachable);
    }

    #[test]
    fn local_poster_cache_is_resolved_after_reopen_and_original_removal() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
        let original = library.path().join("poster.png");
        write_png(&original, [40, 110, 180, 255]);
        let source =
            Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library").unwrap();
        let store = Store::open(profile.path()).unwrap();
        let id = store.upsert_video_source(&source).unwrap();
        let mut scan = scan_folder(&id, library.path()).unwrap();
        crate::video::cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();

        let movies = store.video_titles(TitleKind::Movie).unwrap();
        let poster = movies[0].poster_uri.clone().unwrap();
        assert!(poster.ends_with(".png"));
        assert!(Path::new(&poster).is_file());
        assert_eq!(store.video_poster_keys().unwrap().len(), 1);

        fs::remove_file(&original).unwrap();
        let reopened = Store::open(profile.path()).unwrap();
        let poster = reopened.video_titles(TitleKind::Movie).unwrap()[0]
            .poster_uri
            .clone()
            .unwrap();
        assert!(Path::new(&poster).is_file());
    }

    #[test]
    fn movie_detail_keeps_watched_state_scoped_to_the_file_and_viewer() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"copy1").unwrap();
        fs::write(library.path().join("Дюна (2021).mp4"), b"copy2").unwrap();
        let (store, _) = index_folder(profile.path(), library.path());
        let title = &store.video_titles(TitleKind::Movie).unwrap()[0].id;
        let variants = |provider, viewer| {
            store
                .video_detail(title, provider, viewer)
                .unwrap()
                .unwrap()
                .videos
        };
        let files = variants("", "");
        assert_eq!(files.len(), 2);
        let conn = store.connect().unwrap();
        for (index, position, completed) in [(0, 60_000, true), (1, 25_000, false)] {
            conn.execute(
                "INSERT INTO video_playback_state
                 (video_id, provider, profile_id, title_id, position_ms, duration_ms, completed, updated_at_ms)
                 VALUES (?1, 'jellyfin', 'viewer', ?2, ?3, 60000, ?4, 10)",
                params![files[index].video.as_str(), title.as_str(), position, completed],
            ).unwrap();
        }
        let viewer = variants("jellyfin", "viewer");
        assert_eq!((viewer[0].position_ms, viewer[0].completed), (60_000, true));
        assert_eq!(
            (viewer[1].position_ms, viewer[1].completed),
            (25_000, false)
        );
        assert_eq!(variants("", ""), files);
        assert_eq!(variants("jellyfin", "other"), files);
    }

    #[test]
    fn watch_history_is_profile_scoped_and_ordered() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
        let (store, id) = index_folder(profile.path(), library.path());
        let scan = scan_folder(&id, library.path()).unwrap();
        let file = &scan.files[0];
        let connection = store.connect().unwrap();
        for (provider, profile_id, started) in [
            ("", "", 10_i64),
            ("jellyfin", "viewer", 20),
            ("jellyfin", "viewer", 30),
        ] {
            connection
                .execute(
                    "INSERT INTO video_watch_event
                        (provider, profile_id, video_id, title_id, started_at_ms, ended_at_ms,
                         position_ms, duration_ms, completed)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 100, 1000, 0)",
                    params![
                        provider,
                        profile_id,
                        file.id.as_str(),
                        file.title_id.as_str(),
                        started,
                        started + 5
                    ],
                )
                .unwrap();
        }
        let guest = store.video_history("", "").unwrap();
        assert_eq!(guest.len(), 1);
        assert_eq!(guest[0].started_at_ms, 10);
        let account = store.video_history("jellyfin", "viewer").unwrap();
        assert_eq!(account.len(), 2);
        assert_eq!(account[0].started_at_ms, 30);
        assert_eq!(account[1].started_at_ms, 20);
    }

    #[test]
    fn progress_moves_only_to_a_single_available_copy() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let series = library.path().join("Северный ветер 2020");
        fs::create_dir_all(&series).unwrap();
        fs::write(series.join("S01E01.mkv"), b"episode-a").unwrap();
        let source =
            Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library").unwrap();
        let store = Store::open(profile.path()).unwrap();
        let id = store.upsert_video_source(&source).unwrap();
        let scan = scan_folder(&id, library.path()).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        let original = scan.files[0].clone();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO video_playback_state
                    (video_id, title_id, episode_id, position_ms, duration_ms, completed,
                     updated_at_ms)
                 VALUES (?1, ?2, ?3, 5000, 2400000, 0, 10)",
                params![
                    original.id.as_str(),
                    original.title_id.as_str(),
                    original.episode_id.as_ref().unwrap().as_str()
                ],
            )
            .unwrap();

        for season in ["Сезон 2", "Сезон 3"] {
            let folder = series.join(season);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("S01E01.mkv"), b"episode-copy").unwrap();
        }
        let scan = scan_folder(&id, library.path()).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        fs::remove_file(series.join("S01E01.mkv")).unwrap();
        let scan = scan_folder(&id, library.path()).unwrap();
        let outcome = store.apply_video_scan(&id, &scan).unwrap();
        assert_eq!(outcome.missing, 1);

        assert_eq!(state_rows(&store), vec![(original.id.to_string(), 5_000)]);
        assert!(store.video_continue("", "").unwrap().is_empty());
    }

    #[test]
    fn progress_conflict_keeps_the_existing_target_state_and_the_old_row() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let series = library.path().join("Северный ветер 2020");
        fs::create_dir_all(&series).unwrap();
        fs::write(series.join("S01E01.mkv"), b"episode-a").unwrap();
        let source =
            Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library").unwrap();
        let store = Store::open(profile.path()).unwrap();
        let id = store.upsert_video_source(&source).unwrap();
        let scan = scan_folder(&id, library.path()).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        let original = scan.files[0].clone();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO video_playback_state
                    (video_id, title_id, episode_id, position_ms, duration_ms, completed,
                     updated_at_ms)
                 VALUES (?1, ?2, ?3, 1111, 2400000, 0, 10)",
                params![
                    original.id.as_str(),
                    original.title_id.as_str(),
                    original.episode_id.as_ref().unwrap().as_str()
                ],
            )
            .unwrap();

        let copy = series.join("Сезон 2").join("S01E01.mkv");
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::write(&copy, b"episode-b").unwrap();
        let scan = scan_folder(&id, library.path()).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        let target = scan
            .files
            .iter()
            .find(|file| file.id != original.id)
            .unwrap()
            .clone();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO video_playback_state
                    (video_id, title_id, episode_id, position_ms, duration_ms, completed,
                     updated_at_ms)
                 VALUES (?1, ?2, ?3, 2222, 2400000, 0, 20)",
                params![
                    target.id.as_str(),
                    target.title_id.as_str(),
                    target.episode_id.as_ref().unwrap().as_str()
                ],
            )
            .unwrap();

        fs::remove_file(series.join("S01E01.mkv")).unwrap();
        let scan = scan_folder(&id, library.path()).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();

        let mut rows = state_rows(&store);
        rows.sort();
        let mut expected = vec![
            (original.id.to_string(), 1_111),
            (target.id.to_string(), 2_222),
        ];
        expected.sort();
        assert_eq!(rows, expected);
    }

    #[test]
    fn untitled_files_keep_separate_posters_and_stable_links_after_reopen() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let root = library.path().join("Media");
        let movies = root.join("Movies");
        let series = root.join("Shows");
        fs::create_dir_all(&movies).unwrap();
        fs::create_dir_all(&series).unwrap();
        fs::write(movies.join("01.mkv"), b"first").unwrap();
        fs::write(movies.join("02.mkv"), b"second").unwrap();
        fs::write(series.join("S01E01.mkv"), b"third").unwrap();
        fs::write(series.join("S02E01.mkv"), b"fourth").unwrap();
        write_png(&movies.join("01.png"), [40, 110, 180, 255]);
        write_png(&movies.join("02.png"), [180, 40, 110, 255]);

        crate::localization::activate(crate::localization::Locale::Russian);
        let (store, source) = index_folder(profile.path(), &root);
        let mut scan = scan_folder(&source, &root).unwrap();
        crate::video::cache_posters(&mut scan, &store.poster_directory()).unwrap();
        store.apply_video_scan(&source, &scan).unwrap();
        assert_eq!(store.video_titles(TitleKind::Movie).unwrap().len(), 2);
        assert_eq!(store.video_titles(TitleKind::Series).unwrap().len(), 2);
        let full = Store::open(profile.path()).unwrap();
        for file in &scan.files {
            let detail = full.video_detail(&file.title_id, "", "").unwrap().unwrap();
            if file.kind == TitleKind::Movie {
                assert_eq!(detail.videos.len(), 1);
                assert_eq!(detail.videos[0].locator, file.locator);
                assert_eq!(
                    detail.poster_uri,
                    full.resolved_poster(file.poster_uri.clone())
                );
                assert!(detail.poster_uri.is_some());
            } else {
                assert_eq!(detail.seasons.len(), 1);
                assert_eq!(detail.seasons[0].episodes.len(), 1);
                assert_eq!(
                    detail.seasons[0].episodes[0].locator.as_deref(),
                    Some(file.locator.as_str())
                );
            }
        }
        crate::localization::activate(crate::localization::Locale::English);
        let rescanned = scan_folder(&source, &root).unwrap();
        assert_eq!(rescanned.files.len(), scan.files.len());
        for (next, previous) in rescanned.files.iter().zip(&scan.files) {
            assert_ne!(next.title, previous.title);
            assert_eq!(next.title_id, previous.title_id);
            assert_eq!(next.episode_id, previous.episode_id);
        }
    }

    #[test]
    fn poster_added_after_the_first_scan_is_synced_and_replaced() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
        let (store, id) = index_folder(profile.path(), library.path());
        assert!(
            store.video_titles(TitleKind::Movie).unwrap()[0]
                .poster_uri
                .is_none()
        );

        let cache = profile.path().join("video-posters");
        let source = library.path().join("poster.png");
        write_png(&source, [40, 110, 180, 255]);
        let mut scan = scan_folder(&id, library.path()).unwrap();
        crate::video::cache_posters(&mut scan, &cache).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        let first = store.video_titles(TitleKind::Movie).unwrap()[0]
            .poster_uri
            .clone()
            .unwrap();
        assert!(Path::new(&first).is_file());
        let keys = store.video_poster_keys().unwrap();
        assert_eq!(crate::video::prune_posters(&cache, &keys).unwrap(), 0);
        assert!(Path::new(&first).is_file());

        write_png(&source, [200, 40, 40, 255]);
        let mut scan = scan_folder(&id, library.path()).unwrap();
        crate::video::cache_posters(&mut scan, &cache).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();
        let second = store.video_titles(TitleKind::Movie).unwrap()[0]
            .poster_uri
            .clone()
            .unwrap();
        assert_ne!(first, second);
        assert!(Path::new(&second).is_file());
        let keys = store.video_poster_keys().unwrap();
        assert_eq!(crate::video::prune_posters(&cache, &keys).unwrap(), 1);
        assert!(!Path::new(&first).exists());
        assert!(Path::new(&second).is_file());
    }

    #[test]
    fn changed_title_derivation_updates_state_and_history_links() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дорога домой 2019.mkv"), b"movie").unwrap();
        let (store, id) = index_folder(profile.path(), library.path());
        let scan = scan_folder(&id, library.path()).unwrap();
        let original = scan.files[0].clone();
        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO video_playback_state
                    (video_id, title_id, position_ms, duration_ms, completed, updated_at_ms)
                 VALUES (?1, ?2, 20000, 3600000, 0, 10)",
                params![original.id.as_str(), original.title_id.as_str()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO video_watch_event
                    (provider, profile_id, video_id, title_id, started_at_ms, ended_at_ms,
                     position_ms, duration_ms, completed)
                 VALUES ('', '', ?1, ?2, 10, 20, 20000, 3600000, 0)",
                params![original.id.as_str(), original.title_id.as_str()],
            )
            .unwrap();
        drop(connection);

        let new_title = TitleId::for_title(TitleKind::Movie, &["Новая дорога", "2019"]);
        let mut scan = scan_folder(&id, library.path()).unwrap();
        scan.files[0].title_id = new_title.clone();
        scan.files[0].title = "Новая дорога".to_owned();
        store.apply_video_scan(&id, &scan).unwrap();

        let connection = store.connect().unwrap();
        let state_title: String = connection
            .query_row(
                "SELECT title_id FROM video_playback_state WHERE video_id = ?1",
                [original.id.as_str()],
                |row| row.get(0),
            )
            .unwrap();
        let event_title: String = connection
            .query_row(
                "SELECT title_id FROM video_watch_event WHERE video_id = ?1",
                [original.id.as_str()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state_title, new_title.as_str());
        assert_eq!(event_title, new_title.as_str());

        let continuing = store.video_continue("", "").unwrap();
        assert_eq!(continuing.len(), 1);
        assert_eq!(continuing[0].title, new_title);
        assert_eq!(continuing[0].title_name, "Новая дорога");
        let history = store.video_history("", "").unwrap();
        assert_eq!(history[0].title, new_title);
        assert_eq!(history[0].title_name, "Новая дорога");
    }

    #[test]
    fn history_is_limited_to_the_newest_two_hundred_events() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
        let (store, id) = index_folder(profile.path(), library.path());
        let scan = scan_folder(&id, library.path()).unwrap();
        let file = &scan.files[0];
        let connection = store.connect().unwrap();
        for started in 0..205_i64 {
            connection
                .execute(
                    "INSERT INTO video_watch_event
                        (provider, profile_id, video_id, title_id, started_at_ms, ended_at_ms,
                         position_ms, duration_ms, completed)
                     VALUES ('', '', ?1, ?2, ?3, ?4, 100, 1000, 0)",
                    params![
                        file.id.as_str(),
                        file.title_id.as_str(),
                        started,
                        started + 1
                    ],
                )
                .unwrap();
        }
        drop(connection);
        let history = store.video_history("", "").unwrap();
        assert_eq!(history.len(), 200);
        assert_eq!(history[0].started_at_ms, 204);
        assert_eq!(history[199].started_at_ms, 5);
    }

    #[test]
    fn history_survives_an_unreachable_empty_source() {
        let profile = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let root = library.path().join("media");
        fs::create_dir_all(&root).unwrap();
        let (store, id) = index_folder(profile.path(), &root);
        let title = "a".repeat(32);
        let store_connection = store.connect().unwrap();
        store_connection
            .execute(
                "INSERT INTO video_title (id, kind, name) VALUES (?1, 'movie', 'Old movie')",
                [&title],
            )
            .unwrap();
        store_connection
            .execute(
                "INSERT INTO video_watch_event
                    (provider, profile_id, video_id, title_id, started_at_ms, ended_at_ms,
                     position_ms, duration_ms, completed)
                 VALUES ('', '', ?1, ?2, 10, 20, 100, 1000, 0)",
                params!["b".repeat(32), title],
            )
            .unwrap();
        drop(store_connection);

        fs::rename(&root, library.path().join("offline")).unwrap();
        assert!(store.mark_video_source_unreachable(&id).unwrap());
        let history = store.video_history("", "").unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].title_name, "Old movie");
        let sources = store.video_sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert!(!sources[0].unreachable);
    }

    #[test]
    fn poster_cache_is_isolated_between_profiles() {
        let library = tempfile::tempdir().unwrap();
        fs::write(library.path().join("Дюна (2021).mkv"), b"movie").unwrap();
        write_png(&library.path().join("poster.png"), [40, 110, 180, 255]);
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let mut posters = Vec::new();
        for profile in [first.path(), second.path()] {
            let source =
                Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library")
                    .unwrap();
            let store = Store::open(profile).unwrap();
            let id = store.upsert_video_source(&source).unwrap();
            let mut scan = scan_folder(&id, library.path()).unwrap();
            let cache = profile.join("video-posters");
            crate::video::cache_posters(&mut scan, &cache).unwrap();
            store.apply_video_scan(&id, &scan).unwrap();
            let poster = store.video_titles(TitleKind::Movie).unwrap()[0]
                .poster_uri
                .clone()
                .unwrap();
            assert!(Path::new(&poster).starts_with(&cache));
            assert!(Path::new(&poster).is_file());
            posters.push(poster);
        }
        let first_cache = first.path().join("video-posters");
        assert_eq!(
            crate::video::prune_posters(&first_cache, &[] as &[String]).unwrap(),
            1
        );
        assert!(!Path::new(&posters[0]).exists());
        assert!(Path::new(&posters[1]).is_file());
    }

    #[test]
    fn poster_keys_reject_traversal() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        assert!(!crate::video::valid_poster_key("../../secret"));
        assert!(!crate::video::valid_poster_key(&format!(
            "{}.png",
            "A".repeat(64)
        )));
        assert!(
            store
                .resolved_poster(Some("video-poster://../../secret".to_owned()))
                .is_none()
        );
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO video_title (id, kind, name, poster_uri)
                 VALUES (?1, 'movie', 'Traversal', 'video-poster://../../secret')",
                [&"c".repeat(32)],
            )
            .unwrap();
        assert!(store.video_poster_keys().unwrap().is_empty());
    }
}
