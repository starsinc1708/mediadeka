use rusqlite::Connection;

use super::super::Result;

pub(super) const CATALOG_IDENTITY_PREFIX: &str = "catalog-identity:";
const LEGACY_ASSOCIATION_SLOTS: &str = "slot GLOB 'album:*:equivalent:*'
    OR slot GLOB 'artist:*:linked:*' OR slot GLOB 'artist:*:available:*'";

pub(super) const CATALOG_PAGE_LIMIT: i64 = 1_024;
pub(in crate::storage) const CATALOG_DISK_BYTES: i64 = 128 * 1_024 * 1_024;
pub(in crate::storage) const CATALOG_DETAIL_SLOTS: &str =
    "(slot GLOB 'track:*' OR slot GLOB 'album:*' OR slot GLOB 'artist:*'
      OR slot GLOB 'genre:*' OR slot GLOB 'station:*')
     AND NOT (slot GLOB 'album:*:equivalent:*'
           OR slot GLOB 'artist:*:linked:*' OR slot GLOB 'artist:*:available:*')";
pub(in crate::storage) const CATALOG_PLAYLIST_SLOTS: &str = "slot GLOB 'playlist:*'";
pub(super) const CATALOG_PLAYLIST_LIMIT: i64 = 256;
pub(in crate::storage) const CATALOG_PLAYLIST_DISK_BYTES: i64 = 128 * 1_024 * 1_024;
const CATALOG_COLLECTION_SLOTS: &str =
    "slot IN ('liked','saved-albums','followed-artists','playlists')";
const CATALOG_COLLECTION_LIMIT: i64 = 128;
const CATALOG_COLLECTION_DISK_BYTES: i64 = 128 * 1_024 * 1_024;
pub(super) const CATALOG_DISCOVERY_SLOTS: &str = "slot GLOB 'catalog-discovery:*'";
pub(super) const CATALOG_DISCOVERY_LIMIT: i64 = 256;
pub(super) const CATALOG_DISCOVERY_DISK_BYTES: i64 = 64 * 1_024;
pub(super) const CATALOG_DISCOVERY_INTERVAL_MS: i64 = 60_000;
pub(super) const MATCH_ROWS: i64 = 4_096;
pub(super) const MATCH_BYTES: i64 = 4 * 1_024 * 1_024;

pub(in crate::storage) const CATALOG_BUDGET_MIGRATION: &str =
    "CREATE INDEX music_snapshot_collection_recency ON music_snapshot(saved_at_ms DESC)
     WHERE slot IN ('liked','saved-albums','followed-artists','playlists');";

pub(in crate::storage) fn install_catalog_budget(connection: &Connection) -> Result<()> {
    connection.execute_batch(&format!(
        "DROP INDEX music_snapshot_detail_recency;
         CREATE INDEX music_snapshot_detail_recency ON music_snapshot(saved_at_ms DESC)
         WHERE {CATALOG_DETAIL_SLOTS};"
    ))?;
    for (name, slots, rows, bytes) in [
        (
            "detail",
            CATALOG_DETAIL_SLOTS,
            CATALOG_PAGE_LIMIT,
            CATALOG_DISK_BYTES,
        ),
        (
            "playlist",
            CATALOG_PLAYLIST_SLOTS,
            CATALOG_PLAYLIST_LIMIT,
            CATALOG_PLAYLIST_DISK_BYTES,
        ),
        (
            "collection",
            CATALOG_COLLECTION_SLOTS,
            CATALOG_COLLECTION_LIMIT,
            CATALOG_COLLECTION_DISK_BYTES,
        ),
    ] {
        install_snapshot_budget(connection, name, slots, rows, bytes)?;
    }
    install_durable_associations(connection)?;
    install_discovery_budget(connection)?;
    install_match_budget(connection)
}

fn install_durable_associations(connection: &Connection) -> Result<()> {
    let current_slots = LEGACY_ASSOCIATION_SLOTS.replace("slot ", "NEW.slot ");
    let mirror = format!(
        "INSERT INTO music_snapshot (provider, profile_id, region, slot, payload, saved_at_ms, encoded_bytes)
         VALUES (NEW.provider, NEW.profile_id, NEW.region, '{CATALOG_IDENTITY_PREFIX}' || NEW.slot,
                 NEW.payload, NEW.saved_at_ms, octet_length(NEW.payload))
         ON CONFLICT(provider, profile_id, region, slot) DO UPDATE SET
             payload=excluded.payload, saved_at_ms=excluded.saved_at_ms, encoded_bytes=excluded.encoded_bytes
         WHERE music_snapshot.saved_at_ms < excluded.saved_at_ms"
    );
    connection.execute_batch(&format!(
        "INSERT INTO music_snapshot (provider, profile_id, region, slot, payload, saved_at_ms, encoded_bytes)
         SELECT provider, profile_id, region, '{CATALOG_IDENTITY_PREFIX}' || slot, payload,
                saved_at_ms, octet_length(payload)
         FROM music_snapshot WHERE {LEGACY_ASSOCIATION_SLOTS};
         CREATE TRIGGER music_snapshot_legacy_association_insert AFTER INSERT ON music_snapshot
         WHEN ({current_slots}) BEGIN {mirror}; END;
         CREATE TRIGGER music_snapshot_legacy_association_update AFTER UPDATE OF payload, saved_at_ms ON music_snapshot
         WHEN ({current_slots}) BEGIN {mirror}; END;"
    ))?;
    Ok(())
}

fn install_snapshot_budget(
    connection: &Connection,
    name: &str,
    slots: &str,
    rows: i64,
    bytes: i64,
) -> Result<()> {
    let new_class = slots.replace("slot ", "NEW.slot ");
    let trim = trim_snapshot_class(slots, rows, bytes);
    connection.execute_batch(&format!(
        "{trim};
         CREATE TRIGGER music_snapshot_{name}_insert_admission BEFORE INSERT ON music_snapshot
         WHEN ({new_class}) AND octet_length(NEW.payload) > {bytes}
         BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER music_snapshot_{name}_update_admission BEFORE UPDATE OF slot, payload ON music_snapshot
         WHEN ({new_class}) AND octet_length(NEW.payload) > {bytes}
         BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER music_snapshot_{name}_insert_trim AFTER INSERT ON music_snapshot
         WHEN ({new_class}) BEGIN {trim}; END;
         CREATE TRIGGER music_snapshot_{name}_update_trim AFTER UPDATE OF slot, payload, saved_at_ms ON music_snapshot
         WHEN ({new_class}) BEGIN {trim}; END;"
    ))?;
    Ok(())
}

pub(super) fn trim_snapshot_class(slots: &str, rows: i64, bytes: i64) -> String {
    format!(
        "DELETE FROM music_snapshot WHERE rowid IN (
            WITH snapshots AS (
                SELECT rowid, saved_at_ms, octet_length(payload) AS bytes
                FROM music_snapshot WHERE {slots}
            ), ranked AS (
                SELECT rowid, ROW_NUMBER() OVER recent AS pages, SUM(bytes) OVER recent AS bytes
                FROM snapshots WHERE bytes <= {bytes}
                WINDOW recent AS (ORDER BY saved_at_ms DESC, rowid DESC)
            )
            SELECT rowid FROM ranked WHERE pages > {rows} OR bytes > {bytes}
            UNION ALL SELECT rowid FROM snapshots WHERE bytes > {bytes}
         )"
    )
}

fn install_discovery_budget(connection: &Connection) -> Result<()> {
    let now = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";
    let expired = format!(
        "DELETE FROM music_snapshot WHERE {CATALOG_DISCOVERY_SLOTS}
         AND saved_at_ms <= {now} - {CATALOG_DISCOVERY_INTERVAL_MS}"
    );
    let same_key = "provider=NEW.provider AND profile_id=NEW.profile_id
                    AND region=NEW.region AND slot=NEW.slot";
    let reject = |excluded: &str| {
        format!(
            "SELECT RAISE(IGNORE) WHERE (
            SELECT COUNT(*) >= {CATALOG_DISCOVERY_LIMIT}
                   OR COALESCE(SUM(octet_length(payload)), 0) + octet_length(NEW.payload)
                      > {CATALOG_DISCOVERY_DISK_BYTES}
            FROM music_snapshot WHERE {CATALOG_DISCOVERY_SLOTS} AND NOT ({excluded})
         )"
        )
    };
    let insert = reject(same_key);
    let update = reject("rowid=OLD.rowid");
    connection.execute_batch(&format!(
        "{expired};
         CREATE TRIGGER catalog_discovery_insert_budget BEFORE INSERT ON music_snapshot
         WHEN NEW.slot GLOB 'catalog-discovery:*'
         BEGIN {expired}; {insert}; END;
         CREATE TRIGGER catalog_discovery_update_budget BEFORE UPDATE OF slot, payload, saved_at_ms ON music_snapshot
         WHEN NEW.slot GLOB 'catalog-discovery:*'
         BEGIN {expired} AND rowid <> OLD.rowid; {update}; END;"
    ))?;
    Ok(())
}

pub(super) fn derived_match(table: &str) -> String {
    let payload = format!("{table}payload");
    format!(
        r#"CASE
            WHEN {payload} IS NULL THEN 1
            WHEN json_valid({payload}) THEN CASE
                WHEN json_type({payload}, '$.links') = 'array'
                     AND json_remove({payload}, '$.links', '$.completed_empty_retry_at') = '{{}}'
                THEN CASE json_array_length({payload}, '$.links')
                    WHEN 0 THEN json_type({payload}, '$.completed_empty_retry_at') IS NULL
                             OR json_type({payload}, '$.completed_empty_retry_at') = 'integer'
                    WHEN 1 THEN COALESCE(
                        json_type({payload}, '$.completed_empty_retry_at') IS NULL AND
                        json_extract({payload}, '$.links[0].evidence') = 'Карточка каталога'
                        AND json_extract({payload}, '$.links[0].platform') = {table}provider
                        AND json_extract({payload}, '$.links[0].id') = {table}object_id
                        AND json_type({payload}, '$.links[0].url') = 'text'
                        AND json_type({payload}, '$.links[0].checked_at') = 'integer'
                        AND json_remove({payload}, '$.links[0].evidence', '$.links[0].platform',
                                        '$.links[0].id', '$.links[0].url', '$.links[0].checked_at',
                                        '$.completed_empty_retry_at') = '{{"links":[{{}}]}}'
                        AND NOT ({table}provider = 'soundcloud' AND {table}kind = 'album'), 0)
                    ELSE 0 END
                ELSE 0 END
            ELSE 0 END"#
    )
}

fn match_bytes(table: &str) -> String {
    format!(
        "octet_length({table}region) + octet_length({table}provider) + octet_length({table}kind)
         + octet_length({table}object_id) + COALESCE(octet_length({table}payload), 0) + 8"
    )
}

fn install_match_budget(connection: &Connection) -> Result<()> {
    let derived = derived_match("");
    let new_derived = derived_match("NEW.");
    let old_derived = derived_match("OLD.");
    let bytes = match_bytes("");
    let new_bytes = match_bytes("NEW.");
    let old_bytes = match_bytes("OLD.");
    let expired = format!("DELETE FROM music_match WHERE retry_at <= unixepoch() AND ({derived})");
    let reject = |excluded: &str| {
        format!(
        "SELECT RAISE(IGNORE) WHERE (
            SELECT COUNT(*) >= {MATCH_ROWS} OR COALESCE(SUM({bytes}), 0) + ({new_bytes}) > {MATCH_BYTES}
            FROM music_match WHERE ({derived}) AND NOT ({excluded})
         )"
    )
    };
    let same_key =
        "region=NEW.region AND provider=NEW.provider AND kind=NEW.kind AND object_id=NEW.object_id";
    let insert = reject("0");
    let update = reject("rowid=OLD.rowid");
    connection.execute_batch(&format!(
        "CREATE INDEX music_match_derived_retry ON music_match(retry_at) WHERE ({derived});
         {expired};
         CREATE TRIGGER music_match_preserve_active_retry BEFORE INSERT ON music_match
         WHEN NEW.payload IS NOT NULL AND EXISTS (
             SELECT 1 FROM music_match WHERE {same_key} AND retry_at > unixepoch()
         ) BEGIN SELECT RAISE(IGNORE); END;
         CREATE TRIGGER music_match_insert_budget BEFORE INSERT ON music_match
         WHEN ({new_derived}) AND NOT EXISTS (SELECT 1 FROM music_match WHERE {same_key})
         BEGIN {expired}; {insert}; END;
         CREATE TRIGGER music_match_update_budget BEFORE UPDATE OF region,provider,kind,object_id,retry_at,payload ON music_match
         WHEN ({new_derived}) AND (NOT ({old_derived}) OR ({new_bytes}) > ({old_bytes})
             OR (OLD.retry_at <= unixepoch() AND NEW.retry_at > unixepoch()))
         BEGIN {expired} AND rowid<>OLD.rowid; {update}; END;"
    ))?;
    Ok(())
}
