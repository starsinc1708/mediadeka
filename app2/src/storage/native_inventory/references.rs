use rusqlite::{Connection, params};

use super::Result;

pub(super) fn rebind(db: &Connection, old: &str, new: &str, playable: bool) -> Result<()> {
    let media = playable.then_some(new);
    let args = params![old, new, media];
    db.execute("UPDATE listening_history SET track=json_set(track,'$.id',?2,'$.media',CASE WHEN ?3 IS NULL THEN NULL ELSE json_object('File',?3) END)
        WHERE playlist_kind='local' AND json_extract(track,'$.id')=?1
        AND (json_extract(track,'$.media.File')=?1 OR json_type(track,'$.media')='null')", args)?;
    db.execute("UPDATE liked_local_record SET identity=json_set(identity,'$.id',?2),
        payload=json_set(payload,'$.id',?2,'$.media',CASE WHEN ?3 IS NULL THEN NULL ELSE json_object('File',?3) END)
        WHERE json_extract(identity,'$.provider') IS NULL AND json_extract(identity,'$.profile') IS NULL
        AND json_extract(identity,'$.id')=?1", args)?;
    db.execute(
        "UPDATE favorite_track SET track_id=?2 WHERE kind='local' AND track_id=?1",
        params![old, new],
    )?;
    db.execute("UPDATE confirmed_track_link SET source=json_set(source,'$.id',?2) WHERE json_extract(source,'$.provider') IS NULL
        AND json_extract(source,'$.profile') IS NULL AND json_extract(source,'$.id')=?1", params![old,new])?;
    db.execute("UPDATE recommendation_reaction SET identity=json_set(identity,'$.id',?2) WHERE json_extract(identity,'$.provider') IS NULL
        AND json_extract(identity,'$.profile') IS NULL AND json_extract(identity,'$.id')=?1", params![old,new])?;
    db.execute("UPDATE local_playlist SET revision=revision+1 WHERE id IN (SELECT playlist_id FROM local_playlist_track WHERE path=?1)
        AND id NOT IN (SELECT playlist_id FROM local_playlist_folder)",[old])?;
    db.execute("UPDATE local_playlist_track SET path=?2 WHERE path=?1 AND playlist_id NOT IN (SELECT playlist_id FROM local_playlist_folder)",params![old,new])?;
    let paths = db.prepare_cached("SELECT '$.entries['||j.key||'].entry.track' FROM queue_resume q,json_each(q.plan,'$.entries') j
        WHERE json_type(j.value,'$.entry.playlist.Local')='integer' AND json_extract(j.value,'$.entry.track.id')=?1
        AND (json_extract(j.value,'$.entry.track.media.File')=?1 OR json_type(j.value,'$.entry.track.media')='null')")?
        .query_map([old],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for target in paths {
        db.execute(
            "UPDATE queue_resume SET plan=json_set(plan,?1||'.id',?2,?1||'.media',
            CASE WHEN ?3 IS NULL THEN NULL ELSE json_object('File',?3) END) WHERE singleton=1",
            params![target, new, media],
        )?;
    }
    Ok(())
}

pub(super) fn occupied(db: &Connection, path: &str) -> Result<bool> {
    Ok(db.query_row("SELECT
        EXISTS(SELECT 1 FROM favorite_track WHERE kind='local' AND track_id=?1)
        OR EXISTS(SELECT 1 FROM local_playlist_track t WHERE t.path=?1
           AND NOT EXISTS(SELECT 1 FROM local_playlist_folder p WHERE p.playlist_id=t.playlist_id))
        OR EXISTS(SELECT 1 FROM liked_local_record WHERE json_extract(identity,'$.provider') IS NULL AND json_extract(identity,'$.id')=?1)
        OR EXISTS(SELECT 1 FROM recommendation_reaction WHERE json_extract(identity,'$.provider') IS NULL AND json_extract(identity,'$.id')=?1)
        OR EXISTS(SELECT 1 FROM confirmed_track_link WHERE json_extract(source,'$.provider') IS NULL AND json_extract(source,'$.id')=?1)
        OR EXISTS(SELECT 1 FROM listening_history WHERE playlist_kind='local' AND json_extract(track,'$.id')=?1)",
        [path],|r|r.get(0))?)
}
