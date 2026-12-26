use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{Result, Store, StoreError, native_inventory, native_metadata::NativeTrackMetadata};
use crate::model::{TrackId, valid_mbid};

#[cfg(test)]
mod tests;

pub(super) const MIGRATION: &str = include_str!("file_binding/identity.sql");
pub(super) const REFERENCE_MIGRATION: &str = include_str!("file_binding/references.sql");

pub(super) fn backfill(db: &mut Connection) -> Result<()> {
    while db.query_row("SELECT EXISTS(SELECT 1 FROM library_backfill)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((cursor, last)) = tx
            .query_row("SELECT cursor,last_id FROM library_backfill", [], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .optional()?
        else {
            break;
        };
        let end: i64 = tx.query_row(
            "SELECT coalesce(max(file_id),?2) FROM (
                SELECT file_id FROM native_file WHERE file_id>?1 AND file_id<=?2 ORDER BY file_id LIMIT 512
            )",
            [cursor, last],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO library_recording(origin_file)
             SELECT file_id FROM native_file WHERE file_id>?1 AND file_id<=?2
             ON CONFLICT(origin_file) DO NOTHING",
            [cursor, end],
        )?;
        tx.execute(
            "INSERT INTO library_file_binding(file_id,track_id,stamp)
             SELECT file_id,track_id,stamp FROM native_file JOIN library_recording ON origin_file=file_id
             WHERE file_id>?1 AND file_id<=?2
             ON CONFLICT(file_id) DO NOTHING",
            [cursor, end],
        )?;
        if end == last {
            tx.execute("DELETE FROM library_backfill", [])?;
        } else {
            tx.execute("UPDATE library_backfill SET cursor=?1", [end])?;
        }
        tx.commit()?;
    }
    Ok(())
}

pub(crate) fn bind_verified(
    db: &Connection,
    file_id: i64,
    stamp: &str,
    metadata: Option<&NativeTrackMetadata>,
) -> Result<TrackId> {
    if db.is_autocommit() || stamp.is_empty() {
        return Err(StoreError::InvalidData);
    }
    let fingerprint: String = db.query_row(
        "SELECT fingerprint FROM native_file f WHERE file_id=?1 AND stamp=?2
         AND current=1 AND available=1 AND EXISTS (
             SELECT 1 FROM native_file_member m JOIN native_inventory_root r ON r.playlist_id=m.root_id
             WHERE m.file_id=f.file_id AND r.online=1
         )",
        params![file_id,stamp],
        |r| r.get(0),
    ).optional()?.ok_or(StoreError::InvalidData)?;
    let empty = NativeTrackMetadata::default();
    let tags = metadata.unwrap_or(&empty);
    if tags.identity_conflict || fingerprint.is_empty() {
        return Err(StoreError::InvalidData);
    }
    let mbid = |id: &Option<String>| {
        id.as_deref()
            .filter(|v| valid_mbid(v))
            .map(str::to_ascii_lowercase)
    };
    let recording = mbid(&tags.recording_mbid);
    let release = mbid(&tags.release_mbid);
    let version =
        crate::music::identity::version_markers(tags.album.as_deref().unwrap_or_default());
    let key = serde_json::to_string(&(
        recording.as_deref(),
        recording.is_none().then_some(fingerprint),
        tags.title.as_deref().map(str::to_lowercase),
        tags.artist.as_deref().map(str::to_lowercase),
        tags.parental_advisory.as_deref(),
        tags.isrc.as_deref(),
        version,
    ))?;
    db.execute(
        "UPDATE library_recording SET match_key=?1 WHERE origin_file=?2 AND match_key IS NULL
         AND NOT EXISTS(SELECT 1 FROM library_recording WHERE match_key=?1)",
        params![key, file_id],
    )?;
    let track_id = db
        .query_row(
            "SELECT track_id FROM library_recording WHERE match_key=?1",
            [&key],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    let track_id = match track_id {
        Some(id) => id,
        None => db.query_row(
            "INSERT INTO library_recording(match_key) VALUES(?1) RETURNING track_id",
            [&key],
            |r| r.get(0),
        )?,
    };
    if db.execute(
        "UPDATE library_file_binding SET track_id=?1,verified=1 WHERE file_id=?2 AND stamp=?3",
        params![track_id, file_id, stamp],
    )? != 1
    {
        return Err(StoreError::InvalidData);
    }
    db.execute(
        "INSERT INTO library_source_claim(file_id,stamp,source,observed_at,recording_mbid,
            release_group_mbid,release_mbid,release_track_mbid,disc,position,isrc)
         VALUES(?1,?2,?3,unixepoch(),?4,?5,?6,?7,?8,?9,?10)
         ON CONFLICT(file_id) DO UPDATE SET stamp=excluded.stamp,source=excluded.source,
            observed_at=excluded.observed_at,recording_mbid=excluded.recording_mbid,
            release_group_mbid=excluded.release_group_mbid,release_mbid=excluded.release_mbid,
            release_track_mbid=excluded.release_track_mbid,disc=excluded.disc,position=excluded.position,
            isrc=excluded.isrc",
        params![file_id,stamp,if metadata.is_some() {"file_tags"} else {"audio_digest"},
            recording,mbid(&tags.release_group_mbid),release,mbid(&tags.release_track_mbid),
            tags.disc_number.filter(|v| *v>0),tags.track_number.filter(|v| *v>0),tags.isrc],
    )?;
    Ok(TrackId(track_id))
}

impl Store {
    pub(crate) fn verified_file(&self, file_id: i64, track_id: TrackId) -> Result<Option<PathBuf>> {
        let binding = self
            .connect()?
            .query_row(
                "SELECT path,stamp FROM library_verified_file WHERE file_id=?1 AND track_id=?2",
                [file_id, track_id.0],
                |r| {
                    Ok((
                        PathBuf::from(r.get::<_, String>(0)?),
                        r.get::<_, String>(1)?,
                    ))
                },
            )
            .optional()?;
        let Some((path, expected)) = binding else {
            return Ok(None);
        };
        Ok(native_inventory::path_matches_stamp(&path, &expected).then_some(path))
    }
}
