use std::{
    io::{BufRead, Write},
    net::TcpListener,
    thread,
};

use super::*;

const TEST_KEY: &str = "local-fixture-key";

fn application(
    handle: impl FnOnce(Vec<String>) -> String + Send + 'static,
) -> (Client, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(
        &format!("http://{}/music", listener.local_addr().unwrap()),
        TEST_KEY,
    )
    .unwrap();
    let thread = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let lines: Vec<_> = BufReader::new(&stream)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect();
        let reply = handle(lines);
        let _ = stream.write_all(reply.as_bytes());
    });
    (client, thread)
}

fn response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn lookup_preserves_proxy_prefix_and_reads_catalog_only_results() {
    let (client, worker) = application(|request| {
        let path = request[0].split_whitespace().nth(1).unwrap();
        let url = Url::parse(&format!("http://localhost{path}")).unwrap();
        assert_eq!(url.path(), "/music/api/v1/artist/lookup");
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            [("term".into(), "A + B / & C".into())]
        );
        assert!(request[0].starts_with("GET "));
        assert!(!request[0].contains(TEST_KEY));
        assert!(
            request
                .iter()
                .any(|header| header.eq_ignore_ascii_case("x-api-key: local-fixture-key"))
        );
        response(
            "200 OK",
            r#"[{"artistName":"Fixture with no local id","extra":{"foo":true}}]"#,
        )
    });
    let rows = client
        .lookup_artists("A + B / & C", &AtomicBool::new(false))
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 0);
    assert!(rows[0].foreign_artist_id.is_none());
    worker.join().unwrap();
}

#[test]
fn failures_do_not_leak_the_key_or_turn_into_an_empty_snapshot() {
    for (status, body, expected) in [
        ("401 Unauthorized", TEST_KEY, ErrorKind::Rejected),
        ("200 OK", "[{\"id\":12}]", ErrorKind::InvalidResponse),
        ("200 OK", "[", ErrorKind::InvalidResponse),
    ] {
        let (client, worker) = application(move |_| response(status, body));
        let error = client.artists(&AtomicBool::new(false)).unwrap_err();
        assert_eq!(error.kind, expected);
        assert!(!error.message.contains(TEST_KEY));
        worker.join().unwrap();
    }
}

#[test]
fn status_rejects_another_arr_and_never_follows_a_redirect() {
    let (client, worker) =
        application(|_| response("200 OK", r#"{"appName":"Sonarr","version":"4.0"}"#));
    assert_eq!(
        client.status(&AtomicBool::new(false)).unwrap_err().kind,
        ErrorKind::InvalidResponse
    );
    worker.join().unwrap();
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = target.local_addr().unwrap();
    let (client, worker) = application(move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    });
    assert!(client.status(&AtomicBool::new(false)).is_err());
    worker.join().unwrap();
    target.set_nonblocking(true).unwrap();
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn cold_cancellation_and_deadline_have_distinct_errors() {
    let (client, worker) = application(|_| {
        thread::sleep(Duration::from_millis(450));
        response("200 OK", r#"{"appName":"Lidarr","version":"3.1.0"}"#)
    });
    assert_eq!(
        client.status(&AtomicBool::new(true)).unwrap_err().kind,
        ErrorKind::Cancelled
    );
    let client = client.before(Instant::now() + Duration::from_millis(220));
    assert_eq!(
        client.status(&AtomicBool::new(false)).unwrap_err().kind,
        ErrorKind::Network
    );
    worker.join().unwrap();
}

#[test]
fn connection_accepts_only_explicit_endpoints_and_valid_header_values() {
    for input in [
        "http://public.example",
        "ftp://localhost",
        "https://u@music.example",
        "https://music.example?apikey=s",
        "https://music.example/#path",
        "https://mu\nsic.example",
    ] {
        assert!(Client::new(input, TEST_KEY).is_err());
    }
    assert!(Client::new("http://[::1]:8686/reverse-proxy", TEST_KEY).is_ok());
    assert!(Client::new("https://music.example/lidarr", "abc\r\ndef").is_err());
}

#[test]
fn managed_albums_requires_positive_local_identity_and_retains_artist_metadata() {
    let (client, worker) = application(|request| {
        assert_eq!(request[0], "GET /music/api/v1/album HTTP/1.1");
        response(
            "200 OK",
            r#"[{"id":2,"artistId":7,"title":"Fixture album","artist":{"id":7,"artistName":"Fixture band"}}]"#,
        )
    });
    let rows = client.managed_albums(&AtomicBool::new(false)).unwrap();
    assert_eq!((rows[0].id, rows[0].artist_id), (2, 7));
    assert_eq!(rows[0].artist.as_ref().unwrap().artist_name, "Fixture band");
    worker.join().unwrap();
    for body in [
        r#"[{"id":0,"artistId":7,"title":"Not in library"}]"#,
        r#"[{"id":2,"artistId":0,"title":"Unknown artist"}]"#,
        r#"[{"id":2,"artistId":7,"title":"Wrong artist","artist":{"id":8,"artistName":"Different band"}}]"#,
    ] {
        let (client, worker) = application(move |_| response("200 OK", body));
        assert_eq!(
            client
                .managed_albums(&AtomicBool::new(false))
                .unwrap_err()
                .kind,
            ErrorKind::InvalidResponse
        );
        worker.join().unwrap();
    }
}

#[test]
fn managed_album_request_rejects_oversized_and_rate_limited_snapshots() {
    let (client, worker) =
        application(|_| response("200 OK", &format!("[]{}", " ".repeat(BODY_LIMIT as usize))));
    assert_eq!(
        client
            .managed_albums(&AtomicBool::new(false))
            .unwrap_err()
            .kind,
        ErrorKind::InvalidResponse
    );
    worker.join().unwrap();
    let (client, worker) = application(|_| {
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
    });
    for _ in 0..2 {
        assert!(matches!(
            client
                .managed_albums(&AtomicBool::new(false))
                .unwrap_err()
                .kind,
            ErrorKind::RateLimited { .. }
        ));
    }
    worker.join().unwrap();
}
