use std::collections::HashSet;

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

const RANKED: &str = "WITH ranked AS (
        SELECT path, title, artist, album, duration, added, playlist_id, ordinal,
               ROW_NUMBER() OVER (
                   PARTITION BY path ORDER BY added, playlist_id, ordinal
               ) AS occurrence
        FROM local_playlist_track
    )";

impl Store {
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
            "{RANKED}
             , matched AS (
                 SELECT path, bm25(local_track_search, 8.0, 4.0, 1.0, 0.0) AS score
                 FROM local_track_search
                 WHERE local_track_search MATCH ?1
                 ORDER BY score, path
                 LIMIT ?2
             )
             SELECT ranked.path, ranked.title, ranked.artist, ranked.album, ranked.duration,
                    ranked.added, ranked.playlist_id
             FROM matched JOIN ranked ON ranked.path = matched.path AND ranked.occurrence = 1
             ORDER BY matched.score, ranked.added, ranked.playlist_id, ranked.ordinal
             LIMIT ?2"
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

    pub(crate) fn local_library_fuzzy_matches(
        &self,
        query: &SearchQuery,
        limit: usize,
        exclude: &HashSet<String>,
    ) -> Result<Vec<(i64, PlaylistTrack)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let connection = self.connect()?;
        if !has_table(&connection, "local_track_search_fuzzy")? {
            return Ok(Vec::new());
        }
        let expression = fuzzy_expression(query);
        if expression.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "{RANKED}
             , matched AS (
                 SELECT DISTINCT path
                 FROM local_track_search_fuzzy
                 WHERE local_track_search_fuzzy MATCH ?1
                 LIMIT 400
             )
             SELECT ranked.path, ranked.title, ranked.artist, ranked.album, ranked.duration,
                    ranked.added, ranked.playlist_id
             FROM matched JOIN ranked ON ranked.path = matched.path AND ranked.occurrence = 1"
        );
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query([expression])?;
        let mut scored = Vec::new();
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            if exclude.contains(&path) {
                continue;
            }
            let title: String = row.get(1)?;
            let artist: String = row.get(2)?;
            let album: Option<String> = row.get(3)?;
            let text = format!("{title} {artist} {}", album.as_deref().unwrap_or_default());
            if let Some(score) = query.fuzzy_score(&text) {
                scored.push((
                    score,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    path,
                    row.get::<_, Option<u32>>(4)?,
                ));
            }
        }
        scored.sort_by(|left, right| {
            (left.0, &left.1, left.2, &left.3).cmp(&(right.0, &right.1, right.2, &right.3))
        });
        let mut tracks = Vec::new();
        for (_, _, _, path, _) in scored.into_iter().take(limit) {
            if let Some((id, track)) = self.local_library_track(&path)? {
                tracks.push((id, track));
            }
        }
        Ok(tracks)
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
    let mut terms = Vec::new();
    for term in query.terms() {
        let mut variants = Vec::new();
        for variant in term.variants() {
            if variant.chars().count() < 4 {
                return String::new();
            }
            let mut deletions = vec![variant.to_owned()];
            for (index, _) in variant.char_indices() {
                let mut shorter = String::with_capacity(variant.len());
                shorter.push_str(&variant[..index]);
                shorter.push_str(&variant[index..].chars().skip(1).collect::<String>());
                if !shorter.is_empty() {
                    deletions.push(shorter);
                }
            }
            deletions.truncate(24);
            variants.extend(deletions);
        }
        variants.sort();
        variants.dedup();
        let variants = variants
            .into_iter()
            .map(|variant| format!("\"{variant}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        terms.push(format!("({variants})"));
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
