use rusqlite::{Connection, TransactionBehavior, params};

use super::{Result, Store, StoreError};
use crate::{
    model::{ObjectKind, PublicLink, SearchQuery},
    music::{
        identity::{IdentityScheme, normalize_mbid},
        independent::{CatalogDetail, CatalogHit, CatalogSource},
    },
};

mod index;
#[cfg(test)]
mod tests;

pub(crate) const MAX_ITEMS: usize = 16_384;
pub(super) const MIGRATION: &str = include_str!("native_catalog/schema.sql");

#[derive(Clone, Debug)]
pub(crate) struct NativeCatalogSnapshot {
    pub(crate) detail: CatalogDetail,
    #[cfg(test)]
    pub(crate) appearances: Vec<CatalogHit>,
    #[cfg(test)]
    pub(crate) unverified_groups: Vec<CatalogHit>,
    pub(crate) fetched_at_ms: i64,
    pub(crate) next_offset: Option<usize>,
    pub(crate) refresh_incomplete: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Cursor {
    appearances: bool,
    previous: Option<i64>,
    stage: Option<i64>,
    pub(crate) offset: usize,
    pub(crate) expected: Option<usize>,
}

pub(crate) struct NativePage {
    pub(crate) item: CatalogHit,
    pub(crate) entries: Vec<(&'static str, CatalogHit)>,
    pub(crate) received: usize,
    pub(crate) total: usize,
}

fn cursor(conn: &Connection, url: &str, appearances: bool) -> Result<Cursor> {
    let mut statement = conn.prepare(
        "SELECT id,complete,received,total FROM native_catalog_generation WHERE parent_url=?1 AND appearances=?2",
    )?;
    let mut state = Cursor {
        appearances,
        ..Default::default()
    };
    let mut rows = statement.query(params![url, appearances])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, bool>(1)? {
            state.previous = Some(row.get(0)?);
        } else {
            state.stage = Some(row.get(0)?);
            state.offset =
                usize::try_from(row.get::<_, i64>(2)?).map_err(|_| StoreError::InvalidData)?;
            state.expected =
                Some(usize::try_from(row.get::<_, i64>(3)?).map_err(|_| StoreError::InvalidData)?);
        }
    }
    Ok(state)
}

fn link(namespace: &str, id: &str) -> Option<PublicLink> {
    let id = normalize_mbid(id)?;
    Some(PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Album,
        url: format!("https://musicbrainz.org/{namespace}/{id}"),
        id,
    })
}

impl Store {
    #[cfg(test)]
    pub(crate) fn native_catalog_release(
        &self,
        mbid: &str,
    ) -> Result<Option<NativeCatalogSnapshot>> {
        match link("release", mbid) {
            Some(link) => self.native_catalog_snapshot(&link),
            None => Ok(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn native_catalog_editions(
        &self,
        mbid: &str,
    ) -> Result<Option<NativeCatalogSnapshot>> {
        match link("release-group", mbid) {
            Some(link) => self.native_catalog_snapshot(&link),
            None => Ok(None),
        }
    }

    pub(crate) fn native_catalog_cursor(&self, link: &PublicLink) -> Result<Cursor> {
        cursor(&self.connect()?, &link.url, false)
    }

    pub(crate) fn native_catalog_snapshot(
        &self,
        link: &PublicLink,
    ) -> Result<Option<NativeCatalogSnapshot>> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        snapshot(&tx, link, false)
    }

    pub(crate) fn native_catalog_appearances(
        &self,
        link: &PublicLink,
    ) -> Result<Option<NativeCatalogSnapshot>> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        snapshot(&tx, link, true)
    }

    pub(crate) fn native_appearances_cursor(&self, link: &PublicLink) -> Result<Cursor> {
        cursor(&self.connect()?, &link.url, true)
    }

    pub(crate) fn native_catalog_staged_parent(&self, from: Cursor) -> Result<Option<CatalogHit>> {
        from.stage
            .map(|id| {
                let payload: String = self.connect()?.query_row(
                    "SELECT parent_json FROM native_catalog_generation WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )?;
                Ok(serde_json::from_str(&payload)?)
            })
            .transpose()
    }

    pub(crate) fn native_catalog_failed(&self, link: &PublicLink, from: Cursor) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cursor(&tx, &link.url, from.appearances)? == from {
            tx.execute(
                "UPDATE native_catalog_generation SET failed=1 WHERE parent_url=?1 AND appearances=?2",
                params![link.url,from.appearances],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn abandon_native_stage(&self, link: &PublicLink, from: Cursor) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if from.stage.is_some() && cursor(&tx, &link.url, from.appearances)? == from {
            tx.execute(
                "DELETE FROM native_catalog_generation WHERE id=?1 AND complete=0",
                [from.stage],
            )?;
            tx.execute(
                "UPDATE native_catalog_generation SET failed=1 WHERE id=?1",
                [from.previous],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn save_native_page(
        &self,
        link: &PublicLink,
        from: Cursor,
        page: NativePage,
        now: i64,
    ) -> Result<()> {
        if page.item.link != *link
            || now < 0
            || page.total > MAX_ITEMS
            || page.received == 0 && from.offset < page.total
        {
            return Err(StoreError::InvalidData);
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cursor(&tx, &link.url, from.appearances)? != from {
            return Err(StoreError::LocalChangeRejected);
        }
        if from.expected.is_some_and(|n| n != page.total) {
            tx.execute(
                "DELETE FROM native_catalog_generation WHERE id=?1 AND complete=0",
                [from.stage],
            )?;
            tx.execute(
                "UPDATE native_catalog_generation SET failed=1 WHERE id=?1",
                [from.previous],
            )?;
            tx.commit()?;
            return Err(StoreError::InvalidData);
        }
        let next = from
            .offset
            .checked_add(page.received)
            .filter(|n| *n <= page.total)
            .ok_or(StoreError::InvalidData)?;
        let id = match from.stage {
            Some(id) => id,
            None => {
                if from.previous.is_none()
                    && tx.query_row(
                        "SELECT count(*) FROM native_catalog_generation",
                        [],
                        |row| row.get::<_, i64>(0),
                    )? >= 4096
                {
                    return Err(StoreError::InvalidData);
                }
                let payload = serde_json::to_string(&page.item)?;
                if payload.len() > 32768 {
                    return Err(StoreError::InvalidData);
                }
                save_entity(&tx, link)?;
                tx.execute("INSERT INTO native_catalog_generation(parent_url,parent_json,fetched_ms,total,received,complete,appearances) VALUES(?1,?2,?3,?4,0,0,?5)", params![link.url,payload,now,page.total as i64,from.appearances])?;
                tx.last_insert_rowid()
            }
        };
        let mut order: i64 = tx.query_row(
            "SELECT coalesce(max(ordinal)+1,0) FROM native_catalog_edge WHERE generation=?1",
            [id],
            |r| r.get(0),
        )?;
        let mut indexable = vec![&page.item];
        {
            let mut insert=tx.prepare_cached("INSERT INTO native_catalog_edge(generation,ordinal,relation,child_url,disc,position,release_track,payload) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)")?;
            for (relation, hit) in &page.entries {
                let (disc, pos) = hit.disc_track.unwrap_or_default();
                let track_id = hit
                    .identities
                    .iter()
                    .find(|(scheme, _)| *scheme == IdentityScheme::ReleaseTrackMbid)
                    .map(|(_, value)| value);
                let payload = serde_json::to_string(hit)?;
                if payload.len() > 32768
                    || CatalogSource::from_link(&hit.link) != Some(CatalogSource::MusicBrainz)
                {
                    return Err(StoreError::InvalidData);
                }
                save_entity(&tx, &hit.link)?;
                insert.execute(params![
                    id,
                    order,
                    relation,
                    hit.link.url,
                    disc,
                    pos,
                    track_id,
                    payload
                ])?;
                order += 1;
                if *relation != "slot" {
                    indexable.push(hit);
                }
            }
        }
        if next == page.total {
            tx.execute(
                "DELETE FROM native_catalog_generation WHERE parent_url=?1 AND complete=1 AND appearances=?2",
                params![link.url,from.appearances],
            )?;
        }
        tx.execute("UPDATE native_catalog_generation SET received=?2,complete=?3,fetched_ms=?4,failed=0 WHERE id=?1",params![id,next as i64,next==page.total,now])?;
        index::upsert(&tx, indexable.into_iter(), now)?;
        tx.commit()?;
        Ok(())
    }
}

fn snapshot(
    tx: &Connection,
    link: &PublicLink,
    appearances_only: bool,
) -> Result<Option<NativeCatalogSnapshot>> {
    if CatalogSource::from_link(link) != Some(CatalogSource::MusicBrainz) {
        return Ok(None);
    }
    let state = cursor(tx, &link.url, appearances_only)?;
    let Some(id) = state.previous.or(state.stage) else {
        return Ok(None);
    };
    let (payload, fetch, failed) = tx.query_row(
        "SELECT parent_json,fetched_ms,failed FROM native_catalog_generation WHERE id=?1",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
            ))
        },
    )?;
    let mut item: CatalogHit = serde_json::from_str(&payload)?;
    let mut stmt = tx.prepare(
        "SELECT relation,payload FROM native_catalog_edge WHERE generation=?1 ORDER BY ordinal",
    )?;
    let mut rows = stmt.query([id])?;
    let mut related = Vec::new();
    #[cfg(test)]
    let mut appearances = Vec::new();
    #[cfg(test)]
    let mut unverified_groups = Vec::new();
    while let Some(r) = rows.next()? {
        let hit: CatalogHit = serde_json::from_str(&r.get::<_, String>(1)?)?;
        match &*r.get::<_, String>(0)? {
            #[cfg(test)]
            "appearance" => appearances.push(hit),
            #[cfg(test)]
            "unverified_group" => unverified_groups.push(hit),
            #[cfg(not(test))]
            "appearance" | "unverified_group" => {}
            "parent_group" => {}
            "slot" => {
                item.tracklist.push(hit.title.clone());
                related.push(hit);
            }
            _ => related.push(hit),
        }
    }
    Ok(Some(NativeCatalogSnapshot {
        detail: CatalogDetail {
            item,
            related,
            partial: state.previous.is_none(),
        },
        #[cfg(test)]
        appearances,
        #[cfg(test)]
        unverified_groups,
        fetched_at_ms: fetch,
        next_offset: state.stage.map(|_| state.offset),
        refresh_incomplete: state.stage.is_some() || failed,
    }))
}

pub(crate) fn edition_detail(conn: &Connection, mbid: &str) -> Result<Option<CatalogDetail>> {
    match link("release", mbid) {
        Some(link) => Ok(snapshot(conn, &link, false)?.map(|s| s.detail)),
        None => Ok(None),
    }
}

pub(crate) fn hydrated_editions(db: &Connection) -> Result<std::collections::HashSet<String>> {
    let mut statement=db.prepare("SELECT e.mbid FROM native_catalog_entity e JOIN native_catalog_generation g ON g.parent_url=e.url WHERE e.namespace='release' AND g.appearances=0 AND g.complete=1")?;
    let ids = statement
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

fn save_entity(conn: &Connection, link: &PublicLink) -> Result<()> {
    let (namespace, id) = link
        .url
        .strip_prefix("https://musicbrainz.org/")
        .and_then(|v| v.split_once('/'))
        .ok_or(StoreError::InvalidData)?;
    if CatalogSource::from_link(link) != Some(CatalogSource::MusicBrainz)
        || normalize_mbid(id).as_ref() != Some(&link.id)
    {
        return Err(StoreError::InvalidData);
    }
    conn.prepare_cached("INSERT INTO native_catalog_entity(url,namespace,mbid) VALUES(?1,?2,?3) ON CONFLICT(url) DO NOTHING")?.execute(params![link.url,namespace,id])?;
    Ok(())
}
