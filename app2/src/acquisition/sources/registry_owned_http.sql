CREATE TABLE owned_http_grants (
    owner TEXT NOT NULL CHECK(length(owner) BETWEEN 1 AND 96),
    grant_id TEXT NOT NULL CHECK(length(grant_id) BETWEEN 1 AND 96),
    epoch INTEGER NOT NULL CHECK(epoch > 0),
    pin TEXT NOT NULL UNIQUE CHECK(length(pin) = 64),
    manifest BLOB CHECK(length(manifest) BETWEEN 1 AND 16384),
    PRIMARY KEY (owner, grant_id)
) WITHOUT ROWID, STRICT;
PRAGMA user_version=2;
