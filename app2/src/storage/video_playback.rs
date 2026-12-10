use rusqlite::{OptionalExtension, TransactionBehavior, params};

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

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaybackResume {
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
    pub tracks: PlaybackTracks,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct WatchProgress {
    pub started_at_ms: u64,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
}

#[cfg(not(test))]
const WATCH_HISTORY_LIMIT: i64 = 10_000;
#[cfg(test)]
const WATCH_HISTORY_LIMIT: i64 = 3;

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

    pub(crate) fn video_playback_resume(
        &self,
        item: &PlaybackItem,
        provider: &str,
        profile_id: &str,
    ) -> Result<Option<PlaybackResume>> {
        let connection = self.connect()?;
        let row = connection
            .query_row(
                "SELECT position_ms, duration_ms, completed, audio_track, subtitle_track
                 FROM video_playback_state
                 WHERE video_id = ?1 AND provider = ?2 AND profile_id = ?3",
                params![item.video.as_str(), provider, profile_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((position_ms, duration_ms, completed, audio, subtitle)) = row else {
            return Ok(None);
        };
        Ok(Some(PlaybackResume {
            position_ms: u64::try_from(position_ms).map_err(|_| StoreError::InvalidData)?,
            duration_ms: u64::try_from(duration_ms).map_err(|_| StoreError::InvalidData)?,
            completed,
            tracks: PlaybackTracks {
                audio: audio.filter(|value| valid_track(value)),
                subtitle: subtitle.filter(|value| valid_track(value)),
            },
        }))
    }

    pub(crate) fn record_video_watch(
        &self,
        item: &PlaybackItem,
        provider: &str,
        profile_id: &str,
        watch: &WatchProgress,
    ) -> Result<()> {
        if provider.is_empty() != profile_id.is_empty() || watch.duration_ms == 0 {
            return Err(StoreError::InvalidData);
        }
        let ended_at = now_ms().max(watch.started_at_ms);
        let started_at_ms =
            i64::try_from(watch.started_at_ms).map_err(|_| StoreError::InvalidData)?;
        let position_ms = i64::try_from(watch.position_ms.min(watch.duration_ms))
            .map_err(|_| StoreError::InvalidData)?;
        let duration_ms = i64::try_from(watch.duration_ms).map_err(|_| StoreError::InvalidData)?;
        let ended_at_ms = i64::try_from(ended_at).map_err(|_| StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted = transaction.execute(
            "INSERT INTO video_watch_event
                (provider, profile_id, video_id, title_id, episode_id, started_at_ms,
                 ended_at_ms, position_ms, duration_ms, completed)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
             WHERE NOT EXISTS (
                SELECT 1 FROM video_watch_event
                WHERE provider = ?1 AND profile_id = ?2 AND video_id = ?3
                  AND started_at_ms = ?6
             )",
            params![
                provider,
                profile_id,
                item.video.as_str(),
                item.title.as_str(),
                item.episode.as_ref().map(EpisodeId::as_str),
                started_at_ms,
                ended_at_ms,
                position_ms,
                duration_ms,
                watch.completed,
            ],
        )?;
        if inserted == 0 && watch.completed {
            transaction.execute(
                "UPDATE video_watch_event
                 SET ended_at_ms = MAX(ended_at_ms, ?5), position_ms = ?6,
                     duration_ms = ?7, completed = 1
                 WHERE provider = ?1 AND profile_id = ?2 AND video_id = ?3
                   AND started_at_ms = ?4 AND completed = 0",
                params![
                    provider,
                    profile_id,
                    item.video.as_str(),
                    started_at_ms,
                    ended_at_ms,
                    position_ms,
                    duration_ms,
                ],
            )?;
        }
        transaction.execute(
            "DELETE FROM video_watch_event
             WHERE provider = ?1 AND profile_id = ?2 AND id NOT IN (
                SELECT id FROM video_watch_event
                WHERE provider = ?1 AND profile_id = ?2
                ORDER BY started_at_ms DESC, id DESC LIMIT ?3
             )",
            params![provider, profile_id, WATCH_HISTORY_LIMIT],
        )?;
        transaction.commit()?;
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

    pub(super) struct Fixture {
        pub(super) _profile: tempfile::TempDir,
        pub(super) store: Store,
        pub(super) title: TitleId,
        pub(super) source: SourceId,
    }

    impl Fixture {
        pub(super) fn key(season: u16, number: u16) -> [u8; 32] {
            let mut key = [0_u8; 32];
            key[0] = season as u8;
            key[1] = number as u8;
            key
        }

        pub(super) fn new() -> Self {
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

        pub(super) fn episode(&self, season: u16, number: u16) -> PlaybackItem {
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
            fixture
                .store
                .video_playback_resume(&first, "", "")
                .unwrap()
                .unwrap()
                .tracks,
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

#[cfg(test)]
mod resume_tests {
    use crate::video::{Source, SourceId, scan_folder};

    use super::tests::Fixture;

    fn watch(
        started_at_ms: u64,
        position_ms: u64,
        duration_ms: u64,
        completed: bool,
    ) -> WatchProgress {
        WatchProgress {
            started_at_ms,
            position_ms,
            duration_ms,
            completed,
        }
    }
    use super::*;

    #[test]
    fn state_only_progress_is_read_and_legacy_is_ignored_when_state_exists() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        assert_eq!(
            fixture.store.video_playback_resume(&first, "", "").unwrap(),
            None
        );
        fixture
            .store
            .save_video_playback(
                &first,
                "",
                "",
                &PlaybackProgress {
                    position_ms: 42_000,
                    duration_ms: 60_000,
                    completed: false,
                    tracks: PlaybackTracks::default(),
                },
            )
            .unwrap();
        let resume = fixture.store.video_playback_resume(&first, "", "").unwrap();
        assert_eq!(resume.unwrap().position_ms, 42_000);
        fixture
            .store
            .save_video_position(&Fixture::key(1, 1), 11_000)
            .unwrap();
        let resume = fixture.store.video_playback_resume(&first, "", "").unwrap();
        assert_eq!(resume.unwrap().position_ms, 42_000);
        assert_eq!(
            fixture.store.video_position(&Fixture::key(1, 1)).unwrap(),
            11_000
        );
    }

    #[test]
    fn legacy_progress_is_the_fallback_and_completed_state_clears_resume() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        fixture
            .store
            .save_video_position(&Fixture::key(1, 1), 12_345)
            .unwrap();
        assert_eq!(
            fixture.store.video_playback_resume(&first, "", "").unwrap(),
            None
        );
        fixture
            .store
            .save_video_playback(
                &first,
                "",
                "",
                &PlaybackProgress {
                    position_ms: 60_000,
                    duration_ms: 60_000,
                    completed: true,
                    tracks: PlaybackTracks::default(),
                },
            )
            .unwrap();
        let resume = fixture.store.video_playback_resume(&first, "", "").unwrap();
        assert!(resume.unwrap().completed);
    }

    #[test]
    fn account_scope_keeps_progress_and_history_apart() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        fixture
            .store
            .save_video_playback(
                &first,
                "plex",
                "profile-1",
                &PlaybackProgress {
                    position_ms: 30_000,
                    duration_ms: 60_000,
                    completed: false,
                    tracks: PlaybackTracks::default(),
                },
            )
            .unwrap();
        assert!(
            fixture
                .store
                .video_playback_resume(&first, "", "")
                .unwrap()
                .is_none()
        );
        assert_eq!(
            fixture
                .store
                .video_playback_resume(&first, "plex", "profile-1")
                .unwrap()
                .unwrap()
                .position_ms,
            30_000
        );
        assert!(fixture.store.video_continue("", "").unwrap().is_empty());
        assert_eq!(
            fixture
                .store
                .video_continue("plex", "profile-1")
                .unwrap()
                .len(),
            1
        );

        fixture
            .store
            .record_video_watch(
                &first,
                "plex",
                "profile-1",
                &watch(1_000, 30_000, 60_000, false),
            )
            .unwrap();
        let history = fixture.store.video_history("plex", "profile-1").unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].position_ms, 30_000);
        assert!(!history[0].completed);
        assert!(fixture.store.video_history("", "").unwrap().is_empty());
        assert!(
            fixture
                .store
                .record_video_watch(&first, "plex", "", &watch(1_000, 30_000, 60_000, false))
                .is_err()
        );
    }

    #[test]
    fn watch_history_is_ordered_newest_first() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        let second = fixture.episode(1, 2);
        fixture
            .store
            .record_video_watch(&first, "", "", &watch(1_000, 10_000, 60_000, false))
            .unwrap();
        fixture
            .store
            .record_video_watch(&second, "", "", &watch(2_000, 20_000, 60_000, false))
            .unwrap();
        let history = fixture.store.video_history("", "").unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].video, second.video.as_str());
        assert_eq!(history[1].video, first.video.as_str());
    }

    #[test]
    fn watch_history_evicts_the_oldest_event_at_the_limit() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        for started_at_ms in [1_000, 2_000, 3_000, 4_000] {
            fixture
                .store
                .record_video_watch(
                    &first,
                    "",
                    "",
                    &watch(started_at_ms, started_at_ms, 60_000, false),
                )
                .unwrap();
        }
        let history = fixture.store.video_history("", "").unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].started_at_ms, 4_000);
        assert_eq!(history[2].started_at_ms, 2_000);
    }

    #[test]
    fn repeated_watch_record_for_one_session_is_idempotent() {
        let fixture = Fixture::new();
        let first = fixture.episode(1, 1);
        for _ in 0..2 {
            fixture
                .store
                .record_video_watch(&first, "", "", &watch(1_000, 30_000, 60_000, false))
                .unwrap();
        }
        let history = fixture.store.video_history("", "").unwrap();
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn renamed_file_keeps_progress_through_playback_state() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let folder = root.path().join("show");
        std::fs::create_dir_all(&folder).unwrap();
        let original = folder.join("Show S01E01.mkv");
        std::fs::write(&original, b"first").unwrap();
        let store = Store::open(&profile).unwrap();
        let locator = folder.to_string_lossy().into_owned();
        let source = Source::local_folder(SourceId::stable(&[&locator]), &folder, "Show").unwrap();
        let source_id = store.upsert_video_source(&source).unwrap();
        let scan = scan_folder(&source_id, &folder).unwrap();
        store.apply_video_scan(&source_id, &scan).unwrap();
        let first = &scan.files[0];
        let old_key = *first.resume_key.as_bytes();
        let item = store.video_playback_item(&old_key).unwrap().unwrap();
        store
            .save_video_playback(
                &item,
                "",
                "",
                &PlaybackProgress {
                    position_ms: 42_000,
                    duration_ms: 60_000,
                    completed: false,
                    tracks: PlaybackTracks::default(),
                },
            )
            .unwrap();

        let renamed = folder.join("Show S01E01 Renamed.mkv");
        std::fs::rename(&original, &renamed).unwrap();
        let scan = scan_folder(&source_id, &folder).unwrap();
        store.apply_video_scan(&source_id, &scan).unwrap();
        assert_eq!(scan.files.len(), 1);
        let moved = &scan.files[0];
        let moved_key = *moved.resume_key.as_bytes();
        assert_ne!(old_key, moved_key);
        let detail = store
            .video_detail(&moved.title_id, "", "")
            .unwrap()
            .unwrap();
        let position = detail
            .seasons
            .iter()
            .flat_map(|season| season.episodes.iter())
            .find(|episode| episode.number == 1)
            .map(|episode| episode.position_ms);
        assert_eq!(position, Some(42_000));
    }
}
