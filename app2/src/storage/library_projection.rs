use std::{borrow::Cow, collections::BTreeMap, ops::Range};

use rusqlite::{Connection, OptionalExtension, Row, params};

const SCHEMA: &str = "
    PRAGMA foreign_keys = ON;
    PRAGMA temp_store = MEMORY;
    CREATE TABLE library_row (
        row_id INTEGER PRIMARY KEY,
        added INTEGER,
        downloaded INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE library_member (
        row_id INTEGER NOT NULL REFERENCES library_row(row_id),
        ordinal INTEGER NOT NULL,
        provider TEXT NOT NULL,
        profile TEXT NOT NULL,
        entry_id TEXT NOT NULL,
        tokens TEXT NOT NULL,
        title_sort TEXT NOT NULL,
        artist_sort TEXT NOT NULL,
        album_sort TEXT NOT NULL,
        downloaded INTEGER NOT NULL,
        selectable INTEGER NOT NULL,
        PRIMARY KEY (row_id, ordinal)
    ) STRICT;
    CREATE UNIQUE INDEX library_member_key ON library_member(provider, profile, entry_id);
    CREATE TABLE query_word (value TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
    CREATE TABLE query_scope (
        provider TEXT NOT NULL,
        profile TEXT NOT NULL,
        PRIMARY KEY (provider, profile)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE eligible_row (row_id INTEGER PRIMARY KEY) STRICT;
    CREATE TABLE ranked_row (
        rank INTEGER PRIMARY KEY,
        row_id INTEGER NOT NULL UNIQUE,
        representative INTEGER NOT NULL
    ) STRICT;
";

const MATCH_QUERY: &str = "
    INSERT INTO eligible_row (row_id)
    SELECT row_id FROM library_row AS row
    WHERE (NOT ?1 OR row.downloaded)
      AND NOT EXISTS (
          SELECT 1 FROM query_word AS word
          WHERE NOT EXISTS (
              SELECT 1 FROM library_member AS member
              WHERE member.row_id = row.row_id AND instr(member.tokens, word.value) > 0
          )
      )
";

const RANK_QUERY: &str = "
    INSERT INTO ranked_row (rank, row_id, representative)
    SELECT row_number() OVER (
               ORDER BY CASE WHEN ?1 = 'recent' THEN row.added END DESC,
                        CASE WHEN ?1 = 'artist' THEN member.artist_sort END,
                        CASE WHEN ?1 = 'album' THEN member.album_sort END,
                        member.title_sort, row.row_id
           ) - 1,
           row.row_id, member.ordinal
    FROM eligible_row AS eligible
    JOIN library_row AS row USING (row_id)
    JOIN library_member AS member ON member.row_id = row.row_id AND member.ordinal = (
        SELECT candidate.ordinal FROM library_member AS candidate
        WHERE candidate.row_id = row.row_id
          AND candidate.selectable
          AND (NOT EXISTS (SELECT 1 FROM query_scope) OR EXISTS (
              SELECT 1 FROM query_scope AS scope
              WHERE scope.provider = candidate.provider AND scope.profile = candidate.profile
          ))
        ORDER BY candidate.downloaded DESC, candidate.ordinal
        LIMIT 1
    )
";

const COUNTS: &str = "
    SELECT provider, profile, count(*) FROM (
        SELECT DISTINCT member.row_id, member.provider, member.profile
        FROM eligible_row JOIN library_member AS member USING (row_id)
    ) GROUP BY provider, profile
";

const TOTALS: &str = "
    SELECT count(*), coalesce(sum(row.downloaded), 0), min(row.added)
    FROM ranked_row JOIN library_row AS row USING (row_id)
";

const PROVIDER_COUNT: &str = "
    SELECT count(DISTINCT member.provider)
    FROM ranked_row JOIN library_member AS member USING (row_id)
    WHERE member.provider <> ''
";

const PAGE: &str = "
    SELECT rank, row_id, representative FROM ranked_row
    WHERE rank >= ?1 AND rank < ?2 ORDER BY rank
";

const ANCHOR: &str = "
    SELECT ranked.rank
    FROM library_member AS member JOIN ranked_row AS ranked USING (row_id)
    WHERE member.provider = ?1 AND member.profile = ?2 AND member.entry_id = ?3
";

pub(crate) struct LibraryProjection(Connection);

pub(crate) struct ProjectionMember<'a> {
    pub provider: &'a str,
    pub profile: &'a str,
    pub entry_id: Cow<'a, str>,
    pub tokens: &'a str,
    pub title_sort: &'a str,
    pub artist_sort: &'a str,
    pub album_sort: &'a str,
    pub downloaded: bool,
    pub selectable: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ProjectionSummary {
    pub total: usize,
    pub unfiltered: usize,
    pub counts: BTreeMap<(String, String), usize>,
    pub visible_providers: usize,
    pub downloaded: usize,
    pub first_added: Option<i64>,
}

fn rank_value(row: &Row<'_>, column: usize) -> rusqlite::Result<usize> {
    let value = row.get::<_, i64>(column)?;
    usize::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, value))
}

fn sql_rank(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

impl LibraryProjection {
    pub(crate) fn new<'a, Members>(
        rows: impl IntoIterator<Item = (usize, Option<i64>, bool, Members)>,
    ) -> rusqlite::Result<Self>
    where
        Members: IntoIterator<Item = ProjectionMember<'a>>,
    {
        crate::runtime::assert_not_foreground("SQLite library projection");
        let mut connection = Connection::open_in_memory()?;
        connection.execute_batch(SCHEMA)?;
        let transaction = connection.transaction()?;
        {
            let mut row_insert =
                transaction.prepare("INSERT INTO library_row VALUES (?1, ?2, ?3)")?;
            let mut member_insert = transaction.prepare(
                "INSERT INTO library_member VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for (row_id, added, downloaded, members) in rows {
                row_insert.execute(params![sql_rank(row_id), added, downloaded])?;
                for (ordinal, member) in members.into_iter().enumerate() {
                    member_insert.execute(params![
                        sql_rank(row_id),
                        sql_rank(ordinal),
                        member.provider,
                        member.profile,
                        member.entry_id.as_ref(),
                        member.tokens,
                        member.title_sort,
                        member.artist_sort,
                        member.album_sort,
                        member.downloaded,
                        member.selectable,
                    ])?;
                }
            }
        }
        transaction.commit()?;
        Ok(Self(connection))
    }

    pub(crate) fn rank<'a>(
        &mut self,
        scopes: impl IntoIterator<Item = (&'a str, &'a str)>,
        words: impl IntoIterator<Item = &'a str>,
        downloaded: bool,
        sort: &str,
    ) -> rusqlite::Result<ProjectionSummary> {
        crate::runtime::assert_not_foreground("SQLite library rank");
        let transaction = self.0.transaction()?;
        transaction.execute_batch(
            "DELETE FROM query_word; DELETE FROM query_scope;
             DELETE FROM eligible_row; DELETE FROM ranked_row;",
        )?;
        {
            let mut insert_word =
                transaction.prepare("INSERT OR IGNORE INTO query_word VALUES (?1)")?;
            for word in words {
                insert_word.execute([word])?;
            }
            let mut insert_scope =
                transaction.prepare("INSERT OR IGNORE INTO query_scope VALUES (?1, ?2)")?;
            for (provider, profile) in scopes {
                insert_scope.execute([provider, profile])?;
            }
        }
        transaction.execute(MATCH_QUERY, [downloaded])?;
        transaction.execute(RANK_QUERY, [sort])?;
        transaction.commit()?;
        let counts = self
            .0
            .prepare(COUNTS)?
            .query_map([], |row| {
                Ok((
                    (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                    rank_value(row, 2)?,
                ))
            })?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        let (total, downloaded, first_added) = self.0.query_row(TOTALS, [], |row| {
            Ok((rank_value(row, 0)?, rank_value(row, 1)?, row.get(2)?))
        })?;
        Ok(ProjectionSummary {
            total,
            unfiltered: self
                .0
                .query_row("SELECT count(*) FROM eligible_row", [], |row| {
                    rank_value(row, 0)
                })?,
            counts,
            downloaded,
            first_added,
            visible_providers: self
                .0
                .query_row(PROVIDER_COUNT, [], |row| rank_value(row, 0))?,
        })
    }

    pub(crate) fn page(&self, range: Range<usize>) -> rusqlite::Result<Vec<(usize, usize, usize)>> {
        crate::runtime::assert_not_foreground("SQLite library page");
        self.0
            .prepare_cached(PAGE)?
            .query_map(params![sql_rank(range.start), sql_rank(range.end)], |row| {
                Ok((
                    rank_value(row, 0)?,
                    rank_value(row, 1)?,
                    rank_value(row, 2)?,
                ))
            })?
            .collect()
    }

    pub(crate) fn ordered_row_ids(&self) -> rusqlite::Result<Vec<usize>> {
        crate::runtime::assert_not_foreground("SQLite library rank snapshot");
        self.0
            .prepare_cached("SELECT row_id FROM ranked_row ORDER BY rank")?
            .query_map([], |row| rank_value(row, 0))?
            .collect()
    }

    pub(crate) fn member_row_id(
        &self,
        provider: &str,
        profile: &str,
        id: &str,
    ) -> rusqlite::Result<Option<usize>> {
        crate::runtime::assert_not_foreground("SQLite library member");
        self.0
            .prepare_cached(
                "SELECT row_id FROM library_member WHERE provider = ?1 AND profile = ?2 AND entry_id = ?3",
            )?
            .query_row(params![provider, profile, id], |row| rank_value(row, 0))
            .optional()
    }

    pub(crate) fn anchor_rank(
        &self,
        provider: &str,
        profile: &str,
        id: &str,
    ) -> rusqlite::Result<Option<usize>> {
        crate::runtime::assert_not_foreground("SQLite library anchor");
        self.0
            .prepare_cached(ANCHOR)?
            .query_row(params![provider, profile, id], |row| rank_value(row, 0))
            .optional()
    }

    #[cfg(test)]
    pub(crate) fn seek_plans(&self) -> rusqlite::Result<(Vec<String>, Vec<String>)> {
        let page = self
            .0
            .prepare(&format!("EXPLAIN QUERY PLAN {PAGE}"))?
            .query_map(params![9_000, 9_127], |row| row.get(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let anchor = self
            .0
            .prepare(&format!("EXPLAIN QUERY PLAN {ANCHOR}"))?
            .query_map(params!["", "", "9000"], |row| row.get(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((page, anchor))
    }
}
