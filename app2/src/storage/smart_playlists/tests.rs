use super::*;
use crate::{
    playback::SoundSource,
    playlist::{Media, PlaylistKey, PlaylistTrack},
};

#[test]
fn smart_playlist_round_trips_updates_and_deletes_across_store_reopens() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let rules = SmartPlaylistRules {
        source: SmartSource::Provider(ProviderId::YandexMusic),
        artist: Some("  Ёлка  ".into()),
        history: SmartHistory::NoRecordWithin(SmartHistoryPeriod::Days30),
        liked: SmartLike::Liked,
        ..SmartPlaylistRules::default()
    };
    let row = store.create_smart_playlist("  Discover  ", &rules).unwrap();
    assert_eq!(row.name, "Discover");
    assert_eq!(row.rules.artist.as_deref(), Some("Ёлка"));
    drop(store);

    let store = Store::open(profile.path()).unwrap();
    assert_eq!(store.smart_playlists().unwrap(), vec![row.clone()]);
    assert!(matches!(
        store.update_smart_playlist(&row, " ", &rules),
        Err(StoreError::PlaylistInput(_))
    ));
    assert_eq!(store.smart_playlist(row.id).unwrap(), Some(row.clone()));
    let edited = store
        .update_smart_playlist(&row, "Recent", &SmartPlaylistRules::default())
        .unwrap()
        .unwrap();
    assert_eq!(edited.id, row.id);
    assert_eq!(store.smart_playlist(row.id).unwrap(), Some(edited.clone()));
    assert!(store.delete_smart_playlist(&edited).unwrap());
    assert!(!store.delete_smart_playlist(&edited).unwrap());
    assert!(store.smart_playlists().unwrap().is_empty());
}

#[test]
fn migration_refuses_open_legacy_database_and_fences_old_statements_after_upgrade() {
    let profile = tempfile::tempdir().unwrap();
    let legacy_schema = usize::try_from(ACCOUNT_BINDING_SCHEMA_VERSION - 1).unwrap();
    assert_eq!(
        super::super::MIGRATIONS[legacy_schema],
        &[ACCOUNT_BINDING_MIGRATION]
    );
    let old_store = Store::versioned_fixture(profile.path(), legacy_schema).unwrap();
    let mut legacy = old_store.connect().unwrap();
    legacy.pragma_update(None, "journal_mode", "WAL").unwrap();
    let dynamic =
        r#"{"source":{"provider":"spotify"},"artist":null,"history":"any","liked":"any"}"#;
    legacy.execute(
        "INSERT INTO smart_playlist (id, name, rules_version, rules) VALUES (10, 'Legacy', 1, ?1), (12, 'Deleted', 1, ?1)",
        [dynamic],
    ).unwrap();
    legacy
        .execute("DELETE FROM smart_playlist WHERE id = 12", [])
        .unwrap();
    legacy
        .execute(
            "INSERT INTO local_playlist (id, name) VALUES (3, 'Local')",
            [],
        )
        .unwrap();

    let read = legacy.transaction().unwrap();
    let version = || {
        read.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(version(), ACCOUNT_BINDING_SCHEMA_VERSION - 1);
    assert!(matches!(
        Store::open(profile.path()),
        Err(StoreError::ProfileBusy)
    ));
    assert_eq!(version(), ACCOUNT_BINDING_SCHEMA_VERSION - 1);
    read.commit().unwrap();
    drop(legacy);

    let store = Store::open(profile.path()).unwrap();
    let previous = store.smart_playlist(10).unwrap().unwrap();
    assert_eq!(
        previous.rules.source,
        SmartSource::Provider(ProviderId::Spotify)
    );
    let reopened = Store::open(profile.path()).unwrap();
    assert_eq!(reopened.smart_playlist(10).unwrap(), Some(previous.clone()));
    let exact = SmartPlaylistRules {
        source: SmartSource::Account {
            provider: ProviderId::Spotify,
            profile_id: "first".into(),
        },
        ..previous.rules.clone()
    };
    let binding = reopened
        .update_smart_playlist(&previous, "Bound", &exact)
        .unwrap()
        .unwrap();
    assert_eq!(binding.id, 10);
    let created = reopened.create_smart_playlist("Next", &exact).unwrap();
    assert!(created.id > 12);
    let renamed = reopened
        .update_smart_playlist(&binding, "Renamed", &exact)
        .unwrap()
        .unwrap();
    assert!(
        reopened
            .update_smart_playlist(&previous, "Stale", &previous.rules)
            .is_err()
    );
    assert!(
        reopened
            .update_smart_playlist(&renamed, "Downgrade", &previous.rules)
            .is_err()
    );
    assert!(reopened.delete_smart_playlist(&binding).is_err());

    let mut legacy = old_store.connect().unwrap();
    assert!(
        legacy
            .prepare("SELECT id, name, rules_version, rules FROM smart_playlist ORDER BY id")
            .is_err()
    );
    for sql in [
        "UPDATE smart_playlist SET name = 'Old edit', rules = '{}' WHERE id = 10 AND rules_version = 1",
        "INSERT INTO smart_playlist (name, rules_version, rules) VALUES ('Old create', 1, '{}')",
        "DELETE FROM smart_playlist WHERE id = 10",
    ] {
        assert!(legacy.execute(sql, []).is_err());
    }
    let replace = legacy
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(
        replace
            .execute_batch("DELETE FROM local_playlist; DELETE FROM smart_playlist;")
            .is_err()
    );
    drop(replace);
    assert_eq!(
        legacy
            .query_row(
                "SELECT rules FROM smart_playlist_rule WHERE id = 10",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        serde_json::to_string(&exact).unwrap(),
    );
    assert_eq!(
        reopened.smart_playlists().unwrap(),
        vec![created, renamed.clone()]
    );
    assert_eq!(reopened.local_playlist(3).unwrap().unwrap().name, "Local");
    assert!(reopened.delete_smart_playlist(&renamed).unwrap());
}

#[test]
fn unknown_stored_version_is_neither_loaded_nor_mutated() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let saved = store
        .create_smart_playlist("Rule", &SmartPlaylistRules::default())
        .unwrap();
    let connection = store.connect().unwrap();
    assert!(
        connection
            .execute("UPDATE smart_playlist_rule SET rules_version = 3", [])
            .is_err()
    );
    connection
        .pragma_update(None, "ignore_check_constraints", true)
        .unwrap();
    connection
        .execute("UPDATE smart_playlist_rule SET rules_version = 3", [])
        .unwrap();
    assert!(matches!(
        store.smart_playlist(saved.id),
        Err(StoreError::InvalidData)
    ));
    assert!(matches!(
        store.update_smart_playlist(&saved, "Edit", &saved.rules),
        Err(StoreError::InvalidData)
    ));
    assert!(matches!(
        store.delete_smart_playlist(&saved),
        Err(StoreError::InvalidData)
    ));
    let version = connection
        .query_row("SELECT rules_version FROM smart_playlist_rule", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap();
    assert_eq!(version, 3);
}

#[test]
fn facts_read_only_confirmed_changes_for_current_unrevoked_profile() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute_batch(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
            VALUES ('jellyfin', 'active', 'Active', '{}', 'live'),
                   ('jellyfin', 'other', 'Other', '{}', 'old');
         INSERT INTO account_source VALUES ('jellyfin', 'active');
         INSERT INTO liked_remote_change
            (provider, profile_id, track_id, written_at_ms, payload, state)
            VALUES ('jellyfin', 'active', 'shared-id', 1, NULL, 1),
                   ('jellyfin', 'active', 'pending', 2, '{}', 0),
                   ('jellyfin', 'other', 'shared-id', 3, '{}', 1);",
        )
        .unwrap();
    let rules = SmartPlaylistRules {
        liked: SmartLike::NotLiked,
        ..SmartPlaylistRules::default()
    };
    let facts = SmartPlaylistFacts::read_at(&store, &rules, 0).unwrap();
    let identity = LikeIdentity {
        provider: Some(ProviderId::Jellyfin),
        profile: Some("active".into()),
        id: "shared-id".into(),
    };
    assert_eq!(
        facts
            .active_profiles
            .get(&ProviderId::Jellyfin)
            .map(String::as_str),
        Some("active")
    );
    assert_eq!(facts.remote_likes, HashMap::from([(identity, false)]));

    connection
        .execute(
            "INSERT INTO music_revoked VALUES ('jellyfin', 'active', 'live')",
            [],
        )
        .unwrap();
    let facts = SmartPlaylistFacts::read_at(&store, &rules, 0).unwrap();
    assert!(facts.active_profiles.is_empty());
    assert!(facts.remote_likes.is_empty());
}

#[test]
fn stored_starts_use_original_track_identity_and_ignore_unknown_legacy_rows() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let key = PlaylistKey::Local(42);
    let recording = |id: &str| PlaylistTrack {
        id: id.into(),
        title: "Test".into(),
        artist: String::new(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media: Some(Media::File("test.flac".into())),
    };
    store
        .record_history(&key, &recording("canonical.flac"), SoundSource::LocalFile)
        .unwrap();
    store
        .record_history(
            &key,
            &recording("missing:test.flac"),
            SoundSource::LocalFile,
        )
        .unwrap();
    let legacy = PlaylistTrack {
        media: None,
        ..recording("canonical.flac")
    };
    store
        .record_history(&key, &legacy, SoundSource::LocalFile)
        .unwrap();
    store
        .connect()
        .unwrap()
        .execute("UPDATE listening_history SET started = 99 + id", [])
        .unwrap();
    let rules = SmartPlaylistRules {
        history: SmartHistory::PlayedWithin(SmartHistoryPeriod::Days7),
        ..SmartPlaylistRules::default()
    };
    let facts = SmartPlaylistFacts::read_at(&store, &rules, 103).unwrap();
    assert_eq!(
        facts.latest_starts,
        HashMap::from([(
            LikeIdentity {
                provider: None,
                profile: None,
                id: "canonical.flac".into()
            },
            100,
        )])
    );
}
