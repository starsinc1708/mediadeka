use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

use rusqlite::Connection;

use crate::{
    model::SearchQuery,
    playlist::PlaylistTrack,
    storage::{Result, Store},
};

pub(in crate::storage) const MIGRATION: &str = "CREATE VIRTUAL TABLE local_track_search USING fts5(
    title, artist, album, path UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '2 3'
);
CREATE VIRTUAL TABLE local_track_search_fuzzy USING fts5(
    title, artist, album, path UNINDEXED,
    tokenize = 'trigram'
);
CREATE TABLE local_track_search_doc (
    path TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL
) STRICT;
INSERT OR IGNORE INTO local_track_search_doc (path, title, artist, album)
SELECT path,
       MIN(mediadeka_search_normalize(title)),
       MIN(mediadeka_search_normalize(artist)),
       MIN(mediadeka_search_normalize(COALESCE(album, '')))
FROM local_playlist_track
GROUP BY path;
INSERT INTO local_track_search (rowid, title, artist, album, path)
SELECT rowid, title, artist, album, path FROM local_track_search_doc;
INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
SELECT rowid, title, artist, album, path FROM local_track_search_doc;
CREATE TRIGGER local_track_search_after_insert AFTER INSERT ON local_playlist_track
BEGIN
    INSERT OR IGNORE INTO local_track_search_doc (path, title, artist, album)
    VALUES (NEW.path,
            mediadeka_search_normalize(NEW.title),
            mediadeka_search_normalize(NEW.artist),
            mediadeka_search_normalize(COALESCE(NEW.album, '')));
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT d.rowid, d.title, d.artist, d.album, d.path
    FROM local_track_search_doc d
    WHERE d.path = NEW.path
      AND NOT EXISTS (SELECT 1 FROM local_track_search f WHERE f.rowid = d.rowid);
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT d.rowid, d.title, d.artist, d.album, d.path
    FROM local_track_search_doc d
    WHERE d.path = NEW.path
      AND NOT EXISTS (SELECT 1 FROM local_track_search_fuzzy f WHERE f.rowid = d.rowid);
END;
CREATE TRIGGER local_track_search_after_update
AFTER UPDATE OF path, title, artist, album ON local_playlist_track
BEGIN
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path)
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path)
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    DELETE FROM local_track_search_doc
    WHERE path = OLD.path
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    INSERT OR IGNORE INTO local_track_search_doc (path, title, artist, album)
    VALUES (NEW.path,
            mediadeka_search_normalize(NEW.title),
            mediadeka_search_normalize(NEW.artist),
            mediadeka_search_normalize(COALESCE(NEW.album, '')));
    UPDATE local_track_search_doc
    SET title = mediadeka_search_normalize(NEW.title),
        artist = mediadeka_search_normalize(NEW.artist),
        album = mediadeka_search_normalize(COALESCE(NEW.album, ''))
    WHERE path = NEW.path;
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT d.rowid, d.title, d.artist, d.album, d.path
    FROM local_track_search_doc d WHERE d.path = NEW.path;
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT d.rowid, d.title, d.artist, d.album, d.path
    FROM local_track_search_doc d WHERE d.path = NEW.path;
END;
CREATE TRIGGER local_track_search_after_delete AFTER DELETE ON local_playlist_track
BEGIN
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path)
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path)
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    DELETE FROM local_track_search_doc
    WHERE path = OLD.path
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
END;";

pub(in crate::storage) const METADATA_MIGRATION: &str =
    "DROP TRIGGER IF EXISTS local_track_search_after_insert;
DROP TRIGGER IF EXISTS local_track_search_after_update;
DROP TRIGGER IF EXISTS local_track_search_after_delete;
CREATE INDEX local_playlist_track_canonical
    ON local_playlist_track(path, added, playlist_id, ordinal);
DELETE FROM local_track_search;
DELETE FROM local_track_search_fuzzy;
DELETE FROM local_track_search_doc;
INSERT INTO local_track_search_doc (path, title, artist, album)
SELECT path, title, artist, album FROM (
    SELECT path,
           mediadeka_search_normalize(title) AS title,
           mediadeka_search_normalize(artist) AS artist,
           mediadeka_search_normalize(COALESCE(album, '')) AS album,
           ROW_NUMBER() OVER (
               PARTITION BY path ORDER BY added, playlist_id, ordinal
           ) AS occurrence
    FROM local_playlist_track
)
WHERE occurrence = 1;
INSERT INTO local_track_search (rowid, title, artist, album, path)
SELECT rowid, title, artist, album, path FROM local_track_search_doc;
INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
SELECT rowid, title, artist, album, path FROM local_track_search_doc;
CREATE TRIGGER local_track_search_after_insert AFTER INSERT ON local_playlist_track
BEGIN
    INSERT INTO local_track_search_doc (path, title, artist, album)
    SELECT path, title, artist, album FROM (
        SELECT path,
               mediadeka_search_normalize(title) AS title,
               mediadeka_search_normalize(artist) AS artist,
               mediadeka_search_normalize(COALESCE(album, '')) AS album
        FROM local_playlist_track
        WHERE path = NEW.path
        ORDER BY added, playlist_id, ordinal
        LIMIT 1
    )
    WHERE 1
    ON CONFLICT(path) DO UPDATE
    SET title = excluded.title, artist = excluded.artist, album = excluded.album;
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = NEW.path;
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = NEW.path;
END;
CREATE TRIGGER local_track_search_after_update
AFTER UPDATE OF path, title, artist, album, added, playlist_id, ordinal ON local_playlist_track
BEGIN
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path);
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path);
    DELETE FROM local_track_search_doc
    WHERE path = OLD.path
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    INSERT INTO local_track_search_doc (path, title, artist, album)
    SELECT path, title, artist, album FROM (
        SELECT path,
               mediadeka_search_normalize(title) AS title,
               mediadeka_search_normalize(artist) AS artist,
               mediadeka_search_normalize(COALESCE(album, '')) AS album
        FROM local_playlist_track
        WHERE path = OLD.path
        ORDER BY added, playlist_id, ordinal
        LIMIT 1
    )
    WHERE 1
    ON CONFLICT(path) DO UPDATE
    SET title = excluded.title, artist = excluded.artist, album = excluded.album;
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = OLD.path;
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = OLD.path;
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = NEW.path);
    DELETE FROM local_track_search_doc
    WHERE path = NEW.path
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = NEW.path);
    INSERT INTO local_track_search_doc (path, title, artist, album)
    SELECT path, title, artist, album FROM (
        SELECT path,
               mediadeka_search_normalize(title) AS title,
               mediadeka_search_normalize(artist) AS artist,
               mediadeka_search_normalize(COALESCE(album, '')) AS album
        FROM local_playlist_track
        WHERE path = NEW.path
        ORDER BY added, playlist_id, ordinal
        LIMIT 1
    )
    WHERE 1
    ON CONFLICT(path) DO UPDATE
    SET title = excluded.title, artist = excluded.artist, album = excluded.album;
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = NEW.path;
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = NEW.path;
END;
CREATE TRIGGER local_track_search_after_delete AFTER DELETE ON local_playlist_track
BEGIN
    DELETE FROM local_track_search
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path);
    DELETE FROM local_track_search_fuzzy
    WHERE rowid = (SELECT rowid FROM local_track_search_doc WHERE path = OLD.path);
    DELETE FROM local_track_search_doc
    WHERE path = OLD.path
      AND NOT EXISTS (SELECT 1 FROM local_playlist_track WHERE path = OLD.path);
    INSERT INTO local_track_search_doc (path, title, artist, album)
    SELECT path, title, artist, album FROM (
        SELECT path,
               mediadeka_search_normalize(title) AS title,
               mediadeka_search_normalize(artist) AS artist,
               mediadeka_search_normalize(COALESCE(album, '')) AS album
        FROM local_playlist_track
        WHERE path = OLD.path
        ORDER BY added, playlist_id, ordinal
        LIMIT 1
    )
    WHERE 1
    ON CONFLICT(path) DO UPDATE
    SET title = excluded.title, artist = excluded.artist, album = excluded.album;
    INSERT INTO local_track_search (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = OLD.path;
    INSERT INTO local_track_search_fuzzy (rowid, title, artist, album, path)
    SELECT rowid, title, artist, album, path
    FROM local_track_search_doc WHERE path = OLD.path;
END;";

const CANONICAL_TRACK: &str = "JOIN local_playlist_track AS track ON track.rowid = (
    SELECT occurrence.rowid
    FROM local_playlist_track AS occurrence
    WHERE occurrence.path = matched.path
    ORDER BY occurrence.added, occurrence.playlist_id, occurrence.ordinal
    LIMIT 1
)";
const MATCHED_TRACK_COLUMNS: &str = "track.path, track.title, track.artist, track.album, track.duration, track.added, track.playlist_id, track.embedded_cover_sha256";
const FUZZY_CANDIDATES: i64 = 400;

impl Store {
    #[cfg(test)]
    pub(crate) fn local_library_search_len(&self) -> Result<usize> {
        Ok(self.connect()?.query_row(
            "SELECT COUNT(DISTINCT path) FROM local_playlist_track",
            [],
            |row| row.get::<_, i64>(0),
        )? as usize)
    }

    pub(crate) fn local_library_fts_matches(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Option<Vec<(i64, PlaylistTrack)>>> {
        if limit == 0 {
            return Ok(Some(Vec::new()));
        }
        let connection = self.connect()?;
        if !has_table(&connection, "local_track_search")? {
            return Ok(None);
        }
        let expression = query.fts_expression();
        if expression.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let sql = format!(
            "WITH matched AS MATERIALIZED (
                 SELECT path, rank AS relevance
                 FROM local_track_search
                 WHERE local_track_search MATCH ?1
                   AND rank MATCH 'bm25(8.0, 4.0, 1.0, 0.0)'
                 ORDER BY rank
                 LIMIT ?2
             )
             SELECT {MATCHED_TRACK_COLUMNS}
             FROM matched {CANONICAL_TRACK}
             ORDER BY matched.relevance, track.added, track.playlist_id, track.ordinal"
        );
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params![expression, limit as i64])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            tracks.push((
                row.get(6)?,
                super::playlists::file_track_with_path(row, path)?,
            ));
        }
        Ok(Some(tracks))
    }

    #[cfg(test)]
    pub(crate) fn local_library_fuzzy_matches(
        &self,
        query: &SearchQuery,
        limit: usize,
        exclude: &HashSet<String>,
    ) -> Result<Vec<(i64, PlaylistTrack)>> {
        self.local_library_fuzzy_matches_cancellable(query, limit, exclude, &AtomicBool::new(false))
    }

    pub(crate) fn local_library_fuzzy_matches_cancellable(
        &self,
        query: &SearchQuery,
        limit: usize,
        exclude: &HashSet<String>,
        cancelled: &AtomicBool,
    ) -> Result<Vec<(i64, PlaylistTrack)>> {
        if limit == 0 || cancelled.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let expression = fuzzy_expression(query);
        if expression.is_empty() {
            return Ok(Vec::new());
        }
        let connection = self.connect()?;
        if !has_table(&connection, "local_track_search_fuzzy")? {
            return Ok(Vec::new());
        }
        let sql = format!(
            "WITH matched AS MATERIALIZED (
                 SELECT path
                 FROM local_track_search_fuzzy
                 WHERE local_track_search_fuzzy MATCH ?1
                   AND rank MATCH 'bm25(8.0, 4.0, 1.0, 0.0)'
                   AND rowid NOT IN (
                        SELECT document.rowid
                        FROM json_each(?3) AS skipped
                        JOIN local_track_search_doc AS document ON document.path = skipped.value
                   )
                 ORDER BY rank
                 LIMIT ?2
             )
             SELECT {MATCHED_TRACK_COLUMNS}, track.ordinal
             FROM matched {CANONICAL_TRACK}"
        );
        let mut statement = connection.prepare(&sql)?;
        let mut seen = exclude.clone();
        let mut scored = Vec::new();
        let broad = fuzzy_expression_with_grams(query, true);
        let phases = if broad != expression {
            [
                (expression, FUZZY_CANDIDATES / 2),
                (broad, FUZZY_CANDIDATES),
            ]
        } else {
            [(expression, FUZZY_CANDIDATES), (broad, 0)]
        };
        let mut remaining = FUZZY_CANDIDATES;
        for (expression, phase_cap) in phases {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(Vec::new());
            }
            let budget = remaining.min(phase_cap);
            if budget == 0 {
                break;
            }
            let skipped = serde_json::to_string(&seen)?;
            let mut rows = statement.query(rusqlite::params![expression, budget, skipped])?;
            while let Some(row) = rows.next()? {
                if cancelled.load(Ordering::Relaxed) {
                    return Ok(Vec::new());
                }
                remaining -= 1;
                let path: String = row.get(0)?;
                let track = super::playlists::file_track_with_path(row, path.clone())?;
                seen.insert(path);
                let text = format!(
                    "{} {} {}",
                    track.title,
                    track.artist,
                    track.album.as_deref().unwrap_or_default()
                );
                if let Some(score) = query.fuzzy_score(&text) {
                    let id = row.get::<_, i64>(6)?;
                    let ordinal = row.get::<_, i64>("ordinal")?;
                    scored.push((score, ordinal, id, track));
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        scored.sort_unstable_by(|a, b| {
            (a.0, &a.3.added, a.2, a.1, &a.3.id).cmp(&(b.0, &b.3.added, b.2, b.1, &b.3.id))
        });
        Ok(scored
            .into_iter()
            .take(limit)
            .map(|(_, _, id, track)| (id, track))
            .collect())
    }
}

fn has_table(connection: &Connection, name: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )?)
}

fn fuzzy_expression(query: &SearchQuery) -> String {
    fuzzy_expression_with_grams(query, false)
}

fn fuzzy_expression_with_grams(query: &SearchQuery, grams: bool) -> String {
    const MUTATION_LIMIT: usize = 16;
    const GRAM_LIMIT: usize = 16;

    if !query.terms().any(|term| term.fuzzy_limit() != 0) {
        return String::new();
    }
    let mut terms = Vec::new();
    for term in query.terms() {
        let mut options = Vec::new();
        for variant in term.variants() {
            let chars: Vec<_> = variant.chars().collect();
            if chars.len() < 3 {
                continue;
            }
            options.push(variant.to_owned());
            if term.fuzzy_limit() == 0 {
                continue;
            }
            if grams {
                let windows = chars.len() - 2;
                let stride = windows.div_ceil(GRAM_LIMIT);
                options.extend(
                    chars
                        .windows(3)
                        .step_by(stride)
                        .map(|gram| gram.iter().collect()),
                );
                continue;
            }
            let stride = chars.len().div_ceil(MUTATION_LIMIT);
            for index in (0..chars.len()).step_by(stride) {
                options.push(
                    chars
                        .iter()
                        .enumerate()
                        .filter(|(pos, _)| *pos != index)
                        .map(|(_, ch)| ch)
                        .collect(),
                );
                if index + 1 < chars.len() {
                    let mut swapped = chars.clone();
                    swapped.swap(index, index + 1);
                    options.push(swapped.iter().collect());
                }
            }
        }
        options.retain(|option| option.chars().count() >= 3);
        options.sort_unstable();
        options.dedup();
        if !options.is_empty() {
            let variants = options
                .into_iter()
                .map(|option| format!("\"{option}\""))
                .collect::<Vec<_>>()
                .join(" OR ");
            terms.push(format!("({variants})"));
        }
    }
    terms.join(" AND ")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use rusqlite::params;

    use super::*;
    use crate::storage::Store;

    fn fixture(store: &Store) {
        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO local_playlist (id, name) VALUES (1, 'One')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO local_playlist_track
                 (playlist_id, ordinal, path, title, artist, album, added)
                 VALUES (1, 0, 'C:/audio/elka.flac', 'Ёлка', 'Северный ветер', 'Зима', '2026-12-01')",
                [],
            )
            .unwrap();
    }

    fn titles(tracks: Option<Vec<(i64, PlaylistTrack)>>) -> Vec<String> {
        tracks
            .unwrap()
            .into_iter()
            .map(|(_, track)| track.title)
            .collect()
    }

    #[test]
    fn exact_search_preserves_token_prefixes_without_fts() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        fixture(&store);
        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO local_playlist_track
             (playlist_id, ordinal, path, title, artist, album, added)
             VALUES (1, 1, 'other.flac', 'Стрелка', 'Северный ветер', 'Зима', '2026-12-01')",
                [],
            )
            .unwrap();

        let check = || {
            for input in ["елк сев", "elk sev"] {
                let query = SearchQuery::parse(input).unwrap();
                assert_eq!(
                    titles(Some(store.local_library_matches(&query, 10).unwrap())),
                    vec!["Ёлка".to_owned()],
                    "{input}"
                );
            }
        };
        check();
        connection
            .execute_batch("DROP TABLE local_track_search")
            .unwrap();
        check();
    }

    #[test]
    fn short_terms_do_not_build_a_trigram_expression() {
        assert!(fuzzy_expression(&SearchQuery::parse("abc").unwrap()).is_empty());
    }

    #[test]
    fn prepared_fts_migration_indexes_names_and_keeps_triggers_current() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        fixture(&store);

        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Ёлка".to_owned()]
        );
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("elka").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Ёлка".to_owned()]
        );
        assert_eq!(
            titles(Some(
                store
                    .local_library_fuzzy_matches(
                        &SearchQuery::parse("елкаа").unwrap(),
                        10,
                        &HashSet::new()
                    )
                    .unwrap()
            )),
            vec!["Ёлка".to_owned()]
        );

        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE local_playlist_track SET title = 'Сосна' WHERE path = ?1",
                params!["C:/audio/elka.flac"],
            )
            .unwrap();
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("сосна").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Сосна".to_owned()]
        );

        store
            .connect()
            .unwrap()
            .execute(
                "DELETE FROM local_playlist_track WHERE path = ?1",
                params!["C:/audio/elka.flac"],
            )
            .unwrap();
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("сосна").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );
    }

    #[test]
    fn fuzzy_expansion_spends_budget_on_unseen_paths() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        playlist(&store, 1, "One");
        store
            .connect()
            .unwrap()
            .execute(
                "WITH RECURSIVE ids(id) AS (
                     SELECT 1 UNION ALL SELECT id + 1 FROM ids WHERE id < 202
                 )
                 INSERT INTO local_playlist_track
                     (playlist_id, ordinal, path, title, artist, album, added)
                 SELECT 1, id, 'C:/fixture/' || id || '.flac',
                        CASE WHEN id = 201 THEN 'Foobar' WHEN id = 202 THEN 'Foxbar'
                             ELSE 'Foobadelta' END,
                        'Artist', 'Album', '2026-12-01'
                 FROM ids",
                [],
            )
            .unwrap();

        let query = SearchQuery::parse("foobar").unwrap();
        let exact = store.local_library_matches(&query, 30).unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].1.title, "Foobar");
        let exclude = exact.into_iter().map(|(_, track)| track.id).collect();
        assert_eq!(
            titles(Some(
                store
                    .local_library_fuzzy_matches(&query, 29, &exclude)
                    .unwrap()
            )),
            vec!["Foxbar".to_owned()]
        );
    }

    #[test]
    fn duplicate_path_keeps_the_metadata_of_the_search_result_row() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        playlist(&store, 1, "One");
        playlist(&store, 2, "Two");
        track(&store, 1, 0, "C:/audio/repeated.flac", "Ёлка", "2026-12-02");
        track(
            &store,
            2,
            0,
            "C:/audio/repeated.flac",
            "Яблоко",
            "2026-12-01",
        );

        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Яблоко".to_owned()]
        );
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );
        assert_eq!(
            titles(Some(
                store
                    .local_library_fuzzy_matches(
                        &SearchQuery::parse("яблоко").unwrap(),
                        10,
                        &HashSet::new()
                    )
                    .unwrap()
            )),
            vec!["Яблоко".to_owned()]
        );
        let connection = store.connect().unwrap();
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM local_track_search_doc", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM local_track_search", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM local_track_search_fuzzy", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            1
        );
    }

    #[test]
    fn duplicate_path_metadata_follows_a_new_representative_and_ignores_removals() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        playlist(&store, 1, "One");
        playlist(&store, 2, "Two");
        let path = "C:/audio/repeated.flac";
        track(&store, 1, 0, path, "Ёлка", "2026-12-02");
        track(&store, 2, 0, path, "Яблоко", "2026-12-01");
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Яблоко".to_owned()]
        );

        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE local_playlist_track SET added = '2026-11-30' WHERE playlist_id = 1",
                [],
            )
            .unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Ёлка".to_owned()]
        );
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );

        store
            .connect()
            .unwrap()
            .execute("DELETE FROM local_playlist_track WHERE playlist_id = 2", [])
            .unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Ёлка".to_owned()]
        );
        let connection = store.connect().unwrap();
        for table in [
            "local_track_search_doc",
            "local_track_search",
            "local_track_search_fuzzy",
        ] {
            assert_eq!(
                connection
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                        row.get::<_, i64>(0)
                    })
                    .unwrap(),
                1,
                "{table}"
            );
        }
    }

    #[test]
    fn duplicate_paths_before_the_fts_migration_are_repaired() {
        let directory = tempfile::tempdir().unwrap();
        {
            let store = Store::versioned_fixture(directory.path(), 65).unwrap();
            playlist(&store, 1, "One");
            playlist(&store, 2, "Two");
            let path = "C:/audio/repeated.flac";
            track(&store, 1, 0, path, "Ёлка", "2026-12-02");
            track(&store, 2, 0, path, "Яблоко", "2026-12-01");
        }

        let store = Store::open(directory.path()).unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Яблоко".to_owned()]
        );
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );
    }

    #[test]
    fn duplicate_path_metadata_follows_add_remove_update_and_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = "C:/audio/repeated.flac";
        {
            let store = Store::open(directory.path()).unwrap();
            playlist(&store, 1, "One");
            playlist(&store, 2, "Two");
            track(&store, 1, 0, path, "Ёлка", "2026-12-02");
            track(&store, 2, 0, path, "Яблоко", "2026-12-01");

            store
                .connect()
                .unwrap()
                .execute(
                    "DELETE FROM local_playlist_track WHERE playlist_id = 2 AND ordinal = 0",
                    [],
                )
                .unwrap();
            assert_eq!(
                titles(
                    store
                        .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                        .unwrap()
                ),
                vec!["Ёлка".to_owned()]
            );
            assert!(
                titles(
                    store
                        .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                        .unwrap()
                )
                .is_empty()
            );

            store
                .connect()
                .unwrap()
                .execute(
                    "UPDATE local_playlist_track SET title = 'Сосна' WHERE playlist_id = 1",
                    [],
                )
                .unwrap();
            assert_eq!(
                titles(
                    store
                        .local_library_fts_matches(&SearchQuery::parse("сосна").unwrap(), 10)
                        .unwrap()
                ),
                vec!["Сосна".to_owned()]
            );
        }

        let store = Store::open(directory.path()).unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("сосна").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Сосна".to_owned()]
        );

        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE local_playlist_track SET path = 'C:/audio/moved.flac' WHERE playlist_id = 1",
                [],
            )
            .unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("сосна").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Сосна".to_owned()]
        );
        let connection = store.connect().unwrap();
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM local_track_search_doc", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT path FROM local_track_search_doc", [], |row| row
                    .get::<_, String>(
                    0
                ))
                .unwrap(),
            "C:/audio/moved.flac"
        );
    }

    #[test]
    fn metadata_migration_repairs_duplicate_paths_from_version_67() {
        let directory = tempfile::tempdir().unwrap();
        {
            let store = Store::versioned_fixture(directory.path(), 67).unwrap();
            playlist(&store, 1, "One");
            playlist(&store, 2, "Two");
            track(&store, 1, 0, "C:/audio/repeated.flac", "Ёлка", "2026-12-02");
            track(
                &store,
                2,
                0,
                "C:/audio/repeated.flac",
                "Яблоко",
                "2026-12-01",
            );
            let connection = store.connect().unwrap();
            assert_eq!(
                connection
                    .query_row("SELECT title FROM local_track_search_doc", [], |row| {
                        row.get::<_, String>(0)
                    })
                    .unwrap(),
                crate::model::normalized_search("Ёлка")
            );
        }

        let store = Store::open(directory.path()).unwrap();
        assert_eq!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("яблоко").unwrap(), 10)
                    .unwrap()
            ),
            vec!["Яблоко".to_owned()]
        );
        assert!(
            titles(
                store
                    .local_library_fts_matches(&SearchQuery::parse("елка").unwrap(), 10)
                    .unwrap()
            )
            .is_empty()
        );
    }

    fn playlist(store: &Store, id: i64, name: &str) {
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO local_playlist (id, name) VALUES (?1, ?2)",
                params![id, name],
            )
            .unwrap();
    }

    fn track(store: &Store, playlist_id: i64, ordinal: i64, path: &str, title: &str, added: &str) {
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO local_playlist_track
                 (playlist_id, ordinal, path, title, artist, album, added)
                 VALUES (?1, ?2, ?3, ?4, 'Artist', 'Album', ?5)",
                params![playlist_id, ordinal, path, title, added],
            )
            .unwrap();
    }
}
