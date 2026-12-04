use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Command,
    sync::{atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

use rusqlite::{Connection, params};

use crate::{
    providers::{Capabilities, Credentials, ErrorKind, Profile},
    runtime::{network, wait},
    storage::{CONNECTED_FEED_TEST_CHILD, CacheScope, HOME_CACHE_BUSY_OBSERVED},
};

use super::*;

const TEST: &str = "state::home_sources::connected_tests::connected_feed_finishes_cache_write_without_blocking_network";
const USER: &str = "9a94ac325cdf47c08cb748b21ab8817c";
const TITLE: &str = "Loopback fixture item";
const RECEIVE: Duration = Duration::from_secs(5);

#[test]
fn connected_feed_finishes_cache_write_without_blocking_network() {
    if std::env::var_os(CONNECTED_FEED_TEST_CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--nocapture"])
            .env(CONNECTED_FEED_TEST_CHILD, "1")
            .env("MEDIADEKA_NATIVE_E2E", "1")
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "connected Home child: {status}");
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("connected Home child exceeded deadline");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    for (ending, send_preview) in [
        (Finish::Save, true),
        (Finish::Save, false),
        (Finish::Cancel, false),
        (Finish::Rebind, false),
        (Finish::ColdRebind, true),
        (Finish::ColdDetach, true),
    ] {
        verify_finish(ending, send_preview);
    }
}

#[derive(Clone, Copy, Debug)]
enum Finish {
    Save,
    Cancel,
    Rebind,
    ColdRebind,
    ColdDetach,
}

fn verify_finish(ending: Finish, send_preview: bool) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let server = format!("http://{}/", listener.local_addr().unwrap());
    let profile = Profile {
        id: format!("{server}#{USER}"),
        name: "Fixture".into(),
    };
    let credentials = Credentials::Jellyfin {
        server,
        device: "fixture-device".into(),
        access_token: "synthetic-token".into(),
    };
    let provider = ProviderId::Jellyfin;
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let writer = Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let capabilities = serde_json::to_string(&Capabilities {
        home: true,
        profile_selection: false,
        device_code: true,
    })
    .unwrap();
    writer
        .execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
         VALUES (?1, ?2, ?3, ?4, 'old')",
            params![provider.as_str(), profile.id, profile.name, capabilities],
        )
        .unwrap();
    writer
        .execute(
            "INSERT INTO account_source VALUES (?1, ?2)",
            params![provider.as_str(), profile.id],
        )
        .unwrap();
    let scope = CacheScope::Account(provider, &profile.id);
    let original = store.account(provider, &profile.id).unwrap().unwrap();
    let previous = (!matches!(ending, Finish::ColdRebind | Finish::ColdDetach)).then(|| {
        let snapshot = Snapshot::received(Home {
            title: "Cached".into(),
            items: Vec::new(),
            sections: Vec::new(),
        });
        store
            .save_session_cache(scope, &snapshot, || Some(()))
            .unwrap();
        snapshot
    });

    let (release, releases) = async_channel::bounded::<()>(3);
    let (ready, ready_rx) = mpsc::channel();
    for _ in 0..3 {
        let ready = ready.clone();
        let releases = releases.clone();
        assert!(network().try_spawn(move || {
            ready.send(()).unwrap();
            let _ = releases.recv_blocking();
        }));
    }
    for _ in 0..3 {
        ready_rx.recv_timeout(RECEIVE).unwrap();
    }

    let (fetch_started, fetch_rx) = mpsc::channel();
    let (answer, answer_rx) = mpsc::channel();
    let rounds = if matches!(ending, Finish::ColdRebind) {
        2
    } else {
        1
    };
    let http = thread::spawn(move || serve(&listener, fetch_started, answer_rx, rounds));
    let request = HomeSourceRequest::default();
    let working_request = request.clone();
    let working_store = store.clone();
    let profile_id = profile.id.clone();
    let (cached, cached_rx) = async_channel::bounded(1);
    let cached = send_preview.then_some(cached);
    let (done, done_rx) = mpsc::channel();
    let mut first_credentials = credentials.clone();
    let worker = thread::spawn(move || {
        let result = wait(refresh_connected_feed_with(
            working_request,
            cached,
            provider,
            profile_id,
            move || Ok(working_store),
            move |_, account, cancelled| {
                network().spawn(move || {
                    let result = providers::restore(
                        provider,
                        &account.profile,
                        &mut first_credentials,
                        &cancelled,
                    );
                    (
                        result
                            .map(|session| (session, account.clone()))
                            .map_err(Issue::from),
                        Some(account),
                    )
                })
            },
        ));
        done.send(result).unwrap();
    });
    fetch_rx
        .recv_timeout(RECEIVE)
        .expect("Jellyfin Items must reach loopback");
    if send_preview && let Some(expected) = &previous {
        assert_eq!(&cached_rx.try_recv().unwrap(), expected);
    } else {
        assert!(matches!(
            cached_rx.try_recv(),
            Err(async_channel::TryRecvError::Closed)
        ));
    }
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    HOME_CACHE_BUSY_OBSERVED.store(false, Ordering::Release);
    answer.send(()).unwrap();

    let deadline = Instant::now() + RECEIVE;
    while !HOME_CACHE_BUSY_OBSERVED.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        HOME_CACHE_BUSY_OBSERVED.load(Ordering::Acquire),
        "connected Home never reached SQLite busy"
    );
    let (marker, observed) = mpsc::channel();
    assert!(network().try_spawn(move || {
        let _ = marker.send(());
    }));
    observed
        .recv_timeout(Duration::from_secs(1))
        .expect("connected Home SQLite must not occupy the network worker");
    assert!(matches!(done_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));

    match ending {
        Finish::Save => {}
        Finish::Cancel => request.cancel(),
        Finish::Rebind | Finish::ColdRebind => {
            writer
                .execute(
                    "UPDATE account SET credential_ref='new' WHERE provider=?1 AND profile_id=?2",
                    params![provider.as_str(), profile.id],
                )
                .unwrap();
        }
        Finish::ColdDetach => {
            writer
                .execute(
                    "DELETE FROM account_source WHERE provider=?1 AND profile_id=?2",
                    params![provider.as_str(), profile.id],
                )
                .unwrap();
        }
    }
    writer.execute_batch("COMMIT").unwrap();
    let result = done_rx.recv_timeout(RECEIVE).unwrap();
    let saved = store.cache(scope).unwrap();
    match ending {
        Finish::Save => {
            let saved = saved.unwrap();
            assert!(
                matches!(result, Ok(HomeSourceOutcome::Content(HomeContent::Fresh(fresh))) if fresh == saved)
            );
            assert_eq!(saved.home.items[0].title, TITLE);
        }
        Finish::Cancel => {
            assert!(
                matches!(result, Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled)
            );
            assert_eq!(saved, previous);
        }
        Finish::Rebind | Finish::ColdRebind => {
            assert!(matches!(
                result,
                Ok(HomeSourceOutcome::Obsolete {
                    still_connected: true
                })
            ));
            assert_eq!(saved, previous);
        }
        Finish::ColdDetach => {
            assert!(matches!(
                result,
                Ok(HomeSourceOutcome::Obsolete {
                    still_connected: false
                })
            ));
            assert!(saved.is_none());
            assert!(store.account(provider, &profile.id).unwrap().is_none());
        }
    }
    drop(release);
    worker.join().unwrap();
    if matches!(ending, Finish::ColdRebind) {
        let expected = store.account(provider, &profile.id).unwrap().unwrap();
        assert!(!expected.same_binding(&original));
        let (cached, cached_rx) = async_channel::bounded(1);
        let working_store = store.clone();
        let mut credentials = credentials;
        let result = wait(refresh_connected_feed_with(
            HomeSourceRequest::for_startup(),
            Some(cached),
            provider,
            profile.id.clone(),
            move || Ok(working_store),
            move |_, account, cancelled| {
                network().spawn(move || {
                    assert!(account.same_binding(&expected));
                    let result = providers::restore(
                        provider,
                        &account.profile,
                        &mut credentials,
                        &cancelled,
                    );
                    (
                        result
                            .map(|session| (session, account.clone()))
                            .map_err(Issue::from),
                        Some(account),
                    )
                })
            },
        ))
        .unwrap_or_else(|issue| panic!("replacement Home refresh failed: {issue:?}"));
        assert!(matches!(
            cached_rx.try_recv(),
            Err(async_channel::TryRecvError::Closed)
        ));
        let saved = store.cache(scope).unwrap().unwrap();
        assert!(
            matches!(result, HomeSourceOutcome::Content(HomeContent::Fresh(fresh)) if fresh == saved)
        );
        assert_eq!(saved.home.items[0].title, TITLE);
    }
    http.join().unwrap();
}

fn serve(
    listener: &TcpListener,
    fetch_started: mpsc::Sender<()>,
    answer: mpsc::Receiver<()>,
    rounds: usize,
) {
    let mut wait_to_answer = Some(answer);
    for _ in 0..3 * rounds {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(RECEIVE)).unwrap();
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        assert!(request.read_line(&mut line).unwrap() > 0);
        let target = line.split_whitespace().nth(1).unwrap().to_owned();
        loop {
            line.clear();
            assert!(request.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        let response = if target == "/Users/Me" {
            serde_json::json!({"Id": USER, "Name": "Fixture"})
        } else {
            assert!(target.starts_with("/Items?"));
            if let Some(answer) = wait_to_answer.take() {
                fetch_started.send(()).unwrap();
                answer.recv_timeout(RECEIVE).unwrap();
            }
            if target.contains("IncludeItemTypes=Audio") {
                serde_json::json!({"Items": [{"Id": USER, "Name": TITLE}]})
            } else {
                assert!(target.contains("IncludeItemTypes=Playlist"));
                serde_json::json!({"Items": []})
            }
        }
        .to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
    }
}
