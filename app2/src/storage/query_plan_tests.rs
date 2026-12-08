use rusqlite::Connection;

use super::Store;

fn plan(connection: &Connection, sql: &str) -> String {
    let mut statement = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
}

fn fixture() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute("INSERT INTO local_playlist (name) VALUES ('fixture')", [])
        .unwrap();
    connection
        .execute(
            "INSERT INTO local_playlist_track
                 (playlist_id, ordinal, path, title, artist, album, duration, added)
             VALUES (1, 0, 'C:/music/one.flac', 'One', 'Artist', 'Album', 180, '2026-01-01')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, quality)
             VALUES ('cached', 'audio-published-one', 1024, 1, '{\"codec\":\"flac\"}')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO sound_cache_origin (identity, provider, profile_id, playlist_id)
             VALUES ('cached', 'jellyfin', 'profile', 'playlist')",
            [],
        )
        .unwrap();
    for (slot, saved) in [
        ("track:1", 10),
        ("album:1", 20),
        ("catalog-discovery:1", 30),
        ("playlist:1", 40),
    ] {
        connection
            .execute(
                "INSERT INTO music_snapshot
                     (provider, profile_id, region, slot, payload, saved_at_ms, encoded_bytes)
                 VALUES ('jellyfin', 'profile', 'RU', ?1, 'null', ?2, 4)",
                rusqlite::params![slot, saved],
            )
            .unwrap();
    }
    (directory, store)
}

#[test]
fn local_library_ordering_and_lookup_use_declared_indexes() {
    let (_directory, store) = fixture();
    let connection = store.connect().unwrap();
    let ranked = plan(
        &connection,
        "WITH ranked AS (
             SELECT path, title, artist, album, duration, added, playlist_id, ordinal,
                    ROW_NUMBER() OVER (PARTITION BY path ORDER BY added, playlist_id, ordinal)
                        AS occurrence
             FROM local_playlist_track
         )
         SELECT path, playlist_id FROM ranked WHERE occurrence = 1
         ORDER BY added, playlist_id, ordinal",
    );
    assert!(
        ranked.contains("local_playlist_track_canonical")
            || ranked.contains("local_playlist_track_added")
            || ranked.contains("local_playlist_track_path"),
        "{ranked}"
    );
    let lookup = plan(
        &connection,
        "SELECT path, playlist_id FROM local_playlist_track
         WHERE path = 'C:/music/one.flac' ORDER BY added, playlist_id, ordinal LIMIT 1",
    );
    assert!(
        lookup.contains("local_playlist_track_canonical")
            || lookup.contains("local_playlist_track_path"),
        "{lookup}"
    );
}

#[test]
fn snapshot_retention_uses_the_partial_recency_indexes() {
    let (_directory, store) = fixture();
    let connection = store.connect().unwrap();
    let detail = plan(
        &connection,
        &format!(
            "SELECT rowid, saved_at_ms, octet_length(payload) FROM music_snapshot
             WHERE {} ORDER BY saved_at_ms DESC, rowid DESC",
            super::music::CATALOG_DETAIL_SLOTS
        ),
    );
    assert!(detail.contains("music_snapshot_detail_recency"), "{detail}");
    let discovery = plan(
        &connection,
        "SELECT rowid, saved_at_ms FROM music_snapshot
         WHERE slot GLOB 'catalog-discovery:*' ORDER BY saved_at_ms DESC, rowid DESC",
    );
    assert!(
        discovery.contains("music_snapshot_discovery_recency"),
        "{discovery}"
    );
    let playlist = plan(
        &connection,
        "SELECT rowid, saved_at_ms FROM music_snapshot
         WHERE slot GLOB 'playlist:*' ORDER BY saved_at_ms DESC, rowid DESC",
    );
    assert!(playlist.contains("cached_playlist_recency"), "{playlist}");
}

#[test]
fn sound_cache_scope_lookup_uses_the_scope_index() {
    let (_directory, store) = fixture();
    let connection = store.connect().unwrap();
    let scope = plan(
        &connection,
        "SELECT DISTINCT identity FROM sound_cache_origin
         WHERE provider = 'jellyfin' AND profile_id = 'profile'",
    );
    assert!(scope.contains("sound_cache_origin_scope"), "{scope}");
    let orphans = plan(
        &connection,
        "SELECT file_name FROM sound_cache
         WHERE identity NOT IN (SELECT identity FROM sound_cache_origin)",
    );
    assert!(!orphans.contains("SCAN sound_cache_origin"), "{orphans}");
}

#[test]
fn connections_enforce_foreign_keys_and_wal() {
    let (_directory, store) = fixture();
    let connection = store.connect().unwrap();
    let foreign_keys: i64 = connection
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    let journal: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(foreign_keys, 1);
    assert_eq!(journal.to_ascii_lowercase(), "wal");
}

#[test]
fn history_and_primary_snapshot_lookups_are_indexed() {
    let (_directory, store) = fixture();
    let connection = store.connect().unwrap();
    let history = plan(
        &connection,
        "SELECT id FROM listening_history ORDER BY started DESC, id DESC LIMIT 1000",
    );
    assert!(history.contains("listening_history_started"), "{history}");
    let snapshot = plan(
        &connection,
        "SELECT payload FROM music_snapshot
         WHERE provider = 'jellyfin' AND profile_id = 'profile' AND region = 'RU' AND slot = 'track:1'",
    );
    assert!(snapshot.contains("USING"), "{snapshot}");
    assert!(!snapshot.contains("SCAN music_snapshot"), "{snapshot}");
}

#[test]
#[ignore = "representative 10k-track local library timing"]
fn local_library_ten_thousand_tracks() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    {
        let connection = store.connect().unwrap();
        connection
            .execute("INSERT INTO local_playlist (name) VALUES ('large')", [])
            .unwrap();
        connection
            .execute(
                "WITH RECURSIVE ids(id) AS (
                     SELECT 1 UNION ALL SELECT id + 1 FROM ids WHERE id < 10000
                 )
                 INSERT INTO local_playlist_track
                     (playlist_id, ordinal, path, title, artist, album, duration, added)
                 SELECT 1, id, 'C:/music/' || id || '.flac', 'Track ' || id,
                        'Artist ' || (id % 100), 'Album ' || (id % 500), 180, '2026-01-01'
                 FROM ids",
                [],
            )
            .unwrap();
    }
    let start = std::time::Instant::now();
    let tracks = store.local_library_tracks().unwrap();
    let listing = start.elapsed();
    let start = std::time::Instant::now();
    let matches = store
        .local_library_matches(&crate::model::SearchQuery::parse("track 9999").unwrap(), 50)
        .unwrap();
    let search = start.elapsed();
    eprintln!(
        "local library: {} tracks, list {listing:?}, search {} rows {search:?}",
        tracks.len(),
        matches.len()
    );
    assert_eq!(tracks.len(), 10_000);
    assert!(!matches.is_empty());
}

#[test]
#[ignore = "representative 100k-track local library timing"]
fn local_library_hundred_thousand_tracks() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    {
        let connection = store.connect().unwrap();
        connection
            .execute("INSERT INTO local_playlist (name) VALUES ('large')", [])
            .unwrap();
        connection
            .execute(
                "WITH RECURSIVE ids(id) AS (
                     SELECT 1 UNION ALL SELECT id + 1 FROM ids WHERE id < 100000
                 )
                 INSERT INTO local_playlist_track
                     (playlist_id, ordinal, path, title, artist, album, duration, added)
                 SELECT 1, id, 'C:/music/' || id || '.flac', 'Track ' || id,
                        'Artist ' || (id % 1000), 'Album ' || (id % 5000), 180, '2026-01-01'
                 FROM ids",
                [],
            )
            .unwrap();
    }
    let start = std::time::Instant::now();
    let tracks = store.local_library_tracks().unwrap();
    let listing = start.elapsed();
    let start = std::time::Instant::now();
    let matches = store
        .local_library_matches(
            &crate::model::SearchQuery::parse("track 99999").unwrap(),
            50,
        )
        .unwrap();
    let search = start.elapsed();
    eprintln!(
        "local library: {} tracks, list {listing:?}, search {} rows {search:?}",
        tracks.len(),
        matches.len()
    );
    assert_eq!(tracks.len(), 100_000);
    assert!(!matches.is_empty());
}
