use super::{Result, Store, StoreError};
use crate::music::{
    library::native_watch::{
        LibraryEvidence, Observation, QualityProfile, WatchEntry, WatchKind, WatchRelease,
        edition_evidence, slots_available,
    },
    likes::timestamp_ms,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::PathBuf;

mod jobs;

#[cfg(test)]
mod tests;

pub(super) const MIGRATION:&str="
CREATE TABLE native_watch_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), hours INTEGER NOT NULL CHECK(hours BETWEEN 1 AND 720),
    quality TEXT NOT NULL CHECK(quality IN ('any','flac','mp3'))
) STRICT;
INSERT INTO native_watch_settings VALUES (1,24,'any');
CREATE TABLE native_watch_target (
    id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL CHECK(kind IN ('artist','release-group','release')),
    mbid TEXT NOT NULL, title TEXT NOT NULL, created_ms INTEGER NOT NULL,
    baseline INTEGER NOT NULL DEFAULT 0,
    nonce INTEGER NOT NULL DEFAULT 0, due_ms INTEGER NOT NULL, lease_until INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0, cursor INTEGER, UNIQUE(kind,mbid)
) STRICT;
CREATE INDEX native_watch_due ON native_watch_target(due_ms,lease_until,id);
CREATE TABLE native_watch_member (
    target_id INTEGER NOT NULL REFERENCES native_watch_target(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('release-group','release')), mbid TEXT NOT NULL,
    title TEXT NOT NULL, release_date TEXT, seen_cycle INTEGER NOT NULL, observed_ms INTEGER NOT NULL, discovered INTEGER NOT NULL,
    PRIMARY KEY(target_id,kind,mbid)
) STRICT;
CREATE INDEX native_watch_member_release ON native_watch_member(kind,mbid);";

fn decode_quality(value: String) -> Result<QualityProfile> {
    QualityProfile::parse(&value).ok_or(StoreError::InvalidData)
}

fn settings(db: &Connection) -> Result<(u32, QualityProfile)> {
    let (h, q) = db.query_row(
        "SELECT hours,quality FROM native_watch_settings WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((h, decode_quality(q)?))
}

fn inventory(db: &Connection) -> Result<LibraryEvidence> {
    let files = super::native_inventory::files(db)?;
    let tags = super::native_metadata::read_all(db)?;
    let (scanned,uncertain)=db.query_row("SELECT EXISTS(SELECT 1 FROM native_inventory_root WHERE online=1 AND complete_generation>0), EXISTS(SELECT 1 FROM native_inventory_root WHERE online=0 OR complete_generation=0)",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    Ok(LibraryEvidence::new(files, tags, scanned, uncertain))
}

type StampedPath = (PathBuf, String);
type EditionInspection = (WatchRelease, Vec<StampedPath>);

impl Store {
    pub(crate) fn set_native_watch(
        &self,
        kind: WatchKind,
        mbid: &str,
        title: &str,
        enabled: bool,
    ) -> Result<()> {
        let link = kind.link(mbid).ok_or(StoreError::InvalidData)?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if enabled {
            let title = title.trim();
            if title.is_empty() || title.len() > 4096 || title.chars().any(char::is_control) {
                return Err(StoreError::InvalidData);
            }
            let now = timestamp_ms();
            tx.execute("INSERT INTO native_watch_target(kind,mbid,title,created_ms,due_ms) VALUES(?1,?2,?3,?4,?4) ON CONFLICT(kind,mbid) DO UPDATE SET title=excluded.title",params![kind.tag(),link.id,title,now])?;
            if kind == WatchKind::Edition {
                tx.execute("INSERT OR IGNORE INTO native_watch_member(target_id,kind,mbid,title,release_date,seen_cycle,observed_ms,discovered) SELECT id,kind,mbid,title,NULL,nonce,0,0 FROM native_watch_target WHERE kind=?1 AND mbid=?2",params![kind.tag(),link.id])?;
            }
        } else {
            tx.execute(
                "DELETE FROM native_watch_target WHERE kind=?1 AND mbid=?2",
                params![kind.tag(), link.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn native_watches(&self) -> Result<Vec<WatchEntry>> {
        let db = self.connect()?;
        let mut q=db.prepare("SELECT kind,mbid,title FROM native_watch_target ORDER BY title COLLATE NOCASE,kind,mbid")?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        rows.map(|r| {
            let (k, mbid, title) = r?;
            Ok(WatchEntry {
                kind: WatchKind::parse(&k).ok_or(StoreError::InvalidData)?,
                mbid,
                title,
            })
        })
        .collect()
    }

    pub(crate) fn native_watch_interval_hours(&self) -> Result<u32> {
        Ok(settings(&self.connect()?)?.0)
    }

    pub(crate) fn set_native_watch_interval_hours(&self, hours: u32) -> Result<()> {
        if !(1..=720).contains(&hours) {
            return Err(StoreError::InvalidData);
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE native_watch_settings SET hours=?1 WHERE singleton=1",
            [hours],
        )?;
        tx.execute("UPDATE native_watch_target SET due_ms=min(due_ms,?1) WHERE lease_until=0 AND failures=0",[timestamp_ms().saturating_add(i64::from(hours)*3_600_000)])?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn native_watch_quality_profile(&self) -> Result<QualityProfile> {
        Ok(settings(&self.connect()?)?.1)
    }

    pub(crate) fn set_native_watch_quality_profile(&self, quality: QualityProfile) -> Result<()> {
        self.connect()?.execute(
            "UPDATE native_watch_settings SET quality=?1 WHERE singleton=1",
            [quality.tag()],
        )?;
        Ok(())
    }

    pub(crate) fn native_watch_refresh_now(&self) -> Result<()> {
        self.connect()?.execute("UPDATE native_watch_target SET due_ms=min(due_ms,?1) WHERE failures=0 AND lease_until=0",[timestamp_ms()])?;
        Ok(())
    }

    pub(crate) fn native_watch_releases(&self) -> Result<Vec<WatchRelease>> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let mut releases = members(&tx, timestamp_ms())?;
        if releases.iter().any(|r| r.kind == WatchKind::Edition) {
            let mut lib = None;
            let known = super::native_catalog::hydrated_editions(&tx)?;
            let quality = settings(&tx)?.1;
            for row in releases
                .iter_mut()
                .filter(|r| r.kind == WatchKind::Edition && known.contains(&r.mbid))
            {
                if let Some(detail) = super::native_catalog::edition_detail(&tx, &row.mbid)?
                    && let Some(edition) = edition_evidence(&detail)
                {
                    if lib.is_none() {
                        lib = Some(inventory(&tx)?);
                    }
                    if let Some(library) = &lib {
                        slots_available(row, &edition, library, quality);
                    }
                }
            }
        }
        tx.commit()?;
        Ok(releases)
    }

    pub(crate) fn native_edition_availability(&self, mbid: &str) -> Result<Option<WatchRelease>> {
        Ok(self.inspect_native_edition(mbid, false)?.map(|(r, _)| r))
    }

    pub(crate) fn native_watch_local_paths(&self, mbid: &str) -> Result<Vec<PathBuf>> {
        let stamped = self
            .inspect_native_edition(mbid, true)?
            .map(|(_, paths)| paths)
            .unwrap_or_default();
        Ok(verified_paths(stamped))
    }

    fn inspect_native_edition(
        &self,
        mbid: &str,
        include_paths: bool,
    ) -> Result<Option<EditionInspection>> {
        let id = WatchKind::Edition
            .link(mbid)
            .ok_or(StoreError::InvalidData)?
            .id;
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let Some(detail) = super::native_catalog::edition_detail(&tx, &id)? else {
            return Ok(None);
        };
        let mut row = WatchRelease::unknown(
            WatchKind::Edition,
            id,
            detail.item.title.clone(),
            detail.item.release_date.clone(),
            false,
        );
        let paths = if let Some(evidence) = edition_evidence(&detail) {
            slots_available(&mut row, &evidence, &inventory(&tx)?, settings(&tx)?.1)
        } else {
            Vec::new()
        };
        let stamped = if include_paths {
            let mut query = tx.prepare_cached(
                "SELECT stamp FROM native_file WHERE path=?1 AND current=1 AND available=1",
            )?;
            let mut stamped = Vec::new();
            for path in paths {
                if let Some(key) = path.to_str()
                    && let Some(stamp) = query.query_row([key], |r| r.get(0)).optional()?
                {
                    stamped.push((path, stamp));
                }
            }
            stamped
        } else {
            Vec::new()
        };
        tx.commit()?;
        Ok(Some((row, stamped)))
    }
}

fn verified_paths(stamped: Vec<StampedPath>) -> Vec<PathBuf> {
    stamped
        .into_iter()
        .filter_map(|(path, stamp)| {
            super::native_inventory::path_matches_stamp(&path, &stamp).then_some(path)
        })
        .collect()
}

fn members(db: &Connection, now: i64) -> Result<Vec<WatchRelease>> {
    let mut q=db.prepare("WITH ranked AS (
        SELECT m.*,row_number() OVER (PARTITION BY m.kind,m.mbid ORDER BY observed_ms DESC,release_date IS NOT NULL DESC,target_id DESC) AS seq,
        max(discovered) OVER (PARTITION BY m.kind,m.mbid) AS discovered_any FROM native_watch_member m
    ) SELECT kind,mbid,title,release_date,COALESCE(
      length(release_date) IN (4,7,10) AND
      (release_date>substr(date(?1/1000,'unixepoch'),1,length(release_date)) OR
        (discovered_any=1 AND length(release_date)=10 AND date(release_date)>=date(?1/1000,'unixepoch','-30 days'))),0)
       FROM ranked WHERE seq=1 ORDER BY release_date IS NULL,release_date DESC,title,mbid")?;
    let rows = q.query_map([now], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, bool>(4)?,
        ))
    })?;
    rows.map(|r| {
        let (k, id, title, date, is_new) = r?;
        Ok(WatchRelease::unknown(
            WatchKind::parse(&k).ok_or(StoreError::InvalidData)?,
            id,
            title,
            date,
            is_new,
        ))
    })
    .collect()
}
