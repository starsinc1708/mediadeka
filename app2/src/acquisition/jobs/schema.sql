CREATE TABLE grants(
    torrent BLOB PRIMARY KEY CHECK(length(torrent)=20),
    approval BLOB NOT NULL CHECK(length(approval)=32),
    packet BLOB NOT NULL CHECK(length(packet) BETWEEN 1 AND 8388608)
) STRICT, WITHOUT ROWID;
CREATE TABLE assets(
    digest BLOB PRIMARY KEY CHECK(length(digest)=32),
    extension TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 536870912),
    quality BLOB NOT NULL CHECK(length(quality) BETWEEN 1 AND 4096)
) STRICT, WITHOUT ROWID;
CREATE TABLE jobs(
    id INTEGER PRIMARY KEY,
    torrent BLOB NOT NULL REFERENCES grants(torrent),
    file_index INTEGER NOT NULL CHECK(file_index BETWEEN 0 AND 4294967295),
    expected INTEGER NOT NULL CHECK(expected BETWEEN 1 AND 536870912),
    received INTEGER NOT NULL DEFAULT 0 CHECK(received BETWEEN 0 AND expected),
    state TEXT NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','downloading','paused','verifying','published','imported','failed','cancelled')),
    generation INTEGER NOT NULL DEFAULT 0,
    discard_part INTEGER NOT NULL DEFAULT 0 CHECK(discard_part IN (0,1)),
    digest BLOB CHECK(digest IS NULL OR length(digest)=32),
    extension TEXT,
    label TEXT CHECK(label IS NULL OR length(CAST(label AS BLOB)) BETWEEN 1 AND 512),
    version TEXT CHECK(version IS NULL OR version IN ('clean','explicit','unknown')),
    pending_quality BLOB CHECK(pending_quality IS NULL OR length(pending_quality) BETWEEN 1 AND 4096),
    CHECK(pending_quality IS NULL OR (state='verifying' AND digest IS NOT NULL)),
    CHECK((digest IS NULL)=(extension IS NULL)),
    CHECK(state NOT IN ('published','imported') OR digest IS NOT NULL),
    UNIQUE(torrent,file_index)
) STRICT;
PRAGMA user_version=1;
