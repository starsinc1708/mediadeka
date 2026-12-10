CREATE TABLE catalogs (
    pin TEXT PRIMARY KEY NOT NULL CHECK(length(pin) = 64),
    label TEXT NOT NULL CHECK(length(label) <= 96),
    manifest BLOB CHECK(length(manifest) BETWEEN 1 AND 1048576),
    payload_bytes INTEGER NOT NULL CHECK(payload_bytes BETWEEN 0 AND 8388608),
    revoked INTEGER NOT NULL CHECK(revoked IN (0, 1)),
    CHECK(
        (revoked = 0 AND length(label) > 0 AND manifest IS NOT NULL AND payload_bytes >= length(manifest))
        OR (revoked = 1 AND label = '' AND manifest IS NULL AND payload_bytes = 0)
    )
) STRICT;
CREATE TABLE metainfo (
    pin TEXT NOT NULL REFERENCES catalogs(pin) ON DELETE CASCADE,
    source_id TEXT NOT NULL CHECK(length(source_id) BETWEEN 1 AND 96),
    bytes BLOB NOT NULL CHECK(length(bytes) BETWEEN 1 AND 4194304),
    PRIMARY KEY (pin, source_id)
) WITHOUT ROWID, STRICT;
PRAGMA user_version=1;
