use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::Ordering,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::json;

use crate::model::{Media, ObjectRef};

use super::*;

const USER: &str = "Fixture user";
const PASSWORD: &str = "fixture password+%";
const KEY: &str = "fixture-key+%";
const PREFIX: &str = "/media/rest/";

#[test]
fn server_scope_keeps_the_base_path_and_rejects_unsafe_addresses() {
    let normalized = server(" https://MUSIC.example:443/media/// ").unwrap();
    assert_eq!(normalized.as_str(), "https://music.example/media");
    assert_eq!(normalized, server("https://music.example/media").unwrap());
    for valid in [
        "http://127.0.0.1:4533",
        "http://localhost:4533",
        "http://192.168.3.15",
        "http://172.16.0.3",
        "http://10.0.0.8",
        "http://[::1]:4533",
        "http://[fd92::1]",
    ] {
        assert!(server(valid).is_ok(), "{valid}");
    }
    for invalid in [
        "http://music.example",
        "http://172.32.0.3",
        "http://169.254.169.254",
        "https://alice:secret@music.example",
        "https://music.example?u=alice",
        "https://music.example#fragment",
        "ftp://music.example",
    ] {
        assert_eq!(server(invalid).unwrap_err().kind, ErrorKind::InvalidInput);
    }
    let scoped = profile_id(normalized.as_str(), USER);
    assert_ne!(scoped, profile_id(normalized.as_str(), "Another user"));
    assert_ne!(scoped, profile_id("https://music.example/other", USER));
    assert_ne!(scoped, profile_id("https://music.example:4533/media", USER));
}

#[test]
fn starred_albums_reject_foreign_server_and_partial_metadata() {
    use crate::providers::collections::{Collection, CollectionKind};

    let (base, fixture) = serve(|listener| {
        for last in [json!({"id":"b","name":"B"}), json!({"id":"b"})] {
            Incoming::read(listener, "getStarred2").json(json!({
                "starred2":{"album":[{"id":"a","name":"A"},last]}
            }));
        }
    });
    let server = server(&base).unwrap().to_string();
    let profile = profile_id(&server, USER);
    let credentials = Credentials::OpenSubsonic {
        server,
        username: USER.into(),
        auth: OpenSubsonicAuth::Password {
            password: PASSWORD.into(),
        },
    };
    let read = |profile: &str| {
        read_collection(
            &credentials,
            profile,
            CollectionKind::Albums,
            &AtomicBool::new(false),
        )
    };
    assert_eq!(
        read(&profile_id("https://other.example", USER))
            .unwrap_err()
            .kind,
        ErrorKind::Expired
    );
    assert!(matches!(read(&profile),Ok(Collection::Albums(rows)) if rows.len()==2));
    assert_eq!(read(&profile).unwrap_err().kind, ErrorKind::InvalidResponse);
    fixture.join().unwrap();
}

#[test]
fn password_auth_catalog_and_playlist_preserve_provider_references() {
    let (base, fixture) = serve(move |listener| {
        let login = Incoming::read(listener, "getUser");
        let salt = login.form["s"].clone();
        assert_eq!(login.form["username"], USER);
        login.assert_password();
        login.json(json!({"user": {"username": USER, "streamRole": true}}));

        let search = Incoming::read(listener, "search3");
        search.assert_password();
        assert_ne!(search.form["s"], salt);
        assert_eq!(search.form["query"], "Fixture + %");
        assert_eq!(search.form["artistCount"], "0");
        assert_eq!(search.form["albumCount"], "0");
        assert_eq!(search.form["songCount"], "20");
        search.json(json!({"searchResult3": {"song": [song()]}}));

        let album = Incoming::read(listener, "getAlbum");
        assert_eq!(album.form["id"], "album-1");
        album.json(json!({"album": {
            "id": "album-1", "name": "Fixture Album", "artist": "Fixture Artist",
            "artistId": "artist-1", "year": 2024, "duration": 15, "song": [song()]
        }}));

        let artist = Incoming::read(listener, "getArtist");
        assert_eq!(artist.form["id"], "artist-1");
        artist.json(json!({"artist": {
            "id": "artist-1", "name": "Fixture Artist",
            "album": [{"id": "album-1", "name": "Fixture Album"}]
        }}));

        let home = Incoming::read(listener, "getAlbumList2");
        assert_eq!(home.form["type"], "newest");
        home.json(json!({"albumList2": {"album": [{"id": "album-1", "name": "Fixture Album"}]}}));

        let list = Incoming::read(listener, "getPlaylists");
        list.json(
            json!({"playlists": {"playlist": [{"id": "playlist-1", "name": "Fixture list"}]}}),
        );

        let list = Incoming::read(listener, "getPlaylist");
        assert_eq!(list.form["id"], "playlist-1");
        list.json(json!({"playlist": {
            "id": "playlist-1", "name": "Fixture list", "owner": USER,
            "entry": [song(), song(), {"id":"video-id","title":"Video","isVideo":true}],
        }}));
    });
    let cancelled = AtomicBool::new(false);
    let session = sign_in(
        &base,
        USER,
        OpenSubsonicAuth::Password {
            password: PASSWORD.into(),
        },
        &cancelled,
    )
    .unwrap();
    assert_eq!(session.profile.name, USER);
    let result = search(
        &session.credentials,
        ObjectKind::Track,
        "Fixture + %",
        &cancelled,
    )
    .unwrap();
    let track = &result[0].tracks[0];
    assert_eq!(track.id, "track-1");
    assert_eq!(track.duration, Some(15));
    assert_eq!(result[0].duration, Some(15_000));
    assert_eq!(
        track.artist_credits[0].reference.as_ref().unwrap().id,
        "artist-1"
    );
    assert_eq!(
        track.media,
        Some(Media::Provider {
            provider: PROVIDER,
            id: "track-1".into()
        })
    );
    let album_ref = track.album_ref.as_ref().unwrap();
    let album = read(album_ref, &session.credentials, &cancelled).unwrap();
    assert_eq!(album.reference, *album_ref);
    assert_eq!(album.tracks, result[0].tracks);
    assert_eq!(album.duration, Some(15_000));
    assert_eq!(album.release_details.unwrap().track_count, Some(1));
    let artist = read(
        track.artist_credits[0].reference.as_ref().unwrap(),
        &session.credentials,
        &cancelled,
    )
    .unwrap();
    assert_eq!(
        ObjectRef::from_item(PROVIDER, &artist.releases[0]).as_ref(),
        Some(album_ref)
    );
    let home = home(&session.credentials, &cancelled).unwrap();
    assert_eq!(home.sections.len(), 2);
    let playlist_ref = ObjectRef::from_item(PROVIDER, &home.items[1]).unwrap();
    assert_eq!(playlist_ref.kind, ObjectKind::Playlist);
    let playlist = playlist(&session.credentials, &playlist_ref.id, &cancelled).unwrap();
    assert_eq!(playlist.tracks.len(), 3);
    assert_eq!(playlist.tracks[0], playlist.tracks[1]);
    assert!(playlist.tracks[2].media.is_none());
    assert!(playlist.link.is_none());
    fixture.join().unwrap();
}

#[test]
fn api_key_cannot_bind_a_profile_without_confirming_its_owner() {
    let (base, fixture) = serve(|listener| {
        let request = Incoming::read(listener, "tokenInfo");
        request.assert_key();
        request.respond(
            "200 OK",
            "Content-Type: application/json\r\n",
            br#"{"subsonic-response":{"status":"failed","error":{"code":0}}}"#,
        );
    });
    let result = sign_in(
        &base,
        "An arbitrary user",
        OpenSubsonicAuth::ApiKey { key: KEY.into() },
        &AtomicBool::new(false),
    );
    assert_eq!(result.err().unwrap().kind, ErrorKind::Unavailable);
    fixture.join().unwrap();
}

#[test]
fn revoked_binding_stops_a_stream_post_before_it_reaches_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let credentials = Credentials::OpenSubsonic {
        server: format!("http://{}", listener.local_addr().unwrap()),
        username: USER.into(),
        auth: OpenSubsonicAuth::ApiKey { key: KEY.into() },
    };
    let cancelled = AtomicBool::new(false);
    let source = prepare_stream(&credentials, "track-1", &cancelled).unwrap();

    let result = source.request(Some("bytes=0-63"), &cancelled, || false);
    assert_eq!(result.unwrap_err().kind, ErrorKind::Expired);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn api_key_verifies_restore_and_streams_range_with_a_form_body() {
    let (base, fixture) = serve(|listener| {
        for username in [USER, USER, "Different account"] {
            let request = Incoming::read(listener, "tokenInfo");
            request.assert_key();
            request.json(json!({"tokenInfo": {"username": username}}));
        }
        let stream = Incoming::read(listener, "stream");
        stream.assert_key();
        assert_eq!(stream.form["id"], "track-1");
        assert_eq!(stream.form["format"], "raw");
        assert_eq!(stream.headers["range"], "bytes=3-5");
        stream.respond(
            "206 Partial Content",
            "Content-Type: audio/flac\r\nContent-Range: bytes 3-5/10\r\n",
            b"def",
        );
        let stream = Incoming::read(listener, "stream");
        stream.assert_key();
        assert_eq!(stream.headers["range"], "bytes=10-");
        stream.respond(
            "416 Range Not Satisfiable",
            "Content-Range: bytes */10\r\n",
            b"",
        );
    });
    let cancelled = AtomicBool::new(false);
    let session = sign_in(
        &base,
        "",
        OpenSubsonicAuth::ApiKey { key: KEY.into() },
        &cancelled,
    )
    .unwrap();
    assert_eq!(session.profile.name, USER);
    let restored = restore(&session.credentials, &cancelled).unwrap();
    assert_eq!(restored.profile, session.profile);
    assert_eq!(
        restore(&session.credentials, &cancelled)
            .err()
            .unwrap()
            .kind,
        ErrorKind::Expired
    );
    let source = prepare_stream(&session.credentials, "track-1", &cancelled).unwrap();
    let mut response = source
        .request(Some("bytes=3-5"), &cancelled, || true)
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 3-5/10");
    assert_eq!(response.body_mut().read_to_vec().unwrap(), b"def");
    let response = source
        .request(Some("bytes=10-"), &cancelled, || true)
        .unwrap();
    assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    fixture.join().unwrap();
}

#[test]
fn forms_and_streams_refuse_redirects_and_do_not_echo_protocol_errors() {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let redirect = format!(
        "Location: http://{}/foreign\r\n",
        target.local_addr().unwrap()
    );
    let (base, fixture) = serve(move |listener| {
        Incoming::read(listener, "tokenInfo").respond("307 Temporary Redirect", &redirect, b"");
        Incoming::read(listener, "tokenInfo").respond(
            "200 OK",
            "Content-Type: application/json\r\n",
            format!(r#"{{"subsonic-response":{{"status":"failed","error":{{"code":44,"message":"{KEY}"}}}}}}"#)
                .as_bytes(),
        );
        Incoming::read(listener, "stream").respond("302 Found", &redirect, b"");
    });
    let cancelled = AtomicBool::new(false);
    let auth = OpenSubsonicAuth::ApiKey { key: KEY.into() };
    let form = sign_in(&base, "", auth.clone(), &cancelled).err().unwrap();
    assert_eq!(form.kind, ErrorKind::Unavailable);
    let response = sign_in(&base, "", auth.clone(), &cancelled).err().unwrap();
    assert_eq!(response.kind, ErrorKind::Rejected);
    assert!(!response.message.contains(KEY));
    let credentials = Credentials::OpenSubsonic {
        server: base,
        username: USER.into(),
        auth,
    };
    let source = prepare_stream(&credentials, "track-1", &cancelled).unwrap();
    let stream = source.request(None, &cancelled, || true).unwrap_err();
    assert_eq!(stream.kind, ErrorKind::Unavailable);
    fixture.join().unwrap();
    assert_eq!(
        target.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    cancelled.store(true, Ordering::Relaxed);
    assert_eq!(
        source.request(None, &cancelled, || true).unwrap_err().kind,
        ErrorKind::Cancelled
    );
}

#[test]
fn server_song_kind_controls_playable_entries_not_their_ids() {
    fn endpoint(non_music: bool) -> (String, JoinHandle<()>) {
        serve(move |listener| {
            let item = if non_music {
                json!({"id":"track-1","title":"Other server's album","mediaType":"album"})
            } else {
                json!({"id":"track-1","title":"Legacy song"})
            };
            let request = Incoming::read(listener, "getSong");
            assert_eq!(request.form["id"], "track-1");
            request.json(json!({"song": item}));
            if non_music {
                let request = Incoming::read(listener, "getPlaylist");
                assert_eq!(request.form["id"], "playlist-1");
                request.json(
                    json!({"playlist":{"id":"playlist-1","name":"Mixed","entry":[
                        {"id":"p","title":"Episode","type":"podcast"},
                        {"id":"m","title":"Song","type":"music","mediaType":"song"},
                        {"id":"a","title":"Book","type":"audiobook"},
                        {"id":"r","title":"Artist","mediaType":"artist"},
                        {"id":"v","title":"Video","type":"video"}
                    ]}}),
                );
            }
        })
    }

    let (music, music_fixture) = endpoint(false);
    let (mixed, mixed_fixture) = endpoint(true);
    let credentials = |server| Credentials::OpenSubsonic {
        server,
        username: USER.into(),
        auth: OpenSubsonicAuth::ApiKey { key: KEY.into() },
    };
    let cancelled = AtomicBool::new(false);
    let track = ObjectRef::native(PROVIDER, ObjectKind::Track, "track-1".into()).unwrap();
    let local_song = read(&track, &credentials(music), &cancelled).unwrap();
    assert_eq!(local_song.title, "Legacy song");
    assert!(local_song.tracks[0].media.is_some());
    let other_server = credentials(mixed);
    let rejected = read(&track, &other_server, &cancelled);
    let list = playlist(&other_server, "playlist-1", &cancelled).unwrap();
    music_fixture.join().unwrap();
    mixed_fixture.join().unwrap();
    assert_eq!(rejected.unwrap_err().kind, ErrorKind::InvalidResponse);
    assert_eq!(list.tracks.len(), 5);
    assert_eq!(list.tracks[1].id, "m");
    assert!(list.tracks[1].media.is_some());
    for position in [0, 2, 3, 4] {
        assert!(list.tracks[position].media.is_none());
    }
}

fn song() -> Value {
    json!({
        "id": "track-1", "title": "Fixture song", "album": "Fixture Album", "albumId": "album-1",
        "artists": [{"id": "artist-1", "name": "Fixture Artist"}], "duration": 15,
    })
}

fn serve(run: impl FnOnce(&TcpListener) + Send + 'static) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}/media///", listener.local_addr().unwrap());
    let thread = thread::spawn(move || run(&listener));
    (base, thread)
}

struct Incoming {
    stream: TcpStream,
    headers: HashMap<String, String>,
    form: HashMap<String, String>,
}

impl Incoming {
    fn read(listener: &TcpListener, endpoint: &str) -> Self {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture request {endpoint}: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            line.trim_end(),
            format!("POST {PREFIX}{endpoint}.view HTTP/1.1")
        );
        let mut headers = HashMap::new();
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(headers["content-type"], "application/x-www-form-urlencoded");
        let mut body = vec![0; headers["content-length"].parse().unwrap()];
        reader.read_exact(&mut body).unwrap();
        let form: HashMap<_, _> = url::form_urlencoded::parse(&body).into_owned().collect();
        assert_eq!(form["c"], CLIENT);
        assert_eq!(form["f"], "json");
        assert_eq!(form["v"], API_VERSION);
        Self {
            stream,
            headers,
            form,
        }
    }

    fn assert_password(&self) {
        assert_eq!(self.form["u"], USER);
        let salt = &self.form["s"];
        assert!(salt.len() >= 6);
        let expected = Md5::digest(format!("{PASSWORD}{salt}").as_bytes());
        assert_eq!(self.form["t"], format!("{expected:x}"));
        assert!(!self.form.contains_key("p"));
        assert!(!self.form.contains_key("apiKey"));
    }

    fn assert_key(&self) {
        assert_eq!(self.form["apiKey"], KEY);
        for disallowed in ["u", "p", "s", "t"] {
            assert!(!self.form.contains_key(disallowed));
        }
    }

    fn json(self, mut response: Value) {
        response["status"] = json!("ok");
        self.respond(
            "200 OK",
            "Content-Type: application/json\r\n",
            json!({"subsonic-response": response})
                .to_string()
                .as_bytes(),
        );
    }

    fn respond(mut self, status: &str, headers: &str, body: &[u8]) {
        write!(
            self.stream,
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len(),
        )
        .unwrap();
        self.stream.write_all(body).unwrap();
    }
}
