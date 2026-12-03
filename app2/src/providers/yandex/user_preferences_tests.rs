use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use super::{
    Credentials, ErrorKind, PlaylistVisibility, Profile, playlist_visibility,
    set_playlist_visibility,
    suppression::{self, Kind},
    test_server,
};

#[test]
fn preferences_use_authenticated_account_and_confirm_remote_changes() {
    const CHILD: &str = "MEDIADEKA_TEST_YANDEX_PREFERENCES_FIXTURE";
    const TEST: &str = concat!(
        "providers::yandex::user_preferences_tests::",
        "preferences_use_authenticated_account_and_confirm_remote_changes"
    );
    if std::env::var_os(CHILD).is_none() {
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "1")
                .status()
                .unwrap()
                .success()
        );
        return;
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    test_server::use_loopback(listener.local_addr().unwrap());
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        let account = json!({"result":{"account":{"uid":7,"displayName":"Fixture"}}});
        let playlist = json!({"result":{"owner":{"uid":7},"kind":42,"visibility":"private"}});
        let public = json!({"result":{"uid":7,"kind":42,"visibility":"public"}});
        let status = ("GET /account/status", "", &account);
        let lookup = ("GET /users/7/playlists/42", "", &playlist);
        let owned_alias = ("GET /users/listener/playlists/42", "", &playlist);
        for (request, form, response) in [
            status,
            lookup,
            status,
            owned_alias,
            (
                "POST /users/7/playlists/42/visibility",
                "value=public",
                &public,
            ),
            status,
            ("GET /users/7/playlists/42", "", &public),
            (
                "POST /users/7/playlists/42/visibility",
                "value=private",
                &playlist,
            ),
            status,
            lookup,
            status,
            lookup,
            (
                "POST /users/7/playlists/42/visibility",
                "value=public",
                &json!({"result":{"uid":8,"kind":42,"visibility":"public"}}),
            ),
            status,
            (
                "GET /users/7/dislikes/tracks?if_modified_since_revision=0",
                "",
                &json!({"result":{"library":{"tracks":[{"id":10,"albumId":20},{"id":11}]}}}),
            ),
            (
                "GET /tracks?track-ids=10:20,11",
                "",
                &json!({"result":[{"id":10,"title":"Track","artists":[{"name":"Artist"}]}]}),
            ),
            status,
            (
                "GET /users/7/dislikes/artists",
                "",
                &json!({"result":[{"id":80,"name":"Other artist"}]}),
            ),
            status,
            (
                "POST /users/7/dislikes/tracks/remove",
                "track-ids=11",
                &json!({"result":{"revision":12}}),
            ),
            status,
            (
                "POST /users/7/dislikes/artists/remove",
                "artist-ids=80",
                &json!({"result":"ok"}),
            ),
            status,
        ] {
            step(listener.accept().unwrap().0, request, form, response);
        }
        done.send(()).unwrap();
    });

    let credentials = Credentials::YandexMusic {
        access_token: "fixture-yandex-token".into(),
        refresh_token: None,
        access_expires_at: None,
    };
    let profile = Profile {
        id: "7".into(),
        name: "Fixture".into(),
    };
    let cancelled = AtomicBool::new(false);
    assert_eq!(
        playlist_visibility(&credentials, &profile, "7:42", &cancelled).unwrap(),
        Some(PlaylistVisibility::Private)
    );
    let publish = |id| {
        set_playlist_visibility(
            &credentials,
            &profile,
            id,
            PlaylistVisibility::Public,
            &cancelled,
        )
    };
    assert_eq!(publish("listener:42").unwrap(), PlaylistVisibility::Public);
    for _ in 0..2 {
        assert_eq!(
            set_playlist_visibility(
                &credentials,
                &profile,
                "7:42",
                PlaylistVisibility::Private,
                &cancelled,
            )
            .unwrap(),
            PlaylistVisibility::Private
        );
    }
    assert_eq!(
        publish("7:42").unwrap_err().kind,
        ErrorKind::InvalidResponse
    );

    let tracks = suppression::read(&credentials, &profile, Kind::Track, &cancelled).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(
        (
            tracks[0].id.as_str(),
            tracks[0].title.as_str(),
            tracks[0].subtitle.as_str()
        ),
        ("10", "Track", "Artist")
    );
    assert!(!tracks[0].unavailable);
    assert_eq!(tracks[1].id, "11");
    assert!(tracks[1].unavailable);
    assert!(tracks[1].title.is_empty());
    let artists = suppression::read(&credentials, &profile, Kind::Artist, &cancelled).unwrap();
    assert_eq!(artists[0].title, "Other artist");
    suppression::remove(
        &credentials,
        &profile,
        Kind::Track,
        &tracks[1].id,
        &cancelled,
    )
    .unwrap();
    suppression::remove(
        &credentials,
        &profile,
        Kind::Artist,
        &artists[0].id,
        &cancelled,
    )
    .unwrap();

    let other = Profile {
        id: "8".into(),
        ..profile
    };
    assert_eq!(
        suppression::remove(&credentials, &other, Kind::Artist, "80", &cancelled)
            .unwrap_err()
            .kind,
        ErrorKind::Expired
    );
    assert!(suppression::remove(&credentials, &other, Kind::Track, "11:20", &cancelled).is_err());
    finished.recv_timeout(Duration::from_secs(2)).unwrap();
}

fn step(mut stream: TcpStream, request: &str, form: &str, response: &Value) {
    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end().strip_suffix(" HTTP/1.1"), Some(request));
    let mut authorized = false;
    let mut length = 0;
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if line.eq_ignore_ascii_case("Authorization: OAuth fixture-yandex-token") {
            authorized = true;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    assert!(authorized);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    assert_eq!(body, form.as_bytes());
    let response = response.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
}
