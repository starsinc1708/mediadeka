CREATE TABLE listening_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    service TEXT NOT NULL CHECK (service IN ('lastfm','listenbrainz')),
    kind TEXT NOT NULL CHECK (kind IN ('scrobble','feedback')),
    dedupe_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending','blocked')),
    historical INTEGER NOT NULL DEFAULT 0 CHECK (historical IN (0,1)),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_at INTEGER NOT NULL DEFAULT 0,
    lease INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    UNIQUE (service, kind, dedupe_key)
) STRICT;
CREATE INDEX listening_outbox_due ON listening_outbox(service,state,next_at,id);
CREATE TABLE listenbrainz_dispatch (
    singleton INTEGER PRIMARY KEY CHECK (singleton=1),
    owner TEXT NOT NULL,
    credential_ref TEXT NOT NULL,
    blocked INTEGER NOT NULL DEFAULT 0,
    next_at INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE listenbrainz_receipt (
    dedupe_key TEXT PRIMARY KEY NOT NULL,
    recorded_at INTEGER NOT NULL
) STRICT;
CREATE INDEX listenbrainz_receipt_age ON listenbrainz_receipt(recorded_at);
CREATE TABLE listenbrainz_remote_snapshot (
    singleton INTEGER PRIMARY KEY CHECK (singleton=1),
    fetched_at INTEGER NOT NULL,
    payload TEXT NOT NULL CHECK(length(payload)<=1048576)
) STRICT;
