CREATE VIEW library_playlist_link AS
    SELECT t.playlist_id,t.ordinal,t.path,b.file_id,b.track_id,b.verified
    FROM local_playlist_track t
    LEFT JOIN native_file f ON f.current=1 AND f.path=t.path COLLATE BINARY
    LEFT JOIN library_file_binding b ON b.file_id=f.file_id AND b.stamp=f.stamp;
CREATE VIEW library_queue_link AS
    SELECT q.session,e.key AS ordinal,json_extract(e.value,'$.entry.track.media.File') AS path,
           b.file_id,b.track_id,b.verified
    FROM queue_resume q,json_each(CASE WHEN json_valid(q.plan) THEN q.plan END,'$.entries') e
    LEFT JOIN native_file f ON f.current=1 AND f.path=json_extract(e.value,'$.entry.track.media.File') COLLATE BINARY
    LEFT JOIN library_file_binding b ON b.file_id=f.file_id AND b.stamp=f.stamp
    WHERE e.type='object';
CREATE TABLE library_search_alias(
    alias TEXT NOT NULL,
    track_id INTEGER NOT NULL REFERENCES library_recording(track_id),
    source TEXT NOT NULL,
    PRIMARY KEY(alias,track_id,source)
) STRICT;
CREATE TABLE library_section_cache(
    scope TEXT NOT NULL,
    subject TEXT NOT NULL,
    section TEXT NOT NULL,
    revision TEXT NOT NULL,
    fetched_ms INTEGER NOT NULL,
    expires_ms INTEGER NOT NULL CHECK(expires_ms>=fetched_ms),
    payload TEXT NOT NULL CHECK(json_valid(payload)),
    PRIMARY KEY(scope,subject,section,revision)
) STRICT;
