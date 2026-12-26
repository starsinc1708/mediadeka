use super::*;
use crate::{
    music::{CatalogBinding, ConfirmedLink, MusicPage, ObjectKind},
    playlist::{ArtistCredit, Media, Playlist, PlaylistTrack},
    providers::{Capabilities, HomeItem, collections::Collection},
};

const PROVIDER: ProviderId = ProviderId::YandexMusic;
const REGION: &str = "RU";

fn legacy_store(directory: &std::path::Path) -> Store {
    let version = super::super::MIGRATIONS
        .iter()
        .position(|migration| migration.contains(&CATALOG_BUDGET_MIGRATION))
        .unwrap();
    Store::versioned_fixture(directory, version).unwrap()
}

#[test]
fn match_budget_preserves_live_leases_and_durable_links_on_legacy_connection() {
    let directory = tempfile::tempdir().unwrap();
    let old = legacy_store(directory.path());
    let legacy = old.connect().unwrap();
    let mut insert = legacy
        .prepare("INSERT INTO music_match VALUES ('RU', 'yandex-music', 'track', ?1, ?2, ?3)")
        .unwrap();
    let now = timestamp(crate::music::now());
    let lease = now + 300;
    let past = now - 1;
    let empty = r#"{"links":[]}"#;
    let object = |id: &str| ObjectRef::native(PROVIDER, ObjectKind::Track, id.to_owned()).unwrap();
    let native = |id: &str| {
        serde_json::json!({"links": [{
            "platform": "yandex-music",
            "id": id,
            "url": format!("https://music.yandex.ru/track/{id}"),
            "evidence": "Карточка каталога",
            "checked_at": now
        }]})
    };
    let alternate = serde_json::json!({"links": [{
        "platform": "spotify",
        "id": "75UGzVK6Obcgg4TToPEJHk",
        "url": "https://open.spotify.com/track/75UGzVK6Obcgg4TToPEJHk",
        "evidence": "ISRC",
        "checked_at": now
    }]});
    let public: ConfirmedLink = serde_json::from_value(alternate["links"][0].clone()).unwrap();
    old.remember_music_aliases(REGION, &object("9"), std::slice::from_ref(&public))
        .unwrap();
    for (id, retry, payload) in [
        ("5", past, None),
        ("6", past, Some(empty)),
        ("7", past, Some(&native("7").to_string())),
        ("8", past, Some(&native("9").to_string())),
        ("9", past, Some(&alternate.to_string())),
        ("10", past, Some(r#"{"links":[],"manual":true}"#)),
        ("11", lease, Some(empty)),
        (
            "12",
            past,
            Some(r#"{"links":[],"completed_empty_retry_at":{"manual":true}}"#),
        ),
    ] {
        insert.execute(params![id, retry, payload]).unwrap();
    }
    legacy
        .execute(
            "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id < ?2)
         INSERT INTO music_match
         SELECT 'RU','yandex-music','track',CAST(id+100 AS TEXT),?1,NULL FROM ids",
            params![lease, budget::MATCH_ROWS - 1],
        )
        .unwrap();
    let store = Store::open(directory.path()).unwrap();
    let exists = |id: &str| {
        legacy
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM music_match WHERE object_id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
    };
    for id in ["5", "6", "7"] {
        assert!(!exists(id), "{id}");
    }
    for id in ["8", "9", "10", "11", "12", "101"] {
        assert!(exists(id), "{id}");
    }
    assert_eq!(
        insert
            .execute(params!["20000", lease, Option::<&str>::None])
            .unwrap(),
        0
    );
    let held = object("101");
    let active_alias = object("102");
    let replacement = lease + 1;
    assert!(
        !store
            .claim_music_match(REGION, &held, now as u64, replacement as u64)
            .unwrap()
    );
    assert!(
        store
            .claim_music_match(REGION, &held, lease as u64, replacement as u64)
            .unwrap()
    );
    let alias = object("20000");
    assert!(
        !store
            .save_music_match(
                REGION,
                &[held.clone(), alias.clone()],
                lease as u64,
                u64::MAX,
                &alternate
            )
            .unwrap()
    );
    assert!(!exists(&alias.id));
    assert!(
        store
            .save_music_match(
                REGION,
                &[held, alias, active_alias.clone()],
                replacement as u64,
                u64::MAX,
                &alternate
            )
            .unwrap()
    );
    assert!(
        store
            .music_match::<serde_json::Value>(REGION, &active_alias)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        legacy
            .query_row(
                "SELECT retry_at FROM music_match WHERE object_id='102'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        lease
    );
    assert!(exists("20000"));
    let durable = store
        .music_matches::<serde_json::Value>(REGION, ObjectKind::Track)
        .unwrap();
    assert!(
        durable
            .iter()
            .any(|(object, payload)| object.id == "9" && *payload == alternate)
    );
    assert!(durable.iter().any(|(object, _)| object.id == "8"));
    let public = crate::music::links::public_link(&public.url).unwrap();
    assert_eq!(
        store.native_music_alias(REGION, &public).unwrap(),
        Some(object("9"))
    );
    assert!(exists("11"));
    assert_eq!(
        insert
            .execute(params!["20001", lease, Option::<&str>::None])
            .unwrap(),
        1
    );
}

#[test]
fn legacy_alias_upsert_respects_active_match_leases() {
    let directory = tempfile::tempdir().unwrap();
    let old = legacy_store(directory.path());
    let mut legacy = old.connect().unwrap();
    let lease = timestamp(crate::music::now()) + 300;
    let retained = r#"{"links":[]}"#;
    legacy
        .execute(
            "INSERT INTO music_match VALUES ('RU','yandex-music','track','1',?1,NULL),
         ('RU','yandex-music','track','2',?1,NULL), ('RU','yandex-music','track','3',?1,?2)",
            params![lease, retained],
        )
        .unwrap();
    let store = Store::open(directory.path()).unwrap();
    let alternate = r#"{"links":[],"manual":true}"#;
    let transaction = legacy.transaction().unwrap();
    assert_eq!(
        transaction
            .execute(
                "UPDATE music_match SET retry_at=?1,payload=?2 WHERE region='RU'
             AND provider='yandex-music' AND kind='track' AND object_id='1' AND retry_at=?3",
                params![i64::MAX, alternate, lease],
            )
            .unwrap(),
        1
    );
    for id in ["2", "3", "4"] {
        let changed = transaction
            .execute(
                "INSERT INTO music_match (region,provider,kind,object_id,retry_at,payload)
             VALUES ('RU','yandex-music','track',?1,?2,?3)
             ON CONFLICT(region,provider,kind,object_id) DO UPDATE SET
               retry_at=excluded.retry_at,payload=excluded.payload
             WHERE music_match.payload IS NULL OR music_match.retry_at < excluded.retry_at",
                params![id, i64::MAX, alternate],
            )
            .unwrap();
        assert_eq!(changed, usize::from(id == "4"));
    }
    transaction.commit().unwrap();
    for (id, payload) in [("2", None), ("3", Some(retained))] {
        assert_eq!(
            legacy
                .query_row(
                    "SELECT retry_at,payload FROM music_match WHERE object_id=?1",
                    [id],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .unwrap(),
            (lease, payload.map(str::to_owned))
        );
        let object = ObjectRef::native(PROVIDER, ObjectKind::Track, id.to_owned()).unwrap();
        assert!(
            store
                .save_music_match(
                    REGION,
                    &[object],
                    lease as u64,
                    u64::MAX,
                    &serde_json::from_str::<serde_json::Value>(alternate).unwrap(),
                )
                .unwrap()
        );
    }
}

#[test]
fn match_budget_counts_utf8_keys_and_payloads_without_releasing_retry() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    let started = timestamp(crate::music::now());
    let retry = started + 300;
    let key = "я".repeat((budget::MATCH_BYTES as usize - 40) / 2);
    let insert = |id: &str| {
        connection.execute(
            "INSERT INTO music_match VALUES ('RU','yandex-music','track',?1,?2,'{\"links\":[]}')",
            params![id, retry],
        ).unwrap()
    };
    assert_eq!(insert(&key), 1);
    assert_eq!(insert("20001"), 0);
    assert_eq!(
        connection
            .query_row(
                "SELECT retry_at FROM music_match WHERE object_id=?1",
                [&key],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        retry
    );
    connection
        .execute(
            "UPDATE music_match SET retry_at=?1 WHERE object_id=?2",
            params![started - 1, key],
        )
        .unwrap();
    assert_eq!(insert("20001"), 1);
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM music_match", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn catalog_budgets_migrate_legacy_snapshots_and_preserve_offline_associations() {
    let directory = tempfile::tempdir().unwrap();
    let old = legacy_store(directory.path());
    let account = connect(&old, "scope");
    let binding = CatalogBinding::new(
        ObjectRef::native(PROVIDER, ObjectKind::Album, "7".into()).unwrap(),
        None,
        None,
    )
    .unwrap();
    let entity = old.resolve_catalog_binding(&binding).unwrap();
    assert!(old.set_catalog_preference(&entity, &binding).unwrap());
    let legacy = old.connect().unwrap();
    let mut insert = legacy
        .prepare(
            "INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms)
         VALUES ('yandex-music','scope','RU',?1,?2,?3)
         ON CONFLICT(provider,profile_id,region,slot) DO UPDATE SET
           payload=excluded.payload,saved_at_ms=excluded.saved_at_ms",
        )
        .unwrap();
    for (slot, content) in [
        ("track:old", "\"evict\""),
        ("album:7:equivalent:spotify:person", "\"release\""),
        ("artist:7:linked:spotify", "\"artist\""),
        ("artist:7:available:spotify:person", "\"reverse\""),
    ] {
        insert.execute(params![slot, content, 0]).unwrap();
    }
    legacy
        .execute(
            "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id < ?1)
         INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms)
         SELECT 'yandex-music','scope','RU','track:legacy-fixture-'||id,'true',
                CAST(unixepoch('subsec') * 1000 AS INTEGER) + 60_000 + id FROM ids",
            [budget::CATALOG_PAGE_LIMIT],
        )
        .unwrap();
    legacy
        .execute(
            "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id < 129)
         INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms)
         SELECT 'yandex-music','scope',CAST(id AS TEXT),'liked','true',id FROM ids",
            [],
        )
        .unwrap();
    let store = Store::open(directory.path()).unwrap();
    let cached = |slot: &str| {
        store
            .music_snapshot::<String>(PROVIDER, Some(&account), REGION, slot)
            .unwrap()
    };
    assert_eq!(cached("track:old"), None);
    assert_eq!(
        cached("catalog-identity:album:7:equivalent:spotify:person").as_deref(),
        Some("release")
    );
    let collection = |region: &str| {
        store
            .music_snapshot::<bool>(PROVIDER, Some(&account), region, "liked")
            .unwrap()
    };
    assert_eq!(collection("1"), None);
    assert_eq!(collection("2"), Some(true));
    let newest: i64 = legacy
        .query_row("SELECT max(saved_at_ms) FROM music_snapshot", [], |row| {
            row.get(0)
        })
        .unwrap();
    insert
        .execute(params!["album:legacy-new", "\"ready\"", newest + 1])
        .unwrap();
    assert_eq!(cached("album:legacy-new").as_deref(), Some("ready"));
    assert_eq!(
        store
            .music_snapshot::<bool>(PROVIDER, Some(&account), REGION, "track:legacy-fixture-1")
            .unwrap(),
        None
    );
    assert_eq!(
        legacy.query_row(
            "SELECT count(*) FROM music_snapshot WHERE slot GLOB 'track:legacy-fixture-*' OR slot='album:legacy-new'",
            [],
            |row| row.get::<_, i64>(0),
        ).unwrap(),
        budget::CATALOG_PAGE_LIMIT
    );
    let canonical = "catalog-identity:album:7:equivalent:spotify:person";
    let legacy_slot = "album:7:equivalent:spotify:person";
    let legacy_details =
        "slot GLOB 'track:*' OR slot GLOB 'album:*' OR slot GLOB 'artist:*' OR slot GLOB 'genre:*'";
    assert_eq!(
        legacy.execute(
            &format!(
                "WITH snapshots AS (
                    SELECT rowid, saved_at_ms, encoded_bytes FROM music_snapshot WHERE {legacy_details}
                 ), ranked AS (
                    SELECT rowid, ROW_NUMBER() OVER recent AS pages, SUM(encoded_bytes) OVER recent AS bytes
                    FROM snapshots WHERE encoded_bytes <= ?2
                    WINDOW recent AS (ORDER BY saved_at_ms DESC, rowid DESC)
                 )
                 DELETE FROM music_snapshot WHERE rowid IN (
                    SELECT rowid FROM ranked WHERE pages > ?1 OR bytes > ?2
                    UNION ALL SELECT rowid FROM snapshots WHERE encoded_bytes > ?2
                 )"
            ),
            params![budget::CATALOG_PAGE_LIMIT, budget::CATALOG_DISK_BYTES],
        ).unwrap(),
        3
    );
    assert_eq!(cached(legacy_slot), None);
    assert_eq!(cached(canonical).as_deref(), Some("release"));
    insert
        .execute(params![legacy_slot, "\"new legacy\"", newest + 2])
        .unwrap();
    assert_eq!(cached(canonical).as_deref(), Some("new legacy"));
    insert
        .execute(params![legacy_slot, "\"updated legacy\"", newest + 3])
        .unwrap();
    assert_eq!(cached(canonical).as_deref(), Some("updated legacy"));
    let generation = store.catalog_generation().unwrap();
    assert!(matches!(
        store
            .save_catalog_snapshot(
                PROVIDER,
                Some(&account),
                REGION,
                "album:uncached",
                &"fresh",
                generation
            )
            .unwrap(),
        CatalogSave::Uncached { encoded_bytes: 7 }
    ));
    assert_eq!(cached("album:uncached"), None);
    assert_eq!(cached("album:legacy-new").as_deref(), Some("ready"));
    legacy
        .execute_batch(&format!(
            "BEGIN IMMEDIATE;
             UPDATE catalog_cache_generation SET generation=generation+1 WHERE singleton=1;
             DELETE FROM music_snapshot WHERE {legacy_details} OR slot GLOB 'playlist:*'
                 OR slot GLOB 'catalog-discovery:*';
             COMMIT;"
        ))
        .unwrap();
    assert_eq!(cached(legacy_slot), None);
    assert_eq!(cached(canonical).as_deref(), Some("updated legacy"));
    assert_eq!(cached("album:legacy-new"), None);
    insert
        .execute(params!["album:legacy-new", "\"ready\"", newest + 4])
        .unwrap();
    store.clear_catalog_snapshots().unwrap();
    assert_eq!(
        store.catalog_entity(&entity).unwrap().unwrap().preferred,
        Some(binding)
    );
    assert_eq!(cached("album:legacy-new"), None);
    assert_eq!(
        cached("catalog-identity:artist:7:linked:spotify").as_deref(),
        Some("artist")
    );
    assert_eq!(
        cached("catalog-identity:artist:7:available:spotify:person").as_deref(),
        Some("reverse")
    );
    assert!(matches!(
        store
            .save_catalog_snapshot(
                PROVIDER,
                Some(&account),
                REGION,
                "catalog-identity:album:7:equivalent:spotify:person",
                &"late",
                generation
            )
            .unwrap(),
        CatalogSave::CacheCleared
    ));
    let generation = store.catalog_generation().unwrap();
    let successor = connect(&store, "scope");
    assert!(matches!(
        store
            .save_catalog_snapshot(
                PROVIDER,
                Some(&account),
                REGION,
                "catalog-identity:album:7:equivalent:spotify:person",
                &"late",
                generation
            )
            .unwrap(),
        CatalogSave::AccountChanged
    ));
    assert_eq!(
        store
            .music_snapshot::<String>(
                PROVIDER,
                Some(&successor),
                REGION,
                "catalog-identity:album:7:equivalent:spotify:person"
            )
            .unwrap()
            .as_deref(),
        Some("updated legacy")
    );
    insert
        .execute(params![legacy_slot, "\"latest legacy\"", newest + 5])
        .unwrap();
    assert!(
        !store
            .remove_catalog_snapshot_if(
                &successor,
                REGION,
                canonical,
                &"updated legacy",
                generation,
            )
            .unwrap()
    );
    assert!(store.remove_catalog_snapshot_if(
        &successor, REGION, canonical, &"latest legacy", generation,
    ).unwrap());
    let remaining: i64 = legacy
        .query_row(
            "SELECT COUNT(*) FROM music_snapshot WHERE slot IN (?1,?2)",
            params![canonical, legacy_slot],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
    insert
        .execute(params![legacy_slot, "\"before detach\"", newest + 6])
        .unwrap();
    assert!(
        store
            .disconnect_account(PROVIDER, &successor.profile.id, || Some(()))
            .unwrap()
            .is_some()
    );
    let remaining: i64 = legacy
        .query_row(
            "SELECT COUNT(*) FROM music_snapshot WHERE slot IN (?1,?2)",
            params![canonical, legacy_slot],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn discovery_budget_backpressures_new_keys_without_releasing_old_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let old = legacy_store(directory.path());
    let account = connect(&old, "scope");
    let legacy = old.connect().unwrap();
    legacy
        .execute(
            "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id < ?1)
         INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms)
         SELECT 'yandex-music','scope','RU','catalog-discovery:'||id,'[]',
                CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM ids",
            [budget::CATALOG_DISCOVERY_LIMIT],
        )
        .unwrap();
    let store = Store::open(directory.path()).unwrap();
    let generation = store.catalog_generation().unwrap();
    let new = "catalog-discovery:next";
    assert!(
        !store
            .claim_catalog_discovery(&account, REGION, new, &[1; 16], generation)
            .unwrap()
    );
    assert!(
        !store
            .claim_catalog_discovery(
                &account,
                REGION,
                "catalog-discovery:1",
                &[1; 16],
                generation
            )
            .unwrap()
    );
    assert_eq!(
        legacy.execute(
            "INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms)
             VALUES ('yandex-music','scope','RU',?1,'[]',CAST(unixepoch('subsec') * 1000 AS INTEGER))",
            [new],
        ).unwrap(),
        0
    );
    legacy
        .execute(
            "UPDATE music_snapshot SET saved_at_ms=1 WHERE slot='catalog-discovery:1'",
            [],
        )
        .unwrap();
    assert!(
        store
            .claim_catalog_discovery(&account, REGION, new, &[1; 16], generation)
            .unwrap()
    );
    assert!(
        !store
            .remove_catalog_snapshot_if(&account, REGION, new, &[2; 16], generation)
            .unwrap()
    );
    assert!(
        !store
            .claim_catalog_discovery(&account, REGION, new, &[3; 16], generation)
            .unwrap()
    );
}

fn connect(store: &Store, profile: &str) -> Account {
    let capabilities = serde_json::to_string(&Capabilities {
        home: true,
        profile_selection: false,
        device_code: true,
    })
    .unwrap();
    let mut connection = store.connect().unwrap();
    let transaction = connection.transaction().unwrap();
    // Represent an already verified profile without writing a test secret to the vault.
    transaction
        .execute(
            "INSERT INTO account VALUES (?1, ?2, ?2, ?3, hex(randomblob(16)))
             ON CONFLICT(provider,profile_id) DO UPDATE SET credential_ref=excluded.credential_ref",
            params![PROVIDER.as_str(), profile, capabilities],
        )
        .unwrap();
    transaction
        .execute(
            "INSERT INTO account_source VALUES (?1,?2)
             ON CONFLICT(provider) DO UPDATE SET profile_id=excluded.profile_id",
            params![PROVIDER.as_str(), profile],
        )
        .unwrap();
    transaction.commit().unwrap();
    store.account(PROVIDER, profile).unwrap().unwrap()
}

fn recording() -> ObjectRef {
    ObjectRef {
        provider: PROVIDER,
        kind: ObjectKind::Track,
        id: "42:71".into(),
    }
}

#[test]
fn removing_playlist_snapshot_preserves_a_newer_identical_copy_and_other_binding() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let account = connect(&store, "owned");
    let slot = "playlist:owned:12";
    let generation = store.catalog_generation().unwrap();
    let write = || match store
        .save_catalog_snapshot(PROVIDER, Some(&account), REGION, slot, &"same", generation)
        .unwrap()
    {
        CatalogSave::Stored { saved_at_ms, .. } => saved_at_ms,
        _ => panic!("expected a stored playlist"),
    };
    let before = write();
    let newer = write();
    assert!(newer > before);
    assert!(
        !store
            .remove_catalog_snapshot_version(&account, REGION, slot, before, generation)
            .unwrap()
    );
    let successor = connect(&store, "owned");
    assert!(
        !store
            .remove_catalog_snapshot_version(&account, REGION, slot, newer, generation)
            .unwrap()
    );
    assert!(
        !store
            .remove_catalog_snapshot_version(&successor, REGION, slot, newer, generation + 1)
            .unwrap()
    );
    assert_eq!(
        store
            .music_snapshot::<String>(PROVIDER, Some(&successor), REGION, slot)
            .unwrap()
            .as_deref(),
        Some("same")
    );
    assert!(
        store
            .remove_catalog_snapshot_version(&successor, REGION, slot, newer, generation)
            .unwrap()
    );
}

#[test]
fn previous_snapshot_survives_the_freshness_migration() {
    let directory = tempfile::tempdir().unwrap();
    let previous = super::super::MIGRATIONS
        .iter()
        .position(|migration| migration.contains(&SNAPSHOT_TIMESTAMP_MIGRATION))
        .unwrap();
    let old_store = Store::versioned_fixture(directory.path(), previous).unwrap();
    let page = MusicPage::new(recording(), "Existing".into());
    old_store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO music_snapshot (provider, profile_id, region, slot, payload)
             VALUES (?1, '', ?2, 'track:42:71', ?3)",
            params![
                PROVIDER.as_str(),
                REGION,
                serde_json::to_string(&page).unwrap()
            ],
        )
        .unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert!(matches!(
        store.versioned_music_snapshot::<MusicPage>(PROVIDER, None, REGION, "track:42:71", None)
            .unwrap(),
        Some(MusicSnapshot::Changed { value, saved_at_ms: 0, .. }) if value == page
    ));
    let generation = store.catalog_generation().unwrap();
    let CatalogSave::Stored {
        saved_at_ms: new_stamp,
        ..
    } = store
        .save_catalog_snapshot(PROVIDER, None, REGION, "track:42:71", &page, generation)
        .unwrap()
    else {
        panic!("expected a new snapshot");
    };
    assert!(new_stamp > 0);
    assert!(matches!(
        store
            .versioned_music_snapshot::<MusicPage>(
                PROVIDER,
                None,
                REGION,
                "track:42:71",
                Some((new_stamp, generation))
            )
            .unwrap(),
        Some(MusicSnapshot::Unchanged)
    ));
}

#[test]
fn catalog_allowance_evicts_old_details_and_retains_collection_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    for (slot, value) in [
        ("album:older", "Old"),
        ("album:newer", "New"),
        ("artist:popular", "Artist"),
        ("album:oversized", "Too large for this allowance"),
        ("liked", "Collection"),
        ("playlist:private", "Playlist"),
    ] {
        assert!(
            store
                .save_music_snapshot(PROVIDER, None, REGION, slot, &value)
                .unwrap()
        );
    }
    let connection = store.connect().unwrap();
    connection
        .execute(
            "UPDATE music_snapshot SET saved_at_ms=CASE slot WHEN 'album:older' THEN 1
             WHEN 'album:newer' THEN 2 ELSE 3 END",
            [],
        )
        .unwrap();
    trim_catalog_snapshots(&connection, CATALOG_DETAIL_SLOTS, 10, 8).unwrap();
    for (slot, expected) in [
        ("album:older", None),
        ("album:newer", None),
        ("artist:popular", Some("Artist")),
        ("album:oversized", None),
        ("liked", Some("Collection")),
        ("playlist:private", Some("Playlist")),
    ] {
        let actual = store
            .music_snapshot::<String>(PROVIDER, None, REGION, slot)
            .unwrap();
        assert_eq!(actual.as_deref(), expected);
    }
}

#[test]
fn remote_playlist_budget_migrates_large_cache_and_enforces_new_writes() {
    let directory = tempfile::tempdir().unwrap();
    let previous = super::super::MIGRATIONS
        .iter()
        .position(|migration| migration.contains(&PLAYLIST_SNAPSHOT_BUDGET_MIGRATION))
        .unwrap();
    let old = Store::versioned_fixture(directory.path(), previous).unwrap();
    let local = old.create_local_playlist("Authored list", &[]).unwrap();
    old.connect().unwrap().execute(
        "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id <= ?3)
         INSERT INTO music_snapshot (provider,profile_id,region,slot,payload,saved_at_ms,encoded_bytes)
         SELECT ?1,'',?2,'playlist:'||id,'true',id,4 FROM ids",
        params![PROVIDER.as_str(), REGION, CATALOG_PLAYLIST_LIMIT],
    ).unwrap();
    for outside in ["liked", "album:inside", "collections:user"] {
        old.save_music_snapshot(PROVIDER, None, REGION, outside, &true)
            .unwrap();
    }
    let store = Store::open(directory.path()).unwrap();
    let contains = |slot| {
        store
            .music_snapshot::<bool>(PROVIDER, None, REGION, slot)
            .unwrap()
            .is_some()
    };
    assert!(!contains("playlist:1"));
    assert!(contains("playlist:2"));
    let generation = store.catalog_generation().unwrap();
    assert!(matches!(
        store
            .save_catalog_snapshot(PROVIDER, None, REGION, "playlist:fresh", &true, generation)
            .unwrap(),
        CatalogSave::Stored { .. }
    ));
    assert!(!contains("playlist:2"));
    assert!(contains("playlist:3"));
    assert!(contains("playlist:fresh"));
    trim_catalog_snapshots(&store.connect().unwrap(), CATALOG_PLAYLIST_SLOTS, 50, 5).unwrap();
    assert!(contains("playlist:fresh"));
    assert!(!contains("playlist:257"));
    assert!(contains("liked"));
    assert!(contains("album:inside"));
    assert!(contains("collections:user"));
    assert!(store.local_playlist_exists(local).unwrap());
}

#[test]
fn clearing_catalog_snapshots_rejects_old_writes_and_keeps_profile_records() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let account = connect(&store, "keep");
    let local = store.create_local_playlist("Keep playlist", &[]).unwrap();
    let object = recording();
    let generation = store.catalog_generation().unwrap();
    for slot in [
        "track:42:71",
        "album:42",
        "artist:14",
        "genre:rock",
        "playlist:owner:42",
    ] {
        assert!(matches!(
            store
                .save_catalog_snapshot(PROVIDER, Some(&account), REGION, slot, &"old", generation)
                .unwrap(),
            CatalogSave::Stored { .. }
        ));
    }
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&account), REGION, "liked", &"keep")
            .unwrap()
    );
    assert!(store.claim_music_match(REGION, &object, 1, 60).unwrap());
    store
        .save_music_match(REGION, std::slice::from_ref(&object), 60, 100, &"verified")
        .unwrap();

    let (count, next) = store.clear_catalog_snapshots().unwrap();
    assert_eq!(count, 5);
    assert_eq!(next, generation + 1);
    for slot in ["track:42:71", "playlist:owner:42"] {
        assert!(
            store
                .music_snapshot::<String>(PROVIDER, Some(&account), REGION, slot)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            store
                .save_catalog_snapshot(PROVIDER, Some(&account), REGION, slot, &"late", generation)
                .unwrap(),
            CatalogSave::CacheCleared
        ));
    }
    assert_eq!(
        store
            .music_snapshot::<String>(PROVIDER, Some(&account), REGION, "liked")
            .unwrap()
            .as_deref(),
        Some("keep")
    );
    assert_eq!(
        store
            .music_match::<String>(REGION, &object)
            .unwrap()
            .as_deref(),
        Some("verified")
    );
    assert_eq!(
        store.account(PROVIDER, "keep").unwrap(),
        Some(account.clone())
    );
    assert!(store.local_playlist(local).unwrap().is_some());
    assert!(matches!(
        store
            .save_catalog_snapshot(
                PROVIDER,
                Some(&account),
                REGION,
                "playlist:owner:42",
                &"new",
                next
            )
            .unwrap(),
        CatalogSave::Stored { .. }
    ));
}

#[test]
fn playback_uses_confirmed_recordings_for_the_current_connected_profile() {
    use crate::{
        music::sound::{AlternateStream, confirmed_streams},
        playlist::PlaylistKey,
    };

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let region = crate::music::region();
    let source = ObjectRef {
        provider: ProviderId::Spotify,
        kind: ObjectKind::Track,
        id: "69kOkLUCkxIZYexIgSG8rq".into(),
    };
    let track = PlaylistTrack {
        id: source.id.clone(),
        title: "Track".into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: None,
        artwork: None,
        added: None,
        duration: Some(180),
        media: Some(Media::Provider {
            provider: source.provider,
            id: source.id.clone(),
        }),
    };
    let playlist = PlaylistKey::Source {
        provider: source.provider,
        profile: Some("spotify-listener".into()),
        id: "liked".into(),
    };
    let target = recording();
    let confirmed = ConfirmedLink {
        platform: target.provider.as_str().into(),
        id: target.id.clone(),
        url: target.url().unwrap(),
        evidence: "ISRC".into(),
        checked_at: 1,
    };
    assert!(store.claim_music_match(&region, &source, 0, 1).unwrap());
    store
        .save_music_match(
            &region,
            &[source, target.clone()],
            1,
            2,
            &serde_json::json!({ "links": [confirmed] }),
        )
        .unwrap();
    assert!(
        confirmed_streams(&store, &playlist, &track)
            .unwrap()
            .is_empty()
    );
    for profile in ["first", "second"] {
        connect(&store, profile);
        assert_eq!(
            confirmed_streams(&store, &playlist, &track).unwrap(),
            vec![AlternateStream {
                provider: PROVIDER,
                profile: profile.into(),
                id: target.id.clone(),
                evidence: "Подтверждённая музыкальная ссылка",
            }]
        );
    }
}

#[test]
fn library_sync_publishes_only_the_latest_complete_binding() {
    use std::sync::atomic::AtomicBool;

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let account = connect(&store, "A");
    let start = || {
        store
            .begin_library_sync(&account, REGION, "playlists")
            .unwrap()
            .unwrap()
    };
    let snapshot = || {
        store
            .music_snapshot::<Collection>(PROVIDER, Some(&account), REGION, "playlists")
            .unwrap()
    };
    let cards = |ids: &[&str]| {
        Collection::Playlists(
            ids.iter()
                .map(|id| HomeItem {
                    id: (*id).into(),
                    title: (*id).into(),
                    subtitle: String::new(),
                    artwork: None,
                    url: None,
                })
                .collect(),
        )
    };
    let running = AtomicBool::new(false);
    let full = cards(&["A", "B"]);
    assert!(
        start()
            .publish_collection(&mut full.clone(), 1, &running)
            .unwrap()
    );
    let old = start();
    let current = start();
    assert!(!old.revoke().unwrap());
    assert!(
        !old.publish_collection(&mut cards(&["A"]), 2, &running)
            .unwrap()
    );
    assert!(
        !current
            .publish_collection(&mut cards(&["A"]), 3, &AtomicBool::new(true))
            .unwrap()
    );
    assert!(
        start()
            .publish_collection(&mut cards(&["A", ""]), 4, &running)
            .is_err()
    );
    assert_eq!(snapshot(), Some(full));
    let pending = start();
    let next = connect(&store, "B");
    assert!(!pending.revoke().unwrap());
    assert!(
        !pending
            .publish_collection(&mut cards(&[]), 5, &running)
            .unwrap()
    );
    let b = store
        .begin_library_sync(&next, REGION, "playlists")
        .unwrap()
        .unwrap();
    assert!(
        b.publish_collection(&mut cards(&["X"]), 6, &running)
            .unwrap()
    );
    assert!(!store.forget_music_account(&account).unwrap());
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&next), REGION, "playlists")
            .unwrap(),
        Some(cards(&["X"]))
    );
    assert!(store.forget_music_account(&next).unwrap());
    let count = |profile: &str| {
        store.connect().unwrap().query_row(
        "SELECT count(*) FROM staged_item JOIN sync_generation USING(scope_id) WHERE profile_id=?1", [profile], |row| row.get::<_,i64>(0)
    ).unwrap()
    };
    assert_eq!((count("A"), count("B")), (2, 0));
}

#[test]
fn collections_playlists_and_music_pages_survive_restart_within_their_scope() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let account = connect(&store, "listener");
    let track = PlaylistTrack {
        id: "42:71".into(),
        title: "Track".into(),
        artist: "Joey Valence & Brae, JPEGMAFIA".into(),
        artists: vec!["Joey Valence & Brae".into(), "JPEGMAFIA".into()],
        artist_credits: vec![
            ArtistCredit::from_catalog("Joey Valence & Brae".into(), PROVIDER, Some("7".into())),
            ArtistCredit::from_catalog("JPEGMAFIA".into(), PROVIDER, None),
        ],
        album_ref: ObjectRef::native(PROVIDER, ObjectKind::Album, "71".into()),
        album: Some("Album".into()),
        artwork: None,
        added: None,
        duration: Some(180),
        media: Some(Media::Provider {
            provider: PROVIDER,
            id: "42:71".into(),
        }),
    };
    let liked = Collection::Liked(vec![track.clone()]);
    let playlists = Collection::Playlists(vec![HomeItem {
        id: "playlist:121:3".into(),
        title: "Saved selection".into(),
        subtitle: "Playlist".into(),
        url: None,
        artwork: None,
    }]);
    let playlist = Playlist {
        name: "Saved selection".into(),
        owner: None,
        artwork: None,
        link: None,
        source_revision: None,
        tracks: vec![track.clone()],
    };
    let mut repeated = playlist.clone();
    let mut second = track.clone();
    second.id = "43:72".into();
    repeated.tracks.extend([second, track.clone()]);
    let sync = store
        .begin_library_sync(&account, REGION, "playlist:repeat")
        .unwrap()
        .unwrap();
    assert!(matches!(
        sync.publish_playlist(
            &repeated,
            store.catalog_generation().unwrap(),
            &std::sync::atomic::AtomicBool::new(false)
        )
        .unwrap(),
        CatalogSave::Stored { .. }
    ));
    let ids: String = store.connect().unwrap().query_row(
        "SELECT group_concat(native_id, ',') FROM (SELECT native_id FROM remote_membership WHERE slot='playlist:repeat' ORDER BY ordinal)",
        [], |row|row.get(0)
    ).unwrap();
    assert_eq!(ids, "42:71,43:72,42:71");
    let mut page = MusicPage::new(recording(), track.title.clone());
    page.artist_credits.clone_from(&track.artist_credits);
    page.album_ref.clone_from(&track.album_ref);
    page.tracks.push(track);
    let playlist_slot = "playlist:121:3";
    let track_slot = "track:42:71";
    for (slot, value) in [("liked", &liked), ("playlists", &playlists)] {
        assert!(
            store
                .save_music_snapshot(PROVIDER, Some(&account), REGION, slot, value)
                .unwrap()
        );
    }
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&account), REGION, playlist_slot, &playlist)
            .unwrap()
    );
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&account), REGION, track_slot, &page)
            .unwrap()
    );
    drop(store);

    let store = Store::open(directory.path()).unwrap();
    let restored = store.account(PROVIDER, "listener").unwrap().unwrap();
    assert_eq!(restored, account);
    for (slot, value) in [("liked", liked), ("playlists", playlists)] {
        assert_eq!(
            store
                .music_snapshot(PROVIDER, Some(&restored), REGION, slot)
                .unwrap(),
            Some(value)
        );
    }
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&restored), REGION, playlist_slot)
            .unwrap(),
        Some(playlist)
    );
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&restored), REGION, track_slot)
            .unwrap(),
        Some(page)
    );
    assert!(
        store
            .music_snapshot::<MusicPage>(PROVIDER, Some(&restored), "US", track_slot)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .music_snapshot::<MusicPage>(PROVIDER, None, REGION, track_slot)
            .unwrap()
            .is_none()
    );
}

#[test]
fn disconnected_account_loses_all_regions_and_stale_access_cannot_write_or_purge() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let old = connect(&store, "listener");
    let first = Collection::Liked(Vec::new());
    for region in [REGION, "US"] {
        assert!(
            store
                .save_music_snapshot(PROVIDER, Some(&old), region, "liked", &first)
                .unwrap()
        );
    }

    let other = connect(&store, "other");
    assert!(
        store
            .music_snapshot::<Collection>(PROVIDER, Some(&other), REGION, "liked")
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .music_snapshot::<Collection>(PROVIDER, Some(&old), REGION, "liked")
            .unwrap()
            .is_none()
    );
    assert!(
        !store
            .save_music_snapshot(PROVIDER, Some(&old), REGION, "liked", &first)
            .unwrap()
    );
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&other), REGION, "liked", &first)
            .unwrap()
    );

    let current = connect(&store, "listener");
    assert!(!store.forget_music_account(&old).unwrap());
    assert!(
        store
            .music_snapshot::<Collection>(PROVIDER, Some(&old), REGION, "liked")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&current), REGION, "liked")
            .unwrap(),
        Some(first.clone())
    );
    assert!(
        store
            .disconnect_account(PROVIDER, &current.profile.id, || Some(()))
            .unwrap()
            .is_some()
    );
    let reconnected = connect(&store, "listener");
    for region in [REGION, "US"] {
        assert!(
            store
                .music_snapshot::<Collection>(PROVIDER, Some(&reconnected), region, "liked")
                .unwrap()
                .is_none()
        );
    }
    assert!(
        !store
            .save_music_snapshot(PROVIDER, Some(&current), REGION, "liked", &first)
            .unwrap()
    );
    let other = connect(&store, "other");
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&other), REGION, "liked")
            .unwrap(),
        Some(first)
    );
}

#[test]
fn match_lease_survives_restart_and_positive_aliases_stay_in_one_region() {
    let directory = tempfile::tempdir().unwrap();
    let source = recording();
    let alias = ObjectRef {
        provider: ProviderId::Spotify,
        kind: ObjectKind::Track,
        id: "75UGzVK6Obcgg4TToPEJHk".into(),
    };
    let result = vec![ConfirmedLink {
        platform: alias.provider.as_str().into(),
        id: alias.id.clone(),
        url: alias.url().unwrap(),
        evidence: "ISRC".into(),
        checked_at: 100,
    }];
    let objects = [source, alias];
    let [source, alias] = &objects;
    let now = crate::music::now();
    let first = now + 20;
    let second = now + 30;
    let third = now + 2000;
    let store = Store::open(directory.path()).unwrap();
    assert!(store.claim_music_match(REGION, source, now, first).unwrap());
    drop(store);

    let store = Store::open(directory.path()).unwrap();
    assert!(
        !store
            .claim_music_match(REGION, source, first - 1, second)
            .unwrap()
    );
    assert!(
        store
            .claim_music_match(REGION, source, first, second)
            .unwrap()
    );
    assert!(
        store
            .claim_music_match("US", source, first, second)
            .unwrap()
    );
    store
        .save_music_match(REGION, &objects, first, u64::MAX, &result)
        .unwrap();
    for object in &objects {
        assert!(
            store
                .music_match::<Vec<ConfirmedLink>>(REGION, object)
                .unwrap()
                .is_none()
        );
    }

    store
        .save_music_match(REGION, &objects, second, u64::MAX, &result)
        .unwrap();
    drop(store);
    let store = Store::open(directory.path()).unwrap();
    for object in &objects {
        assert_eq!(
            store.music_match(REGION, object).unwrap(),
            Some(result.clone())
        );
        assert!(
            !store
                .claim_music_match(REGION, object, third - 1000, third)
                .unwrap()
        );
        assert!(
            store
                .music_match::<Vec<ConfirmedLink>>("US", object)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        store
            .claim_music_match("US", alias, third - 1000, third)
            .unwrap()
    );
    assert!(
        store
            .reopen_completed_music_match(REGION, source, ProviderId::Spotify, third)
            .unwrap()
    );
    assert!(
        !store
            .reopen_completed_music_match(REGION, source, ProviderId::Spotify, third + 1)
            .unwrap()
    );
    assert_eq!(store.music_match(REGION, source).unwrap(), Some(result));
    store
        .save_music_match(
            REGION,
            &objects,
            third,
            u64::MAX,
            &serde_json::json!({"links": [{"platform": "spotify"}]}),
        )
        .unwrap();
    assert!(
        !store
            .reopen_completed_music_match(REGION, source, ProviderId::Spotify, third + 1)
            .unwrap()
    );
}

#[test]
fn confirmed_revocation_blocks_an_in_flight_success_until_credentials_change() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let previous = connect(&store, "listener");
    let data = Collection::Liked(Vec::new());
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&previous), REGION, "liked", &data)
            .unwrap()
    );
    assert!(store.forget_music_account(&previous).unwrap());
    assert!(!store.forget_music_account(&previous).unwrap());
    assert!(
        !store
            .save_music_snapshot(PROVIDER, Some(&previous), REGION, "liked", &data)
            .unwrap()
    );
    assert!(
        store
            .music_snapshot::<Collection>(PROVIDER, Some(&previous), REGION, "liked")
            .unwrap()
            .is_none()
    );
    let current = connect(&store, "listener");
    assert!(
        store
            .save_music_snapshot(PROVIDER, Some(&current), REGION, "liked", &data)
            .unwrap()
    );
    assert!(!store.forget_music_account(&previous).unwrap());
    assert_eq!(
        store
            .music_snapshot(PROVIDER, Some(&current), REGION, "liked")
            .unwrap(),
        Some(data)
    );
}
