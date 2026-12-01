use super::*;

fn track(id: &str, media: Option<Media>) -> PlaylistTrack {
    PlaylistTrack {
        id: id.into(),
        title: "Mediadeka fixture recording".into(),
        artist: "Mediadeka".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: None,
        artwork: None,
        added: None,
        duration: Some(4),
        media,
    }
}

#[test]
fn a_saved_online_copy_preserves_its_original_identity_and_preferences() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let provider = ProviderId::Jellyfin;
    let key = PlaylistKey::Source {
        provider,
        profile: Some("jellyfin-fixture-account".into()),
        id: "test".into(),
    };
    let id = "29ef048cedd44ff8b81c413058f60d00";
    let track = track(
        id,
        Some(Media::Provider {
            provider,
            id: id.into(),
        }),
    );
    let subject = Subject::new(&key, &track).unwrap();
    let cancelled = AtomicBool::new(false);
    let defaults = [Some(provider), None];
    store.set_like_defaults(&defaults).unwrap();
    set_local(&store, &subject, true, &cancelled).unwrap();
    drop(store);

    let store = Store::open(profile.path()).unwrap();
    assert_eq!(store.like_defaults().unwrap(), defaults);
    let saved = store.local_liked_tracks().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].title, track.title);
    assert_eq!(saved[0].media, track.media);
    assert!(saved[0].added.is_some());
    assert_eq!(
        LikeIdentity::from_track(&PlaylistKey::Local(0), &saved[0]),
        Some(subject.identity.clone())
    );
    assert!(store.local_like(&subject.identity).unwrap());
    set_local(&store, &subject, false, &cancelled).unwrap();
    assert!(store.local_liked_tracks().unwrap().is_empty());
}

#[test]
fn remote_like_intent_survives_the_first_network_failure() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    use crate::providers::{Capabilities, Profile, Session};

    const ID: &str = "29ef048cedd44ff8b81c413058f60d00";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}/", listener.local_addr().unwrap());
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let provider = ProviderId::Jellyfin;
    let session = Session {
        provider,
        profile: Profile {
            id: format!("{server}#{ID}"),
            name: "Retry fixture".into(),
        },
        credentials: Credentials::Jellyfin {
            server,
            device: "test-device".into(),
            access_token: "test-token".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    };
    let profile_id = session.profile.id.clone();
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let account = store.account(provider, &profile_id).unwrap().unwrap();
    let track = track(
        ID,
        Some(Media::Provider {
            provider,
            id: ID.into(),
        }),
    );
    let subject = Subject::new(
        &PlaylistKey::Source {
            provider,
            profile: Some(profile_id.clone()),
            id: "fixture".into(),
        },
        &track,
    )
    .unwrap();
    let recording = Match {
        reference: subject.identity.reference().unwrap(),
        track,
    };
    let destination = Destination {
        provider: Some(provider),
        profile: Some(profile_id.clone()),
        state: State::Ready {
            recording: Arc::new(recording.clone()),
            liked: Some(false),
        },
    };
    let worker = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            if let Ok((mut stream, _)) = listener.accept() {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut request = String::new();
                BufReader::new(&stream).read_line(&mut request).unwrap();
                assert!(request.starts_with("GET /Users/Me "));
                stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no profile request");
            thread::sleep(Duration::from_millis(10));
        }
    });
    let failed = set_remote(
        &store,
        &subject,
        &destination,
        &recording,
        true,
        false,
        &AtomicBool::new(false),
    );
    let reopened = Store::open(profile.path()).unwrap();
    let pending = reopened.pending_remote_likes(&account).unwrap();
    let overlay = reopened.remote_like_override(&account, ID).unwrap();
    reopened
        .disconnect_account(provider, &profile_id, || Some(()))
        .unwrap();
    worker.join().unwrap();
    assert!(failed.is_err());
    assert_eq!(overlay, None);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0, ID);
    assert!(pending[0].1.is_some());
}

#[cfg(all(windows, feature = "capture"))]
#[test]
fn spotify_like_refreshes_once_after_a_rejected_access_token() {
    const CHILD: &str = "MEDIADEKA_TEST_SPOTIFY_LIKE_REFRESH";
    const TEST: &str =
        "music::likes::tests::spotify_like_refreshes_once_after_a_rejected_access_token";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
        time::Duration,
    };

    use crate::providers::{
        Capabilities, Credentials, Profile, Session, SpotifySessionCredentials,
        use_spotify_loopback_for_test,
    };

    const PROFILE: &str = "spotify-rotation-fixture";
    const TRACK: &str = "4uLU6hMCjMI75M1A2tKUQC";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    use_spotify_loopback_for_test(base);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&seen);
    let server = thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let method = line.split(' ').next().unwrap().to_owned();
            let path = line.split(' ').nth(1).unwrap().to_owned();
            let mut authorization = None;
            let mut length = 0;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("authorization") {
                        authorization = Some(value.trim().to_owned());
                    }
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            observed
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), authorization.clone()));
            let (status, payload) = if method == "POST" && path == "/api/token" {
                (
                    "200 OK",
                    r#"{"access_token":"fresh-access","refresh_token":"rotated-refresh","expires_in":3600}"#
                        .to_owned(),
                )
            } else if method == "PUT"
                && path.starts_with("/v1/me/library")
                && authorization.as_deref() == Some("Bearer old-access")
            {
                ("401 Unauthorized", "{}".to_owned())
            } else if method == "PUT" && path.starts_with("/v1/me/library") {
                ("200 OK", "{}".to_owned())
            } else {
                ("404 Not Found", "{}".to_owned())
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
            .unwrap();
        }
    });

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let profile = Profile {
        id: PROFILE.into(),
        name: "Spotify rotation fixture".into(),
    };
    let session = Session {
        provider: ProviderId::Spotify,
        profile: profile.clone(),
        credentials: Credentials::Spotify {
            client_id: "fixture-client".into(),
            access_token: "old-access".into(),
            refresh_token: "old-refresh".into(),
            access_expires_at: Some(crate::providers::epoch_seconds().unwrap() + 3600),
            librespot: Some(SpotifySessionCredentials {
                username: PROFILE.into(),
                auth_data: vec![1],
            }),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let before = store
        .account(ProviderId::Spotify, PROFILE)
        .unwrap()
        .unwrap();
    let remote_track = track(
        TRACK,
        Some(Media::Provider {
            provider: ProviderId::Spotify,
            id: TRACK.into(),
        }),
    );
    let subject_track = track(
        "local-copy",
        Some(Media::File(std::path::PathBuf::from("fixture.wav"))),
    );
    let subject = Subject::new(&PlaylistKey::Local(0), &subject_track).unwrap();
    let recording = Match {
        reference: crate::model::ObjectRef::native(
            ProviderId::Spotify,
            ObjectKind::Track,
            TRACK.into(),
        )
        .unwrap(),
        track: remote_track,
    };
    let destination = Destination {
        provider: Some(ProviderId::Spotify),
        profile: Some(PROFILE.into()),
        state: State::Ready {
            recording: Arc::new(recording.clone()),
            liked: Some(false),
        },
    };
    let result = set_remote(
        &store,
        &subject,
        &destination,
        &recording,
        true,
        false,
        &AtomicBool::new(false),
    );
    server.join().unwrap();
    result.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[0].0, "PUT");
    assert_eq!(seen[0].2.as_deref(), Some("Bearer old-access"));
    assert_eq!(seen[1].0, "POST");
    assert_eq!(seen[1].1, "/api/token");
    assert_eq!(seen[2].0, "PUT");
    assert_eq!(seen[2].2.as_deref(), Some("Bearer fresh-access"));
    let account = store
        .account(ProviderId::Spotify, PROFILE)
        .unwrap()
        .unwrap();
    assert_ne!(account, before);
    assert!(matches!(
        store.credentials(&account).unwrap().unwrap(),
        Credentials::Spotify { access_token, refresh_token, .. }
            if access_token == "fresh-access" && refresh_token == "rotated-refresh"
    ));
    assert_eq!(
        store.remote_like_override(&account, TRACK).unwrap(),
        Some(true)
    );
}

#[cfg(windows)]
#[test]
#[ignore = "mutates a new track in an isolated Jellyfin fixture and removes the mark"]
fn live_jellyfin_and_mediadeka_favorites() {
    use crate::providers::{
        LoginInput,
        collections::{self, CollectionKind},
        read_playlist, sign_in,
    };

    const REOPEN_PROFILE: &str = "MEDIADEKA_TEST_JELLYFIN_LIKE_REOPEN_PROFILE";
    const REOPEN_TRACK: &str = "MEDIADEKA_TEST_JELLYFIN_LIKE_REOPEN_TRACK";
    if let Some(profile) = std::env::var_os(REOPEN_PROFILE) {
        let store = Store::open(profile).unwrap();
        let account = store
            .preferred_account(ProviderId::Jellyfin)
            .unwrap()
            .unwrap();
        let credentials = store.credentials(&account).unwrap().unwrap();
        let id = std::env::var(REOPEN_TRACK).unwrap();
        let Collection::Liked(tracks) = collections::read(
            &credentials,
            &account.profile,
            CollectionKind::Liked,
            &AtomicBool::new(false),
        )
        .unwrap() else {
            panic!("Jellyfin returned a different collection");
        };
        assert!(tracks.iter().any(|track| track.id == id));
        assert!(
            store
                .local_liked_tracks()
                .unwrap()
                .iter()
                .any(|track| track.id == "local-copy")
        );
        assert_eq!(
            store.remote_like_override(&account, &id).unwrap(),
            Some(true)
        );
        return;
    }

    let cancelled = AtomicBool::new(false);
    let required = |name| std::env::var(name).expect("isolated Jellyfin fixture variable");
    let url = required("MEDIADEKA_TEST_JELLYFIN_URL");
    assert!(
        url::Url::parse(&url)
            .unwrap()
            .host_str()
            .is_some_and(|host| host == "127.0.0.1")
    );
    let provider = ProviderId::Jellyfin;
    let session = sign_in(
        provider,
        LoginInput::JellyfinPassword {
            server: url,
            username: required("MEDIADEKA_TEST_JELLYFIN_USER"),
            password: required("MEDIADEKA_TEST_JELLYFIN_PASSWORD"),
        },
        &cancelled,
        |_| {},
    )
    .unwrap();
    let read_liked = || {
        let Collection::Liked(tracks) = collections::read(
            &session.credentials,
            &session.profile,
            CollectionKind::Liked,
            &cancelled,
        )
        .unwrap() else {
            panic!("Jellyfin expected a track collection");
        };
        tracks
    };
    let playlist = required("MEDIADEKA_TEST_JELLYFIN_PLAYLIST");
    let before = read_liked();
    let initial =
        read_playlist(provider, Some(&session.credentials), &playlist, &cancelled).unwrap();
    let track = initial
        .tracks
        .into_iter()
        .find(|track| track.media.is_some() && before.iter().all(|liked| liked.id != track.id))
        .expect("an initially unliked test recording");
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    store.use_account(&session, || Some(()), || {}).unwrap();
    let id = track.id.clone();
    // Use a local copy to exercise catalog search and explicit confirmation before writing.
    let mut local = track.clone();
    local.id = "local-copy".into();
    local.media = Some(Media::File(profile.path().join("fixture.wav")));
    let subject = Subject::new(&PlaylistKey::Local(0), &local).unwrap();
    let remote = || {
        destinations(&store, &subject)
            .unwrap()
            .into_iter()
            .find(|row| row.provider == Some(provider))
            .unwrap()
    };
    let destination = remote();
    assert!(matches!(destination.state, State::Unmatched));
    let candidates =
        candidates(&store, &subject, provider, &session.profile.id, &cancelled).unwrap();
    let recording = candidates
        .into_iter()
        .find(|recording| recording.reference.id == id)
        .unwrap();
    set_local(&store, &subject, true, &cancelled).unwrap();
    set_remote(
        &store,
        &subject,
        &destination,
        &recording,
        true,
        true,
        &cancelled,
    )
    .unwrap();

    let reopened = Store::open(profile.path()).unwrap();
    let rows = destinations(&reopened, &subject).unwrap();
    let confirmed = reopened.confirmed_track_pairs().unwrap();
    let server_saved = read_liked().into_iter().any(|track| track.id == id);
    let membership = check_remote(&reopened, &destination, &recording, &cancelled);
    let new_process = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "music::likes::tests::live_jellyfin_and_mediadeka_favorites",
            "--ignored",
        ])
        .env(REOPEN_PROFILE, profile.path())
        .env(REOPEN_TRACK, &id)
        .output();
    let mut rejected_track = recording.clone();
    rejected_track.reference.id = "00000000000000000000000000000001".into();
    let rejected = set_remote(
        &reopened,
        &subject,
        &destination,
        &rejected_track,
        true,
        false,
        &cancelled,
    );
    let mapping_retained = reopened.confirmed_track_pairs().unwrap() == confirmed;
    // Always remove the fixture's remote mark before validating recorded evidence.
    set_remote(
        &reopened,
        &subject,
        &destination,
        &recording,
        false,
        true,
        &cancelled,
    )
    .unwrap();
    let server_removed = read_liked().into_iter().all(|track| track.id != id);
    let local_retained = reopened.local_like(&subject.identity).unwrap();
    let _ = reopened.disconnect_account(provider, &session.profile.id, || Some(()));

    assert!(server_saved && server_removed);
    assert!(membership.unwrap());
    let new_process = new_process.unwrap();
    assert!(
        new_process.status.success(),
        "{}{}",
        String::from_utf8_lossy(&new_process.stdout),
        String::from_utf8_lossy(&new_process.stderr)
    );
    assert!(mapping_retained);
    assert_eq!(confirmed.len(), 1);
    assert!(matches!(rows[0].state, State::Local { liked: true }));
    assert!(rows.iter().any(|row| matches!(
        row.state,
        State::Ready {
            liked: Some(true),
            ..
        }
    )));
    assert!(rejected.is_err());
    assert!(local_retained);
    println!(
        "Jellyfin и Mediadeka: поиск, выбор совпадения, две отметки, чтение SQLite и сервера в новом процессе, отдельный отказ и снятие тестового лайка."
    );
}
