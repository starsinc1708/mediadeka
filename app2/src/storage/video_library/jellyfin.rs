use super::*;
use crate::{
    providers::{
        ProviderId,
        jellyfin_video::{self as api, Entry, Kind},
    },
    storage::{Account, music::account_binding_is_current},
    video::{ProfileScope, jellyfin_locator},
};

impl Store {
    pub(crate) fn remember_jellyfin_video(
        &self,
        account: &Account,
        server: &str,
        info: &Entry,
        key: &[u8; 32],
    ) -> Result<Option<TitleId>> {
        if account.provider != ProviderId::Jellyfin {
            return Err(StoreError::InvalidData);
        }
        let profile = &account.profile.id;
        let scope = ProfileScope::new(account.provider, profile.clone())
            .map_err(|_| StoreError::InvalidData)?;
        let source = Source::jellyfin(
            SourceId::for_jellyfin(profile),
            scope,
            server,
            &account.profile.name,
        )
        .map_err(|_| StoreError::InvalidData)?;
        let locator = jellyfin_locator(&source.id, &info.id);
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !account_binding_is_current(&tx, account)? {
            return Err(StoreError::LocalChangeRejected);
        }
        tx.execute(
            "INSERT INTO video_source(id, kind, provider, profile_id, dedup_key, location, name, created_at_ms)
             VALUES(?1,'jellyfin','jellyfin',?2,?3,?4,?5,?6)
             ON CONFLICT(dedup_key) DO UPDATE SET name=excluded.name",
            params![source.id.as_str(), profile, source.dedup_key(), source.location, source.name, now_ms() as i64],
        )?;
        let stored: String = tx.query_row(
            "SELECT id FROM video_source WHERE dedup_key=?1",
            [source.dedup_key()],
            |row| row.get(0),
        )?;
        let source_id = SourceId::parse(stored).map_err(|_| StoreError::InvalidData)?;
        let now = now_ms() as i64;
        let (kind, remote_title, name) = match info.kind {
            Kind::Movie => (TitleKind::Movie, info.id.as_str(), info.name.as_str()),
            Kind::Episode => match (info.series_id.as_deref(), info.series_name.as_deref()) {
                (Some(id), Some(name)) => (TitleKind::Series, id, name),
                _ => return Ok(None),
            },
            _ => return Err(StoreError::InvalidData),
        };
        let title = TitleId::for_title(kind, &["jellyfin", source_id.as_str(), remote_title]);
        let year = if kind == TitleKind::Movie {
            info.year.filter(|n| (1870..=2200).contains(n))
        } else {
            None
        };
        let overview = if kind == TitleKind::Movie {
            info.overview.as_deref()
        } else {
            None
        };
        tx.execute(
            "INSERT INTO video_title(id, kind, name, year, overview, added_at_ms, updated_at_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?6) ON CONFLICT(id) DO UPDATE SET
             name=excluded.name, year=COALESCE(excluded.year,video_title.year),
             overview=COALESCE(excluded.overview,video_title.overview), updated_at_ms=excluded.updated_at_ms",
            params![title.as_str(), kind.as_str(), name, year, overview, now],
        )?;
        let (season_id, episode_id) = if info.kind == Kind::Episode {
            let Some((season, number)) = info
                .season
                .zip(info.index)
                .and_then(|(s, e)| Some((u16::try_from(s).ok()?, u16::try_from(e).ok()?)))
            else {
                return Ok(None);
            };
            let season_id = SeasonId::for_season(&title, season);
            let episode_id = EpisodeId::for_episode(&title, season, number);
            tx.execute(
                "INSERT OR IGNORE INTO video_season(id,series_id,number) VALUES(?1,?2,?3)",
                params![season_id.as_str(), title.as_str(), season],
            )?;
            tx.execute(
                "INSERT INTO video_episode(id,series_id,season_id,number,name,overview,runtime_ms)
                 VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET
                 name=excluded.name, overview=COALESCE(excluded.overview,video_episode.overview),
                 runtime_ms=COALESCE(excluded.runtime_ms,video_episode.runtime_ms)",
                params![
                    episode_id.as_str(),
                    title.as_str(),
                    season_id.as_str(),
                    number,
                    info.name,
                    info.overview,
                    info.duration_ms
                        .and_then(|n| i64::try_from(n).ok())
                        .filter(|n| *n > 0)
                ],
            )?;
            (Some(season_id.to_string()), Some(episode_id.to_string()))
        } else {
            (None, None)
        };
        let file = VideoId::for_video(&source_id, &locator);
        tx.execute("INSERT INTO video_item(id,source_id,title_id,season_id,episode_id,locator,resume_key,
                probe,availability,added_at_ms,updated_at_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7,'pending','available',?8,?8)
            ON CONFLICT(source_id,locator) DO UPDATE SET title_id=excluded.title_id,
             season_id=excluded.season_id, episode_id=excluded.episode_id, resume_key=excluded.resume_key,
             availability='available',updated_at_ms=excluded.updated_at_ms",
            params![file.as_str(),source_id.as_str(),title.as_str(),season_id,episode_id,locator,key.as_slice(),now])?;
        tx.commit()?;
        Ok(Some(title))
    }
}

impl Store {
    pub(crate) fn load_jellyfin_poster(
        &self,
        account: &Account,
        title: &TitleId,
        request: api::PosterRequest,
    ) -> Result<()> {
        if !self.account_binding_is_current(account)? {
            return Ok(());
        }
        let profile = &account.profile.id;
        let connection = self.connect()?;
        let target = connection
            .query_row(
                "SELECT t.poster_uri FROM video_title t WHERE t.id=?1 AND EXISTS (
                SELECT 1 FROM video_item i JOIN video_source s ON s.id=i.source_id
                WHERE i.title_id=t.id AND s.kind='jellyfin' AND s.provider=?2 AND s.profile_id=?3
             )",
                params![title.as_str(), account.provider.as_str(), profile],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        drop(connection);
        let Some(previous) = target else {
            return Ok(());
        };
        if self.resolved_poster(previous).is_some() {
            return Ok(());
        }
        let Some(bytes) = request.read() else {
            return Ok(());
        };
        if !self.account_binding_is_current(account)? {
            return Ok(());
        }
        let Some(uri) = crate::video::cache_poster_bytes(
            &self.poster_directory(),
            &bytes,
            "jpg",
            image::ImageFormat::Jpeg,
        )?
        else {
            return Ok(());
        };
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if account_binding_is_current(&tx, account)? {
            tx.execute(
                "UPDATE video_title SET poster_uri=?2 WHERE id=?1",
                params![title.as_str(), uri],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
