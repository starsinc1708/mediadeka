use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::video::{
    EpisodeId, FolderScan, ScannedVideo, SeasonId, Source, SourceId, TitleId, TitleKind,
    VideoAvailability, VideoId, now_ms,
};

use super::{Result, Store, StoreError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VideoSourceRow {
    pub id: SourceId,
    pub name: String,
    pub location: String,
    pub enabled: bool,
    pub indexed_at_ms: Option<u64>,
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct VideoScanOutcome {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub missing: usize,
}

impl Store {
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
            "SELECT id, name, location, enabled, indexed_at_ms
             FROM video_source ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, name, location, enabled, indexed_at_ms)| {
                Ok(VideoSourceRow {
                    id: SourceId::parse(id).map_err(|_| StoreError::InvalidData)?,
                    name,
                    location,
                    enabled,
                    indexed_at_ms: indexed_at_ms.and_then(|value| u64::try_from(value).ok()),
                })
            })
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
                    poster_uri,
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
        let legacy = statement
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
                poster_uri: row.7,
                position_ms: u64::try_from(row.8).map_err(|_| StoreError::InvalidData)?,
                duration_ms: u64::try_from(row.9).map_err(|_| StoreError::InvalidData)?,
                updated_at_ms: u64::try_from(row.10).map_err(|_| StoreError::InvalidData)?,
            });
        }
        Ok(entries)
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
            poster_uri,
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
        let mut titles = HashSet::new();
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
        transaction.execute(
            "UPDATE video_source SET indexed_at_ms = ?2 WHERE id = ?1",
            params![source.as_str(), now_ms() as i64],
        )?;
        transaction.commit()?;
        Ok(outcome)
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
    titles: &mut HashSet<TitleId>,
) -> Result<()> {
    let now = now_ms() as i64;
    if titles.insert(file.title_id.clone()) {
        transaction.execute(
            "INSERT INTO video_title (id, kind, name, year, added_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name, year = excluded.year, updated_at_ms = excluded.updated_at_ms",
            params![
                file.title_id.as_str(),
                file.kind.as_str(),
                file.title,
                file.year.map(i64::from),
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
