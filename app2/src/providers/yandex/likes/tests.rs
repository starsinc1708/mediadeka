use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use serde_json::json;

use super::*;
use crate::providers::yandex::test_server;

struct Request {
    target: String,
    authorization: String,
    response: mpsc::Sender<String>,
}

impl Request {
    fn reply(self, ids: &[u64]) {
        self.response
            .send(
                json!({"result":{"library":{"tracks":
                    ids.iter().map(|id| json!({"id":id})).collect::<Vec<_>>()
                }}})
                .to_string(),
            )
            .unwrap();
    }
}

struct Fixture {
    requests: mpsc::Receiver<Request>,
    count: Arc<AtomicUsize>,
    stopped: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn new() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        test_server::use_loopback(listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let (observed, requests) = mpsc::channel();
        let count = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&count);
        let stop = Arc::clone(&stopped);
        let server = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                let observed = observed.clone();
                let seen = Arc::clone(&seen);
                workers.push(thread::spawn(move || {
                    prepare_accepted_stream(&stream);
                    let mut stream = BufReader::new(stream);
                    let mut target = String::new();
                    stream.read_line(&mut target).unwrap();
                    let mut authorization = String::new();
                    loop {
                        let mut line = String::new();
                        assert_ne!(stream.read_line(&mut line).unwrap(), 0);
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':')
                            && name.eq_ignore_ascii_case("authorization")
                        {
                            authorization = value.trim().to_owned();
                        }
                    }
                    let (response, received) = mpsc::channel();
                    seen.fetch_add(1, Ordering::Relaxed);
                    observed
                        .send(Request {
                            target: target.trim().to_owned(),
                            authorization,
                            response,
                        })
                        .unwrap();
                    let Ok(body) = received.recv_timeout(Duration::from_secs(3)) else {
                        return;
                    };
                    write!(
                        stream.get_mut(),
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Self {
            requests,
            count,
            stopped,
            server: Some(server),
        }
    }

    fn next(&self) -> Request {
        self.requests.recv_timeout(Duration::from_secs(3)).unwrap()
    }

    fn overlapping(&self) -> Option<Request> {
        self.requests.recv_timeout(Duration::from_millis(150)).ok()
    }

    fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
}

fn prepare_accepted_stream(stream: &TcpStream) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
}

#[test]
fn accepted_stream_waits_for_delayed_request_headers() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (accepted, _) = listener.accept().unwrap();
    prepare_accepted_stream(&accepted);
    let (started, reading) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut reader = BufReader::new(accepted);
        let mut target = String::new();
        started.send(()).unwrap();
        reader.read_line(&mut target).map(|_| target)
    });
    reading.recv_timeout(Duration::from_secs(3)).unwrap();
    thread::sleep(Duration::from_millis(100));
    let sent = client.write_all(b"GET /users/7/likes/tracks HTTP/1.1\r\n");
    let target = worker.join().unwrap().unwrap();
    assert!(sent.is_ok());
    assert_eq!(target, "GET /users/7/likes/tracks HTTP/1.1\r\n");
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.server.take().unwrap().join().unwrap();
    }
}

fn isolated(name: &str) -> bool {
    const CHILD: &str = "MEDIADEKA_TEST_YANDEX_LIKES_FLIGHT";
    if std::env::var_os(CHILD).is_some() {
        return false;
    }
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("providers::yandex::likes::tests::{name}"),
                "--nocapture"
            ])
            .env(CHILD, "1")
            .status()
            .unwrap()
            .success()
    );
    true
}

fn credentials(token: &str) -> Credentials {
    Credentials::YandexMusic {
        access_token: token.into(),
        refresh_token: Some("same-fixture-refresh".into()),
        access_expires_at: None,
    }
}

fn profile(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "Fixture".into(),
    }
}

#[test]
fn different_tracks_share_one_list_but_a_completed_read_is_not_cached() {
    if isolated("different_tracks_share_one_list_but_a_completed_read_is_not_cached") {
        return;
    }
    let fixture = Fixture::new();
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "10:20",
                &AtomicBool::new(false),
            )
        });
        let request = fixture.next();
        assert_eq!(request.target, "GET /users/7/likes/tracks HTTP/1.1");
        assert_eq!(request.authorization, "OAuth grant-a");
        let second = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "11:20",
                &AtomicBool::new(false),
            )
        });
        if let Some(duplicate) = fixture.overlapping() {
            duplicate.reply(&[10]);
        }
        request.reply(&[10]);
        assert!(first.join().unwrap().unwrap());
        assert!(!second.join().unwrap().unwrap());
    });
    assert_eq!(fixture.count(), 1);
    thread::scope(|scope| {
        let fresh = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "10:20",
                &AtomicBool::new(false),
            )
        });
        fixture.next().reply(&[11]);
        assert!(!fresh.join().unwrap().unwrap());
    });
    assert_eq!(fixture.count(), 2);
}

#[test]
fn different_access_grants_and_profiles_never_share_a_list() {
    if isolated("different_access_grants_and_profiles_never_share_a_list") {
        return;
    }
    let fixture = Fixture::new();
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "10",
                &AtomicBool::new(false),
            )
        });
        let original = fixture.next();
        let other_grant = scope.spawn(|| {
            contains(
                &credentials("grant-b"),
                &profile("7"),
                "11",
                &AtomicBool::new(false),
            )
        });
        let grant = fixture.next();
        assert_eq!(grant.target, original.target);
        assert_eq!(grant.authorization, "OAuth grant-b");
        let other_profile = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("8"),
                "10",
                &AtomicBool::new(false),
            )
        });
        let account = fixture.next();
        assert_eq!(account.target, "GET /users/8/likes/tracks HTTP/1.1");
        assert_eq!(account.authorization, original.authorization);
        original.reply(&[10]);
        grant.reply(&[11]);
        account.reply(&[]);
        assert!(first.join().unwrap().unwrap());
        assert!(other_grant.join().unwrap().unwrap());
        assert!(!other_profile.join().unwrap().unwrap());
    });
    assert_eq!(fixture.count(), 3);
}

#[test]
fn cancelling_a_follower_does_not_cancel_the_shared_list() {
    if isolated("cancelling_a_follower_does_not_cancel_the_shared_list") {
        return;
    }
    let fixture = Fixture::new();
    let cancelled = AtomicBool::new(false);
    thread::scope(|scope| {
        let leader = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "10",
                &AtomicBool::new(false),
            )
        });
        let request = fixture.next();
        let (done, finished) = mpsc::channel();
        let flag = &cancelled;
        let follower = scope.spawn(move || {
            done.send(contains(&credentials("grant-a"), &profile("7"), "11", flag))
                .unwrap();
        });
        let duplicate = fixture.overlapping();
        cancelled.store(true, Ordering::Relaxed);
        let early = finished.recv_timeout(Duration::from_secs(1));
        if let Some(duplicate) = duplicate {
            duplicate.reply(&[10]);
        }
        request.reply(&[10]);
        assert!(leader.join().unwrap().unwrap());
        follower.join().unwrap();
        assert_eq!(early.unwrap().unwrap_err().kind, ErrorKind::Cancelled);
    });
    assert_eq!(fixture.count(), 1);
}

#[test]
fn an_active_follower_reloads_after_the_leader_is_cancelled() {
    if isolated("an_active_follower_reloads_after_the_leader_is_cancelled") {
        return;
    }
    let fixture = Fixture::new();
    let cancelled = AtomicBool::new(false);
    thread::scope(|scope| {
        let leader =
            scope.spawn(|| contains(&credentials("grant-a"), &profile("7"), "10", &cancelled));
        let request = fixture.next();
        let follower = scope.spawn(|| {
            contains(
                &credentials("grant-a"),
                &profile("7"),
                "11",
                &AtomicBool::new(false),
            )
        });
        let duplicate = fixture.overlapping();
        cancelled.store(true, Ordering::Relaxed);
        request.reply(&[10]);
        match duplicate {
            Some(duplicate) => duplicate.reply(&[11]),
            None => fixture.next().reply(&[11]),
        }
        assert_eq!(
            leader.join().unwrap().unwrap_err().kind,
            ErrorKind::Cancelled
        );
        assert!(follower.join().unwrap().unwrap());
    });
    assert_eq!(fixture.count(), 2);
}
