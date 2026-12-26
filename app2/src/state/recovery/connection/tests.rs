use std::{
    env,
    fs::{self, OpenOptions, TryLockError},
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Command},
    sync::mpsc,
    thread,
    time::Instant,
};

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{
    providers::yandex::test_server::use_loopback,
    storage::{CONNECTION_RESTORE_TEST_CHILD, CONNECTION_WRITE_BUSY_ATTEMPTS},
};

use super::*;

const TEST: &str =
    "state::recovery::connection::tests::restore_discards_stale_results_and_keeps_rotation_durable";
const PROVIDER: ProviderId = ProviderId::YandexMusic;
const PROFILE: &str = "74368";
const WAIT: Duration = Duration::from_secs(8);
const DIRECTORY: &str = "MEDIADEKA_TEST_CONNECTION_SHARED_DIRECTORY";
const ADDRESS: &str = "MEDIADEKA_TEST_CONNECTION_SHARED_ADDRESS";
const PEER_STARTED: &str = "contender-started";
const PROBE: &str = "contender-probe";
const READY: &str = "contender-ready";
const COMMITTED: &str = "replacement-committed";
const OLD: &str = "old-access";
const ROTATED: &str = "rotated-access";
const REBOUND: &str = "rebound-access";

#[test]
fn restore_discards_stale_results_and_keeps_rotation_durable() {
    match env::var(CONNECTION_RESTORE_TEST_CHILD).as_deref() {
        Ok("contender") | Ok("rebind") | Ok("revoke") => {
            verify_other_process(&env::var(CONNECTION_RESTORE_TEST_CHILD).unwrap());
        }
        Ok("coordinator") => {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            server.set_nonblocking(true).unwrap();
            let address = server.local_addr().unwrap();
            use_loopback(address);
            runtime::mark_foreground_thread();
            verify_cancel_before_http(&server);
            verify_detached_rotation(&server, address);
            verify_failed_profile_still_saves_rotation(&server);
            verify_race(&server, address, "rebind");
            verify_race(&server, address, "revoke");
        }
        _ => {
            let profile = tempfile::tempdir().unwrap();
            let child = fixture_command("coordinator")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .spawn()
                .unwrap();
            finish_child(child, Duration::from_secs(60));
        }
    }
}

fn fixture_command(role: &str) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--exact", TEST, "--nocapture"])
        .env(CONNECTION_RESTORE_TEST_CHILD, role)
        .env("MEDIADEKA_YANDEX_CLIENT_ID", "fixture-client")
        .env("MEDIADEKA_YANDEX_CLIENT_SECRET", "fixture-client-secret")
        .env("MEDIADEKA_NATIVE_E2E", "1")
        .env("MEDIADEKA_STRICT_EXECUTORS", "1");
    command
}

fn start_peer(fixture: &Fixture, address: SocketAddr, role: &str) -> Child {
    fixture_command(role)
        .env(DIRECTORY, fixture.directory.path())
        .env(ADDRESS, address.to_string())
        .spawn()
        .unwrap()
}

fn finish_child(mut child: Child, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "restore fixture process exited: {status}");
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("restore fixture process exceeded its deadline");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

struct Fixture {
    directory: tempfile::TempDir,
    store: Store,
    original: Account,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let working_directory = directory.path().to_path_buf();
        let (store, original) = runtime::wait(runtime::database().spawn(move || {
            let store = Store::open(working_directory).unwrap();
            let session = session(OLD);
            assert!(store.use_account(&session, || Some(()), || {}).unwrap());
            let account = store.preferred_account(PROVIDER).unwrap().unwrap();
            (store, account)
        }));
        Self {
            directory,
            store,
            original,
        }
    }

    fn start(&self, cancelled: Arc<AtomicBool>) -> tokio::task::JoinHandle<RestoredConnection> {
        let store = self.store.clone();
        let original = self.original.clone();
        runtime::async_handle().unwrap().spawn(async move {
            restore_connection_with_receipt(&store, &original, cancelled, false).await
        })
    }

    fn reopen(&self) -> (Account, Credentials, bool) {
        let directory = self.directory.path().to_path_buf();
        runtime::wait(runtime::database().spawn(move || {
            let store = Store::open(directory).unwrap();
            let account = store.preferred_account(PROVIDER).unwrap().unwrap();
            let credentials = store.credentials(&account).unwrap().unwrap();
            let revoked = store.account_revoked(&account).unwrap();
            (account, credentials, revoked)
        }))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let store = self.store.clone();
        runtime::wait(runtime::database().spawn(move || {
            let _ = store.disconnect_account(PROVIDER, PROFILE, || Some(()));
        }));
    }
}

fn session(access: &str) -> Session {
    Session {
        provider: PROVIDER,
        profile: providers::Profile {
            id: PROFILE.into(),
            name: "Fixture".into(),
        },
        credentials: Credentials::YandexMusic {
            access_token: access.into(),
            refresh_token: Some("initial-refresh".into()),
            access_expires_at: None,
        },
        capabilities: providers::Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    }
}

fn verify_cancel_before_http(server: &TcpListener) {
    let fixture = Fixture::new();
    let lease = runtime::wait(
        fixture
            .store
            .lock_connection_async(PROVIDER, &AtomicBool::new(false)),
    )
    .unwrap()
    .unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let restore = fixture.start(Arc::clone(&cancelled));
    cancelled.store(true, Ordering::Relaxed);
    let (result, _) = runtime::wait(restore).unwrap();
    assert!(matches!(result, Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled));
    assert!(server.accept().unwrap_err().kind() == std::io::ErrorKind::WouldBlock);
    drop(lease);
    assert_eq!(fixture.reopen().0, fixture.original);
}

fn verify_detached_rotation(server: &TcpListener, address: SocketAddr) {
    let fixture = Fixture::new();
    let (ready, ready_rx) = mpsc::channel();
    let (release, releases) = async_channel::bounded::<()>(3);
    for _ in 0..3 {
        let ready = ready.clone();
        let releases = releases.clone();
        assert!(runtime::network().try_spawn(move || {
            ready.send(()).unwrap();
            let _ = releases.recv_blocking();
        }));
    }
    for _ in 0..3 {
        ready_rx.recv_timeout(WAIT).unwrap();
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let restore = fixture.start(Arc::clone(&cancelled));
    let exchange = start_exchange(server);
    let contender = start_peer(&fixture, address, "contender");
    until(|| fixture.directory.path().join(PEER_STARTED).exists());
    let writer = Connection::open(fixture.directory.path().join("mediadeka.sqlite3")).unwrap();
    let reference = || {
        writer.query_row(
            "SELECT credential_ref FROM account WHERE provider=?1 AND profile_id=?2",
            [PROVIDER.as_str(), PROFILE],
            |row| row.get::<_, String>(0),
        )
    };
    let original_ref = reference().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    CONNECTION_WRITE_BUSY_ATTEMPTS.store(0, Ordering::Release);
    cancelled.store(true, Ordering::Relaxed);
    send_grant(exchange);
    until(|| CONNECTION_WRITE_BUSY_ATTEMPTS.load(Ordering::Acquire) > COMMIT_ATTEMPTS);
    restore.abort();
    assert!(matches!(runtime::wait(restore), Err(error) if error.is_cancelled()));

    fs::write(fixture.directory.path().join(PROBE), []).unwrap();
    until(|| fixture.directory.path().join(READY).exists());
    assert!(runtime::network().try_spawn(move || {
        let mut marker = TcpStream::connect_timeout(&address, WAIT).unwrap();
        marker.write_all(b"GET /marker HTTP/1.1\r\n\r\n").unwrap();
    }));
    let (_, marker, _) = receive(server);
    assert_eq!(marker.trim(), "GET /marker HTTP/1.1");
    writer.execute_batch("COMMIT").unwrap();
    until(|| reference().is_ok_and(|current| current != original_ref));
    drop(writer);
    fs::write(fixture.directory.path().join(COMMITTED), []).unwrap();

    reply(profile_request(server, ROTATED), 200, profile());
    finish_child(contender, WAIT);
    drop(release);

    let (current, credentials, revoked) = fixture.reopen();
    assert!(!current.same_binding(&fixture.original));
    assert!(matches!(
        credentials,
        Credentials::YandexMusic { access_token, refresh_token: Some(refresh_token), .. }
        if access_token == ROTATED && refresh_token == "durable-refresh"
    ));
    assert!(!revoked);
}

fn verify_failed_profile_still_saves_rotation(server: &TcpListener) {
    let fixture = Fixture::new();
    let restore = fixture.start(Arc::default());
    send_grant(start_exchange(server));
    reply(profile_request(server, ROTATED), 503, json!({}));
    let (result, receipt) = runtime::wait(restore).unwrap();
    assert!(matches!(result, Err(Issue::Provider(error)) if error.kind == ErrorKind::Network));
    let (current, credentials, _) = fixture.reopen();
    assert_eq!(receipt.as_ref(), Some(&current));
    assert!(!current.same_binding(&fixture.original));
    assert!(
        matches!(credentials, Credentials::YandexMusic { access_token, .. } if access_token == ROTATED)
    );
}

fn verify_race(server: &TcpListener, address: SocketAddr, role: &str) {
    let fixture = Fixture::new();
    let restore = fixture.start(Arc::default());
    send_grant(start_exchange(server));
    let verification = profile_request(server, ROTATED);
    finish_child(start_peer(&fixture, address, role), WAIT);
    reply(verification, 200, profile());
    let (result, receipt) = runtime::wait(restore).unwrap();
    assert!(result.is_err());
    assert_eq!(receipt.as_ref(), Some(&fixture.original));
    let (current, credentials, revoked) = fixture.reopen();
    if role == "rebind" {
        assert!(!current.same_binding(&fixture.original));
        assert!(credentials == session(REBOUND).credentials);
        assert!(!revoked);
    } else {
        assert!(current.same_binding(&fixture.original));
        assert!(credentials == session(OLD).credentials);
        assert!(revoked);
    }
}

fn verify_other_process(role: &str) {
    let directory = std::path::PathBuf::from(env::var_os(DIRECTORY).unwrap());
    let store = Store::open(&directory).unwrap();
    let prior = store.preferred_account(PROVIDER).unwrap().unwrap();
    if role == "contender" {
        use_loopback(env::var(ADDRESS).unwrap().parse().unwrap());
        fs::write(directory.join(PEER_STARTED), []).unwrap();
        until(|| directory.join(PROBE).exists());
    }
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.join(format!("{}-connection.lock", PROVIDER.as_str())))
        .unwrap();
    assert!(matches!(lease.try_lock(), Err(TryLockError::WouldBlock)));
    drop(lease);
    if role == "contender" {
        fs::write(directory.join(READY), []).unwrap();
        until(|| directory.join(COMMITTED).exists());
        let (verified, receipt) =
            runtime::wait(restore_connection(&store, &prior, Arc::default(), false)).unwrap();
        assert!(
            matches!(verified.credentials, Credentials::YandexMusic { access_token, .. } if access_token == ROTATED)
        );
        assert!(!receipt.same_binding(&prior));
    } else if role == "rebind" {
        assert!(
            store
                .reconnect_account(&session(REBOUND), &prior, || Some(()), || {})
                .unwrap()
                .is_some()
        );
    } else {
        assert!(store.forget_music_account(&prior).unwrap());
    }
}

fn start_exchange(server: &TcpListener) -> TcpStream {
    reply(profile_request(server, OLD), 401, json!({}));
    let (stream, request, body) = receive(server);
    assert!(request.starts_with("POST /token HTTP/"));
    let fields = url::form_urlencoded::parse(&body).collect::<std::collections::HashMap<_, _>>();
    assert_eq!(fields["grant_type"], "refresh_token");
    assert_eq!(fields["refresh_token"], "initial-refresh");
    stream
}

fn send_grant(stream: TcpStream) {
    reply(
        stream,
        200,
        json!({
            "access_token": ROTATED,
            "refresh_token": "durable-refresh",
            "expires_in": 3600,
        }),
    );
}

fn profile() -> Value {
    json!({"result":{"account":{"uid":74368,"displayName":"Fixture"}}})
}

fn profile_request(server: &TcpListener, access: &str) -> TcpStream {
    let (stream, request, _) = receive(server);
    assert!(request.starts_with("GET /account/status HTTP/"));
    let expected = format!("Authorization: OAuth {access}");
    assert!(
        request
            .lines()
            .any(|header| header.eq_ignore_ascii_case(&expected))
    );
    stream
}

fn receive(server: &TcpListener) -> (TcpStream, String, Vec<u8>) {
    let mut stream = None;
    until(|| {
        match server.accept() {
            Ok((connection, _)) => stream = Some(connection),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("loopback accept error: {error}"),
        }
        stream.is_some()
    });
    let mut stream = stream.unwrap();
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut request = String::new();
    let mut reader = BufReader::new(&mut stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((field, value)) = line.split_once(':')
            && field.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
        request.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (stream, request, body)
}

fn reply(mut stream: TcpStream, status: u16, body: Value) {
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} Fixture\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ).unwrap();
}

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "restore fixture exceeded its deadline"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
