use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::atomic::Ordering,
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::Value;
use url::Url;

use super::*;
use crate::providers::SpotifySessionCredentials;

const DEVICE_LIST: &str = r#"{"devices":[
    {"id":"active+&device/one","name":"Synthetic Speaker","type":"speaker","is_active":true,"is_restricted":false,"volume_percent":43,"supports_volume":true},
    {"id":"remote-device","name":"Synthetic Phone","type":"smartphone","is_active":false,"is_restricted":false,"volume_percent":null,"supports_volume":true},
    {"id":"restricted-device","name":"Restricted","type":"computer","is_active":true,"is_restricted":true,"volume_percent":57,"supports_volume":true},
    {"id":null,"name":"No ID","type":"speaker","is_active":false,"is_restricted":false,"volume_percent":null,"supports_volume":false},
    {"id":"  ","name":"Blank ID","type":"speaker","is_active":true,"is_restricted":false,"volume_percent":null,"supports_volume":true},
    {"id":"fixed-device","name":"Fixed Volume","type":"speaker","is_active":true,"is_restricted":false,"volume_percent":101}
]}"#;

fn profile(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "Fixture".into(),
    }
}

fn credentials(profile: &Profile) -> Credentials {
    Credentials::Spotify {
        client_id: "fixture-client".into(),
        access_token: "fixture-access".into(),
        refresh_token: "fixture-refresh".into(),
        access_expires_at: Some(u64::MAX),
        scope: None,
        librespot: Some(SpotifySessionCredentials {
            username: profile.id.clone(),
            auth_data: vec![1],
            binding: None,
        }),
    }
}

struct Request {
    method: String,
    url: Url,
    body: Vec<u8>,
}

fn serve_once(
    listener: TcpListener,
    status: &'static str,
    body: &'static str,
) -> (String, JoinHandle<Request>) {
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let endpoint = format!("{origin}/v1/me/player");
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut connection = BufReader::new(stream);
        let mut line = String::new();
        assert_ne!(connection.read_line(&mut line).unwrap(), 0);
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap().to_owned();
        let url = Url::parse(&origin)
            .unwrap()
            .join(parts.next().unwrap())
            .unwrap();
        let mut headers = HashMap::new();
        loop {
            line.clear();
            assert_ne!(connection.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(
            headers.get("authorization").unwrap(),
            "Bearer fixture-access"
        );
        let len = headers
            .get("content-length")
            .map_or(0, |value| value.parse().unwrap());
        let mut request_body = vec![0; len];
        connection.read_exact(&mut request_body).unwrap();
        write!(
            connection.get_mut(),
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        )
        .unwrap();
        Request {
            method,
            url,
            body: request_body,
        }
    });
    (endpoint, server)
}

fn listener() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).unwrap()
}

#[test]
fn lists_devices_and_sends_only_explicitly_targeted_player_commands() {
    let profile = profile("fixture");
    let credentials = credentials(&profile);
    let cancelled = AtomicBool::new(false);
    let (endpoint, server) = serve_once(listener(), "200 OK", DEVICE_LIST);
    let client = Client::new(&credentials, &profile, &cancelled, endpoint).unwrap();
    let devices = client.list().unwrap();
    let read = server.join().unwrap();
    assert_eq!(read.method, "GET");
    assert_eq!(read.url.path(), "/v1/me/player/devices");
    assert!(read.url.query().is_none());
    assert_eq!(devices.len(), 6);
    let active = &devices[0];
    assert_eq!(active.name, "Synthetic Speaker");
    assert_eq!(active.device_type, "speaker");
    assert_eq!(active.volume_percent, Some(43));
    assert!(active.can_set_volume());
    let remote = &devices[1];
    assert!(remote.can_transfer());
    assert!(!remote.can_set_volume());
    assert_eq!(remote.volume_percent, None);

    let (endpoint, server) = serve_once(listener(), "204 No Content", "");
    let client = Client::new(&credentials, &profile, &cancelled, endpoint).unwrap();
    client.transfer(remote, || Ok(())).unwrap();
    let transfer = server.join().unwrap();
    assert_eq!(transfer.method, "PUT");
    assert_eq!(transfer.url.path(), "/v1/me/player");
    assert!(transfer.url.query().is_none());
    assert_eq!(
        serde_json::from_slice::<Value>(&transfer.body).unwrap(),
        json!({"device_ids":["remote-device"],"play":false}),
    );

    for level in [0, 100] {
        let (endpoint, server) = serve_once(listener(), "204 No Content", "");
        let client = Client::new(&credentials, &profile, &cancelled, endpoint).unwrap();
        client.set_volume(active, level, || Ok(())).unwrap();
        let volume = server.join().unwrap();
        assert_eq!(volume.method, "PUT");
        assert_eq!(volume.url.path(), "/v1/me/player/volume");
        let query = volume
            .url
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(query.len(), 2);
        assert_eq!(query.get("device_id").unwrap(), "active+&device/one");
        assert_eq!(query.get("volume_percent").unwrap(), &level.to_string());
        assert!(volume.body.is_empty());
    }
}

#[test]
fn rejects_ineligible_devices_mismatched_profiles_and_cancellation_before_sending() {
    let account = profile("fixture");
    let grant = credentials(&account);
    let other = profile("other");
    let other_grant = credentials(&other);
    let cancelled = AtomicBool::new(false);
    let listener = listener();
    let (endpoint, server) = serve_once(listener.try_clone().unwrap(), "200 OK", DEVICE_LIST);
    let client = Client::new(&grant, &account, &cancelled, endpoint.clone()).unwrap();
    let devices = client.list().unwrap();
    server.join().unwrap();

    for device in &devices[2..5] {
        assert!(!device.can_transfer());
        assert_eq!(
            client.transfer(device, || Ok(())).unwrap_err().kind,
            ErrorKind::InvalidInput
        );
    }
    assert!(devices[3].id().is_none());
    assert!(devices[4].id().is_none());
    assert_eq!(devices[5].volume_percent, None);
    for device in &devices[1..] {
        assert!(!device.can_set_volume());
        assert_eq!(
            client.set_volume(device, 30, || Ok(())).unwrap_err().kind,
            ErrorKind::InvalidInput
        );
    }
    assert_eq!(
        client
            .set_volume(&devices[0], 101, || Ok(()))
            .unwrap_err()
            .kind,
        ErrorKind::InvalidInput
    );
    assert!(matches!(
        Client::new(&grant, &other, &cancelled, endpoint.clone()),
        Err(ProviderError {
            kind: ErrorKind::Expired,
            ..
        })
    ));
    let other_client = Client::new(&other_grant, &other, &cancelled, endpoint).unwrap();
    assert_eq!(
        other_client
            .transfer(&devices[1], || Ok(()))
            .unwrap_err()
            .kind,
        ErrorKind::InvalidInput
    );
    cancelled.store(true, Ordering::Relaxed);
    assert_eq!(
        client.transfer(&devices[1], || Ok(())).unwrap_err().kind,
        ErrorKind::Cancelled
    );
    assert_eq!(client.list().unwrap_err().kind, ErrorKind::Cancelled);
    listener.set_nonblocking(true).unwrap();
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn a_replaced_binding_blocks_both_writes_before_they_reach_the_wire() {
    let account = profile("fixture");
    let grant = credentials(&account);
    let cancelled = AtomicBool::new(false);
    let listener = listener();
    let (endpoint, server) = serve_once(listener.try_clone().unwrap(), "200 OK", DEVICE_LIST);
    let client = Client::new(&grant, &account, &cancelled, endpoint).unwrap();
    let devices = client.list().unwrap();
    server.join().unwrap();

    let rejected = ProviderError::new(ErrorKind::InvalidInput, "fixture binding replaced");
    let check = || Err(rejected.clone());
    assert_eq!(client.transfer(&devices[1], check), Err(rejected.clone()));
    assert_eq!(client.set_volume(&devices[0], 25, check), Err(rejected));
    listener.set_nonblocking(true).unwrap();
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn requires_204_and_does_not_repeat_failed_writes() {
    let account = profile("fixture");
    let grant = credentials(&account);
    let cancelled = AtomicBool::new(false);
    let (endpoint, server) = serve_once(listener(), "200 OK", DEVICE_LIST);
    let client = Client::new(&grant, &account, &cancelled, endpoint).unwrap();
    let device = client.list().unwrap().remove(0);
    server.join().unwrap();

    for (status, kind) in [
        ("200 OK", ErrorKind::InvalidResponse),
        ("401 Unauthorized", ErrorKind::Expired),
        ("403 Forbidden", ErrorKind::Rejected),
        ("500 Internal Server Error", ErrorKind::Network),
    ] {
        let (endpoint, server) = serve_once(listener(), status, "{}");
        let client = Client::new(&grant, &account, &cancelled, endpoint).unwrap();
        let error = client.transfer(&device, || Ok(())).unwrap_err();
        assert_eq!(error.kind, kind);
        if status.starts_with("500") {
            assert!(error.message.contains("HTTP 500"));
        }
        assert_eq!(server.join().unwrap().method, "PUT");
    }

    let (endpoint, server) = serve_once(listener(), "500 Internal Server Error", "{}");
    let client = Client::new(&grant, &account, &cancelled, endpoint).unwrap();
    let error = client.set_volume(&device, 50, || Ok(())).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network);
    assert!(error.message.contains("HTTP 500"));
    assert_eq!(server.join().unwrap().method, "PUT");
}
