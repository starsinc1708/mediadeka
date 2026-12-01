use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

use serde_json::json;

use ureq::http::{StatusCode, header};

use crate::{
    providers::{ProviderId, downloads},
    storage::Store,
};

use super::*;

#[test]
fn jellyfin_download_keeps_the_access_token_out_of_the_url_and_supports_ranges() {
    const ITEM: &str = "00000000000000000000000000000002";
    const USER: &str = "00000000000000000000000000000003";
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = format!("http://{}/media/", listener.local_addr().unwrap());
    let profile = format!("{address}#{USER}");
    let expected = (0..=u8::MAX).collect::<Vec<_>>();
    let bytes = expected.clone();
    let server = thread::spawn(move || {
        let metadata = json!({
            "Id": ITEM, "Type": "Audio",
            "MediaSources": [
                {"Id":USER,"Container":"flac","Size":1024},
                {"Id":ITEM,"Container":"mp3","Size":bytes.len(),"MediaStreams":[
                    {"Type":"Audio","BitRate":192000,"SampleRate":44100}
                ]}
            ]
        })
        .to_string();
        for request in 0..4 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap().to_owned();
            assert!(!path.contains("fixture-access"));
            let mut authorization = None;
            let mut range = None;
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
                    if name.eq_ignore_ascii_case("range") {
                        range = Some(value.trim().to_owned());
                    }
                }
            }
            if request == 0 {
                assert!(path.starts_with(&format!("/media/Items/{ITEM}?")));
                assert!(path.contains(&format!("UserId={USER}")));
            } else {
                assert_eq!(path, format!("/media/Items/{ITEM}/Download"));
            }
            assert_eq!(
                authorization.as_deref().is_some_and(|value| {
                    value.starts_with("MediaBrowser ") && value.contains("Token=\"fixture-access\"")
                }),
                request != 1
            );
            let (status, body, headers) = match request {
                0 => ("200 OK", metadata.as_bytes(), ""),
                1 => ("401 Unauthorized", &[][..], ""),
                2 => ("200 OK", bytes.as_slice(), ""),
                _ => {
                    assert_eq!(range.as_deref(), Some("bytes=9-23"));
                    (
                        "206 Partial Content",
                        &bytes[9..24],
                        "Content-Range: bytes 9-23/256\r\n",
                    )
                }
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
    });

    let candidate = original(
        &address,
        "fixture-device",
        "fixture-access",
        &profile,
        ITEM,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(candidate.url.query().is_none());
    let authorization = &candidate.headers[AUTHORIZATION];
    assert!(authorization.is_sensitive());
    assert_eq!(candidate.format.as_deref(), Some("mp3"));
    assert_eq!(candidate.bytes, Some(256));
    assert_eq!(candidate.bitrate_bps, Some(192_000));
    assert_eq!(candidate.sample_rate_hz, Some(44_100));

    let client = agent();
    let request = || client.get(candidate.url.as_str());
    assert_eq!(request().call().unwrap().status(), StatusCode::UNAUTHORIZED);
    let mut full = request()
        .header(AUTHORIZATION, authorization)
        .call()
        .unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.body_mut().read_to_vec().unwrap(), expected);
    let mut range = request()
        .header(AUTHORIZATION, authorization)
        .header(header::RANGE, "bytes=9-23")
        .call()
        .unwrap();
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(range.headers()[header::CONTENT_RANGE], "bytes 9-23/256");
    assert_eq!(range.body_mut().read_to_vec().unwrap(), expected[9..24]);
    server.join().unwrap();
}

#[test]
#[ignore = "uses an isolated Jellyfin server with an indexed original audio file"]
fn live_jellyfin_download_preserves_original_bytes_and_supports_ranges() {
    let fixture = |name: &str| env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
    let server = fixture("MEDIADEKA_TEST_JELLYFIN_URL");
    let user = fixture("MEDIADEKA_TEST_JELLYFIN_USER");
    let password = fixture("MEDIADEKA_TEST_JELLYFIN_PASSWORD");
    let item = fixture("MEDIADEKA_TEST_JELLYFIN_ITEM");
    let expected = fs::read(fixture("MEDIADEKA_TEST_JELLYFIN_ORIGINAL_FILE")).unwrap();
    assert!(expected.len() > 128);
    let session = super::super::sign_in(&server, &user, &password).expect("fixture sign-in");
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    store.connect_account(&session, || Some(()), || {}).unwrap();
    let candidate = downloads::original(
        &session.credentials,
        &session.profile.id,
        &item,
        &AtomicBool::new(false),
    );
    store
        .disconnect_account(ProviderId::Jellyfin, &session.profile.id, || Some(()))
        .unwrap();
    let candidate = candidate.unwrap();
    assert!(candidate.url.query().is_none());
    assert!(candidate.headers[AUTHORIZATION].is_sensitive());
    assert_eq!(candidate.format.as_deref(), Some("mp3"));
    assert!(candidate.bitrate_bps.is_some() && candidate.sample_rate_hz.is_some());
    assert!(
        candidate
            .bytes
            .is_none_or(|hint| hint == expected.len() as u64)
    );

    let agent = agent();
    let denied = agent.get(candidate.url.as_str()).call().unwrap().status();
    assert!(denied.is_client_error());
    let mut response = agent
        .get(candidate.url.as_str())
        .header(AUTHORIZATION, &candidate.headers[AUTHORIZATION])
        .call()
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.body_mut().read_to_vec().unwrap(), expected);

    let mut range = agent
        .get(candidate.url.as_str())
        .header(AUTHORIZATION, &candidate.headers[AUTHORIZATION])
        .header(header::RANGE, "bytes=9-23")
        .call()
        .unwrap();
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        range.headers()[header::CONTENT_RANGE],
        format!("bytes 9-23/{}", expected.len())
    );
    assert_eq!(range.body_mut().read_to_vec().unwrap(), expected[9..24]);
    println!(
        "Jellyfin authenticated original matched {} bytes; range returned 15 matching bytes; ETag present: {}; metadata size: {:?}",
        expected.len(),
        range.headers().contains_key(header::ETAG),
        candidate.bytes,
    );
}
