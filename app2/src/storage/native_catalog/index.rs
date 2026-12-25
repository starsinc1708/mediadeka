use super::*;

pub(super) fn upsert<'a>(
    conn: &Connection,
    hits: impl Iterator<Item = &'a CatalogHit>,
    now: i64,
) -> Result<()> {
    let mut stmt=conn.prepare_cached("INSERT INTO native_catalog_index(url,kind,title,artists,fetched_ms,payload) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(url) DO UPDATE SET kind=excluded.kind,title=excluded.title,artists=excluded.artists,fetched_ms=excluded.fetched_ms,payload=excluded.payload WHERE excluded.fetched_ms >= native_catalog_index.fetched_ms")?;
    for hit in
        hits.filter(|h| CatalogSource::from_link(&h.link) == Some(CatalogSource::MusicBrainz))
    {
        let mut plain = hit.clone();
        plain.canonical = None;
        plain.tracklist.clear();
        plain.disc_track = None;
        plain
            .identities
            .retain(|(scheme, _)| *scheme != IdentityScheme::ReleaseTrackMbid);
        let payload = serde_json::to_string(&plain)?;
        if payload.len() > 8192 {
            continue;
        }
        stmt.execute(params![
            plain.link.url,
            plain.link.kind.path(),
            crate::model::index_text(&plain.title),
            crate::model::index_text(&plain.artists.join(" ")),
            now,
            payload
        ])?;
    }
    conn.execute("DELETE FROM native_catalog_index WHERE id IN (SELECT id FROM native_catalog_index ORDER BY fetched_ms,id LIMIT (SELECT max(0,count(*)-32768) FROM native_catalog_index))",[])?;
    Ok(())
}

impl Store {
    pub(crate) fn cache_native_hits(&self, hits: &[CatalogHit], observed_at_ms: i64) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        upsert(&tx, hits.iter(), observed_at_ms)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn native_catalog_search(
        &self,
        query: &SearchQuery,
        kind: ObjectKind,
        limit: usize,
    ) -> Result<Vec<CatalogHit>> {
        let conn = self.connect()?;
        let mut stmt=conn.prepare("SELECT n.payload FROM native_catalog_fts JOIN native_catalog_index n ON n.id=native_catalog_fts.rowid WHERE native_catalog_fts MATCH ?1 AND n.kind=?2 ORDER BY bm25(native_catalog_fts,5,1),n.url LIMIT ?3")?;
        let mut rows = stmt.query(params![
            query.fts_expression(),
            kind.path(),
            limit.min(512) as i64
        ])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            hits.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
        }
        Ok(hits)
    }
}
