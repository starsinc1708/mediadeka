use std::sync::Mutex;

use crate::{
    music::ObjectRef,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{LoginInput, sign_in},
};

use super::*;

#[test]
fn global_search_matches_saved_likes_outside_the_local_index() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let track = saved_recording("track", "Ёлка", "Зимний вечер", 180);
    let identity = LikeIdentity {
        provider: Some(ProviderId::Spotify),
        profile: Some("fixture".into()),
        id: track.id.clone(),
    };
    store
        .set_local_like(&identity, &track, true, &AtomicBool::new(false))
        .unwrap();
    for (input, expected) in [("elka glaive zimnii", 1), ("ёлка летний", 0)] {
        let query = crate::model::SearchQuery::parse(input).unwrap();
        let matches = local::matching_tracks(&store, &query, 30, &AtomicBool::new(false)).unwrap();
        assert_eq!(matches.len(), expected, "{input}");
        if let Some(entry) = matches.first() {
            assert_eq!(entry.title, "Ёлка");
            assert_eq!(entry.key.0, Scope::Local);
            assert!(entry.liked);
        }
    }
}

#[test]
fn saved_recordings_need_a_confirmed_link_not_matching_release_text() {
    let source_track = saved_recording("12AbCdEfgHiJkL0mNOpQRs", "Same", "Same", 142);
    let target_track = saved_recording("100:200", "Same", "Same", 142);
    let other = saved_recording("101:200", "Same (Live)", "Same", 142);
    let mut local = saved_recording("own.flac", "Same", "Same", 142);
    local.media = Some(Media::File("own.flac".into()));
    let spotify = ProviderId::Spotify;
    let yandex = ProviderId::YandexMusic;
    let rows: [Arc<[Entry]>; 3] = [
        vec![Entry::track(
            Scope::Local,
            PlaylistKey::Local(7),
            local,
            true,
        )]
        .into(),
        source_entries(
            spotify,
            "first",
            Collection::Liked(vec![source_track.clone(), source_track]),
        )
        .into(),
        source_entries(
            yandex,
            "second",
            Collection::Liked(vec![target_track, other]),
        )
        .into(),
    ];
    let identity = |batch: usize| {
        let EntryAction::Track(key, track) = &rows[batch][0].action else {
            panic!("expected track")
        };
        LikeIdentity::from_track(key, track).unwrap()
    };
    assert_eq!(
        LibraryIndex::build(rows.clone(), &MatchLinks::default())
            .rows
            .len(),
        4
    );
    let links = MatchLinks {
        choices: vec![(identity(0), identity(1)), (identity(0), identity(2))],
        ..Default::default()
    };
    let index = LibraryIndex::build(rows, &links);
    assert_eq!(index.rows.len(), 2);
    let joined = index
        .rows
        .iter()
        .find(|row| row.entries().count() == 3)
        .unwrap();
    for (provider, profile, expected) in [
        (spotify, "first", "12AbCdEfgHiJkL0mNOpQRs"),
        (yandex, "second", "100:200"),
    ] {
        let entry = joined.entry(&[Scope::Provider {
            provider,
            profile: profile.into(),
        }]);
        let EntryAction::Track(key, track) = &entry.action else {
            panic!("expected track")
        };
        assert_eq!(key.connected_source(), Some((provider, Some(profile))));
        assert_eq!(track.id, expected);
    }
    assert!(matches!(
        joined.entry(&[Scope::Local]).action,
        EntryAction::Track(PlaylistKey::Local(7), _)
    ));
}

#[test]
fn a_confirmed_like_link_with_conflicting_version_labels_keeps_both_tracks() {
    let rows = [
        source_entries(
            ProviderId::Spotify,
            "first",
            Collection::Liked(vec![saved_recording(
                "12AbCdEfgHiJkL0mNOpQRs",
                "Song (Explicit)",
                "Album",
                142,
            )]),
        ),
        source_entries(
            ProviderId::YandexMusic,
            "second",
            Collection::Liked(vec![saved_recording(
                "100:200",
                "Song (Clean)",
                "Album",
                142,
            )]),
        ),
    ];
    let identity = |batch: usize| {
        let EntryAction::Track(key, track) = &rows[batch][0].action else {
            panic!("expected track")
        };
        LikeIdentity::from_track(key, track).unwrap()
    };
    let links = MatchLinks {
        choices: vec![(identity(0), identity(1))],
        ..Default::default()
    };
    assert_eq!(
        LibraryIndex::build(rows.map(Arc::from), &links).rows.len(),
        2
    );
}

#[test]
fn revoked_or_switched_endpoints_cannot_bridge_two_current_likes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let db = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    db.execute_batch(
        "INSERT INTO account (provider,profile_id,display_name,capabilities,credential_ref) VALUES
         ('youtube-music','me','Me','{}','youtube-key'),
         ('spotify','me','Me','{}','spotify-key'), ('spotify','other','Other','{}','other-key');
         INSERT INTO account_source VALUES ('youtube-music','me'),('spotify','me');",
    )
    .unwrap();
    let id = |provider, track: &str| LikeIdentity {
        provider,
        profile: provider.map(|_| "me".to_owned()),
        id: track.to_owned(),
    };
    let local = id(None, "own.flac");
    let youtube = id(Some(ProviderId::YouTubeMusic), "xyzabc01_00");
    let spotify = id(Some(ProviderId::Spotify), "12AbCdEfgHiJkL0mNOpQRs");
    let save_pair = |source: &LikeIdentity, target: &LikeIdentity| {
        db.execute(
            "INSERT INTO confirmed_track_link(source,provider,profile_id,target) VALUES (?1,?2,'me',?3)",
            rusqlite::params![serde_json::to_string(source).unwrap(), target.provider.unwrap().as_str(), serde_json::to_string(target).unwrap()],
        ).unwrap();
    };
    save_pair(&local, &spotify);
    save_pair(&spotify, &youtube);
    assert_eq!(store.confirmed_track_pairs().unwrap().len(), 2);
    db.execute(
        "INSERT INTO music_revoked VALUES ('spotify','me','spotify-key')",
        [],
    )
    .unwrap();
    assert!(store.confirmed_track_pairs().unwrap().is_empty());
    db.execute("DELETE FROM music_revoked", []).unwrap();
    db.execute(
        "UPDATE account_source SET profile_id='other' WHERE provider='spotify'",
        [],
    )
    .unwrap();
    assert!(store.confirmed_track_pairs().unwrap().is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM confirmed_track_link", [], |row| row
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        2
    );
}

#[test]
fn ambiguous_saved_recordings_do_not_create_cross_service_groups() {
    let spotify = [
        saved_recording("12AbCdEfgHiJkL0mNOpQRs", "Weird", "Y’all", 85),
        saved_recording("12AbCdEfgHiJkL0mNOpQRt", "Weird", "Y’all", 86),
        saved_recording("12AbCdEfgHiJkL0mNOpQRu", "Seconds", "Y’all", 100),
    ];
    let yandex = [
        saved_recording("100:200", "Weird", "Y’all", 85),
        saved_recording("101:200", "Seconds", "Y’all", 102),
    ];
    let youtube = [saved_recording("xyzabc01_00", "Seconds", "Y’all", 104)];
    let index = LibraryIndex::build(
        [
            source_entries(
                ProviderId::Spotify,
                "sample",
                Collection::Liked(spotify.into()),
            )
            .into(),
            source_entries(
                ProviderId::YandexMusic,
                "sample",
                Collection::Liked(yandex.into()),
            )
            .into(),
            source_entries(
                ProviderId::YouTubeMusic,
                "sample",
                Collection::Liked(youtube.into()),
            )
            .into(),
        ],
        &MatchLinks::default(),
    );
    assert_eq!(index.rows.len(), 6);
}

fn saved_recording(id: &str, title: &str, album: &str, duration: u32) -> PlaylistTrack {
    PlaylistTrack {
        id: id.into(),
        title: title.into(),
        artist: "glaive".into(),
        artists: vec!["glaive".into()],
        artist_credits: Vec::new(),
        album: Some(album.into()),
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(duration),
        media: None,
    }
}

#[test]
fn confirmed_recordings_share_one_row_and_keep_the_earliest_known_date() {
    let spotify = ProviderId::Spotify;
    let yandex = ProviderId::YandexMusic;
    let soundcloud = ProviderId::SoundCloud;
    let spotify_id = "12AbCdEfgHiJkL0mNOpQRs";
    let spotify_rows = source(spotify, &[("Spotify Name", spotify_id, "2026-11-22")]);
    let yandex_rows = source(
        yandex,
        &[("Yandex Name", "100:200", "2026-10-15T09:00:00+04:00")],
    );
    let soundcloud_rows = source(soundcloud, &[("Spotify Name", "123", "2026-11-01")]);
    let source_ref = ObjectRef {
        provider: spotify,
        kind: ObjectKind::Track,
        id: spotify_id.into(),
    };
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let region = region();
    assert!(
        store
            .claim_music_match(&region, &source_ref, 100, 150)
            .unwrap()
    );
    store
        .save_music_match(
            &region,
            &[source_ref],
            150,
            999,
            &serde_json::json!({
                "links": [{
                    "platform": "yandex-music",
                    "id": "100:201",
                    "url": "https://music.yandex.ru/album/201/track/100",
                    "evidence": "Название, исполнители, версия и длительность",
                    "checked_at": 100
                }]
            }),
        )
        .unwrap();
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    let links = MatchLinks::load(&reopened, &region, ObjectKind::Track).unwrap();
    let index = LibraryIndex::build([spotify_rows, yandex_rows, soundcloud_rows], &links);
    let summary = index.project(&[], None, "", false, LibrarySort::Recent);
    assert_eq!(summary.visible.len(), 2);
    assert_eq!(summary.visible_providers, 3);
    assert_eq!(scope_count(&summary, spotify, "sample"), 1);
    assert_eq!(scope_count(&summary, yandex, "sample"), 1);
    assert_eq!(scope_count(&summary, soundcloud, "sample"), 1);
    let merged = &index.rows[summary.visible[1]];
    assert_eq!(merged.added, summary.first_added);
    assert_eq!(merged.scopes().count(), 2);
    assert_eq!(merged.added, Some(1792040400));

    let source = Scope::Provider {
        provider: yandex,
        profile: "sample".into(),
    };
    let filtered = index.project(
        std::slice::from_ref(&source),
        None,
        "Spotify Name",
        false,
        LibrarySort::Title,
    );
    assert_eq!(filtered.visible.len(), 1);
    assert_eq!(
        index.rows[filtered.visible[0]]
            .entry(std::slice::from_ref(&source))
            .title,
        "Yandex Name"
    );
    assert_eq!(filtered.unfiltered, 2);
    let other_profile = Scope::Provider {
        provider: yandex,
        profile: "other".into(),
    };
    assert!(
        index
            .project(&[other_profile], None, "", false, LibrarySort::Title)
            .visible
            .is_empty()
    );
}

#[test]
fn confirmed_public_permalink_joins_its_native_catalog_recording() {
    let spotify = ProviderId::Spotify;
    let soundcloud = ProviderId::SoundCloud;
    let spotify_id = "12AbCdEfgHiJkL0mNOpQRs";
    let source_ref = ObjectRef {
        provider: spotify,
        kind: ObjectKind::Track,
        id: spotify_id.into(),
    };
    let soundcloud_ref = |id: &str| ObjectRef {
        provider: soundcloud,
        kind: ObjectKind::Track,
        id: id.to_owned(),
    };
    let link = crate::music::ConfirmedLink {
        platform: soundcloud.as_str().into(),
        id: "artist/recording".into(),
        url: "https://soundcloud.com/artist/recording".into(),
        evidence: "ISRC".into(),
        checked_at: 100,
    };
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert!(
        store
            .claim_music_match("FR", &source_ref, 100, 150)
            .unwrap()
    );
    store
        .save_music_match(
            "FR",
            &[source_ref],
            150,
            999,
            &serde_json::json!({"links": [&link]}),
        )
        .unwrap();
    store
        .remember_music_aliases("FR", &soundcloud_ref("123"), std::slice::from_ref(&link))
        .unwrap();
    store
        .remember_music_aliases("DE", &soundcloud_ref("456"), &[link])
        .unwrap();
    drop(store);

    let reopened = Store::open(directory.path()).unwrap();
    let links = MatchLinks::load(&reopened, "FR", ObjectKind::Track).unwrap();
    let index = LibraryIndex::build(
        [
            source(spotify, &[("Recording", spotify_id, "2026-11-22")]),
            source(
                soundcloud,
                &[
                    ("Recording", "123", "2026-10-15"),
                    ("Recording", "456", "2026-11-01"),
                ],
            ),
        ],
        &links,
    );
    assert_eq!(index.rows.len(), 2);
    let merged = index
        .rows
        .iter()
        .find(|row| row.scopes().count() == 2)
        .unwrap();
    assert!(
        merged
            .entries()
            .any(|entry| entry.key.1 == EntryId::Source("123".into()))
    );
}

#[test]
fn local_folder_files_supply_the_downloaded_and_saved_groups() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Imported");
    std::fs::create_dir_all(&folder).unwrap();
    let track = folder.join("Blue.wav");
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&[40, 0, 0, 0]);
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&[
        16, 0, 0, 0, 1, 0, 1, 0, 64, 31, 0, 0, 128, 62, 0, 0, 2, 0, 16, 0,
    ]);
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&[4, 0, 0, 0, 0, 0, 1, 0]);
    std::fs::write(&track, wave).unwrap();
    std::fs::write(folder.join("notes.txt"), "notes").unwrap();
    let store = Store::open(directory.path()).unwrap();
    let id = store
        .create_local_playlist("First", std::slice::from_ref(&folder))
        .unwrap();
    store.create_local_playlist("Second", &[track]).unwrap();
    let database = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&database).unwrap();
    database.execute("UPDATE local_playlist_track SET artist = 'Artist', album = 'Album' WHERE playlist_id = ?1", [id]).unwrap();
    let albums = local::read(&store, CollectionKind::Albums).unwrap();
    assert_eq!(albums.len(), 1);
    let EntryAction::LocalGroup(group) = &albums[0].action else {
        panic!("local album");
    };
    let artists = local::read(&store, CollectionKind::Artists).unwrap();
    assert_eq!(artists[0].title, "Artist");
    let local = local::read(&store, CollectionKind::Liked).unwrap();
    let index = LibraryIndex::build([local.into()], &MatchLinks::default());
    let result = index.project(
        &[Scope::Local],
        Some(group),
        "blue",
        true,
        LibrarySort::Title,
    );
    assert_eq!(result.visible.len(), 1);
    assert_eq!(result.downloaded, 1);
    assert_eq!(result.scope_counts[&Scope::Local], 1);
    let playlists = store.local_playlists().unwrap();
    assert_eq!(playlists.len(), 2);
    assert!(
        playlists
            .iter()
            .all(|playlist| playlist.has_files && playlist.track_count == 1)
    );
}

fn source(provider: ProviderId, tracks: &[(&str, &str, &str)]) -> Arc<[Entry]> {
    index::source_entries(
        provider,
        "sample",
        Collection::Liked(
            tracks
                .iter()
                .map(|&(title, id, added)| PlaylistTrack {
                    title: title.into(),
                    id: id.into(),
                    artist: "Artist".into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album_ref: None,
                    album: None,
                    artwork: None,
                    added: Some(added.into()),
                    duration: Some(197),
                    media: Some(Media::Provider {
                        provider,
                        id: id.into(),
                    }),
                })
                .collect(),
        ),
    )
    .into()
}

#[test]
#[ignore = "reads the isolated Jellyfin stage 4 profile using actual connected collection loading"]
fn live_jellyfin_unified_library() {
    let cancelled = AtomicBool::new(false);
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let env = |field| {
        std::env::var(format!("MEDIADEKA_TEST_JELLYFIN_{field}")).expect("fixture environment")
    };
    let session = sign_in(
        ProviderId::Jellyfin,
        LoginInput::JellyfinPassword {
            server: env("URL"),
            username: env("USER"),
            password: env("PASSWORD"),
        },
        &cancelled,
        |_| {},
    )
    .unwrap();
    store.connect_account(&session, || Some(()), || {}).unwrap();
    let result = probe_jellyfin(&store, &cancelled, &env("PLAYLIST"));
    store
        .disconnect_account(ProviderId::Jellyfin, &session.profile.id, || Some(()))
        .unwrap();
    result.unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "reads the connected Spotify profile and saves its stage 4 snapshots"]
fn live_spotify_unified_library() {
    let directory = std::env::var_os("MEDIADEKA_SPOTIFY_TEST_PROFILE").expect("test profile");
    let store = Store::open(&directory).expect("open Spotify profile");
    let account = store
        .preferred_account(ProviderId::Spotify)
        .unwrap()
        .expect("connected Spotify profile");
    let account = store
        .account(ProviderId::Spotify, &account.profile.id)
        .unwrap()
        .unwrap();
    let region = region();
    let cancelled = AtomicBool::new(false);
    let credentials = store
        .credentials(&account)
        .unwrap()
        .expect("Spotify account access");
    for (kind, object_kind) in [
        (CollectionKind::Albums, ObjectKind::Album),
        (CollectionKind::Artists, ObjectKind::Artist),
    ] {
        let entries = match refresh(&store, &account, &region, kind, &cancelled)
            .unwrap()
            .expect("active account")
        {
            CollectionUpdate::Data { entries, .. } => entries,
            CollectionUpdate::Error { message, .. } => panic!("{kind:?}: {message}"),
            _ => panic!("expected Spotify {kind:?} collection"),
        };
        let entry = entries
            .iter()
            .find(|entry| {
                !entry.title.is_empty()
                    && entry.artwork.is_some()
                    && entry.added.is_some()
                    && (kind != CollectionKind::Albums
                        || (entry.year.is_some() && !entry.subtitle.is_empty()))
            })
            .expect("Spotify profile must contain a collection with metadata");
        let EntryAction::Object { object, .. } = &entry.action else {
            panic!("expected navigable Spotify {kind:?} entry");
        };
        assert_eq!(object.kind, object_kind);
        if kind == CollectionKind::Albums {
            let page = crate::providers::catalog::read(object, Some(&credentials), &cancelled)
                .expect("open saved Spotify album");
            assert_eq!(page.title, entry.title);
            assert_eq!(page.year, entry.year);
            assert!(!page.tracks.is_empty());
        }
        let reopened = Store::open(&directory).unwrap();
        let snapshot = cached_data(&reopened, &account, &region, kind)
            .unwrap()
            .expect("persisted Spotify snapshot");
        let CollectionUpdate::Data {
            entries: cached, ..
        } = data(&account, snapshot)
        else {
            unreachable!()
        };
        assert_eq!(cached.len(), entries.len());
        assert!(
            cached
                .iter()
                .any(|cached| cached.key == entry.key && cached.year == entry.year)
        );
        let index = LibraryIndex::build([entries], &MatchLinks::default());
        let projection = index.project(&[], None, "", false, LibrarySort::Recent);
        assert_eq!(
            provider_count(&projection, ProviderId::Spotify),
            cached.len()
        );
        println!(
            "{kind:?}: {} Spotify library entries, persisted and projected",
            cached.len()
        );
    }
}

fn probe_jellyfin(store: &Store, cancelled: &AtomicBool, playlist: &str) -> Result<(), String> {
    for (kind, expected) in [
        (CollectionKind::Liked, "Mediadeka Jellyfin Acceptance"),
        (CollectionKind::Albums, "Mediadeka Acceptance Collection"),
        (CollectionKind::Artists, "Mediadeka"),
        (CollectionKind::Playlists, playlist),
    ] {
        let remote = Mutex::new(None);
        let errors = Mutex::new(Vec::new());
        load_from_store(store, kind, cancelled, |update| match update {
            CollectionUpdate::Data {
                provider: ProviderId::Jellyfin,
                entries,
                ..
            } => {
                *remote.lock().unwrap() = Some(entries);
            }
            CollectionUpdate::Error { message, .. } | CollectionUpdate::Issue(message) => {
                errors.lock().unwrap().push(message);
            }
            _ => {}
        })
        .map_err(|error| error.to_string())?;
        if !errors.lock().unwrap().is_empty() {
            return Err(format!("{kind:?}: {:?}", errors.into_inner().unwrap()));
        }
        let rows = remote
            .into_inner()
            .unwrap()
            .ok_or_else(|| format!("{kind:?}: no Jellyfin rows"))?;
        if !rows.iter().any(|row| {
            row.title == expected
                || matches!(
                    &row.action, EntryAction::Object { object, .. } if object.id == expected
                )
        }) {
            return Err(format!(
                "{kind:?}: {expected} absent from {:?}",
                rows.iter().map(|row| &row.title).collect::<Vec<_>>()
            ));
        }
        let index = LibraryIndex::build([rows], &MatchLinks::default());
        let projection = index.project(&[], None, "", false, LibrarySort::Recent);
        assert_eq!(
            provider_count(&projection, ProviderId::Jellyfin),
            projection.visible.len()
        );
        println!(
            "{kind:?}: {} library rows via Jellyfin",
            projection.visible.len()
        );
    }
    Ok(())
}

#[test]
fn all_space_keeps_two_profiles_of_one_provider_apart() {
    let provider = ProviderId::Jellyfin;
    let track = |id: &str, title: &str| PlaylistTrack {
        id: id.into(),
        title: title.into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: Some("Album".into()),
        artwork: None,
        added: None,
        duration: None,
        media: None,
    };
    let first = source_entries(
        provider,
        "first",
        Collection::Liked(vec![track("first-1", "First track")]),
    );
    let second = source_entries(
        provider,
        "second",
        Collection::Liked(vec![track("second-1", "Second track")]),
    );
    let index = LibraryIndex::build([first.into(), second.into()], &MatchLinks::default());
    let all = index.project(&[], None, "", false, LibrarySort::Title);
    assert_eq!(all.visible.len(), 2);
    assert_eq!(all.visible_providers, 1);
    assert_eq!(scope_count(&all, provider, "first"), 1);
    assert_eq!(scope_count(&all, provider, "second"), 1);

    let only_second = index.project(
        &[Scope::Provider {
            provider,
            profile: "second".into(),
        }],
        None,
        "",
        false,
        LibrarySort::Title,
    );
    assert_eq!(only_second.visible.len(), 1);
    assert_eq!(
        index.rows[only_second.visible[0]].entry(&[]).title,
        "Second track"
    );
}

#[test]
fn all_space_shows_a_shared_track_once_with_both_profiles() {
    let provider = ProviderId::Spotify;
    let track = PlaylistTrack {
        id: "spotify-shared".into(),
        title: "Shared track".into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: Some("Album".into()),
        artwork: None,
        added: None,
        duration: None,
        media: None,
    };
    let first = source_entries(provider, "first", Collection::Liked(vec![track.clone()]));
    let second = source_entries(provider, "second", Collection::Liked(vec![track]));
    let index = LibraryIndex::build([first.into(), second.into()], &MatchLinks::default());
    let all = index.project(&[], None, "", false, LibrarySort::Title);
    assert_eq!(all.visible.len(), 1);
    assert_eq!(index.rows[all.visible[0]].scopes().count(), 2);
    assert_eq!(scope_count(&all, provider, "first"), 1);
    assert_eq!(scope_count(&all, provider, "second"), 1);
}

fn scope_count(results: &LibraryResults, provider: ProviderId, profile: &str) -> usize {
    results
        .scope_counts
        .get(&Scope::Provider {
            provider,
            profile: profile.to_owned(),
        })
        .copied()
        .unwrap_or_default()
}

fn provider_count(results: &LibraryResults, provider: ProviderId) -> usize {
    results
        .scope_counts
        .iter()
        .filter(|(scope, _)| scope.provider() == Some(provider))
        .map(|(_, count)| *count)
        .sum()
}
