use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::video::{
    EpisodeId, FolderScan, POSTER_URI_PREFIX, ScannedVideo, SeasonId, Source, SourceId, TitleId,
    TitleKind, VideoAvailability, VideoId, now_ms,
};

use super::{Result, Store, StoreError};

const HISTORY_LIMIT: i64 = 200;
const POSTER_DIRECTORY: &str = "video-posters";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoSourceRow {
    pub id: SourceId,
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
        let path = self.poster_directory().join(key);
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
            .filter_map(|uri| uri.strip_prefix(POSTER_URI_PREFIX).map(str::to_owned))
            .collect())
    }

    pub(crate) fn upsert_video_source(&self, source: &Source) -> Result<SourceId> {
        let (provider, profile_id) = source.profile.as_ref().map_or((None, None), |profile| {
            (
                Some(profile.provider.as_str().to_owned()),
                Some(profile.profile_id.clone()),
            )
        });
        let connection = self.connect()?;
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

    pub(crate) fn video_sources(&self) -> Result<Vec<VideoSourceRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT s.id, s.name, s.location, s.enabled, s.indexed_at_ms,
                    EXISTS(
                        SELECT 1 FROM video_item i
                        WHERE i.source_id = s.id AND i.availability = 'unreachable'
                    )
             FROM video_source s ORDER BY s.name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, bool>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(
                |(id, name, location, enabled, indexed_at_ms, unreachable)| {
                    Ok(VideoSourceRow {
                        id: SourceId::parse(id).map_err(|_| StoreError::InvalidData)?,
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
            "SELECT p.video_id, p.title_id, t.name, p.episode_id, e.name,
                    s.number, e.number, t.poster_uri, p.position_ms, p.duration_ms,
                    p.updated_at_ms
             FROM video_playback_state p
             JOIN video_item i ON i.id = p.video_id AND i.availability = 'available'
             JOIN video_title t ON t.id = p.title_id
             LEFT JOIN video_episode e ON e.id = p.episode_id
             LEFT JOIN video_season s ON s.id = e.season_id
             WHERE p.provider = ?1 AND p.profile_id = ?2
               AND p.completed = 0 AND p.position_ms > 0 AND p.duration_ms > 0
               AND p.position_ms < p.duration_ms * 95 / 100
             ORDER BY p.updated_at_ms DESC",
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
        let legacy = if provider.is_empty() && profile_id.is_empty() {
            let mut statement = connection.prepare(
                "SELECT i.id, i.title_id, t.name, i.episode_id, e.name,
                        s.number, e.number, t.poster_uri, r.position_ms, 0, r.saved_at_ms
                 FROM local_video_resume r
                 JOIN video_item i ON i.resume_key = r.file_key AND i.availability = 'available'
                 JOIN video_title t ON t.id = i.title_id
                 LEFT JOIN video_episode e ON e.id = i.episode_id
                 LEFT JOIN video_season s ON s.id = e.season_id
                 WHERE r.position_ms > 0 AND NOT EXISTS (
                    SELECT 1 FROM video_playback_state p
                    WHERE p.video_id = i.id AND p.provider = ?1 AND p.profile_id = ?2
                 )
                 ORDER BY r.saved_at_ms DESC",
            )?;
            statement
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
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for row in rows.into_iter().chain(legacy) {
            let video = VideoId::parse(row.0).map_err(|_| StoreError::InvalidData)?;
            let title = TitleId::parse(row.1).map_err(|_| StoreError::InvalidData)?;
            let episode = row
                .3
                .map(EpisodeId::parse)
                .transpose()
                .map_err(|_| StoreError::InvalidData)?;
            if !seen.insert((title.clone(), episode.clone())) {
                continue;
            }
            entries.push(ContinueRow {
                video,
                title,
                title_name: row.2,
                episode,
                episode_name: row.4,
                season: row.5.and_then(|value| u16::try_from(value).ok()),
                number: row.6.and_then(|value| u16::try_from(value).ok()),
                poster_uri: self.resolved_poster(row.7),
                position_ms: u64::try_from(row.8).map_err(|_| StoreError::InvalidData)?,
                duration_ms: u64::try_from(row.9).map_err(|_| StoreError::InvalidData)?,
                updated_at_ms: u64::try_from(row.10).map_err(|_| StoreError::InvalidData)?,
            });
        }
        Ok(entries)
    }

    pub(crate) fn video_history(
        &self,
        provider: &str,
        profile_id: &str,
    ) -> Result<Vec<VideoHistoryRow>> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT w.id, w.video_id, w.title_id, t.name, w.episode_id, e.name,
                    s.number, e.number, t.poster_uri, w.started_at_ms, w.position_ms,
                    w.duration_ms, w.completed
             FROM video_watch_event w
             JOIN video_title t ON t.id = w.title_id
             LEFT JOIN video_episode e ON e.id = w.episode_id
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
                 FROM video_title WHERE id = ?1",
                [id.as_str()],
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

    pub(crate) fn apply_video_scan(
        &self,
        source: &SourceId,
        scan: &FolderScan,
    ) -> Result<VideoScanOutcome> {
        let mut connection = self.connect()?;
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = existing_items(&transaction, source)?;
        let scanned = scan
            .files
            .iter()
            .map(|file| file.locator.clone())
            .collect::<HashSet<_>>();
        let mut outcome = VideoScanOutcome::default();
        let mut titles = HashMap::new();
        for file in &scan.files {
            let unchanged = existing.get(&file.locator).is_some_and(|row| {
                row.0 == file.size_bytes
                    && row.1 == file.modified_at_ms
                    && row.2 == VideoAvailability::Available
            });
            if unchanged {
                outcome.unchanged += 1;
                continue;
            }
            if existing.contains_key(&file.locator) {
                outcome.updated += 1;
            } else {
                outcome.added += 1;
            }
            upsert_video(&transaction, source, file, &mut titles)?;
        }
        for (locator, row) in &existing {
            if scanned.contains(locator) || row.2 == VideoAvailability::Missing {
                continue;
            }
            transaction.execute(
                "UPDATE video_item SET availability = 'missing' WHERE id = ?1",
                [row.3.as_str()],
            )?;
            outcome.missing += 1;
        }
        migrate_missing_progress(&transaction, source)?;
        transaction.execute(
            "UPDATE video_source SET indexed_at_ms = ?2 WHERE id = ?1",
            params![source.as_str(), now_ms() as i64],
        )?;
        transaction.commit()?;
        Ok(outcome)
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

fn movie_videos(
    connection: &rusqlite::Connection,
    id: &TitleId,
    provider: &str,
    profile_id: &str,
) -> Result<Vec<VideoPlaybackRow>> {
    let mut statement = connection.prepare(
        "SELECT i.id, i.locator, COALESCE(p.position_ms, 0), COALESCE(p.duration_ms, 0)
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
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(video, locator, position_ms, duration_ms)| {
            Ok(VideoPlaybackRow {
                video: VideoId::parse(video).map_err(|_| StoreError::InvalidData)?,
                locator,
                position_ms: u64::try_from(position_ms).map_err(|_| StoreError::InvalidData)?,
                duration_ms: u64::try_from(duration_ms).map_err(|_| StoreError::InvalidData)?,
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
         ORDER BY e.number, i.id IS NULL, i.locator",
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

fn migrate_missing_progress(transaction: &Transaction<'_>, source: &SourceId) -> Result<()> {
    let mut statement = transaction.prepare(
        "SELECT id, title_id, episode_id FROM video_item
         WHERE source_id = ?1 AND availability = 'missing'
         ORDER BY updated_at_ms DESC, id",
    )?;
    let missing = statement
        .query_map([source.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for (old, title, episode) in missing {
        let target = transaction
            .query_row(
                "SELECT id FROM video_item
                 WHERE source_id = ?1 AND availability = 'available'
                   AND title_id = ?2 AND episode_id IS ?3
                 ORDER BY id LIMIT 1",
                params![source.as_str(), title, episode],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(target) = target else {
            continue;
        };
        transaction.execute(
            "UPDATE OR IGNORE video_playback_state SET video_id = ?2 WHERE video_id = ?1",
            params![old, target],
        )?;
        transaction.execute(
            "DELETE FROM video_playback_state WHERE video_id = ?1",
            [old],
        )?;
    }
    Ok(())
}

fn existing_items(
    transaction: &Transaction<'_>,
    source: &SourceId,
) -> Result<HashMap<String, (u64, u64, VideoAvailability, VideoId)>> {
    let mut statement = transaction.prepare(
        "SELECT locator, size_bytes, modified_at_ms, availability, id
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
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut existing = HashMap::new();
    for (locator, size, modified, availability, id) in rows {
        existing.insert(
            locator,
            (
                size.and_then(|value| u64::try_from(value).ok())
                    .unwrap_or(0),
                modified
                    .and_then(|value| u64::try_from(value).ok())
                    .unwrap_or(0),
                VideoAvailability::parse(&availability).ok_or(StoreError::InvalidData)?,
                VideoId::parse(id).map_err(|_| StoreError::InvalidData)?,
            ),
        );
    }
    Ok(existing)
}

fn upsert_video(
    transaction: &Transaction<'_>,
    source: &SourceId,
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
         ON CONFLICT(source_id, locator) DO UPDATE SET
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
        let original = library.path().join("poster.jpg");
        fs::write(&original, b"poster bytes").unwrap();
        let source =
            Source::local_folder(SourceId::stable(&["local"]), library.path(), "Library").unwrap();
        let store = Store::open(profile.path()).unwrap();
        let id = store.upsert_video_source(&source).unwrap();
        let mut scan = scan_folder(&id, library.path()).unwrap();
        crate::video::cache_posters(&mut scan, &profile.path().join("video-posters")).unwrap();
        store.apply_video_scan(&id, &scan).unwrap();

        let movies = store.video_titles(TitleKind::Movie).unwrap();
        let poster = movies[0].poster_uri.clone().unwrap();
        assert!(poster.ends_with(".jpg"));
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
}
