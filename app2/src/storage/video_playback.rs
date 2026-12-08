use rusqlite::{OptionalExtension, params};

use crate::video::{EpisodeId, TitleId, VideoId, now_ms};

use super::{Result, Store, StoreError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PlaybackItem {
    pub video: VideoId,
    pub title: TitleId,
    pub episode: Option<EpisodeId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NextEpisode {
    pub item: PlaybackItem,
    pub locator: String,
    pub resume_key: [u8; 32],
    pub season: u16,
    pub number: u16,
    pub name: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaybackTracks {
    pub audio: Option<String>,
    pub subtitle: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaybackProgress {
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
    pub tracks: PlaybackTracks,
}

impl Store {
    pub(crate) fn video_playback_item(
        &self,
        resume_key: &[u8; 32],
    ) -> Result<Option<PlaybackItem>> {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT id, title_id, episode_id FROM video_item
                 WHERE resume_key = ?1 AND availability = 'available'",
                [resume_key.as_slice()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((video, title, episode)) = row else {
            return Ok(None);
        };
        let Some(title) = title else {
            return Ok(None);
        };
        Ok(Some(PlaybackItem {
            video: VideoId::parse(video).map_err(|_| StoreError::InvalidData)?,
            title: TitleId::parse(title).map_err(|_| StoreError::InvalidData)?,
            episode: episode
                .map(EpisodeId::parse)
                .transpose()
                .map_err(|_| StoreError::InvalidData)?,
        }))
    }

    pub(crate) fn video_playback_tracks(
        &self,
        item: &PlaybackItem,
        provider: &str,
        profile_id: &str,
    ) -> Result<PlaybackTracks> {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT audio_track, subtitle_track FROM video_playback_state
                 WHERE video_id = ?1 AND provider = ?2 AND profile_id = ?3",
                params![item.video.as_str(), provider, profile_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()?;
        let (audio, subtitle) = row.unwrap_or_default();
        Ok(PlaybackTracks {
            audio: audio.filter(|value| valid_track(value)),
            subtitle: subtitle.filter(|value| valid_track(value)),
        })
    }

    pub(crate) fn save_video_playback(
        &self,
        item: &PlaybackItem,
        provider: &str,
        profile_id: &str,
        progress: &PlaybackProgress,
    ) -> Result<()> {
        if (provider.is_empty() != profile_id.is_empty())
            || !progress.tracks.audio.as_deref().is_none_or(valid_track)
            || !progress.tracks.subtitle.as_deref().is_none_or(valid_track)
        {
            return Err(StoreError::InvalidData);
        }
        let position_ms = i64::try_from(if progress.duration_ms > 0 {
            progress.position_ms.min(progress.duration_ms)
        } else {
            0
        })
        .map_err(|_| StoreError::InvalidData)?;
        let duration_ms =
            i64::try_from(progress.duration_ms).map_err(|_| StoreError::InvalidData)?;
        self.connect()?.execute(
            "INSERT INTO video_playback_state
                (video_id, provider, profile_id, title_id, episode_id, audio_track,
                 subtitle_track, position_ms, duration_ms, completed, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(video_id, provider, profile_id) DO UPDATE SET
                title_id = excluded.title_id,
                episode_id = excluded.episode_id,
                audio_track = excluded.audio_track,
                subtitle_track = excluded.subtitle_track,
                position_ms = excluded.position_ms,
                duration_ms = excluded.duration_ms,
                completed = excluded.completed,
                updated_at_ms = excluded.updated_at_ms",
            params![
                item.video.as_str(),
                provider,
                profile_id,
                item.title.as_str(),
                item.episode.as_ref().map(EpisodeId::as_str),
                progress.tracks.audio.as_deref(),
                progress.tracks.subtitle.as_deref(),
                position_ms,
                duration_ms,
                progress.completed,
                now_ms() as i64,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn next_video_episode(&self, video: &VideoId) -> Result<Option<NextEpisode>> {
        let connection = self.connect()?;
        connection
            .query_row(
                "WITH current AS (
                    SELECT i.title_id AS title_id, s.number AS season, e.number AS number
                    FROM video_item i
                    JOIN video_episode e ON e.id = i.episode_id
                    JOIN video_season s ON s.id = e.season_id
                    WHERE i.id = ?1
                 )
                 SELECT i.id, i.title_id, i.episode_id, i.locator, i.resume_key,
                        s.number, e.number, e.name
                 FROM video_item i
                 JOIN video_episode e ON e.id = i.episode_id
                 JOIN video_season s ON s.id = e.season_id
                 JOIN current c ON c.title_id = i.title_id
                 WHERE i.episode_id IS NOT NULL AND i.availability = 'available'
                   AND (s.number > c.season OR (s.number = c.season AND e.number > c.number))
                 ORDER BY s.number, e.number, i.id
                 LIMIT 1",
                [video.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Vec<u8>>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()?
            .map(|row| {
                let resume_key: [u8; 32] = row
                    .4
                    .as_slice()
                    .try_into()
                    .map_err(|_| StoreError::InvalidData)?;
                Ok(NextEpisode {
                    item: PlaybackItem {
                        video: VideoId::parse(row.0).map_err(|_| StoreError::InvalidData)?,
                        title: TitleId::parse(row.1).map_err(|_| StoreError::InvalidData)?,
                        episode: Some(
                            EpisodeId::parse(row.2).map_err(|_| StoreError::InvalidData)?,
                        ),
                    },
                    locator: row.3,
                    resume_key,
                    season: u16::try_from(row.5).map_err(|_| StoreError::InvalidData)?,
                    number: u16::try_from(row.6).map_err(|_| StoreError::InvalidData)?,
                    name: row.7,
                })
            })
            .transpose()
    }
}

fn valid_track(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use crate::video::{SeasonId, SourceId, TitleKind};

    use super::*;

    fn progress(
        position_ms: u64,
        duration_ms: u64,
        completed: bool,
        tracks: &PlaybackTracks,
    ) -> PlaybackProgress {
        PlaybackProgress {
            position_ms,
            duration_ms,
            completed,
            tracks: tracks.clone(),
        }
    }

    struct Fixture {
        _profile: tempfile::TempDir,
        store: Store,
        title: TitleId,
        source: SourceId,
    }

    impl Fixture {
        fn key(season: u16, number: u16) -> [u8; 32] {
            let mut key = [0_u8; 32];
            key[0] = season as u8;
            key[1] = number as u8;
            key
        }

        fn new() -> Self {
            let profile = tempfile::tempdir().unwrap();
            let store = Store::open(profile.path()).unwrap();
            let title = TitleId::for_title(TitleKind::Series, &["show"]);
            let source = SourceId::stable(&["fixture"]);
            store
                .connect()
                .unwrap()
                .execute(
                    "INSERT INTO video_title (id, kind, name) VALUES (?1, 'series', 'Show')",
                    [title.as_str()],
                )
                .unwrap();
            Self {
                _profile: profile,
                store,
                title,
                source,
            }
        }

        fn episode(&self, season: u16, number: u16) -> PlaybackItem {
            let season_id = SeasonId::for_season(&self.title, season);
            let episode = EpisodeId::for_episode(&self.title, season, number);
            let locator = format!("C:/fixture/S{season:02}E{number:02}.mkv");
            let video = VideoId::for_video(&self.source, &locator);
            let connection = self.store.connect().unwrap();
            connection
                .execute(
                    "INSERT OR IGNORE INTO video_source
                        (id, kind, dedup_key, location, name)
                     VALUES (?1, 'local-folder', 'fixture', 'C:/fixture', 'Fixture')",
                    [self.source.as_str()],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT OR IGNORE INTO video_season (id, series_id, number)
                     VALUES (?1, ?2, ?3)",
                    params![season_id.as_str(), self.title.as_str(), season],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT OR IGNORE INTO video_episode
                        (id, series_id, season_id, number, name)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        episode.as_str(),
                        self.title.as_str(),
                        season_id.as_str(),
                        number,
                        format!("Episode {number}")
                    ],
                )
                .unwrap();
            let key = Self::key(season, number);
            connection
                .execute(
                    "INSERT OR IGNORE INTO video_item
                        (id, source_id, title_id, season_id, episode_id, locator, resume_key,
                         probe, availability)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'complete', 'available')",
                    params![
                        video.as_str(),
                        self.source.as_str(),
                        self.title.as_str(),
                        season_id.as_str(),
                        episode.as_str(),
                        locator,
                        key.as_slice()
                    ],
                )
                .unwrap();
            PlaybackItem {
                video,
                title: self.title.clone(),
                episode: Some(episode),
            }
        }
    }

    #[test]
    fn next_episode_follows_season_order_and_skips_specials() {
        let fixture = Fixture::new();
        let special = fixture.episode(0, 1);
        let first = fixture.episode(1, 1);
        let second = fixture.episode(1, 2);
        let later = fixture.episode(2, 1);
        let found = |item: &PlaybackItem| {
            fixture
                .store
                .next_video_episode(&item.video)
                .unwrap()
                .map(|next| next.item.video)
        };
        assert_eq!(found(&special), Some(first.video.clone()));
        assert_eq!(found(&first), Some(second.video.clone()));
        assert_eq!(found(&second), Some(later.video.clone()));
        assert_eq!(found(&later), None);
        assert_eq!(
            fixture
                .store
                .next_video_episode(&later.video)
                .unwrap()
                .map(|next| (next.season, next.number)),
            None
        );
        let next = fixture
            .store
            .next_video_episode(&first.video)
            .unwrap()
            .unwrap();
        assert_eq!((next.season, next.number), (1, 2));
        assert_eq!(next.locator, "C:/fixture/S01E02.mkv");
    }

    #[test]
    fn missing_episodes_are_not_played_next() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        let second = fixture.episode(1, 2);
        fixture
            .store
            .connect()
            .unwrap()
            .execute(
                "UPDATE video_item SET availability = 'missing' WHERE id = ?1",
                [second.video.as_str()],
            )
            .unwrap();
        assert_eq!(
            fixture.store.next_video_episode(&first.video).unwrap(),
            None
        );
    }

    #[test]
    fn playback_state_round_trips_position_tracks_and_completion() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        assert_eq!(
            fixture
                .store
                .video_playback_item(&Fixture::key(1, 1))
                .unwrap(),
            Some(first.clone())
        );
        let tracks = PlaybackTracks {
            audio: Some("2".into()),
            subtitle: Some("4".into()),
        };
        fixture
            .store
            .save_video_playback(&first, "", "", &progress(42_000, 60_000, false, &tracks))
            .unwrap();
        assert_eq!(
            fixture.store.video_playback_tracks(&first, "", "").unwrap(),
            tracks
        );
        let continue_rows = fixture.store.video_continue("", "").unwrap();
        assert_eq!(continue_rows.len(), 1);
        assert_eq!(continue_rows[0].position_ms, 42_000);
        assert_eq!(continue_rows[0].duration_ms, 60_000);

        fixture
            .store
            .save_video_playback(&first, "", "", &progress(60_000, 60_000, true, &tracks))
            .unwrap();
        assert!(fixture.store.video_continue("", "").unwrap().is_empty());
        let (position, completed): (i64, bool) = fixture
            .store
            .connect()
            .unwrap()
            .query_row(
                "SELECT position_ms, completed FROM video_playback_state WHERE video_id = ?1",
                [first.video.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(position, 60_000);
        assert!(completed);
    }

    #[test]
    fn invalid_scope_tracks_and_positions_are_rejected_or_clamped() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        let tracks = PlaybackTracks::default();
        assert!(
            fixture
                .store
                .save_video_playback(&first, "plex", "", &progress(10, 20, false, &tracks))
                .is_err()
        );
        let long = PlaybackTracks {
            audio: Some("x".repeat(65)),
            subtitle: None,
        };
        assert!(
            fixture
                .store
                .save_video_playback(&first, "", "", &progress(10, 20, false, &long))
                .is_err()
        );
        fixture
            .store
            .save_video_playback(&first, "", "", &progress(90_000, 60_000, false, &tracks))
            .unwrap();
        let (position, duration): (i64, i64) = fixture
            .store
            .connect()
            .unwrap()
            .query_row(
                "SELECT position_ms, duration_ms FROM video_playback_state WHERE video_id = ?1",
                [first.video.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((position, duration), (60_000, 60_000));
    }
}
