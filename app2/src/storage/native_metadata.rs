#[cfg(test)]
use rusqlite::OptionalExtension;
use rusqlite::{Connection, types::Type};
use serde::{Deserialize, Serialize};

pub(crate) mod parser;

pub(crate) const MIGRATION: &str = "
ALTER TABLE local_tag_cache ADD COLUMN native_metadata TEXT CHECK(native_metadata IS NULL OR json_valid(native_metadata));
ALTER TABLE local_tag_cache ADD COLUMN native_stamp TEXT;
DROP TRIGGER IF EXISTS local_tag_cache_limit_insert;
DROP TRIGGER IF EXISTS local_tag_cache_limit_update;
DROP TRIGGER IF EXISTS local_tag_cache_budget_insert;
DROP TRIGGER IF EXISTS local_tag_cache_budget_update;
DROP TRIGGER IF EXISTS local_tag_cache_budget_delete;
DELETE FROM local_tag_cache_budget;";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct NativeTrackMetadata {
    pub(crate) title: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) artist: Option<String>,
    pub(crate) album_artist: Option<String>,
    pub(crate) artist_mbids: Vec<String>,
    pub(crate) album_artist_mbids: Vec<String>,
    pub(crate) release_group_mbid: Option<String>,
    pub(crate) release_mbid: Option<String>,
    pub(crate) recording_mbid: Option<String>,
    pub(crate) release_track_mbid: Option<String>,
    pub(crate) isrc: Option<String>,
    pub(crate) identity_conflict: bool,
    pub(crate) disc_number: Option<u32>,
    pub(crate) track_number: Option<u32>,
    pub(crate) recording_date: Option<String>,
    pub(crate) release_date: Option<String>,
    pub(crate) parental_advisory: Option<String>,
    pub(crate) codec: Option<String>,
    pub(crate) sample_rate_hz: Option<u32>,
    pub(crate) bit_depth: Option<u8>,
    pub(crate) bitrate_kbps: Option<u32>,
}

pub(super) fn decode(row: &rusqlite::Row<'_>, n: usize) -> rusqlite::Result<NativeTrackMetadata> {
    let source = row.get_ref(n)?.as_str()?;
    serde_json::from_str(source)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(n, Type::Text, Box::new(error)))
}

#[cfg(test)]
pub(crate) fn read(conn: &Connection, path: &str) -> rusqlite::Result<Option<NativeTrackMetadata>> {
    let Ok((stamp, _)) = super::native_inventory::stamp::path(std::path::Path::new(path)) else {
        return Ok(None);
    };
    conn.prepare_cached(
        "SELECT native_metadata FROM local_tag_cache WHERE path=?1 AND native_metadata IS NOT NULL
         AND native_stamp=printf('%d:%s:%s',bytes,modified,?2)",
    )?
    .query_row(rusqlite::params![path, stamp], |row| decode(row, 0))
    .optional()
}

pub(crate) fn read_all(conn: &Connection) -> rusqlite::Result<Vec<(String, NativeTrackMetadata)>> {
    conn.prepare_cached(
        "SELECT c.path,c.native_metadata FROM local_tag_cache c
         JOIN native_file f ON f.path=c.path COLLATE BINARY AND f.current=1
         WHERE c.native_metadata IS NOT NULL
         AND c.native_stamp=printf('%d:%s:%s',c.bytes,c.modified,f.stamp)
         ORDER BY c.path",
    )?
    .query_map([], |row| Ok((row.get(0)?, decode(row, 1)?)))?
    .collect()
}

#[cfg(test)]
mod tests;
