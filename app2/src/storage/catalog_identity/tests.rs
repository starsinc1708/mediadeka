use std::{sync::Barrier, thread};

use super::*;
use crate::storage::{MIGRATIONS, Startup};

fn binding(
    provider: ProviderId,
    kind: ObjectKind,
    id: &str,
    profile: Option<&str>,
) -> CatalogBinding {
    CatalogBinding::new(
        ObjectRef::native(provider, kind, id.into()).unwrap(),
        profile.map(str::to_owned),
        None,
    )
    .unwrap()
}

#[test]
#[ignore = "checks a read-only SQLite snapshot from MEDIADEKA_CATALOG_LEGACY_PROFILE"]
fn migrates_an_isolated_copy_of_an_existing_profile() {
    let original_path = std::path::PathBuf::from(
        std::env::var_os("MEDIADEKA_CATALOG_LEGACY_PROFILE").expect("legacy profile directory"),
    )
    .join(crate::storage::DATABASE);
    let original =
        Connection::open_with_flags(original_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let before: i64 = original
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert!(before > 0 && before < MIGRATIONS.len() as i64);
    let counts = |database: &Connection| {
        database
            .query_row(
                "SELECT (SELECT count(*) FROM account), (SELECT count(*) FROM music_snapshot)",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .unwrap()
    };
    let expected = counts(&original);
    let isolated = tempfile::tempdir().unwrap();
    let copy = isolated.path().join(crate::storage::DATABASE);
    original
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    let reopened = Store::open(isolated.path()).unwrap();
    let migrated = reopened.connect().unwrap();
    let after: i64 = migrated
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(after, MIGRATIONS.len() as i64);
    assert_eq!(counts(&migrated), expected);
    assert_eq!(
        migrated
            .query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    let native = binding(ProviderId::YandexMusic, ObjectKind::Artist, "424243", None);
    let id = reopened.resolve_catalog_binding(&native).unwrap();
    assert_eq!(
        Store::open(isolated.path())
            .unwrap()
            .get_catalog_binding(&native)
            .unwrap(),
        Some(id)
    );
    println!(
        "Isolated profile: SQLite schema {before} → {after}, {} accounts and {} catalogue snapshots preserved",
        expected.0, expected.1
    );
}

#[test]
fn migration_preserves_guest_and_simultaneous_opens_share_a_native_id() {
    let directory = tempfile::tempdir().unwrap();
    let previous = Store::versioned_fixture(directory.path(), MIGRATIONS.len() - 1).unwrap();
    assert!(previous.use_guest(|| Some(())).unwrap());
    let upgraded = Store::open(directory.path()).unwrap();
    assert!(matches!(upgraded.startup().unwrap(), Startup::Guest));

    const CONCURRENT: usize = 8;
    let barrier = Barrier::new(CONCURRENT);
    let ids = thread::scope(|scope| {
        let handles: Vec<_> = (0..CONCURRENT)
            .map(|index| {
                let barrier = &barrier;
                let directory = directory.path();
                scope.spawn(move || {
                    barrier.wait();
                    let connection = Store::open(directory).unwrap();
                    let account = format!("profile-{index}");
                    let object = binding(
                        ProviderId::YandexMusic,
                        ObjectKind::Artist,
                        "404",
                        Some(&account),
                    );
                    connection.resolve_catalog_binding(&object).unwrap()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(ids.iter().all(|id| *id == ids[0]));
    assert_eq!(
        upgraded
            .catalog_entity(&ids[0])
            .unwrap()
            .unwrap()
            .bindings
            .len(),
        CONCURRENT
    );
    let public = binding(ProviderId::YandexMusic, ObjectKind::Artist, "404", None);
    assert_eq!(
        upgraded.get_catalog_binding(&public).unwrap().as_ref(),
        ids.first()
    );
    assert_eq!(upgraded.resolve_catalog_binding(&public).unwrap(), ids[0]);
}

#[test]
fn public_soundcloud_release_addresses_survive_reopen_and_merge() {
    const ORIGINAL: &str = "https://soundcloud.com/performer/sets/record";
    const RENAMED: &str = "https://soundcloud.com/performer/sets/new-record";
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let yandex = binding(ProviderId::YandexMusic, ObjectKind::Album, "9696", None);
    let canonical = store.resolve_catalog_binding(&yandex).unwrap();
    let soundcloud = |id, address: &str| {
        CatalogBinding::new(
            ObjectRef::native(ProviderId::SoundCloud, ObjectKind::Album, format!("{id}")).unwrap(),
            Some("former-profile".into()),
            Some(address.into()),
        )
        .unwrap()
    };
    let source = soundcloud(123, ORIGINAL);
    let previous = store.resolve_catalog_binding(&source).unwrap();
    assert_eq!(
        store
            .resolve_catalog_binding(&soundcloud(123, RENAMED))
            .unwrap(),
        previous
    );
    let generation = store.catalog_generation().unwrap();
    assert_eq!(
        store
            .confirm_catalog_bindings(&[source, yandex], generation)
            .unwrap(),
        Some(canonical.clone())
    );
    drop(store);

    let reopened = Store::open(directory.path()).unwrap();
    for address in [
        ORIGINAL.to_owned(),
        format!("{RENAMED}?utm_source=clipboard"),
    ] {
        let entity = reopened
            .catalog_by_address(&address, None)
            .unwrap()
            .unwrap();
        assert_eq!(entity.id, canonical);
        assert_eq!(entity.bindings.len(), 2);
    }
    assert!(
        reopened
            .catalog_by_address(&format!("{ORIGINAL}?secret_token=s-private"), None)
            .unwrap()
            .is_none()
    );
    let conflict = reopened
        .resolve_catalog_binding(&soundcloud(456, ORIGINAL))
        .unwrap();
    assert_ne!(conflict, canonical);
    assert!(
        reopened
            .catalog_by_address(ORIGINAL, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        reopened
            .catalog_by_address(RENAMED, None)
            .unwrap()
            .unwrap()
            .id,
        canonical
    );
}

#[test]
fn confirmed_merge_keeps_the_oldest_id_permanent_redirects_and_exact_preference() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let spotify = binding(
        ProviderId::Spotify,
        ObjectKind::Album,
        "4m2880jivSbbyEGAKfITCa",
        Some("spotify-profile"),
    );
    let yandex = binding(ProviderId::YandexMusic, ObjectKind::Album, "9696", None);
    let youtube = binding(
        ProviderId::YouTubeMusic,
        ObjectKind::Album,
        "MPRErelease",
        Some("youtube-profile"),
    );
    let first_id = store.resolve_catalog_binding(&spotify).unwrap();
    let second_id = store.resolve_catalog_binding(&yandex).unwrap();
    let third_id = store.resolve_catalog_binding(&youtube).unwrap();
    assert_ne!(first_id, second_id);
    assert_ne!(second_id, third_id);
    assert!(!store.set_catalog_preference(&first_id, &youtube).unwrap());
    assert!(store.set_catalog_preference(&third_id, &youtube).unwrap());

    let generation = store.catalog_generation().unwrap();
    assert_eq!(
        store
            .confirm_catalog_bindings(&[youtube.clone(), yandex.clone()], generation)
            .unwrap(),
        Some(second_id.clone())
    );
    assert_eq!(
        store
            .confirm_catalog_bindings(&[yandex, spotify.clone()], generation)
            .unwrap(),
        Some(first_id.clone())
    );

    let cached_generation = store.catalog_generation().unwrap();
    store.clear_catalog_snapshots().unwrap();
    let unconfirmed = binding(ProviderId::YandexMusic, ObjectKind::Album, "9697", None);
    assert!(
        store
            .confirm_catalog_bindings(&[spotify, unconfirmed.clone()], cached_generation)
            .unwrap()
            .is_none()
    );
    assert!(store.get_catalog_binding(&unconfirmed).unwrap().is_none());
    drop(store);

    let reopened = Store::open(directory.path()).unwrap();
    let canonical = reopened.catalog_entity(&first_id).unwrap().unwrap();
    assert_eq!(canonical.bindings.len(), 3);
    assert_eq!(canonical.preferred.as_ref(), Some(&youtube));
    assert_eq!(
        reopened.catalog_entity(&second_id).unwrap().as_ref(),
        Some(&canonical)
    );
    assert_eq!(
        reopened.catalog_entity(&third_id).unwrap().as_ref(),
        Some(&canonical)
    );
    assert_eq!(
        reopened.get_catalog_binding(&youtube).unwrap(),
        Some(first_id)
    );
}

#[test]
fn jellyfin_addresses_and_native_ids_resolve_within_the_verified_server_and_profile() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let compact = "abcdef0123456789abcdef0123456789";
    let dashed = "ABCDEF01-2345-6789-ABCD-EF0123456789";
    let first_user = "https://jellyfin.example:8443/media/#11111111111111111111111111111111";
    let other_user = "https://jellyfin.example:8443/media/#22222222222222222222222222222222";
    let other_server = "https://other.example:8443/media/#11111111111111111111111111111111";
    let first = binding(
        ProviderId::Jellyfin,
        ObjectKind::Artist,
        compact,
        Some(first_user),
    );
    let first_id = store.resolve_catalog_binding(&first).unwrap();
    let alias = binding(
        ProviderId::Jellyfin,
        ObjectKind::Artist,
        dashed,
        Some(first_user),
    );
    assert_eq!(store.resolve_catalog_binding(&alias).unwrap(), first_id);
    assert_eq!(
        store.catalog_entity(&first_id).unwrap().unwrap().bindings,
        std::slice::from_ref(&first)
    );
    let other = binding(
        ProviderId::Jellyfin,
        ObjectKind::Artist,
        compact,
        Some(other_user),
    );
    let other_user_id = store.resolve_catalog_binding(&other).unwrap();
    let other = binding(
        ProviderId::Jellyfin,
        ObjectKind::Artist,
        compact,
        Some(other_server),
    );
    let other_server_id = store.resolve_catalog_binding(&other).unwrap();
    assert_ne!(first_id, other_user_id);
    assert_ne!(other_server_id, other_user_id);
    assert_ne!(first_id, other_server_id);
    let scoped = |id, profile| {
        store
            .catalog_by_address(id, profile)
            .unwrap()
            .map(|entry| entry.id)
    };
    let first_address = first.address.as_deref().unwrap();
    let legacy =
        format!("https://jellyfin.example:8443/media/web/index.html#!/details?id={dashed}");
    assert_eq!(scoped(&legacy, Some(first_user)), Some(first_id));
    assert_eq!(scoped(first_address, Some(other_user)), Some(other_user_id));
    assert_eq!(scoped(first_address, Some(other_server)), None);
    assert_eq!(scoped(first_address, None), None);
    assert!(CatalogBinding::new(first.object, None, None).is_none());
}

#[test]
fn catalog_ids_decode_only_as_durable_lowercase_tokens() {
    const VALID: &str = "abcdef0123456789abcdef0123456789";
    let id = CatalogId::parse(VALID).unwrap();
    assert_eq!(id.as_str(), VALID);
    assert_eq!(
        serde_json::from_str::<CatalogId>(&format!("\"{VALID}\"")).unwrap(),
        id
    );
    for invalid in [
        "short",
        "abcdef0123456789abcdef012345678x",
        "ABCDEF0123456789abcdef0123456789",
    ] {
        assert!(CatalogId::parse(invalid).is_none());
        assert!(serde_json::from_str::<CatalogId>(&format!("\"{invalid}\"")).is_err());
    }
}

#[test]
fn opensubsonic_catalog_ids_are_private_to_each_profile() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::OpenSubsonic;
    let kind = ObjectKind::Album;
    let object = ObjectRef::native(provider, kind, "same-id".into()).unwrap();
    assert!(CatalogBinding::new(object, None, None).is_none());
    let first = binding(provider, kind, "same-id", Some("profile-one"));
    let second = binding(provider, kind, "same-id", Some("profile-two"));
    let first_id = store.resolve_catalog_binding(&first).unwrap();
    let second_id = store.resolve_catalog_binding(&second).unwrap();
    assert_ne!(first_id, second_id);
    assert_eq!(
        store.get_catalog_binding(&first).unwrap(),
        Some(first_id.clone())
    );
    assert_eq!(
        store.get_catalog_binding(&second).unwrap(),
        Some(second_id.clone())
    );
    assert_eq!(
        store.catalog_entity(&first_id).unwrap().unwrap().bindings,
        vec![first]
    );
    assert_eq!(
        store.catalog_entity(&second_id).unwrap().unwrap().bindings,
        vec![second]
    );
}

#[test]
fn adding_scoped_providers_keeps_existing_catalog_links_and_preference() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    db.execute_batch(MIGRATION).unwrap();
    db.execute_batch(
        "
        INSERT INTO catalog_entity (id, kind)
            VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'artist');
        INSERT INTO catalog_binding
            (binding_id, entity_id, kind, provider, object_id, native_key, identity_scope,
             profile_scope, address)
        VALUES (7, 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'artist', 'jellyfin',
            'abcdef0123456789abcdef0123456789', 'abcdef0123456789abcdef0123456789',
            'profile', 'profile', 'https://jellyfin.invalid/artist');
        INSERT INTO catalog_address VALUES ('https://jellyfin.invalid/artist', 7);
        INSERT INTO catalog_preference VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 7);
    ",
    )
    .unwrap();

    let migration = db.unchecked_transaction().unwrap();
    migration.execute_batch(SCOPED_PROVIDER_MIGRATION).unwrap();
    migration.commit().unwrap();

    let preserved: i64 = db
        .query_row(
            "SELECT count(*) FROM catalog_binding AS b
             JOIN catalog_address AS a USING (binding_id)
             JOIN catalog_preference AS p USING (binding_id)
             WHERE b.binding_id = 7 AND b.identity_scope = 'profile'
               AND a.address = b.address AND p.entity_id = b.entity_id",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(preserved, 1);
    let invalid = db.execute(
        "INSERT INTO catalog_binding
            (entity_id, kind, provider, object_id, native_key, identity_scope, profile_scope)
         VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'artist', 'opensubsonic', 'id', 'id', '', '')",
        [],
    );
    assert!(invalid.is_err());
}
