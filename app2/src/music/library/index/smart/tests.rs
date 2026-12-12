use crate::{
    playlist::{PlaylistKey, PlaylistTrack},
    providers::ProviderId,
    storage::SmartHistoryPeriod,
};

use super::super::{LIBRARY_PAGE_SIZE, remote_liked_track};
use super::*;

fn track(id: &str, title: &str, artist: &str, media: Option<Media>) -> PlaylistTrack {
    PlaylistTrack {
        id: id.into(),
        title: title.into(),
        artist: artist.into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media,
    }
}

fn local(id: &str, title: &str, artist: &str) -> Entry {
    Entry::track(
        Scope::Local,
        PlaylistKey::Local(42),
        track(id, title, artist, Some(Media::File(id.into()))),
        false,
    )
}

fn remote(provider: ProviderId, profile: &str, id: &str, artist: &str) -> Entry {
    remote_liked_track(
        Scope::Provider {
            provider,
            profile: profile.into(),
        },
        provider,
        profile,
        track(
            id,
            "Remote",
            artist,
            Some(Media::Provider {
                provider,
                id: id.into(),
            }),
        ),
    )
}

#[test]
fn smart_playlist_reports_unavailable_service_and_follows_active_account_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let provider = ProviderId::Spotify;
    let rules = SmartPlaylistRules {
        source: SmartSource::Provider(provider),
        ..Default::default()
    };
    let id = store
        .create_smart_playlist("By service", &rules)
        .unwrap()
        .id;
    let first = store
        .create_smart_playlist(
            "By exact account",
            &SmartPlaylistRules {
                source: SmartSource::Account {
                    provider,
                    profile_id: "first".into(),
                },
                ..Default::default()
            },
        )
        .unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let saved = store.smart_playlist(id).unwrap().unwrap();
    assert_eq!(saved.rules, rules);
    let entries: Arc<[Entry]> = Arc::from([
        remote(provider, "first", "same-id", "First artist"),
        remote(provider, "second", "same-id", "Second artist"),
    ]);
    let projection = |rules: &SmartPlaylistRules| {
        LibraryGeneration::new_smart(
            &store,
            [entries.clone()],
            &MatchLinks::default(),
            &BTreeMap::new(),
            rules,
            "",
            LibrarySort::Title,
        )
        .unwrap()
    };
    assert_eq!(store.smart_playlist(first.id).unwrap(), Some(first.clone()));
    let assert_unavailable = |rules: &SmartPlaylistRules| {
        let disconnected = projection(rules);
        assert!(disconnected.smart_source_unavailable());
        assert_eq!(disconnected.total, 0);
    };
    assert_unavailable(&first.rules);
    let disconnected = projection(&saved.rules);
    assert!(disconnected.smart_source_unavailable());
    assert_eq!(disconnected.total, 0);

    let connection = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES ('spotify', 'first', 'First', '{}', 'stub-1'),
                    ('spotify', 'second', 'Second', '{}', 'stub-2');
             INSERT INTO account_source VALUES ('spotify', 'first');",
        )
        .unwrap();
    let assert_profile = |rules, expected: &str| {
        let current = projection(rules);
        assert!(!current.smart_source_unavailable());
        assert_eq!(current.total, 1);
        assert_eq!(
            current.window(0..1).unwrap()[0].entry(&[]).key.0,
            Scope::Provider {
                provider,
                profile: expected.into(),
            }
        );
    };
    assert_profile(&saved.rules, "first");
    assert_profile(&first.rules, "first");
    connection
        .execute(
            "UPDATE account_source SET profile_id = 'second' WHERE provider = 'spotify'",
            [],
        )
        .unwrap();
    assert_profile(&saved.rules, "second");
    assert_unavailable(&first.rules);
    connection
        .execute(
            "INSERT INTO music_revoked VALUES ('spotify', 'second', 'stub-2')",
            [],
        )
        .unwrap();
    let revoked = projection(&saved.rules);
    assert!(revoked.smart_source_unavailable());
    assert_eq!(revoked.total, 0);
    connection
        .execute(
            "UPDATE account_source SET profile_id = 'first' WHERE provider = 'spotify'",
            [],
        )
        .unwrap();
    assert_profile(&saved.rules, "first");
    assert_profile(&first.rules, "first");
    connection
        .execute_batch("INSERT INTO music_revoked VALUES ('spotify', 'first', 'stub-1');")
        .unwrap();
    assert_unavailable(&first.rules);
    connection.execute_batch(
        "DELETE FROM music_revoked WHERE provider = 'spotify' AND profile_id = 'first';
         UPDATE account SET credential_ref = 'new' WHERE provider = 'spotify' AND profile_id = 'first';",
    ).unwrap();
    assert_profile(&first.rules, "first");
}

#[test]
fn smart_playlist_exact_offline_cache_requires_the_active_audio_owner() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let connection = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    connection
        .execute_batch(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
         VALUES ('spotify', 'first', 'First', '{}', 'stub-1'),
                ('spotify', 'second', 'Second', '{}', 'stub-2');
         INSERT INTO account_source VALUES ('spotify', 'first');",
        )
        .unwrap();
    let entry = remote(ProviderId::Spotify, "first", "same-id", "Artist");
    let identity = serde_json::to_string(&entry.identity().unwrap()).unwrap();
    let audio = profile.path().join("sound-cache");
    std::fs::create_dir_all(&audio).unwrap();
    std::fs::write(audio.join("audio-fixture"), b"cache").unwrap();
    connection.execute(
        "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, quality, audio_provider, audio_profile_id)
         VALUES (?1, 'audio-fixture', 5, 0, '{}', 'spotify', 'second')",
        [identity],
    ).unwrap();
    let entries: Arc<[Entry]> = Arc::from([entry]);
    let dynamic = SmartPlaylistRules {
        source: SmartSource::Provider(ProviderId::Spotify),
        offline_only: true,
        ..Default::default()
    };
    let exact = SmartPlaylistRules {
        source: SmartSource::Account {
            provider: ProviderId::Spotify,
            profile_id: "first".into(),
        },
        ..dynamic.clone()
    };
    let projection = |rules: &SmartPlaylistRules| {
        LibraryGeneration::new_smart(
            &store,
            [entries.clone()],
            &MatchLinks::default(),
            &BTreeMap::new(),
            rules,
            "",
            LibrarySort::Title,
        )
        .unwrap()
    };
    assert_eq!(projection(&dynamic).total, 1);
    assert_eq!(projection(&exact).total, 0);
    connection
        .execute(
            "UPDATE sound_cache SET audio_provider = NULL, audio_profile_id = NULL",
            [],
        )
        .unwrap();
    assert_eq!(projection(&exact).total, 0);

    connection
        .execute(
            "UPDATE sound_cache SET audio_provider = 'spotify', audio_profile_id = 'first'",
            [],
        )
        .unwrap();
    let visible = projection(&exact);
    assert_eq!(visible.total, 1);
    let cancelled = AtomicBool::new(false);
    assert!(visible.track_queue(None, &cancelled).unwrap().is_some());

    connection
        .execute("UPDATE sound_cache SET audio_profile_id = 'second'", [])
        .unwrap();
    assert!(visible.track_queue(None, &cancelled).unwrap().is_none());
    connection
        .execute_batch(
            "UPDATE sound_cache SET audio_profile_id = 'first';
         UPDATE account_source SET profile_id = 'second' WHERE provider = 'spotify';",
        )
        .unwrap();
    assert!(visible.track_queue(None, &cancelled).unwrap().is_none());
}

#[test]
fn smart_playlist_combines_alias_facts_and_keeps_source_artist_on_one_member() {
    let spotify = ProviderId::Spotify;
    let jellyfin = ProviderId::Jellyfin;
    let on_disk = local("record.flac", "Local", "Ёлка");
    let via_spotify = remote(spotify, "main", "spotify-id", "Other");
    let via_jellyfin = remote(jellyfin, "connected", "shared", "Other");
    let unrelated = remote(jellyfin, "inactive", "shared", "Ёлка");
    let key = on_disk.key.clone();
    let spotify_key = via_spotify.key.clone();
    let disk_id = on_disk.identity().unwrap();
    let spotify_id = via_spotify.identity().unwrap();
    let jellyfin_id = via_jellyfin.identity().unwrap();
    let inactive_id = unrelated.identity().unwrap();
    let entries = Arc::from([on_disk, via_spotify, unrelated]);
    let links = MatchLinks {
        choices: vec![
            (disk_id.clone(), spotify_id),
            (disk_id, jellyfin_id.clone()),
        ],
        ..MatchLinks::default()
    };
    let seconds = SmartHistoryPeriod::Days7.seconds();
    let facts = SmartPlaylistFacts {
        active_profiles: HashMap::from([(spotify, "main".into()), (jellyfin, "connected".into())]),
        latest_starts: HashMap::from([(jellyfin_id, 10), (inactive_id, seconds + 10)]),
        now: seconds + 10,
        ..SmartPlaylistFacts::default()
    };
    let mut rules = SmartPlaylistRules {
        source: SmartSource::Local,
        artist: Some("ЕЛКА".into()),
        history: SmartHistory::PlayedWithin(SmartHistoryPeriod::Days7),
        liked: SmartLike::Liked,
        ..SmartPlaylistRules::default()
    };
    let mut index = smart_index([Arc::clone(&entries)], &links, &BTreeMap::new(), &facts);
    assert_eq!(
        apply_rules(&mut index, &rules, &facts, &links),
        Some(seconds + 11)
    );
    let generation =
        LibraryGeneration::new(index, &[], None, "", false, LibrarySort::Title).unwrap();
    assert_eq!(generation.total, 1);
    assert_eq!(generation.anchor_rank(&spotify_key).unwrap(), Some(0));
    let page = generation.window(0..1).unwrap();
    let representative = page[0].entry(&[]);
    assert_eq!(representative.key, key);
    assert!(matches!(
        representative.action,
        EntryAction::Track(PlaylistKey::Local(42), _)
    ));
    assert_eq!(page[0].entries().count(), 2);

    rules.source = SmartSource::Provider(spotify);
    let mut index = smart_index([Arc::clone(&entries)], &links, &BTreeMap::new(), &facts);
    apply_rules(&mut index, &rules, &facts, &links);
    assert!(index.rows.is_empty());

    rules.source = SmartSource::Account {
        provider: spotify,
        profile_id: "main".into(),
    };
    rules.artist = Some("Other".into());
    let mut index = smart_index([Arc::clone(&entries)], &links, &BTreeMap::new(), &facts);
    apply_rules(&mut index, &rules, &facts, &links);
    assert!(index.rows.is_empty());

    rules.source = SmartSource::Local;
    rules.artist = Some("ЕЛКА".into());
    let expired = SmartPlaylistFacts {
        now: seconds + 11,
        ..facts
    };
    let mut index = smart_index([entries], &links, &BTreeMap::new(), &expired);
    apply_rules(&mut index, &rules, &expired, &links);
    assert!(index.rows.is_empty());
}

#[test]
fn smart_playlist_local_server_tracks_require_the_current_profile() {
    let saved = |provider: ProviderId, profile: Option<&str>, id: &str| {
        Entry::track(
            Scope::Local,
            PlaylistKey::Source {
                provider,
                profile: profile.map(str::to_owned),
                id: format!("track:{id}"),
            },
            track(
                id,
                "Saved",
                "Artist",
                Some(Media::Provider {
                    provider,
                    id: id.into(),
                }),
            ),
            true,
        )
    };
    let entries: Arc<[Entry]> = Arc::from([
        saved(ProviderId::Jellyfin, None, "unbound-jellyfin"),
        saved(ProviderId::OpenSubsonic, None, "unbound-opensubsonic"),
        saved(ProviderId::Jellyfin, Some("home"), "home-track"),
        saved(ProviderId::Jellyfin, Some("away"), "away-track"),
        saved(ProviderId::YouTubeMusic, None, "public-track"),
        local("original.flac", "Original", "Artist"),
    ]);
    let visible = |profile: Option<&str>| {
        let facts = SmartPlaylistFacts {
            active_profiles: profile
                .map(|profile| (ProviderId::Jellyfin, profile.to_owned()))
                .into_iter()
                .collect(),
            ..SmartPlaylistFacts::default()
        };
        let index = smart_index(
            [Arc::clone(&entries)],
            &MatchLinks::default(),
            &BTreeMap::new(),
            &facts,
        );
        let mut ids: Vec<_> = index
            .rows
            .iter()
            .flat_map(LibraryRow::entries)
            .map(|entry| entry.identity().unwrap().id)
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(
        visible(Some("home")),
        ["home-track", "original.flac", "public-track"]
    );
    assert_eq!(
        visible(Some("away")),
        ["away-track", "original.flac", "public-track"]
    );
    assert_eq!(visible(None), ["original.flac", "public-track"]);
}

#[test]
fn smart_playlist_matches_saved_guest_likes_and_confirmed_guest_starts() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let provider = ProviderId::YouTubeMusic;
    let key = PlaylistKey::Local(42);
    let id = "abcdefghijk";
    let recording = track(
        id,
        "Guest",
        "Public artist",
        Some(Media::Provider {
            provider,
            id: id.into(),
        }),
    );
    let identity = LikeIdentity::from_track(&key, &recording).unwrap();
    assert_eq!(identity.profile, None);
    store
        .set_local_like(
            &identity,
            &recording,
            true,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
    store
        .record_history(
            &key,
            &recording,
            crate::playback::SoundSource::Stream(provider),
        )
        .unwrap();
    let saved = store.local_liked_tracks().unwrap().pop().unwrap();
    let entries = Arc::from([Entry::track(Scope::Local, key, saved, true)]);
    let rules = SmartPlaylistRules {
        history: SmartHistory::PlayedWithin(SmartHistoryPeriod::Days7),
        liked: SmartLike::Liked,
        ..SmartPlaylistRules::default()
    };
    let generation = LibraryGeneration::new_smart(
        &store,
        [entries],
        &MatchLinks::default(),
        &BTreeMap::new(),
        &rules,
        "",
        LibrarySort::Title,
    )
    .unwrap();
    assert_eq!(generation.total, 1);
    assert!(generation.next_smart_refresh_at().is_some());
}

#[test]
fn smart_playlist_pages_known_no_record_and_excludes_unknown_identity() {
    let mut entries: Vec<_> = (0..259)
        .map(|number| {
            local(
                &format!("{number:03}.flac"),
                &format!("{number:03}"),
                "Érable",
            )
        })
        .collect();
    entries.push(Entry::track(
        Scope::Local,
        PlaylistKey::Local(42),
        track("missing:file", "000", "Érable", None),
        false,
    ));
    let entries: Arc<[Entry]> = entries.into();
    let links = MatchLinks::default();
    let rules = SmartPlaylistRules {
        artist: Some("ÉRABLE".into()),
        history: SmartHistory::NoRecordWithin(SmartHistoryPeriod::Days90),
        liked: SmartLike::NotLiked,
        ..SmartPlaylistRules::default()
    };
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let generation = LibraryGeneration::new_smart(
        &store,
        [entries],
        &links,
        &BTreeMap::new(),
        &rules,
        "",
        LibrarySort::Title,
    )
    .unwrap();
    assert_eq!(generation.next_smart_refresh_at(), None);
    assert_eq!(generation.total, 259);
    let first = generation.window(0..LIBRARY_PAGE_SIZE).unwrap();
    let second = generation
        .window(LIBRARY_PAGE_SIZE..2 * LIBRARY_PAGE_SIZE)
        .unwrap();
    assert_eq!(first.last().unwrap().entry(&[]).title, "127");
    assert_eq!(second.first().unwrap().entry(&[]).title, "128");
    assert_eq!(
        generation.anchor_rank(&second[0].entry(&[]).key).unwrap(),
        Some(128)
    );
}
