#[cfg(windows)]
use std::env;
#[cfg(any(windows, target_os = "macos"))]
use std::ffi::OsString;

use super::*;
use crate::profile;
use crate::providers::{Home, HomeItem};

#[test]
fn profile_override_takes_priority_and_persists_guest_startup() {
    let directory = tempfile::tempdir().unwrap();
    let override_dir = directory.path().join("override");
    let fallback = directory.path().join("fallback");
    let profile = profile::directory_with(|name| {
        let path = if name == profile::OVERRIDE {
            &override_dir
        } else {
            &fallback
        };
        Some(path.as_os_str().to_owned())
    })
    .unwrap();
    assert_eq!(profile, override_dir);

    let store = Store::open(&profile).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Welcome));
    assert!(store.use_guest(|| Some(())).unwrap());
    assert!(override_dir.join(DATABASE).is_file());
    assert!(!fallback.exists());
    let reopened = Store::open(&profile).unwrap();
    assert!(matches!(reopened.startup().unwrap(), Startup::Guest));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_profile_uses_absolute_xdg_data_home_or_home_fallback() {
    let directory = tempfile::tempdir().unwrap();
    let xdg = directory.path().join("xdg");
    let home = directory.path().join("home");
    for (value, expected) in [
        (Some(xdg.as_os_str()), xdg.join("Mediadeka/app2")),
        (
            Some("relative".as_ref()),
            home.join(".local/share/Mediadeka/app2"),
        ),
        (Some("".as_ref()), home.join(".local/share/Mediadeka/app2")),
        (None, home.join(".local/share/Mediadeka/app2")),
    ] {
        let profile = profile::directory_with(|name| match name {
            "XDG_DATA_HOME" => value.map(ToOwned::to_owned),
            "HOME" => Some(home.as_os_str().to_owned()),
            _ => None,
        })
        .unwrap();
        assert_eq!(profile, expected);
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn profile_uses_platform_data_folder_when_override_is_empty() {
    let directory = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    let (name, suffix) = ("LOCALAPPDATA", "Mediadeka/app2");
    #[cfg(target_os = "macos")]
    let (name, suffix) = ("HOME", "Library/Application Support/Mediadeka/app2");
    let profile = profile::directory_with(|key| match key {
        profile::OVERRIDE => Some(OsString::new()),
        key if key == name => Some(directory.path().as_os_str().to_owned()),
        _ => None,
    })
    .unwrap();
    assert_eq!(profile, directory.path().join(suffix));
}

fn snapshot(title: &str, received_at_ms: i64) -> Snapshot {
    Snapshot {
        home: Home {
            title: title.into(),
            items: Vec::new(),
            sections: Vec::new(),
        },
        received_at_ms,
    }
}

#[test]
fn concurrent_partial_cache_updates_merge_before_commit() {
    use std::{sync::Barrier, thread};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let scope = CacheScope::Guest;
    let other_scope = CacheScope::Account(ProviderId::SoundCloud, "other-profile");
    let original = snapshot("Guest", 1);
    let other = snapshot("Another profile", 1);
    store.save_cache(scope, &original, || Some(())).unwrap();
    store.save_cache(other_scope, &other, || Some(())).unwrap();

    let start = Barrier::new(2);
    thread::scope(|threads| {
        for id in ["one", "two"] {
            let store = &store;
            let start = &start;
            threads.spawn(move || {
                start.wait();
                store
                    .merge_session_cache(
                        scope,
                        |previous| {
                            let mut home = previous.unwrap().clone();
                            home.items.push(HomeItem {
                                id: id.into(),
                                title: id.into(),
                                subtitle: String::new(),
                                url: None,
                                artwork: None,
                            });
                            (home, ())
                        },
                        || Some(()),
                    )
                    .unwrap();
            });
        }
    });
    let reopened = Store::open(directory.path()).unwrap();
    let merged = reopened.cache(scope).unwrap().unwrap();
    let mut ids: Vec<_> = merged
        .home
        .items
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["one", "two"]);
    assert_eq!(reopened.cache(other_scope).unwrap(), Some(other));

    store
        .merge_session_cache(scope, |_| (original.home, ()), || None::<()>)
        .unwrap();
    assert_eq!(reopened.cache(scope).unwrap(), Some(merged));
}

#[test]
fn migrates_populated_v1_profile_and_keeps_route() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = Connection::open(directory.path().join(DATABASE)).unwrap();
    for migration in MIGRATIONS[0] {
        legacy.execute_batch(migration).unwrap();
    }
    legacy.pragma_update(None, "user_version", 1).unwrap();
    legacy
        .execute("INSERT INTO startup (id, kind) VALUES (1, 'guest')", [])
        .unwrap();
    drop(legacy);

    let store = Store::open(directory.path()).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Guest));
    let version: i64 = store
        .connect()
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, MIGRATIONS.len() as i64);
    store
        .save_cache(CacheScope::Guest, &snapshot("Guest", 1), || Some(()))
        .unwrap();
    assert_eq!(
        store.cache(CacheScope::Guest).unwrap(),
        Some(snapshot("Guest", 1))
    );
}

#[test]
fn migrates_a_populated_current_profile_into_the_new_tables() {
    for previous in [8, 72, 73, 74] {
        check_populated_profile_upgrade(previous);
    }
}

fn check_populated_profile_upgrade(previous: usize) {
    use crate::playlist::{Media, PlaylistKey, PlaylistTrack};

    let directory = tempfile::tempdir().unwrap();
    let legacy = Store::versioned_fixture(directory.path(), previous)
        .unwrap()
        .connect()
        .unwrap();
    legacy
        .execute(
            "INSERT INTO local_playlist (id, name) VALUES (7, 'Старый')",
            [],
        )
        .unwrap();
    legacy
        .execute(
            "INSERT INTO local_playlist_track
                (playlist_id, ordinal, path, title, artist, added)
             VALUES (7, 0, 'C:/audio.mp3', 'Трек', 'Артист', '2026-01-01')",
            [],
        )
        .unwrap();
    let cover = (previous >= 73).then(|| "ab".repeat(32));
    if let Some(digest) = &cover {
        legacy
            .execute(
                "UPDATE local_playlist_track SET embedded_cover_sha256 = ?1 WHERE playlist_id = 7",
                [digest],
            )
            .unwrap();
    }
    drop(legacy);

    let store = Store::open(directory.path()).unwrap();
    let connection = store.connect().unwrap();
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, MIGRATIONS.len() as i64);
    let migrated_cover: Option<String> = connection
        .query_row(
            "SELECT embedded_cover_sha256 FROM local_playlist_track WHERE playlist_id = 7",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(migrated_cover, cover);
    let preferences = store.profile_preferences().unwrap();
    assert!(preferences.auto_refresh);
    assert_eq!(preferences.interface_size, 100);
    assert!(preferences.download_folder.is_none());
    assert_eq!(preferences.download_mib_per_second, 0);
    let playlist = store.local_playlist(7).unwrap().expect("local playlist");
    assert_eq!(playlist.name, "Старый");
    assert_eq!(playlist.tracks.len(), 1);
    assert_eq!(playlist.tracks[0].artist, "Артист");
    assert!(playlist.tracks[0].artists.is_empty());
    let track = PlaylistTrack {
        id: "track".into(),
        title: "Новый".into(),
        artist: "Артист".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: None,
        artwork: None,
        added: None,
        duration: Some(90),
        media: Some(Media::File("audio.mp3".into())),
    };
    store
        .record_history(
            &PlaylistKey::Local(7),
            &track,
            crate::playback::SoundSource::LocalFile,
        )
        .unwrap();
    assert_eq!(store.listening_history().unwrap().len(), 1);
    assert!(
        store
            .pin_object(&NewPin {
                id: PinId {
                    kind: PinnedKind::Playlist,
                    provider: None,
                    profile: String::new(),
                    object_id: "7".into(),
                },
                title: None,
                artwork: None,
                link: None,
            })
            .unwrap()
    );
    assert_eq!(store.pinned_objects().unwrap().len(), 1);
    assert_eq!(store.panel_state().unwrap(), PanelState::default());
}

#[test]
fn migrates_legacy_bindings_to_one_profile_per_provider() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = Connection::open(directory.path().join(DATABASE)).unwrap();
    for migration in MIGRATIONS[..2].iter().flat_map(|version| *version) {
        legacy.execute_batch(migration).unwrap();
    }
    legacy.pragma_update(None, "user_version", 2).unwrap();
    let capabilities = serde_json::to_string(&Capabilities {
        home: true,
        profile_selection: false,
        device_code: false,
    })
    .unwrap();
    for (provider, id, name) in [
        ("spotify", "active", "Active Spotify"),
        ("spotify", "newer-row", "Newer Spotify"),
        ("soundcloud", "old", "Old SoundCloud"),
        ("soundcloud", "new", "New SoundCloud"),
    ] {
        legacy
            .execute(
                "INSERT INTO account VALUES (?1, ?2, ?3, ?4, '')",
                params![provider, id, name, capabilities],
            )
            .unwrap();
    }
    legacy.execute(
        "INSERT INTO startup (id, kind, provider, profile_id) VALUES (1, 'account', 'spotify', 'active')",
        [],
    ).unwrap();
    drop(legacy);

    let store = Store::open(directory.path()).unwrap();
    let account_ids = store
        .accounts()
        .unwrap()
        .into_iter()
        .map(|account| (account.provider, account.profile.id))
        .collect::<Vec<_>>();
    assert_eq!(
        account_ids,
        [
            (ProviderId::SoundCloud, "new".into()),
            (ProviderId::Spotify, "active".into()),
        ]
    );
    assert!(
        store
            .account(ProviderId::Spotify, "newer-row")
            .unwrap()
            .is_none()
    );
    assert!(
        !store
            .select_account(ProviderId::SoundCloud, "old", || Some(()))
            .unwrap()
    );
    assert!(matches!(
        store.startup().unwrap(),
        Startup::Account(account) if account.profile.id == "active"
    ));
}

#[test]
fn migrates_connected_profile_without_a_startup_route() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = Connection::open(directory.path().join(DATABASE)).unwrap();
    for migration in MIGRATIONS[..3].iter().flat_map(|version| *version) {
        legacy.execute_batch(migration).unwrap();
    }
    legacy.pragma_update(None, "user_version", 3).unwrap();
    legacy
        .execute_batch(
            r#"INSERT INTO account VALUES ('spotify', 'saved', 'Saved Spotify',
            '{"home":true,"profile_selection":false,"device_code":false}', '');
         INSERT INTO account_source VALUES ('spotify', 'saved');"#,
        )
        .unwrap();
    drop(legacy);

    let store = Store::open(directory.path()).unwrap();
    assert!(matches!(
        store.startup().unwrap(),
        Startup::Account(account) if account.profile.id == "saved"
    ));
    let selected = store
        .connect()
        .unwrap()
        .query_row("SELECT profile_id FROM startup WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    assert_eq!(selected, "saved");
}

#[test]
fn cache_isolated_between_guests_profiles_and_providers() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let scopes = [
        (CacheScope::Guest, snapshot("Guest", 12)),
        (
            CacheScope::Account(ProviderId::YouTubeMusic, "one"),
            snapshot("YouTube one", 12),
        ),
        (
            CacheScope::Account(ProviderId::YouTubeMusic, "two"),
            snapshot("YouTube two", 12),
        ),
        (
            CacheScope::Account(ProviderId::Spotify, "one"),
            snapshot("Spotify one", 12),
        ),
    ];
    for (scope, snapshot) in &scopes {
        store.save_cache(*scope, snapshot, || Some(())).unwrap();
    }
    store
        .save_cache(CacheScope::Guest, &snapshot("Old", 11), || Some(()))
        .unwrap();

    let reopened = Store::open(directory.path()).unwrap();
    for (scope, snapshot) in scopes {
        assert_eq!(reopened.cache(scope).unwrap(), Some(snapshot));
    }
    assert!(
        reopened
            .cache(CacheScope::Account(ProviderId::SoundCloud, "one"))
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn a_saved_youtube_profile_keeps_its_cache_separate_from_independent_startup() {
    use crate::state::{ActiveSession, HomeContent, HomeView, Intent, Screen, State};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::YouTubeMusic;
    let session = Session {
        provider,
        profile: Profile {
            id: "saved-user".into(),
            name: "Saved YouTube Music".into(),
        },
        credentials: Credentials::YouTubeMusic {
            cookies: String::new(),
            index: 0,
            page_id: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: true,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let account = store.preferred_account(provider).unwrap().unwrap();
    let _credential = TestCredential(target(provider, &account.credential_ref).unwrap());
    let guest_snapshot = snapshot("Guest snapshot", 1);
    store
        .save_cache(CacheScope::Guest, &guest_snapshot, || Some(()))
        .unwrap();
    assert!(store.use_guest(|| Some(())).unwrap());

    let mut state = State::default();
    let startup = state.begin(Intent::Startup);
    let preview = startup.home_preview(&store).unwrap();
    assert!(matches!(preview.session, ActiveSession::Guest));
    assert!(matches!(preview.content, HomeContent::Independent));
    assert!(state.set_home_preview(&startup, preview));
    assert!(state.has_youtube_account());

    let account_snapshot = snapshot("Account snapshot", 1);
    store
        .save_cache(
            CacheScope::Account(provider, &session.profile.id),
            &account_snapshot,
            || Some(()),
        )
        .unwrap();
    assert!(matches!(
        startup.run(&store),
        Screen::Home(HomeView {
            session: ActiveSession::Guest,
            content: HomeContent::Independent,
            ..
        })
    ));
    assert!(matches!(store.startup().unwrap(), Startup::Guest));
    let choice = state.begin_account(provider, session.profile.id);
    assert!(matches!(
        choice.home_preview(&store),
        Some(HomeView { content: HomeContent::Fresh(cached), .. }) if cached == account_snapshot
    ));
    assert_eq!(
        store.cache(CacheScope::Guest).unwrap(),
        Some(guest_snapshot)
    );
}

#[cfg(windows)]
#[test]
fn settings_connections_preserve_the_collection_and_disconnect_atomically() {
    use crate::{
        providers::{HomeSection, SpotifySessionCredentials},
        state::{ActiveSession, HomeContent, Intent, Screen, State},
    };

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let capabilities = Capabilities {
        home: true,
        profile_selection: false,
        device_code: false,
    };
    let spotify = Session {
        provider: ProviderId::Spotify,
        profile: Profile {
            id: "primary".into(),
            name: "Primary".into(),
        },
        credentials: Credentials::Spotify {
            client_id: "test-client".into(),
            access_token: "test-access".into(),
            refresh_token: "test-refresh".into(),
            access_expires_at: None,
            scope: None,
            librespot: Some(SpotifySessionCredentials {
                username: "primary".into(),
                auth_data: vec![1],
                binding: None,
            }),
        },
        capabilities,
    };
    let youtube = Session {
        provider: ProviderId::YouTubeMusic,
        profile: Profile {
            id: "secondary".into(),
            name: "Secondary".into(),
        },
        credentials: Credentials::YouTubeMusic {
            cookies: String::new(),
            index: 0,
            page_id: None,
        },
        capabilities,
    };
    assert!(store.use_account(&spotify, || Some(()), || {}).unwrap());
    let saved_spotify = store.preferred_account(spotify.provider).unwrap().unwrap();
    let spotify_target = target(spotify.provider, &saved_spotify.credential_ref).unwrap();
    let _spotify_cleanup = TestCredential(spotify_target.clone());
    let spotify_scope = CacheScope::Account(spotify.provider, &spotify.profile.id);
    let youtube_scope = CacheScope::Account(youtube.provider, &youtube.profile.id);
    let collection = Snapshot::received(Home {
        title: "Primary collection".into(),
        items: Vec::new(),
        sections: vec![HomeSection {
            title: "Library".into(),
            start: 0,
            len: 0,
            quick: false,
            ..Default::default()
        }],
    });
    store
        .save_session_cache(spotify_scope, &collection, || Some(()))
        .unwrap();

    let mut state = State::default();
    let startup = state.begin(Intent::Startup);
    let preview = startup.home_preview(&store).unwrap();
    assert!(state.finish(&startup, Screen::Home(preview)));
    let connect = state.begin(Intent::Connect(youtube.provider));
    let connected = connect.finish_login(&store, Ok(youtube.clone()));
    let saved_youtube = store.preferred_account(youtube.provider).unwrap().unwrap();
    let first_target = target(youtube.provider, &saved_youtube.credential_ref).unwrap();
    let _youtube_cleanup = TestCredential(first_target.clone());
    assert!(!state.dismiss_connection());
    assert!(state.finish(&connect, connected));
    let (home, busy) = state.home_view().unwrap();
    assert!(!busy);
    assert!(matches!(
        home.session,
        ActiveSession::Account {
            provider: ProviderId::Spotify,
            ..
        }
    ));
    assert!(matches!(&home.content, HomeContent::Fresh(snapshot) if snapshot == &collection));
    assert_eq!(home.accounts.len(), 2);
    assert!(
        matches!(store.startup().unwrap(), Startup::Account(account) if account == saved_spotify)
    );

    store
        .save_session_cache(youtube_scope, &collection, || Some(()))
        .unwrap();
    assert!(store.cache(youtube_scope).unwrap().is_some());
    assert!(
        store
            .disconnect_account(youtube.provider, &youtube.profile.id, || None::<()>)
            .unwrap()
            .is_none()
    );
    assert!(vault::read(&first_target).unwrap().is_some());
    assert!(store.cache(youtube_scope).unwrap().is_some());

    let logout = state.begin(Intent::Disconnect(youtube.provider));
    assert!(state.finish(&logout, logout.run(&store)));
    let (home, _) = state.home_view().unwrap();
    assert_eq!(home.accounts.len(), 1);
    assert!(matches!(&home.content, HomeContent::Fresh(snapshot) if snapshot == &collection));
    assert!(store.preferred_account(youtube.provider).unwrap().is_none());
    assert!(vault::read(&first_target).unwrap().is_none());
    store
        .save_session_cache(youtube_scope, &collection, || Some(()))
        .unwrap();
    assert!(store.cache(youtube_scope).unwrap().is_none());

    let connect = state.begin(Intent::Connect(youtube.provider));
    let reply = connect.finish_login(&store, Ok(youtube.clone()));
    let saved_youtube = store.preferred_account(youtube.provider).unwrap().unwrap();
    let second_target = target(youtube.provider, &saved_youtube.credential_ref).unwrap();
    let _youtube_cleanup = TestCredential(second_target.clone());
    assert!(state.finish(&connect, reply));
    let logout = state.begin(Intent::Disconnect(spotify.provider));
    assert!(state.finish(&logout, logout.run(&store)));
    let (home, _) = state.home_view().unwrap();
    assert!(matches!(
        home.session,
        ActiveSession::Account {
            provider: ProviderId::YouTubeMusic,
            ..
        }
    ));
    assert!(
        matches!(store.startup().unwrap(), Startup::Account(account) if account == saved_youtube)
    );
    assert!(store.cache(spotify_scope).unwrap().is_none());
    assert!(vault::read(&spotify_target).unwrap().is_none());

    assert!(matches!(
        store
            .disconnect_account(youtube.provider, &youtube.profile.id, || Some(()))
            .unwrap(),
        Some(Startup::Guest)
    ));
    assert!(vault::read(&second_target).unwrap().is_none());
    assert!(matches!(
        Store::open(directory.path()).unwrap().startup().unwrap(),
        Startup::Guest
    ));
}

#[test]
fn reads_home_cache_written_before_artwork_support() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO home_cache (kind, provider, profile_id, received_at_ms, payload)
             VALUES ('guest', 'youtube-music', '', 1, ?1)",
            [r#"{"title":"Guest","items":[{"id":"1","title":"A title","subtitle":"An artist","url":null}]}"#],
        )
        .unwrap();
    let saved = store.cache(CacheScope::Guest).unwrap().unwrap();
    assert_eq!(saved.home.items[0].title, "A title");
    assert!(saved.home.items[0].artwork.is_none());
}

#[test]
fn rejected_route_transition_keeps_last_selection() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Welcome));
    store.use_guest(|| None::<()>).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Welcome));
    store.use_guest(|| Some(())).unwrap();
    store.welcome(|| None::<()>).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Guest));
    store.welcome(|| Some(())).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Welcome));
}

#[test]
fn unknown_database_version_is_left_intact() {
    let directory = tempfile::tempdir().unwrap();
    let connection = Connection::open(directory.path().join(DATABASE)).unwrap();
    let new_version = MIGRATIONS.len() as i64 + 10;
    connection
        .pragma_update(None, "user_version", new_version)
        .unwrap();
    assert!(
        matches!(Store::open(directory.path()), Err(StoreError::NewerVersion(found)) if found == new_version)
    );
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        new_version
    );
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(windows),
    ignore = "requires an unlocked disposable desktop keyring"
)]
#[test]
fn verified_account_and_vault_survive_restart_and_abort_an_uncommitted_rotation() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::SoundCloud;
    let fake_token = format!("storage-test-token-{}", std::process::id());
    let mut session = Session {
        provider,
        profile: Profile {
            id: "profile-42".into(),
            name: "Profile".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
        credentials: Credentials::SoundCloud {
            token: fake_token.clone(),
            client_id: "storage-test-client".into(),
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let reopened = Store::open(directory.path()).unwrap();
    let Startup::Account(account) = reopened.startup().unwrap() else {
        panic!("Saved account was lost")
    };
    let original = session.credentials.clone();
    let key = target(provider, &account.credential_ref).unwrap();
    let _guard = TestCredential(key);
    assert_eq!(account.profile, session.profile);
    assert_eq!(account.capabilities, session.capabilities);
    assert_saved_credentials(&reopened, &account, &original);
    let sqlite_bytes = fs::read(&store.database).unwrap();
    assert!(
        !sqlite_bytes
            .windows(fake_token.len())
            .any(|window| window == fake_token.as_bytes())
    );

    let Credentials::SoundCloud { token, .. } = &mut session.credentials else {
        unreachable!()
    };
    *token = "storage-test-uncommitted-credential".into();
    assert!(
        !reopened
            .use_account(&session, || None::<()>, || {})
            .unwrap()
    );
    assert_saved_credentials(&reopened, &account, &original);
    let Startup::Account(found) = reopened.startup().unwrap() else {
        panic!("Saved account was lost")
    };
    assert_eq!(found, account);

    let mut new_credential = None;
    let rotated = reopened
        .reconnect_account(
            &session,
            &account,
            || {
                let connection = store.connect().unwrap();
                let reference: String = connection
                    .query_row(
                        "SELECT credential_ref FROM credential_staging WHERE provider = ?1",
                        [provider.as_str()],
                        |row| row.get(0),
                    )
                    .unwrap();
                let visible_to_legacy_cleanup: bool = connection
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM credential_cleanup
                         WHERE provider = ?1 AND credential_ref = ?2)",
                        rusqlite::params![provider.as_str(), reference],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(!visible_to_legacy_cleanup);
                let target = target(provider, &reference).unwrap();
                new_credential = Some(TestCredential(target.clone()));
                assert!(vault::read(&target).unwrap().is_some());
                std::thread::scope(|scope| {
                    scope
                        .spawn(|| store.retry_credential_cleanup())
                        .join()
                        .unwrap();
                });
                assert!(vault::read(&target).unwrap().is_some());
                Some(())
            },
            || {},
        )
        .unwrap();
    let Some(Startup::Account(rotated)) = rotated else {
        panic!("Rotated account was lost");
    };
    assert_saved_credentials(&reopened, &rotated, &session.credentials);
    assert!(
        vault::read(&target(provider, &account.credential_ref).unwrap())
            .unwrap()
            .is_none()
    );
    drop(new_credential);
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    not(windows),
    ignore = "requires an unlocked disposable desktop keyring"
)]
#[test]
fn credential_recovery_removes_a_secret_abandoned_before_commit() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::SoundCloud;
    let (staged, retired) = {
        let changes = credential_cleanup::CredentialChanges::lock(&store).unwrap();
        let connection = store.connect().unwrap();
        let reference = changes
            .stage(&connection, provider.as_str(), b"abandoned-test-secret")
            .unwrap();
        let retired_ref: String = connection
            .query_row("SELECT hex(randomblob(16))", [], |row| row.get(0))
            .unwrap();
        let retired = target(provider, &retired_ref).unwrap();
        vault::write(&retired, b"retired-test-secret").unwrap();
        changes
            .defer_cleanup(&connection, provider.as_str(), &retired_ref)
            .unwrap();
        (target(provider, &reference).unwrap(), retired)
    };
    let _staged = TestCredential(staged.clone());
    let _retired = TestCredential(retired.clone());
    assert!(vault::read(&staged).unwrap().is_some());
    assert!(vault::read(&retired).unwrap().is_some());

    let reopened = Store::open(directory.path()).unwrap();
    reopened.retry_credential_cleanup();

    assert!(vault::read(&staged).unwrap().is_none());
    assert!(vault::read(&retired).unwrap().is_none());
    let pending: bool = reopened
        .connect()
        .unwrap()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM credential_staging
                           UNION ALL SELECT 1 FROM credential_cleanup)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!pending);
}

#[cfg(windows)]
#[test]
fn selects_each_saved_source_and_previews_a_recent_spotify_feed() {
    use crate::{
        providers::{HomeItem, HomeSection, SpotifySessionCredentials},
        state::{ActiveSession, HomeContent, HomeView, Intent, State},
    };

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let capabilities = Capabilities {
        home: true,
        profile_selection: false,
        device_code: false,
    };
    let spotify = |profile_id: &str| Session {
        provider: ProviderId::Spotify,
        profile: Profile {
            id: profile_id.into(),
            name: format!("Spotify {profile_id}"),
        },
        credentials: Credentials::Spotify {
            client_id: "storage-test-client".into(),
            access_token: "storage-test-spotify".into(),
            refresh_token: "storage-test-refresh".into(),
            access_expires_at: None,
            scope: None,
            librespot: Some(SpotifySessionCredentials {
                username: profile_id.into(),
                auth_data: vec![1],
                binding: None,
            }),
        },
        capabilities,
    };
    let soundcloud = Session {
        provider: ProviderId::SoundCloud,
        profile: Profile {
            id: "soundcloud".into(),
            name: "Saved SoundCloud".into(),
        },
        credentials: Credentials::SoundCloud {
            token: "storage-test-token".into(),
            client_id: "storage-test-client".into(),
        },
        capabilities,
    };
    let mut test_credentials = Vec::new();
    for session in [spotify("old"), spotify("active"), soundcloud] {
        assert!(store.use_account(&session, || Some(()), || {}).unwrap());
        let account = store
            .account(session.provider, &session.profile.id)
            .unwrap()
            .unwrap();
        test_credentials.push(TestCredential(
            target(session.provider, &account.credential_ref).unwrap(),
        ));
        assert_saved_credentials(&store, &account, &session.credentials);
    }
    assert!(store.account(ProviderId::Spotify, "old").unwrap().is_none());
    assert_eq!(store.accounts().unwrap().len(), 2);

    let playlist = HomeItem {
        id: "spotify-active".into(),
        title: "Mix for active Spotify".into(),
        subtitle: String::new(),
        url: None,
        artwork: None,
    };
    let spotify_home = Snapshot::received(Home {
        title: "Spotify".into(),
        items: vec![playlist],
        sections: vec![HomeSection {
            title: "Made for You".into(),
            start: 0,
            len: 1,
            quick: false,
            ..Default::default()
        }],
    });
    store
        .save_cache(
            CacheScope::Account(ProviderId::Spotify, "active"),
            &spotify_home,
            || Some(()),
        )
        .unwrap();
    let soundcloud_home = snapshot("SoundCloud", 2);
    store
        .save_cache(
            CacheScope::Account(ProviderId::SoundCloud, "soundcloud"),
            &soundcloud_home,
            || Some(()),
        )
        .unwrap();
    let guest_home = snapshot("Guest", 3);
    store
        .save_cache(CacheScope::Guest, &guest_home, || Some(()))
        .unwrap();
    store.use_guest(|| Some(())).unwrap();
    assert!(matches!(store.startup().unwrap(), Startup::Guest));
    assert!(
        !store
            .select_account(ProviderId::Spotify, "old", || Some(()))
            .unwrap()
    );
    assert!(
        !store
            .select_account(ProviderId::Spotify, "active", || None::<()>)
            .unwrap()
    );
    assert!(matches!(store.startup().unwrap(), Startup::Guest));

    let mut state = State::default();
    let choose = state.begin_account(ProviderId::Spotify, "active".into());
    assert!(choose.home_preview(&store).is_some());
    assert!(
        store
            .select_account(ProviderId::Spotify, "active", || Some(()))
            .unwrap()
    );
    assert_eq!(
        store
            .cache(CacheScope::Account(ProviderId::SoundCloud, "soundcloud"))
            .unwrap(),
        Some(soundcloud_home)
    );
    assert_eq!(store.cache(CacheScope::Guest).unwrap(), Some(guest_home));
    assert!(matches!(
        store.startup().unwrap(),
        Startup::Account(account) if account.provider == ProviderId::Spotify && account.profile.id == "active"
    ));
    let reopened = Store::open(directory.path()).unwrap();
    let restart = state.begin(Intent::Startup);
    assert!(matches!(
        restart.home_preview(&reopened),
        Some(HomeView {
            session: ActiveSession::Account { provider: ProviderId::Spotify, .. },
            content: HomeContent::Fresh(snapshot),
            accounts,
            ..
        }) if snapshot == spotify_home && accounts.len() == 2
    ));
    assert!(
        reopened
            .select_account(ProviderId::SoundCloud, "soundcloud", || Some(()))
            .unwrap()
    );
    assert!(matches!(
        reopened.startup().unwrap(),
        Startup::Account(account) if account.provider == ProviderId::SoundCloud
    ));
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn assert_saved_credentials(store: &Store, account: &Account, expected: &Credentials) {
    let credential = store
        .credentials(account)
        .unwrap()
        .expect("Persisted credential is missing");
    assert!(&credential == expected, "Persisted credential changed");
}

#[cfg(windows)]
#[test]
fn concurrent_apps_keep_separate_credentials() {
    use std::process::{Command, Stdio};

    let executable = env::current_exe().unwrap();
    let children: Vec<_> = (0..6).map(|_| {
        Command::new(&executable)
            .args(["--exact", "storage::tests::verified_account_and_vault_survive_restart_and_abort_an_uncommitted_rotation"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn().unwrap()
    }).collect();
    for child in children {
        let output = child.wait_with_output().unwrap();
        let summary = String::from_utf8_lossy(&output.stdout);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && summary.contains("1 passed; 0 failed"),
            "Concurrent credential verification failed: {errors}"
        );
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
struct TestCredential(String);

#[cfg(windows)]
#[test]
#[ignore = "runs the built Windows application twice against an existing v1 Yandex Music test session"]
fn live_yandex_restores_in_windows_application() {
    use std::{path::Path, process::Command};

    use crate::providers::live_tests::existing_yandex_session;

    let directory = tempfile::tempdir().unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let executable = std::env::var_os("MEDIADEKA_TEST_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("target/debug/mediadeka.exe"));
    assert!(
        executable.is_file(),
        "build Mediadeka with cargo build --locked"
    );
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::YandexMusic;
    let session = existing_yandex_session();
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let Startup::Account(account) = store.startup().unwrap() else {
        panic!("Verified Yandex Music account was not saved");
    };
    let _credential = TestCredential(target(provider, &account.credential_ref).unwrap());
    assert_eq!(account.provider, provider);
    let scope = CacheScope::Account(provider, &account.profile.id);
    assert!(store.cache(scope).unwrap().is_none());

    let mut online_snapshot = None;
    for offline in [false, true] {
        let script = manifest.join("scripts/check-welcome.ps1");
        let mut command = Command::new("pwsh.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .arg("-Executable")
            .arg(&executable)
            .arg("-Evidence")
            .arg(directory.path())
            .arg("-RestoredProfile")
            .arg(directory.path())
            .arg("-RestoredAccountSource")
            .arg(provider.display_name());
        if offline {
            let closed_proxy = "http://127.0.0.1:1";
            command
                .arg("-ExpectOfflineCache")
                .env("HTTPS_PROXY", closed_proxy)
                .env("HTTP_PROXY", closed_proxy)
                .env("ALL_PROXY", closed_proxy)
                .env("NO_PROXY", "");
        }
        let output = command.output().expect("launch Windows UI Automation");
        print!("{}", String::from_utf8_lossy(&output.stdout));
        assert!(
            output.status.success(),
            "Windows UIA: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let snapshot = store
            .cache(scope)
            .unwrap()
            .expect("The online launch saved the Yandex Music feed to SQLite");
        if offline {
            assert!(
                online_snapshot.as_ref() == Some(&snapshot),
                "Offline startup changed the saved Yandex Music feed"
            );
        } else {
            assert_yandex_editorial_home(&snapshot.home);
            online_snapshot = Some(snapshot);
        }
    }

    capture_connected_home(
        directory.path(),
        &manifest.join("target/acceptance/yandex-expanded/frames"),
        "yandex",
    );
}

#[cfg(windows)]
fn assert_yandex_editorial_home(home: &Home) {
    use std::collections::HashSet;
    use url::Url;

    let shelves = [
        ("В стиле", true, &["/album/"][..]),
        ("Волна открытий", true, &[][..]),
        ("Новые релизы", true, &["/album/"][..]),
        ("Подборки музыки", false, &["/landing/", "/tag/"][..]),
        ("Вы могли пропустить", false, &["/playlists/"][..]),
        ("Больше новой музыки", false, &["/playlists/"][..]),
    ];
    let artwork = |item: &crate::providers::HomeItem| {
        item.artwork
            .as_deref()
            .and_then(|address| Url::parse(address).ok())
            .is_some_and(|url| {
                url.scheme() == "https"
                    && matches!(
                        url.host_str(),
                        Some("avatars.yandex.net" | "avatars.mds.yandex.net")
                    )
            })
    };
    for (title, filtered, paths) in shelves {
        let shelf = home
            .sections
            .iter()
            .find(|shelf| shelf.title == title)
            .unwrap_or_else(|| panic!("Missing Yandex Music section «{title}»"));
        let end = shelf.start.checked_add(shelf.len).expect("shelf range");
        let items = &home.items[shelf.start..end];
        assert!(!items.is_empty(), "Empty Yandex Music section «{title}»");
        if filtered {
            assert!(shelf.tabs.len() >= 2, "Missing filters in «{title}»");
            for tab in &shelf.tabs {
                assert!(
                    !tab.title.trim().is_empty()
                        && !tab.indices.is_empty()
                        && tab
                            .indices
                            .iter()
                            .all(|index| (shelf.start..end).contains(index)),
                    "Invalid filter in «{title}»"
                );
            }
            assert_ne!(
                shelf.tabs[0].indices, shelf.tabs[1].indices,
                "Filters in «{title}» show the same items"
            );
            if title == "Новые релизы" {
                assert_eq!(shelf.tabs[0].title, "Для вас");
                assert_eq!(shelf.tabs[1].title, "Тренды");
            }
        }
        if paths.is_empty() {
            let top_artwork = shelf.tabs[0]
                .indices
                .iter()
                .take(3)
                .map(|&index| &home.items[index])
                .filter(|item| artwork(item))
                .filter_map(|item| item.artwork.as_ref())
                .collect::<HashSet<_>>();
            assert!(
                top_artwork.len() == 3 && items.iter().all(|item| item.url.is_none()),
                "The top waves need distinct service artwork and no fabricated web destinations"
            );
        } else {
            assert!(
                items.iter().any(|item| {
                    artwork(item)
                        && item
                            .url
                            .as_deref()
                            .and_then(|address| Url::parse(address).ok())
                            .is_some_and(|url| {
                                url.scheme() == "https"
                                    && url.host_str() == Some("music.yandex.ru")
                                    && paths.iter().any(|prefix| url.path().starts_with(*prefix))
                            })
                }),
                "No card with service artwork and a public link in «{title}»"
            );
        }
        println!(
            "Yandex Music «{title}»: {} entries, {} filters",
            shelf.len,
            shelf.tabs.len()
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore = "uses an existing app2 YouTube Music connection to read its live home feed"]
fn live_saved_youtube_home() {
    use std::sync::atomic::AtomicBool;

    let store = Store::open_default().expect("open Mediadeka profile");
    let provider = ProviderId::YouTubeMusic;
    let account = store
        .preferred_account(provider)
        .expect("read saved YouTube Music profile")
        .expect("a YouTube Music profile is connected");
    let mut credentials = store
        .credentials(&account)
        .expect("read the connection through Mediadeka's credential store")
        .expect("YouTube Music credentials are present");
    let cancelled = AtomicBool::new(false);
    let session =
        crate::providers::restore(provider, &account.profile, &mut credentials, &cancelled)
            .unwrap_or_else(|issue| panic!("YouTube Music connection check: {issue}"));
    let home = crate::providers::home(&session, &cancelled)
        .unwrap_or_else(|issue| panic!("YouTube Music account feed: {issue}"));
    assert!(home.sections.len() > 1);
    assert!(home.items.iter().any(|item| item.artwork.is_some()));
    println!(
        "YouTube Music signed-in home: {} sections, {} items, quick picks: {}",
        home.sections.len(),
        home.items.len(),
        home.sections.iter().any(|section| section.quick),
    );
    for section in &home.sections {
        let items = &home.items[section.start..section.start + section.len];
        let with_artwork = items.iter().filter(|item| item.artwork.is_some()).count();
        println!("{}: {with_artwork}/{} covers", section.title, items.len());
        if matches!(
            section.title.as_str(),
            "Миксы для вас" | "Новинки и любимые треки" | "Плейлисты Recap"
        ) {
            assert_eq!(with_artwork, items.len(), "{}", section.title);
        }
    }
    if std::env::var_os("MEDIADEKA_TEST_CAPTURE_WINDOW").is_some() {
        let directory = tempfile::tempdir().unwrap();
        let isolated = Store::open(directory.path()).unwrap();
        assert!(isolated.use_account(&session, || Some(()), || {}).unwrap());
        let Startup::Account(account) = isolated.startup().unwrap() else {
            panic!("The isolated YouTube Music connection was not saved");
        };
        let _credential = TestCredential(target(provider, &account.credential_ref).unwrap());
        capture_connected_home(
            directory.path(),
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/acceptance/youtube-mix-artwork/frames"),
            "youtube-mixes",
        );
    }
}

#[cfg(unix)]
#[test]
fn the_profile_directory_and_database_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path().join("profile");
    let store = Store::open(&profile).unwrap();
    let _ = store.connect().unwrap();
    let directory_mode = std::fs::metadata(&profile).unwrap().permissions().mode() & 0o777;
    let database_mode = std::fs::metadata(profile.join("mediadeka.sqlite3"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(directory_mode, 0o700);
    assert_eq!(database_mode, 0o600);
}

#[cfg(windows)]
fn capture_connected_home(profile: &Path, evidence: &Path, mode: &str) {
    let Some(capture) = std::env::var_os("MEDIADEKA_TEST_CAPTURE_WINDOW") else {
        return;
    };
    let status = std::process::Command::new(capture)
        .arg("--home")
        .arg(evidence)
        .arg(mode)
        .arg(profile)
        .status()
        .expect("launch provider home GPUI capture");
    assert!(status.success(), "Provider home GPUI capture failed");
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl Drop for TestCredential {
    fn drop(&mut self) {
        remove_credential(&self.0);
    }
}

#[test]
fn disconnecting_an_account_removes_its_scoped_data_and_keeps_journal_starts() {
    use crate::music::likes::LikeIdentity;
    use crate::providers::{Capabilities, Credentials, Profile, Session};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let capabilities = Capabilities {
        home: true,
        profile_selection: false,
        device_code: true,
    };
    let jellyfin = Session {
        provider: ProviderId::Jellyfin,
        profile: Profile {
            id: "jelly-a".into(),
            name: "Jellyfin A".into(),
        },
        credentials: Credentials::Jellyfin {
            server: "http://127.0.0.1:1/".into(),
            device: "device".into(),
            access_token: "token".into(),
        },
        capabilities,
    };
    let soundcloud = Session {
        provider: ProviderId::SoundCloud,
        profile: Profile {
            id: "sound-b".into(),
            name: "SoundCloud B".into(),
        },
        credentials: Credentials::SoundCloud {
            token: "token".into(),
            client_id: "client".into(),
        },
        capabilities,
    };
    assert!(store.use_account(&jellyfin, || Some(()), || {}).unwrap());
    assert!(
        store
            .connect_account(&soundcloud, || Some(()), || {})
            .unwrap()
            .is_some()
    );
    let jelly_account = store
        .account(ProviderId::Jellyfin, "jelly-a")
        .unwrap()
        .unwrap();
    let sound_account = store
        .account(ProviderId::SoundCloud, "sound-b")
        .unwrap()
        .unwrap();
    let _jelly_credential =
        TestCredential(target(ProviderId::Jellyfin, &jelly_account.credential_ref).unwrap());
    let _sound_credential =
        TestCredential(target(ProviderId::SoundCloud, &sound_account.credential_ref).unwrap());

    let connection = store.connect().unwrap();
    let legacy_track = serde_json::json!({
        "id": "https://example.test/track/fixture?access_token=history-fixture-secret",
        "title": "Fixture played",
        "artist": "Fixture artist",
        "artwork": "https://example.test/cover?api_key=history-fixture-secret",
        "media": {"Url": "https://example.test/stream?token=history-fixture-secret"}
    })
    .to_string();
    for (provider, profile) in [("jellyfin", "jelly-a"), ("soundcloud", "sound-b")] {
        connection
            .execute(
                "INSERT INTO collection_listening
                     (kind, provider, profile_id, collection_id, activity, title, tracks, progress, session)
                 VALUES ('source', ?1, ?2, 'collection', 1, 'Title', '[]', '{}', 'session')",
                rusqlite::params![provider, profile],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO listening_history
                     (started, playlist_kind, provider, profile_id, playlist_id, platform,
                      source_kind, source_provider, track, sound_details)
                 VALUES (1, 'source', ?1, ?2, 'playlist', ?1, 'stream', ?1, ?3, ?4)",
                rusqlite::params![
                    provider,
                    profile,
                    legacy_track,
                    r#"{"audio_profile":"history-fixture-secret","reason":"https://example.test/?api_key=history-fixture-secret"}"#
                ],
            )
            .unwrap();
        let identity = LikeIdentity {
            provider: Some(if provider == "jellyfin" {
                ProviderId::Jellyfin
            } else {
                ProviderId::SoundCloud
            }),
            profile: Some(profile.into()),
            id: "track".into(),
        };
        connection
            .execute(
                "INSERT INTO recommendation_reaction (identity, reaction) VALUES (?1, 'more')",
                [serde_json::to_string(&identity).unwrap()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pinned_object
                     (kind, provider, profile_id, object_id, title, position)
                 VALUES ('album', ?1, ?2, 'object', 'Title', 0)",
                rusqlite::params![provider, profile],
            )
            .unwrap();
    }
    let entity: String = connection
        .query_row(
            "INSERT INTO catalog_entity (kind) VALUES ('album') RETURNING id",
            [],
            |row| row.get(0),
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO catalog_binding
                 (binding_id, entity_id, kind, provider, object_id, native_key,
                  identity_scope, profile_scope, address)
             VALUES (1, ?1, 'album', 'jellyfin', 'object', 'native', 'jelly-a', 'jelly-a', 'http://jelly/album')",
            [&entity],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO catalog_preference (entity_id, binding_id) VALUES (?1, 1)",
            [&entity],
        )
        .unwrap();
    drop(connection);

    assert!(
        store
            .disconnect_account(ProviderId::Jellyfin, "jelly-a", || Some(()))
            .unwrap()
            .is_some()
    );

    let connection = store.connect().unwrap();
    let count = |table: &str, provider: &str, profile: &str| -> i64 {
        connection
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE provider=?1 AND profile_id=?2"),
                rusqlite::params![provider, profile],
                |row| row.get(0),
            )
            .unwrap()
    };
    for table in ["collection_listening", "pinned_object"] {
        assert_eq!(count(table, "jellyfin", "jelly-a"), 0, "{table}");
        assert_eq!(count(table, "soundcloud", "sound-b"), 1, "{table}");
    }
    assert_eq!(count("listening_history", "jellyfin", "jelly-a"), 1);
    assert_eq!(count("listening_history", "soundcloud", "sound-b"), 1);
    let persisted_private_data: bool = connection
        .query_row(
            "SELECT track LIKE '%history-fixture-secret%'
                    OR sound_details LIKE '%history-fixture-secret%'
             FROM listening_history WHERE provider='jellyfin' AND profile_id='jelly-a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!persisted_private_data);
    let history = store.listening_history().unwrap();
    let jellyfin_start = history
        .iter()
        .find(|row| row.platform == Some(ProviderId::Jellyfin))
        .unwrap();
    assert_eq!(jellyfin_start.track.title, "Fixture played");
    assert_eq!(
        jellyfin_start.track.id,
        "https://example.test/track/fixture"
    );
    assert!(jellyfin_start.track.media.is_none());
    assert!(jellyfin_start.track.artwork.is_none());
    let reactions = |profile: &str| -> i64 {
        connection
            .query_row(
                "SELECT COUNT(*) FROM recommendation_reaction
                 WHERE json_extract(identity, '$.profile') = ?1",
                [profile],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(reactions("jelly-a"), 0);
    assert_eq!(reactions("sound-b"), 1);
    let bindings: i64 = connection
        .query_row("SELECT COUNT(*) FROM catalog_binding", [], |row| row.get(0))
        .unwrap();
    let preferences: i64 = connection
        .query_row("SELECT COUNT(*) FROM catalog_preference", [], |row| {
            row.get(0)
        })
        .unwrap();
    let entities: i64 = connection
        .query_row("SELECT COUNT(*) FROM catalog_entity", [], |row| row.get(0))
        .unwrap();
    assert_eq!((bindings, preferences, entities), (0, 0, 0));
}

#[test]
fn disconnecting_last_provider_preserves_local_data_and_live_catalog_redirects() {
    use std::sync::atomic::AtomicBool;

    use crate::{
        music::{CatalogBinding, ObjectKind, ObjectRef, likes::LikeIdentity},
        playback::SoundSource,
        playlist::{Media, PlaylistKey},
    };

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::Spotify;
    let profile = "disconnect-fixture";
    let connection = store.connect().unwrap();
    let capabilities =
        serde_json::json!({"home":true,"profile_selection":false,"device_code":false});
    let reference: String = connection
        .query_row("SELECT hex(randomblob(16))", [], |row| row.get(0))
        .unwrap();
    connection
        .execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
         VALUES (?1, ?2, 'Fixture', ?3, ?4)",
            rusqlite::params![
                provider.as_str(),
                profile,
                capabilities.to_string(),
                reference
            ],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)",
            rusqlite::params![provider.as_str(), profile],
        )
        .unwrap();
    activate_account(&connection, provider, profile).unwrap();
    drop(connection);
    let account = store.account(provider, profile).unwrap().unwrap();

    let local_file = directory.path().join("Recording.wav");
    let mut file_contents = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file_contents.extend(8_000_u32.to_le_bytes());
    file_contents.extend(16_000_u32.to_le_bytes());
    file_contents.extend([2, 0, 16, 0]);
    file_contents.extend(b"data\x04\0\0\0\x00\x10\x00\xf0");
    std::fs::write(&local_file, &file_contents).unwrap();
    let playlist_id = store
        .create_local_playlist("Local recordings", std::slice::from_ref(&local_file))
        .unwrap();
    let playlist = store.local_playlist(playlist_id).unwrap().unwrap();
    let key = PlaylistKey::Local(playlist_id);
    store
        .record_history(&key, &playlist.tracks[0], SoundSource::LocalFile)
        .unwrap();
    let history = store.listening_history().unwrap();
    let stop = AtomicBool::new(false);
    let local_like = LikeIdentity::from_track(&key, &playlist.tracks[0]).unwrap();
    store
        .set_local_like(&local_like, &playlist.tracks[0], true, &stop)
        .unwrap();
    let remote_id = "0000000000000000000001";
    let remote_key = PlaylistKey::Source {
        provider,
        profile: Some(profile.into()),
        id: format!("track:{remote_id}"),
    };
    let mut remote_track = playlist.tracks[0].clone();
    remote_track.id = remote_id.into();
    remote_track.media = Some(Media::Provider {
        provider,
        id: remote_id.into(),
    });
    let remote_like = LikeIdentity::from_track(&remote_key, &remote_track).unwrap();
    store
        .set_local_like(&remote_like, &remote_track, true, &stop)
        .unwrap();

    let public = CatalogBinding::new(
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Album, "3696".into()).unwrap(),
        None,
        None,
    )
    .unwrap();
    let scoped = |id: &str| {
        CatalogBinding::new(
            ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap(),
            Some(profile.into()),
            None,
        )
        .unwrap()
    };
    let bound = scoped("0000000000000000000710");
    let orphan = scoped("0000000000000000000711");
    let orphan_binding = scoped("0000000000000000000712");
    let canonical = store.resolve_catalog_binding(&public).unwrap();
    let previous = store.resolve_catalog_binding(&bound).unwrap();
    let orphan_id = store.resolve_catalog_binding(&orphan).unwrap();
    let orphan_alias = store.resolve_catalog_binding(&orphan_binding).unwrap();
    let generation = store.catalog_generation().unwrap();
    assert_eq!(
        store
            .confirm_catalog_bindings(&[public.clone(), bound.clone()], generation)
            .unwrap(),
        Some(canonical.clone())
    );
    assert_eq!(
        store
            .confirm_catalog_bindings(&[orphan, orphan_binding], generation)
            .unwrap(),
        Some(orphan_id.clone())
    );
    assert!(store.set_catalog_preference(&canonical, &bound).unwrap());
    assert!(
        store
            .save_music_snapshot(provider, Some(&account), "RU", "liked", &["fixture"])
            .unwrap()
    );

    assert!(matches!(
        store
            .disconnect_account(provider, profile, || Some(()))
            .unwrap(),
        Some(Startup::Guest)
    ));
    let store = Store::open(directory.path()).unwrap();
    assert_eq!(std::fs::read(&local_file).unwrap(), file_contents);
    assert_eq!(
        store.local_playlist(playlist_id).unwrap().as_ref(),
        Some(&playlist)
    );
    assert_eq!(store.listening_history().unwrap(), history);
    for identity in [&local_like, &remote_like] {
        assert!(store.local_like(identity).unwrap());
    }
    assert!(matches!(
        crate::state::State::default()
            .begin(crate::state::Intent::Startup)
            .run(&store),
        crate::state::Screen::Home(crate::state::HomeView {
            content: crate::state::HomeContent::Independent,
            ..
        })
    ));
    assert!(store.account(provider, profile).unwrap().is_none());
    assert!(
        store
            .music_snapshot::<Vec<String>>(provider, Some(&account), "RU", "liked")
            .unwrap()
            .is_none()
    );
    assert!(
        !store
            .save_music_snapshot(provider, Some(&account), "RU", "liked", &["late"])
            .unwrap()
    );
    use crate::music::recommendations::{Mode, home_snapshot, wave};
    let (picks, unavailable) = home_snapshot(
        &store,
        Vec::new(),
        Mode::Familiar,
        None,
        wave::Access::Saved,
        &stop,
    )
    .unwrap();
    assert!(unavailable.is_empty());
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].entry.playlist, key);
    let mut wave = wave::start_local(
        &store,
        wave::DiscoveryBalance::default(),
        wave::Access::Saved,
        &stop,
    )
    .unwrap();
    let initial = wave.take_initial_entries();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].track.id, playlist.tracks[0].id);
    assert!(
        wave.feed
            .refill(&store, &initial, &stop)
            .unwrap()
            .take_initial_entries()
            .is_empty()
    );

    let resolved = store.catalog_entity(&previous).unwrap().unwrap();
    assert_eq!(resolved.id, canonical);
    assert_eq!(resolved.bindings, [public]);
    assert!(resolved.preferred.is_none());
    assert!(store.catalog_entity(&orphan_id).unwrap().is_none());
    assert!(store.catalog_entity(&orphan_alias).unwrap().is_none());
}

#[test]
fn pending_remote_like_survives_restart_and_overlays_only_after_confirmation() {
    use crate::playlist::PlaylistTrack;

    let directory = tempfile::tempdir().unwrap();
    let store = Store::versioned_fixture(directory.path(), 74).unwrap();
    let provider = ProviderId::SoundCloud;
    let session = Session {
        provider,
        profile: Profile {
            id: "pending-profile".into(),
            name: "Pending".into(),
        },
        credentials: Credentials::SoundCloud {
            token: "storage-test-pending".into(),
            client_id: "storage-test-client".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let account = store
        .account(provider, &session.profile.id)
        .unwrap()
        .unwrap();
    let _guard = TestCredential(target(provider, &account.credential_ref).unwrap());
    let track = |id: &str| PlaylistTrack {
        id: id.into(),
        title: format!("Track {id}"),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media: None,
    };

    store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO liked_remote_change(provider,profile_id,track_id,written_at_ms,payload,state)
             VALUES (?1,?2,'1',11,?3,0),(?1,?2,'2',12,NULL,1)",
            rusqlite::params![provider.as_str(), account.profile.id, serde_json::to_string(&track("1")).unwrap()],
        )
        .unwrap();
    let written = 11;
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(
        reopened.remote_like_override(&account, "2").unwrap(),
        Some(false)
    );
    assert_eq!(reopened.pending_remote_likes(&account).unwrap().len(), 1);
    assert!(
        reopened
            .save_liked_snapshot(
                &account,
                "US",
                "liked",
                crate::music::likes::timestamp_ms() + 180_000,
                &mut crate::providers::collections::Collection::Liked(Vec::new()),
            )
            .unwrap()
    );
    assert_eq!(reopened.pending_remote_likes(&account).unwrap().len(), 1);
    let mut tracks = Vec::new();
    reopened
        .apply_liked_changes(provider, &session.profile.id, &mut tracks)
        .unwrap();
    assert!(tracks.is_empty());

    let before_replay = crate::music::likes::timestamp_ms();
    assert!(
        reopened
            .confirm_pending_like(&account, "1", written)
            .unwrap()
    );
    assert!(
        reopened
            .save_liked_snapshot(
                &account,
                "US",
                "liked",
                before_replay,
                &mut crate::providers::collections::Collection::Liked(Vec::new()),
            )
            .unwrap()
    );
    assert!(reopened.pending_remote_likes(&account).unwrap().is_empty());
    reopened
        .apply_liked_changes(provider, &session.profile.id, &mut tracks)
        .unwrap();
    assert_eq!(
        tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect::<Vec<_>>(),
        ["1"]
    );

    let discarded = reopened
        .record_remote_like_intent(&account, &track("1"), false)
        .unwrap();
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(
        reopened.remote_like_override(&account, "1").unwrap(),
        Some(true)
    );
    reopened
        .discard_remote_like(&account, "1", discarded)
        .unwrap();
    assert!(reopened.pending_remote_likes(&account).unwrap().is_empty());
    assert_eq!(
        reopened.remote_like_override(&account, "1").unwrap(),
        Some(true)
    );
}

fn pending_like_track() -> crate::playlist::PlaylistTrack {
    crate::playlist::PlaylistTrack {
        id: "track".into(),
        title: "Track".into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media: None,
    }
}

#[test]
fn pending_remote_like_survives_credential_rotation() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::SoundCloud;
    let session = Session {
        provider,
        profile: Profile {
            id: "rotating-profile".into(),
            name: "Rotating".into(),
        },
        credentials: Credentials::SoundCloud {
            token: "storage-test-rotating".into(),
            client_id: "storage-test-client".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let account = store
        .account(provider, &session.profile.id)
        .unwrap()
        .unwrap();
    let _guard = TestCredential(target(provider, &account.credential_ref).unwrap());
    let track = pending_like_track();
    let written = store
        .record_remote_like_intent(&account, &track, true)
        .unwrap();
    assert!(
        store
            .reconnect_account(&session, &account, || Some(()), || {})
            .unwrap()
            .is_some()
    );
    let rotated = store
        .account(provider, &session.profile.id)
        .unwrap()
        .unwrap();
    assert_ne!(rotated.credential_ref, account.credential_ref);
    let _rotated_guard = TestCredential(target(provider, &rotated.credential_ref).unwrap());
    let pending = store.pending_remote_likes(&rotated).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].2, written);
    assert!(
        !store
            .confirm_pending_like(&account, &track.id, written)
            .unwrap()
    );
    assert!(
        store
            .confirm_pending_like(&rotated, &track.id, pending[0].2)
            .unwrap()
    );
    assert!(store.pending_remote_likes(&rotated).unwrap().is_empty());
}

#[test]
fn a_stale_confirmation_does_not_clear_a_newer_like_intent() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::SoundCloud;
    let session = Session {
        provider,
        profile: Profile {
            id: "stale-profile".into(),
            name: "Stale".into(),
        },
        credentials: Credentials::SoundCloud {
            token: "storage-test-stale".into(),
            client_id: "storage-test-client".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let account = store
        .account(provider, &session.profile.id)
        .unwrap()
        .unwrap();
    let _guard = TestCredential(target(provider, &account.credential_ref).unwrap());
    let track = pending_like_track();
    let first = store
        .record_remote_like_intent(&account, &track, true)
        .unwrap();
    let second = store
        .record_remote_like_intent(&account, &track, false)
        .unwrap();
    assert!(second > first);
    assert!(
        !store
            .confirm_pending_like(&account, &track.id, first)
            .unwrap()
    );
    let pending = store.pending_remote_likes(&account).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].2, second);
    store
        .discard_remote_like(&account, &track.id, first)
        .unwrap();
    assert_eq!(store.pending_remote_likes(&account).unwrap().len(), 1);
    store
        .discard_remote_like(&account, &track.id, second)
        .unwrap();
    assert!(store.pending_remote_likes(&account).unwrap().is_empty());
}
