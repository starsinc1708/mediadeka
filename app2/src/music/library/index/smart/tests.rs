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
    let mut index = smart_index(
        [Arc::clone(&entries)],
        &links,
        &BTreeMap::new(),
        &facts,
        None,
    );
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
    let mut index = smart_index(
        [Arc::clone(&entries)],
        &links,
        &BTreeMap::new(),
        &facts,
        None,
    );
    apply_rules(&mut index, &rules, &facts, &links);
    assert!(index.rows.is_empty());

    rules.source = SmartSource::Local;
    let expired = SmartPlaylistFacts {
        now: seconds + 11,
        ..facts
    };
    let mut index = smart_index([entries], &links, &BTreeMap::new(), &expired, None);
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
            None,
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

#[test]
fn pinned_smart_playlist_uses_only_saved_profile_after_switch_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let connection = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES ('spotify', 'saved', 'Saved', '{}', 'stub-1'),
                    ('spotify', 'other', 'Other', '{}', 'stub-2'),
                    ('jellyfin', 'unrelated', 'Unrelated', '{}', 'stub-3');
             INSERT INTO account_source VALUES ('spotify', 'saved'), ('jellyfin', 'unrelated');",
        )
        .unwrap();
    let spotify = ProviderId::Spotify;
    let jellyfin = ProviderId::Jellyfin;
    let original = remote(spotify, "saved", "same-id", "Original");
    let other = remote(spotify, "other", "same-id", "Different account");
    let outside = remote(jellyfin, "unrelated", "outside", "Unrelated");
    let local = local("local.flac", "Local", "Local");
    let links = MatchLinks {
        choices: vec![
            (original.identity().unwrap(), outside.identity().unwrap()),
            (original.identity().unwrap(), local.identity().unwrap()),
        ],
        ..Default::default()
    };
    let (key, playable) = match &outside.action {
        EntryAction::Track(key, track) => (key, track),
        _ => panic!("test recording must be playable"),
    };
    store
        .record_history(
            key,
            playable,
            crate::playback::SoundSource::Stream(jellyfin),
        )
        .unwrap();
    let batches = Arc::from([original, other, outside, local]);
    let pinned = SmartPlaylistRules {
        source: SmartSource::Provider(spotify),
        source_profile: Some("saved".into()),
        ..Default::default()
    };
    let rules = SmartPlaylistRules {
        history: SmartHistory::PlayedWithin(SmartHistoryPeriod::Days7),
        ..pinned.clone()
    };
    let id = store.create_smart_playlist("Bound", &rules).unwrap().id;
    let projection = |store: &Store, rules| {
        LibraryGeneration::new_smart(
            store,
            [Arc::clone(&batches)],
            &links,
            &BTreeMap::new(),
            rules,
            "",
            LibrarySort::Title,
        )
        .unwrap()
    };
    let facts = SmartPlaylistFacts::read(&store, &pinned).unwrap();
    assert_eq!(
        facts.active_profiles,
        HashMap::from([(spotify, "saved".to_owned())])
    );
    let no_matches = projection(&store, &rules);
    assert_eq!(no_matches.total, 0);
    assert!(!no_matches.smart_source_unavailable());

    let legacy = SmartPlaylistRules {
        source_profile: None,
        ..rules.clone()
    };
    assert_eq!(projection(&store, &legacy).total, 1);
    let known = projection(&store, &pinned);
    assert_eq!(known.total, 1);
    assert_eq!(known.window(0..1).unwrap()[0].entries().count(), 1);
    let stored = store
        .update_smart_playlist(id, "Bound", &pinned)
        .unwrap()
        .unwrap();
    assert_eq!(stored.rules, pinned);

    connection
        .execute(
            "UPDATE account_source SET profile_id = 'other' WHERE provider = 'spotify'",
            [],
        )
        .unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let saved = store.smart_playlist(id).unwrap().unwrap();
    assert_eq!(saved.rules, pinned);
    let unavailable = projection(&store, &saved.rules);
    assert_eq!(unavailable.total, 0);
    assert!(unavailable.smart_source_unavailable());

    connection
        .execute(
            "UPDATE account_source SET profile_id = 'saved' WHERE provider = 'spotify'",
            [],
        )
        .unwrap();
    assert_eq!(projection(&store, &saved.rules).total, 1);
    connection
        .execute(
            "INSERT INTO music_revoked VALUES ('spotify', 'saved', 'stub-1')",
            [],
        )
        .unwrap();
    assert!(projection(&store, &saved.rules).smart_source_unavailable());
}
