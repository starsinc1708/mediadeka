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
        store.update_smart_playlist(row.id, " ", &rules),
        Err(StoreError::PlaylistInput(_))
    ));
    assert_eq!(store.smart_playlist(row.id).unwrap(), Some(row.clone()));
    let edited = store
        .update_smart_playlist(row.id, "Recent", &SmartPlaylistRules::default())
        .unwrap()
        .unwrap();
    assert_eq!(edited.id, row.id);
    assert_eq!(store.smart_playlist(row.id).unwrap(), Some(edited));
    assert!(store.delete_smart_playlist(row.id).unwrap());
    assert!(!store.delete_smart_playlist(row.id).unwrap());
    assert!(store.smart_playlists().unwrap().is_empty());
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

#[test]
fn v1_rules_without_source_profile_stay_unbound_until_explicitly_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let rules = SmartPlaylistRules {
        source: SmartSource::Provider(ProviderId::YandexMusic),
        ..Default::default()
    };
    let mut legacy_json = serde_json::to_value(&rules).unwrap();
    legacy_json.as_object_mut().unwrap().remove("offline_only");
    let old = store.create_smart_playlist("Old", &rules).unwrap();
    let connection = store.connect().unwrap();
    connection
        .execute(
            "UPDATE smart_playlist SET rules = ?1 WHERE id = ?2",
            params![legacy_json.to_string(), old.id],
        )
        .unwrap();
    let legacy = store.smart_playlist(old.id).unwrap().unwrap();
    assert!(legacy.rules.has_legacy_source());
    assert_eq!(legacy.rules, rules);
    let renamed = store
        .update_smart_playlist(old.id, "Rename", &legacy.rules)
        .unwrap()
        .unwrap();
    assert!(renamed.rules.has_legacy_source());

    let invalid = SmartPlaylistRules {
        source: SmartSource::Any,
        source_profile: Some("nonempty".into()),
        ..Default::default()
    };
    assert!(matches!(
        store.update_smart_playlist(old.id, "Invalid", &invalid),
        Err(StoreError::InvalidData)
    ));
    let bound = SmartPlaylistRules {
        source_profile: Some("saved-profile".into()),
        ..rules
    };
    let edited = store
        .update_smart_playlist(old.id, "Rebound", &bound)
        .unwrap()
        .unwrap();
    assert_eq!(
        edited.rules.bound_source(),
        Some((ProviderId::YandexMusic, "saved-profile"))
    );
    assert!(!edited.rules.has_legacy_source());
}
