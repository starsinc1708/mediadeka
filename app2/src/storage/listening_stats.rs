use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{
    OptionalExtension, Statement, Transaction, TransactionBehavior,
    functions::{Aggregate, Context, FunctionFlags},
    params,
};
use sha2::{Digest, Sha256};

use crate::{
    model::{ObjectKind, reference::yandex_track_id},
    music::{likes::LikeIdentity, recording::Recording},
    playback::ListeningCheckpoint,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::ProviderId,
};

use super::{
    Account, Result, SpaceKind, Store, StoreError, account_columns, account_from_columns,
    unsigned_column,
};

pub(super) const MIGRATION: &str = "CREATE TABLE listening_stats_play (
    play_id TEXT PRIMARY KEY NOT NULL CHECK (length(play_id) > 0),
    transport_provider TEXT NOT NULL,
    transport_profile TEXT NOT NULL,
    metadata_provider TEXT NOT NULL,
    metadata_profile TEXT NOT NULL,
    recording TEXT NOT NULL CHECK (length(recording) > 0),
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    CHECK ((transport_provider = '') = (transport_profile = '')),
    CHECK ((metadata_provider = '') = (metadata_profile = ''))
) STRICT;
CREATE INDEX listening_stats_play_transport
    ON listening_stats_play (transport_provider, transport_profile);
CREATE INDEX listening_stats_play_metadata
    ON listening_stats_play (metadata_provider, metadata_profile);
CREATE TABLE listening_stats_day (
    play_id TEXT NOT NULL REFERENCES listening_stats_play (play_id) ON DELETE CASCADE,
    day INTEGER NOT NULL CHECK (day BETWEEN -100000000 AND 100000000),
    listened_ms INTEGER NOT NULL CHECK (listened_ms > 0),
    PRIMARY KEY (play_id, day)
) STRICT;
CREATE INDEX listening_stats_day_range ON listening_stats_day (day);
CREATE TABLE listening_stats_credit (
    play_id TEXT NOT NULL REFERENCES listening_stats_play (play_id) ON DELETE CASCADE,
    credit TEXT NOT NULL CHECK (length(credit) > 0),
    name TEXT NOT NULL CHECK (length(name) > 0),
    PRIMARY KEY (play_id, credit)
) STRICT;
CREATE VIEW listening_stats_active_profile AS
    SELECT provider, profile_id FROM account_source JOIN account USING (provider, profile_id)
    WHERE NOT EXISTS (
        SELECT 1 FROM music_revoked WHERE music_revoked.provider = account.provider
        AND music_revoked.profile_id = account.profile_id
        AND music_revoked.credential_ref = account.credential_ref
    );
CREATE VIEW visible_listening_stats_day AS
    SELECT day.play_id, day.day, day.listened_ms, play.recording
    FROM listening_stats_day AS day
    JOIN listening_stats_play AS play USING (play_id)
    WHERE (play.transport_provider = '' OR EXISTS (
        SELECT 1 FROM listening_stats_active_profile
        WHERE provider = play.transport_provider AND profile_id = play.transport_profile
    )) AND (play.metadata_provider = '' OR EXISTS (
        SELECT 1 FROM listening_stats_active_profile
        WHERE provider = play.metadata_provider AND profile_id = play.metadata_profile
    ));";

const RANK_LIMIT: i64 = 10;
const SCOPED_DAYS: &str = "WITH scope_days AS (
    SELECT day.play_id, day.day, day.listened_ms, day.recording,
           play.transport_provider, play.transport_profile
    FROM visible_listening_stats_day AS day
    JOIN listening_stats_play AS play USING (play_id)
    WHERE ?3 = 'all' OR (
        ?3 = 'local' AND play.metadata_provider = '' AND play.transport_provider = ''
    ) OR (
        ?3 = 'profile' AND (
            (play.metadata_provider = ?4 AND play.metadata_profile = ?5) OR
            (play.metadata_provider = '' AND play.transport_provider = ?4 AND play.transport_profile = ?5)
        )
    )
), scoped AS (
    SELECT * FROM scope_days
    WHERE ?6 IS NULL OR (transport_provider = ?6 AND transport_profile = ?7)
)";

struct ListeningTimeSum;

impl Aggregate<i64, i64> for ListeningTimeSum {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<i64> {
        Ok(0)
    }

    fn step(&self, context: &mut Context<'_>, sum: &mut i64) -> rusqlite::Result<()> {
        *sum = sum.saturating_add(context.get(0)?);
        Ok(())
    }

    fn finalize(&self, _: &mut Context<'_>, sum: Option<i64>) -> rusqlite::Result<i64> {
        Ok(sum.unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ListeningStatsPeriod {
    #[default]
    Four,
    Twelve,
    FiftyTwo,
    ThisMonth,
    ThisYear,
}

impl ListeningStatsPeriod {
    fn start(self, today: NaiveDate) -> Option<NaiveDate> {
        let weeks: u64 = match self {
            Self::Four => 4,
            Self::Twelve => 12,
            Self::FiftyTwo => 52,
            Self::ThisMonth => return today.with_day(1),
            Self::ThisYear => return today.with_ordinal(1),
        };
        let offset = today.weekday().num_days_from_monday() as u64 + 7 * (weeks - 1);
        today.checked_sub_days(Days::new(offset))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsReport {
    pub weeks: Vec<ListeningStatsWeek>,
    pub tracks: Vec<ListeningStatsTrack>,
    pub artists: Vec<ListeningStatsArtist>,
    pub sources: Vec<ListeningStatsSource>,
    pub source_choices: Vec<ListeningStatsSourceFilter>,
    pub plays: u64,
    pub listened_ms: u64,
    pub comparison: Option<ListeningStatsComparison>,
    pub coverage_start: Option<NaiveDate>,
    pub today: NaiveDate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsComparison {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsWeek {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsTrack {
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsArtist {
    pub credit: String,
    pub name: String,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListeningStatsSource {
    pub provider: String,
    pub profile_id: String,
    pub plays: u64,
    pub listened_ms: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum ListeningStatsSourceFilter {
    #[default]
    All,
    Unbound,
    Profile {
        provider: ProviderId,
        profile_id: String,
    },
}

impl ListeningStatsSourceFilter {
    fn columns(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::All => (None, None),
            Self::Unbound => (Some(""), Some("")),
            Self::Profile {
                provider,
                profile_id,
            } => (Some(provider.as_str()), Some(profile_id)),
        }
    }

    fn from_columns(provider: String, profile_id: String) -> Result<Self> {
        if provider.is_empty() && profile_id.is_empty() {
            return Ok(Self::Unbound);
        }
        let provider = ProviderId::ALL
            .into_iter()
            .find(|value| value.as_str() == provider)
            .ok_or(StoreError::InvalidData)?;
        if profile_id.is_empty() {
            return Err(StoreError::InvalidData);
        }
        Ok(Self::Profile {
            provider,
            profile_id,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ListeningStatsEntity {
    Recording(String),
    Artist(String),
}

pub(crate) struct ListeningStatsDetail {
    pub plays: u64,
    pub listened_ms: u64,
    pub days: Vec<ListeningStatsDay>,
}

pub(crate) struct ListeningStatsDay {
    pub date: NaiveDate,
    pub plays: u64,
    pub listened_ms: u64,
}

impl Store {
    pub(crate) fn write_listening_stats(&self, checkpoints: &[ListeningCheckpoint]) -> Result<()> {
        if checkpoints.is_empty() {
            return Ok(());
        }
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut active_account = transaction.prepare(
                "SELECT provider, profile_id, display_name, capabilities, credential_ref
                 FROM listening_stats_active_profile JOIN account USING (provider, profile_id)
                 WHERE provider = ?1 AND profile_id = ?2",
            )?;
            let mut play = transaction.prepare(
                "INSERT INTO listening_stats_play
                    (play_id, transport_provider, transport_profile, metadata_provider, metadata_profile,
                     recording, title, artist)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (play_id) DO NOTHING",
            )?;
            let mut credit = transaction.prepare(
                "INSERT INTO listening_stats_credit (play_id, credit, name) VALUES (?1, ?2, ?3)",
            )?;
            let mut day = transaction.prepare(
                "INSERT INTO listening_stats_day (play_id, day, listened_ms)
                 SELECT ?1, ?2, ?3 FROM listening_stats_play
                 WHERE play_id = ?1 AND transport_provider = ?4 AND transport_profile = ?5
                   AND metadata_provider = ?6 AND metadata_profile = ?7 AND recording = ?8
                 ON CONFLICT (play_id, day) DO UPDATE SET listened_ms = excluded.listened_ms
                 WHERE listening_stats_day.listened_ms < excluded.listened_ms",
            )?;
            for checkpoint in checkpoints {
                if checkpoint.listened_ms == 0 || checkpoint.play_id.is_empty() {
                    continue;
                }
                let transport = checkpoint.account.as_ref();
                let explicit = listening_metadata_scope(&checkpoint.playlist, &checkpoint.track);
                let private_provider = checkpoint
                    .playlist
                    .provider()
                    .or_else(|| {
                        LikeIdentity::from_track(&checkpoint.playlist, &checkpoint.track)
                            .and_then(|identity| identity.provider)
                    })
                    .filter(|provider| provider.is_profile_scoped());
                let requires_profile = explicit.is_some() || private_provider.is_some();
                let matches_metadata = |account: &Account| {
                    explicit.as_ref().is_none_or(|(provider, profile)| {
                        account.provider == *provider && account.profile.id == profile.as_ref()
                    }) && private_provider.is_none_or(|provider| account.provider == provider)
                };
                let metadata = checkpoint.metadata_account.as_ref().or_else(|| {
                    transport.filter(|account| requires_profile && matches_metadata(account))
                });
                if metadata.map_or(requires_profile, |account| !matches_metadata(account))
                    || !current_account(&mut active_account, transport)?
                    || !current_account(&mut active_account, metadata)?
                {
                    continue;
                }
                let (transport_provider, transport_profile) = account_scope(transport);
                let (metadata_provider, metadata_profile) = account_scope(metadata);
                let recording = recording_key(checkpoint, metadata)?;
                if play.execute(params![
                    checkpoint.play_id,
                    transport_provider,
                    transport_profile,
                    metadata_provider,
                    metadata_profile,
                    recording.key,
                    checkpoint.track.title,
                    checkpoint.track.artist
                ])? != 0
                {
                    for (key, name) in artist_credits(&checkpoint.track, &recording)? {
                        credit.execute(params![checkpoint.play_id, key, name])?;
                    }
                }
                day.execute(params![
                    checkpoint.play_id,
                    checkpoint.day.num_days_from_ce(),
                    i64::try_from(checkpoint.listened_ms).unwrap_or(i64::MAX),
                    transport_provider,
                    transport_profile,
                    metadata_provider,
                    metadata_profile,
                    recording.key,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn listening_stats(
        &self,
        period: ListeningStatsPeriod,
        today: NaiveDate,
    ) -> Result<ListeningStatsReport> {
        self.listening_stats_in(
            period,
            today,
            (SpaceKind::All, "", ""),
            &ListeningStatsSourceFilter::All,
        )
    }

    pub(crate) fn listening_stats_in(
        &self,
        period: ListeningStatsPeriod,
        today: NaiveDate,
        scope: (SpaceKind, &str, &str),
        source: &ListeningStatsSourceFilter,
    ) -> Result<ListeningStatsReport> {
        let (kind, provider, profile) = scope;
        if !super::space_view::valid_key(kind, provider, profile) {
            return Err(StoreError::InvalidData);
        }
        let start = period.start(today).ok_or(StoreError::InvalidData)?;
        let first = start.num_days_from_ce();
        let last = today.num_days_from_ce();
        let scope = kind.as_str();
        let mut bucket_start = start;
        let mut weeks = Vec::new();
        loop {
            let remaining_week = 6 - u64::from(bucket_start.weekday().num_days_from_monday());
            let end = bucket_start
                .checked_add_days(Days::new(remaining_week))
                .map_or(today, |end| end.min(today));
            weeks.push(ListeningStatsWeek {
                start: bucket_start,
                end,
                listened_ms: 0,
            });
            if end == today {
                break;
            }
            bucket_start = end.succ_opt().ok_or(StoreError::InvalidData)?;
        }
        let mut connection = self.connect()?;
        connection.create_aggregate_function(
            "listening_time_sum",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            ListeningTimeSum,
        )?;
        let transaction = connection.transaction()?;
        let scoped = |body: &str| format!("{SCOPED_DAYS} {body}");
        let (source_provider, source_profile) = source.columns();
        let source_choices = transaction
            .prepare(&scoped(
                "SELECT DISTINCT transport_provider, transport_profile
                FROM scope_days WHERE day <= ?2 ORDER BY 1, 2",
            ))?
            .query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .map(|pair| {
                let (provider, profile_id) = pair?;
                ListeningStatsSourceFilter::from_columns(provider, profile_id)
            })
            .collect::<Result<Vec<_>>>()?;
        let coverage_start = transaction
            .query_row(
                &scoped("SELECT MIN(day) FROM scoped WHERE day <= ?2"),
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile
                ],
                |row| row.get::<_, Option<i32>>(0),
            )?
            .and_then(NaiveDate::from_num_days_from_ce_opt);
        {
            let mut statement = transaction.prepare(&scoped(
                "SELECT (day - ?1 + ?8) / 7, listening_time_sum(listened_ms)
                      FROM scoped WHERE day BETWEEN ?1 AND ?2 GROUP BY 1",
            ))?;
            let weekday = start.weekday().num_days_from_monday();
            let totals = statement.query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile,
                    weekday
                ],
                |row| Ok((unsigned_column::<usize>(row, 0)?, unsigned_column(row, 1)?)),
            )?;
            for total in totals {
                let (index, listened_ms) = total?;
                weeks
                    .get_mut(index)
                    .ok_or(StoreError::InvalidData)?
                    .listened_ms = listened_ms;
            }
        }
        let tracks = transaction
            .prepare(&scoped(
                ", ranked AS (
                SELECT recording, MIN(play_id) AS representative,
                       COUNT(DISTINCT play_id) AS plays,
                       listening_time_sum(listened_ms) AS listened_ms
                FROM scoped
                WHERE day BETWEEN ?1 AND ?2 GROUP BY recording
                ORDER BY plays DESC, listened_ms DESC, recording LIMIT ?8
             )
             SELECT play.title, play.artist, ranked.plays, ranked.listened_ms, ranked.recording
             FROM ranked JOIN listening_stats_play AS play ON play.play_id = ranked.representative
             ORDER BY ranked.plays DESC, ranked.listened_ms DESC, ranked.recording",
            ))?
            .query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile,
                    RANK_LIMIT
                ],
                |row| {
                    Ok(ListeningStatsTrack {
                        recording: row.get(4)?,
                        title: row.get(0)?,
                        artist: row.get(1)?,
                        plays: unsigned_column(row, 2)?,
                        listened_ms: unsigned_column(row, 3)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        let artists = transaction
            .prepare(&scoped(
                "SELECT MIN(credit.name), COUNT(DISTINCT credit.play_id),
                    listening_time_sum(day.listened_ms), credit.credit
             FROM scoped AS day
             JOIN listening_stats_credit AS credit USING (play_id)
             WHERE day.day BETWEEN ?1 AND ?2 GROUP BY credit.credit
             ORDER BY 2 DESC, 3 DESC, credit.credit LIMIT ?8",
            ))?
            .query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile,
                    RANK_LIMIT
                ],
                |row| {
                    Ok(ListeningStatsArtist {
                        credit: row.get(3)?,
                        name: row.get(0)?,
                        plays: unsigned_column(row, 1)?,
                        listened_ms: unsigned_column(row, 2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        let sources = transaction
            .prepare(&scoped(
                "SELECT transport_provider, transport_profile,
                COUNT(DISTINCT play_id), listening_time_sum(listened_ms)
             FROM scoped WHERE day BETWEEN ?1 AND ?2
             GROUP BY transport_provider, transport_profile ORDER BY 4 DESC, 3 DESC, 1, 2",
            ))?
            .query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile
                ],
                |row| {
                    Ok(ListeningStatsSource {
                        provider: row.get(0)?,
                        profile_id: row.get(1)?,
                        plays: unsigned_column(row, 2)?,
                        listened_ms: unsigned_column(row, 3)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let plays = sources
            .iter()
            .fold(0_u64, |total, source| total.saturating_add(source.plays));
        let listened_ms = sources.iter().fold(0_u64, |total, source| {
            total.saturating_add(source.listened_ms)
        });
        let length = Days::new((today - start).num_days() as u64 + 1);
        let comparison = start
            .checked_sub_days(length)
            .zip(start.pred_opt())
            .map(|(start, end)| {
                transaction.query_row(
                    &scoped(
                        "SELECT COUNT(DISTINCT play_id), listening_time_sum(listened_ms)
                             FROM scoped WHERE day BETWEEN ?1 AND ?2",
                    ),
                    params![
                        start.num_days_from_ce(),
                        end.num_days_from_ce(),
                        scope,
                        provider,
                        profile,
                        source_provider,
                        source_profile
                    ],
                    |row| {
                        Ok(ListeningStatsComparison {
                            start,
                            end,
                            plays: unsigned_column(row, 0)?,
                            listened_ms: unsigned_column(row, 1)?,
                        })
                    },
                )
            })
            .transpose()?;
        transaction.commit()?;
        Ok(ListeningStatsReport {
            weeks,
            tracks,
            artists,
            sources,
            source_choices,
            plays,
            listened_ms,
            comparison,
            coverage_start,
            today,
        })
    }

    pub(crate) fn listening_stats_detail(
        &self,
        period: ListeningStatsPeriod,
        today: NaiveDate,
        scope: (SpaceKind, &str, &str),
        source: &ListeningStatsSourceFilter,
        entity: &ListeningStatsEntity,
    ) -> Result<ListeningStatsDetail> {
        let (kind, provider, profile) = scope;
        if !super::space_view::valid_key(kind, provider, profile) {
            return Err(StoreError::InvalidData);
        }
        let start = period.start(today).ok_or(StoreError::InvalidData)?;
        let (key, filter) = match entity {
            ListeningStatsEntity::Recording(key) => (key, "day.recording = ?8"),
            ListeningStatsEntity::Artist(key) => (
                key,
                "EXISTS (SELECT 1 FROM listening_stats_credit AS credit
                         WHERE credit.play_id = day.play_id AND credit.credit = ?8)",
            ),
        };
        let matched = format!(
            "{SCOPED_DAYS}, matched AS (
            SELECT day.day, day.play_id, day.listened_ms FROM scoped AS day
            WHERE day.day BETWEEN ?1 AND ?2 AND {filter}
        )"
        );
        let first = start.num_days_from_ce();
        let last = today.num_days_from_ce();
        let scope = kind.as_str();
        let (source_provider, source_profile) = source.columns();
        let mut connection = self.connect()?;
        connection.create_aggregate_function(
            "listening_time_sum",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            ListeningTimeSum,
        )?;
        let transaction = connection.transaction()?;
        let (plays, listened_ms) = transaction.query_row(
            &format!("{matched} SELECT COUNT(DISTINCT play_id), listening_time_sum(listened_ms) FROM matched"),
            params![first, last, scope, provider, profile, source_provider, source_profile, key],
            |row| Ok((unsigned_column(row, 0)?, unsigned_column(row, 1)?)),
        )?;
        let days = transaction
            .prepare(&format!(
                "{matched} SELECT day, COUNT(DISTINCT play_id), listening_time_sum(listened_ms)
             FROM matched GROUP BY day ORDER BY day DESC"
            ))?
            .query_map(
                params![
                    first,
                    last,
                    scope,
                    provider,
                    profile,
                    source_provider,
                    source_profile,
                    key
                ],
                |row| {
                    let day = row.get(0)?;
                    let date = NaiveDate::from_num_days_from_ce_opt(day)
                        .ok_or(rusqlite::Error::IntegralValueOutOfRange(0, i64::from(day)))?;
                    Ok(ListeningStatsDay {
                        date,
                        plays: unsigned_column(row, 1)?,
                        listened_ms: unsigned_column(row, 2)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        transaction.commit()?;
        Ok(ListeningStatsDetail {
            plays,
            listened_ms,
            days,
        })
    }
}

impl Store {
    pub(crate) fn local_repeat_candidates(
        &self,
        today: NaiveDate,
        limit: usize,
    ) -> Result<Vec<(i64, usize, PlaylistTrack, u32)>> {
        let start = today
            .checked_sub_days(Days::new(29))
            .ok_or(StoreError::InvalidData)?;
        let connection = self.connect()?;
        connection.create_aggregate_function(
            "listening_time_sum",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            ListeningTimeSum,
        )?;
        register_local_recording_key(&connection)?;
        let mut statement = connection.prepare(
            "WITH per_play AS MATERIALIZED (
                 SELECT play.recording, day.play_id,
                        listening_time_sum(day.listened_ms) AS listened_ms,
                        MAX(day.day) AS last_day
                 FROM listening_stats_day day
                 JOIN listening_stats_play play USING (play_id)
                 WHERE day.day BETWEEN ?1 AND ?2
                   AND play.transport_provider = '' AND play.metadata_provider = ''
                 GROUP BY day.play_id, play.recording
             ), measured AS MATERIALIZED (
                 SELECT DISTINCT recording FROM per_play
             ), files AS MATERIALIZED (
                 SELECT track.path, track.title, track.artist, track.album, track.duration,
                        track.added, track.playlist_id, track.ordinal, measured.recording,
                        track.embedded_cover_sha256
                 FROM local_playlist_track track
                 JOIN measured ON measured.recording = local_file_recording(track.path)
                 WHERE track.duration > 0 AND NOT EXISTS (
                     SELECT 1 FROM local_playlist_track prior
                     WHERE prior.path = track.path AND
                           (prior.added, prior.playlist_id, prior.ordinal) <
                           (track.added, track.playlist_id, track.ordinal)
                 )
             ), qualified AS (
                 SELECT files.recording, COUNT(*) AS plays, MAX(last_day) AS last_day,
                        listening_time_sum(listened_ms) AS listened_ms
                 FROM per_play JOIN files USING (recording)
                 WHERE listened_ms >= CAST(files.duration AS INTEGER) * 500
                 GROUP BY files.recording HAVING COUNT(*) >= 2
             )
             SELECT path, title, artist, album, duration, added, playlist_id, ordinal, plays,
                    embedded_cover_sha256
             FROM qualified JOIN files USING (recording)
             ORDER BY plays DESC, qualified.last_day DESC, qualified.listened_ms DESC, path
             LIMIT ?3",
        )?;
        let limit = i64::try_from(limit).map_err(|_| StoreError::InvalidData)?;
        let mut rows = statement.query(params![
            start.num_days_from_ce(),
            today.num_days_from_ce(),
            limit
        ])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            tracks.push((
                row.get(6)?,
                unsigned_column(row, 7)?,
                super::playlists::file_track_with_path(row, path)?,
                unsigned_column(row, 8)?,
            ));
        }
        Ok(tracks)
    }
}

impl Store {
    pub(crate) fn forgotten_local_candidates(
        &self,
        today: NaiveDate,
        limit: usize,
    ) -> Result<Vec<(i64, usize, PlaylistTrack, NaiveDate)>> {
        let oldest = today
            .checked_sub_days(Days::new(365))
            .ok_or(StoreError::InvalidData)?;
        let recent = today
            .checked_sub_days(Days::new(89))
            .ok_or(StoreError::InvalidData)?;
        let recent_start = recent
            .and_hms_opt(0, 0, 0)
            .and_then(|date| date.and_local_timezone(chrono::Local).earliest())
            .ok_or(StoreError::InvalidData)?
            .timestamp();
        let connection = self.connect()?;
        connection.create_aggregate_function(
            "listening_time_sum",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            ListeningTimeSum,
        )?;
        register_local_recording_key(&connection)?;
        let mut statement = connection.prepare(
            "WITH local_days AS MATERIALIZED (
                 SELECT play.recording, day.play_id, day.day, day.listened_ms
                 FROM listening_stats_day day JOIN listening_stats_play play USING (play_id)
                 WHERE day.day BETWEEN ?1 AND ?2 AND play.transport_provider = ''
                   AND play.metadata_provider = ''
                   AND CASE WHEN json_valid(play.recording)
                       THEN json_extract(play.recording, '$[0]') = 'local' ELSE 0 END
             ), recent_starts AS MATERIALIZED (
                 SELECT DISTINCT json_extract(track, '$.media.File') AS path
                 FROM listening_history
                 WHERE started >= ?4 AND json_type(track, '$.media.File') = 'text'
             ), liked AS MATERIALIZED (
                 SELECT track_id AS path FROM favorite_track WHERE kind = 'local'
                 UNION
                 SELECT json_extract(identity, '$.id') FROM liked_local_record
                 WHERE json_type(identity, '$.provider') = 'null'
                   AND json_type(identity, '$.profile') = 'null'
             ), hidden AS MATERIALIZED (
                 SELECT json_extract(identity, '$.id') AS path FROM recommendation_reaction
                 WHERE reaction = 'hide' AND json_type(identity, '$.provider') = 'null'
                   AND json_type(identity, '$.profile') = 'null'
             ), files AS MATERIALIZED (
                 SELECT track.path, track.title, track.artist, track.album, track.duration,
                        track.added, track.playlist_id, track.ordinal, track.embedded_cover_sha256,
                        local_file_recording(track.path) AS recording
                 FROM local_playlist_track track JOIN liked ON liked.path = track.path
                 WHERE track.duration > 0
                   AND NOT EXISTS (SELECT 1 FROM hidden WHERE hidden.path = track.path)
                   AND NOT EXISTS (SELECT 1 FROM recent_starts WHERE recent_starts.path = track.path)
                   AND NOT EXISTS (
                     SELECT 1 FROM local_playlist_track prior
                     WHERE prior.path = track.path AND
                           (prior.added, prior.playlist_id, prior.ordinal) <
                           (track.added, track.playlist_id, track.ordinal)
                 )
             ), sufficient AS (
                 SELECT files.recording, local_days.play_id
                 FROM files JOIN local_days USING (recording)
                 WHERE local_days.day < ?3
                 GROUP BY files.recording, local_days.play_id
                 HAVING listening_time_sum(local_days.listened_ms) >= MAX(files.duration) * 500
             ), last_seen AS (
                 SELECT recording, MAX(day) AS last_day
                 FROM local_days GROUP BY recording HAVING MAX(day) < ?3
             )
             SELECT path, title, artist, album, duration, added, playlist_id, ordinal, last_day,
                    embedded_cover_sha256
             FROM files JOIN last_seen USING (recording)
             WHERE EXISTS (SELECT 1 FROM sufficient WHERE sufficient.recording = files.recording)
               AND EXISTS (SELECT 1 FROM local_days WHERE day >= ?3)
             ORDER BY last_day DESC, path LIMIT ?5",
        )?;
        let limit = i64::try_from(limit).map_err(|_| StoreError::InvalidData)?;
        let mut rows = statement.query(params![
            oldest.num_days_from_ce(),
            today.num_days_from_ce(),
            recent.num_days_from_ce(),
            recent_start,
            limit
        ])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let last_seen =
                NaiveDate::from_num_days_from_ce_opt(row.get(8)?).ok_or(StoreError::InvalidData)?;
            tracks.push((
                row.get(6)?,
                unsigned_column(row, 7)?,
                super::playlists::file_track_with_path(row, path)?,
                last_seen,
            ));
        }
        Ok(tracks)
    }
}

fn register_local_recording_key(connection: &rusqlite::Connection) -> Result<()> {
    connection.create_scalar_function(
        "local_file_recording",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            let locator: String = context.get(0)?;
            let digest = local_file_digest(std::path::Path::new(&locator));
            serde_json::to_string(&("local", "", digest, "", ""))
                .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
        },
    )?;
    Ok(())
}

fn local_file_digest(path: &std::path::Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

pub(crate) fn listening_metadata_scope<'a>(
    playlist: &'a PlaylistKey,
    track: &'a PlaylistTrack,
) -> Option<(ProviderId, Cow<'a, str>)> {
    if let Some((provider, Some(profile))) = playlist.connected_source() {
        return Some((provider, Cow::Borrowed(profile)));
    }
    if playlist.provider().is_none() && track.id.starts_with("liked:") {
        let identity = LikeIdentity::from_track(playlist, track)?;
        return Some((identity.provider?, Cow::Owned(identity.profile?)));
    }
    None
}

fn account_scope(account: Option<&Account>) -> (&str, &str) {
    account.map_or(("", ""), |account| {
        (account.provider.as_str(), account.profile.id.as_str())
    })
}

fn current_account(statement: &mut Statement<'_>, account: Option<&Account>) -> Result<bool> {
    let Some(account) = account else {
        return Ok(true);
    };
    let current = statement
        .query_row(
            params![account.provider.as_str(), account.profile.id],
            account_columns,
        )
        .optional()?
        .map(account_from_columns)
        .transpose()?;
    Ok(current.is_some_and(|current| current.same_binding(account)))
}

pub(super) fn delete_account_listening_stats(
    transaction: &Transaction<'_>,
    provider: &ProviderId,
    profile: &str,
) -> Result<()> {
    transaction.execute(
        "DELETE FROM listening_stats_play
         WHERE (transport_provider = ?1 AND transport_profile = ?2)
            OR (metadata_provider = ?1 AND metadata_profile = ?2)",
        params![provider.as_str(), profile],
    )?;
    Ok(())
}

struct RecordingKey<'a> {
    key: String,
    provider: Option<ProviderId>,
    source: &'static str,
    profile: &'a str,
}

fn recording_key<'a>(
    checkpoint: &'a ListeningCheckpoint,
    metadata: Option<&'a Account>,
) -> Result<RecordingKey<'a>> {
    let track = &checkpoint.track;
    let (source, provider, id) = match Recording::from_track(&checkpoint.playlist, track) {
        Some(Recording::Catalogue { provider, id, .. }) => {
            let id = if provider == ProviderId::YandexMusic {
                yandex_track_id(&id).to_owned()
            } else {
                id.into_owned()
            };
            (provider.as_str(), Some(provider), id)
        }
        Some(Recording::File(path)) => ("local", None, local_file_digest(path)),
        Some(Recording::Url(url)) => ("link", None, format!("{:x}", Sha256::digest(url))),
        None => {
            let provider = match &track.media {
                Some(Media::Provider { provider, .. }) => Some(*provider),
                _ => checkpoint.playlist.provider(),
            };
            let id = match &track.media {
                Some(Media::Provider { id, .. }) => id,
                _ => &track.id,
            };
            (
                provider.map_or("local", ProviderId::as_str),
                provider,
                format!("{:x}", Sha256::digest(id)),
            )
        }
    };
    let profile = metadata
        .into_iter()
        .chain(checkpoint.account.as_ref())
        .find(|account| Some(account.provider) == provider)
        .map_or("", |account| account.profile.id.as_str());
    let (metadata_provider, metadata_profile) =
        account_scope(metadata.filter(|account| Some(account.provider) != provider));
    Ok(RecordingKey {
        key: serde_json::to_string(&(source, profile, id, metadata_provider, metadata_profile))?,
        provider: metadata.map(|account| account.provider).or(provider),
        source: metadata.map_or(source, |account| account.provider.as_str()),
        profile: metadata.map_or(profile, |account| account.profile.id.as_str()),
    })
}

fn artist_credits(
    track: &PlaylistTrack,
    recording: &RecordingKey<'_>,
) -> Result<BTreeMap<String, String>> {
    let verified = track
        .artist_credits
        .iter()
        .filter_map(|credit| {
            let reference = credit.reference.as_ref()?;
            (Some(reference.provider) == recording.provider
                && reference.kind == ObjectKind::Artist
                && reference.is_valid()
                && !credit.name.trim().is_empty())
            .then_some((credit.name.trim(), reference.id.as_str()))
        })
        .collect::<Vec<_>>();
    let verified_names = verified
        .iter()
        .map(|(name, _)| normalized_name(name))
        .collect::<HashSet<_>>();
    let names = if !track.artist_credits.is_empty() {
        track
            .artist_credits
            .iter()
            .map(|credit| credit.name.as_str())
            .collect::<Vec<_>>()
    } else if !track.artists.is_empty() {
        track.artists.iter().map(String::as_str).collect()
    } else {
        vec![track.artist.as_str()]
    };
    let mut credits = BTreeMap::new();
    for (name, id) in verified {
        let key = serde_json::to_string(&(recording.source, recording.profile, "id", id))?;
        credits.entry(key).or_insert_with(|| name.to_owned());
    }
    for name in names {
        let normalized = normalized_name(name);
        if !normalized.is_empty() && !verified_names.contains(&normalized) {
            let key =
                serde_json::to_string(&(recording.source, recording.profile, "name", normalized))?;
            credits.entry(key).or_insert_with(|| name.trim().to_owned());
        }
    }
    Ok(credits)
}

fn normalized_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests;
