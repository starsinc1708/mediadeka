CREATE TABLE download_job(
    job_id TEXT PRIMARY KEY,
    dedupe_key TEXT NOT NULL UNIQUE,
    attempt_id INTEGER NOT NULL CHECK(attempt_id > 0),
    generation INTEGER NOT NULL CHECK(generation > 0),
    revision INTEGER NOT NULL CHECK(revision > 0),
    state TEXT NOT NULL CHECK(state IN ('queued','searching','resolving','downloading','paused','verifying','importing','finished','failed','cancelled')),
    payload TEXT NOT NULL
) STRICT;
CREATE TABLE download_legacy_import(root TEXT PRIMARY KEY) STRICT;
