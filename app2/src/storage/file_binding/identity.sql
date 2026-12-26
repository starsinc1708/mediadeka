CREATE TABLE library_recording(
    track_id INTEGER PRIMARY KEY AUTOINCREMENT,
    origin_file INTEGER UNIQUE,
    match_key TEXT UNIQUE,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE TABLE library_file_binding(
    file_id INTEGER PRIMARY KEY REFERENCES native_file(file_id) ON DELETE CASCADE,
    track_id INTEGER NOT NULL REFERENCES library_recording(track_id),
    stamp TEXT NOT NULL,
    verified INTEGER NOT NULL DEFAULT 0 CHECK(verified IN (0,1))
) STRICT;
CREATE INDEX library_recording_files ON library_file_binding(track_id);
CREATE TABLE library_source_claim(
    file_id INTEGER PRIMARY KEY REFERENCES library_file_binding(file_id) ON DELETE CASCADE,
    stamp TEXT NOT NULL,
    source TEXT NOT NULL,
    observed_at INTEGER NOT NULL,
    recording_mbid TEXT,
    release_group_mbid TEXT,
    release_mbid TEXT,
    release_track_mbid TEXT,
    disc INTEGER CHECK(disc>0),
    position INTEGER CHECK(position>0),
    isrc TEXT
) STRICT;
CREATE TABLE library_field_override(
    track_id INTEGER NOT NULL REFERENCES library_recording(track_id),
    field TEXT NOT NULL CHECK(length(field)>0),
    value TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision>0),
    PRIMARY KEY(track_id,field)
) STRICT;
CREATE VIEW library_release_slot AS
    SELECT c.release_mbid,c.disc,c.position,c.release_track_mbid,b.track_id,b.file_id
    FROM library_source_claim c JOIN library_file_binding b USING(file_id,stamp)
    WHERE c.release_mbid IS NOT NULL AND c.disc IS NOT NULL
      AND c.position IS NOT NULL AND b.verified=1;
CREATE VIEW library_verified_file AS
    SELECT b.file_id,b.track_id,f.path,f.stamp
    FROM library_file_binding b JOIN native_file f USING(file_id,stamp)
    WHERE b.verified=1 AND f.current=1 AND f.available=1 AND EXISTS (
        SELECT 1 FROM native_file_member m JOIN native_inventory_root r ON r.playlist_id=m.root_id
        JOIN local_playlist_track t ON t.playlist_id=m.root_id AND t.path=f.path COLLATE BINARY
        WHERE m.file_id=f.file_id AND r.online=1
    );
CREATE TRIGGER library_new_file AFTER INSERT ON native_file BEGIN
    INSERT INTO library_recording(origin_file) VALUES(new.file_id);
    INSERT INTO library_file_binding(file_id,track_id,stamp) VALUES(new.file_id,last_insert_rowid(),new.stamp);
END;
CREATE TRIGGER library_changed_file AFTER UPDATE OF stamp,fingerprint ON native_file
WHEN new.stamp<>old.stamp OR new.fingerprint<>old.fingerprint BEGIN
    UPDATE library_file_binding SET stamp=new.stamp,verified=0 WHERE file_id=new.file_id;
END;
CREATE TABLE library_backfill(
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    cursor INTEGER NOT NULL,
    last_id INTEGER NOT NULL
) STRICT;
INSERT INTO library_backfill SELECT 1,0,max(file_id) FROM native_file HAVING max(file_id)>0;
