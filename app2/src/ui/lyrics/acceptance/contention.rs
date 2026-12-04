use std::{
    env,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use gpui::AsyncApp;
use rusqlite::Connection;
use serde_json::json;

use crate::{
    music::lyrics::{Recording, Source},
    playback::QueueEntry,
    playlist::{PlaylistKey, PlaylistTrack},
    providers::lrclib::test_server,
    runtime,
    storage::Store,
    ui::{CaptureLayout, application, open_capture_window},
};

const CHILD: &str = "MEDIADEKA_TEST_LYRICS_PHASES";
const TEST: &str = "ui::lyrics::acceptance::contention::native_lyrics_publish_after_writer_contention_without_occupying_network";
const TIMEOUT: Duration = Duration::from_secs(5);

#[test]
#[ignore = "requires a Windows GPUI window and production executors"]
fn native_lyrics_publish_after_writer_contention_without_occupying_network() {
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let stdout = std::fs::File::create(profile.path().join("stdout")).unwrap();
        let stderr = std::fs::File::create(profile.path().join("stderr")).unwrap();
        let mut child = Command::new(env::current_exe().unwrap())
            .args([TEST, "--exact", "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .env("MEDIADEKA_NATIVE_E2E", "1")
            .env("MEDIADEKA_STRICT_EXECUTORS", "1")
            .env("MEDIADEKA_PROFILE_DIR", profile.path().join("profile"))
            .env("NO_PROXY", "127.0.0.1")
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(35);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert!(
            status.is_some_and(|status| status.success()),
            "native lyrics child failed or timed out: {}{}",
            std::fs::read_to_string(profile.path().join("stdout")).unwrap_or_default(),
            std::fs::read_to_string(profile.path().join("stderr")).unwrap_or_default()
        );
        return;
    }

    let store = Store::open_default().unwrap();
    let database = store.directory().join("mediadeka.sqlite3");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    test_server::use_loopback(address);
    let (release_writer, wait_writer) = mpsc::channel();
    let fixture = thread::spawn(move || serve(listener, database, wait_writer));

    let (release_workers, wait_workers) = async_channel::bounded::<()>(3);
    let (ready, wait_ready) = mpsc::channel();
    let blockers: Vec<_> = (0..3)
        .map(|_| {
            let ready = ready.clone();
            let wait_workers = wait_workers.clone();
            thread::spawn(move || {
                runtime::wait(runtime::network().spawn(move || {
                    ready.send(()).unwrap();
                    let _ = wait_workers.recv_blocking();
                }));
            })
        })
        .collect();
    for _ in 0..3 {
        wait_ready.recv_timeout(TIMEOUT).unwrap();
    }
    application().run(move |cx| {
        let release_writer = release_writer.clone();
        cx.spawn(async move |cx| {
            check_panel(cx, address, release_writer).await.unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    drop(release_workers);
    for blocker in blockers {
        blocker.join().unwrap();
    }
    fixture.join().unwrap();

    runtime::wait(runtime::database().spawn(move || {
        let key =
            serde_json::to_string(&(Source::Lrclib, Recording::from_entry(&entry()))).unwrap();
        let reopened = Store::open(store.directory()).unwrap();
        assert!(
            reopened
                .lyrics_snapshot(&key, None, crate::providers::lyrics::http_cache::now())
                .unwrap()
                .is_some()
        );
    }));
}

async fn check_panel(
    cx: &mut AsyncApp,
    address: SocketAddr,
    release_writer: mpsc::Sender<()>,
) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 1200.,
                height: 800.,
                reduced_motion: true,
            },
        )
    })?;
    window.update(cx, |view, window, cx| {
        view.start_home_skeleton_for_capture(window, cx);
        view.show_track_lyrics(entry(), window, cx);
    })?;
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + TIMEOUT;
    while !Store::lyrics_snapshot_busy_observed() {
        assert!(
            Instant::now() < deadline,
            "lyrics write did not reach SQLITE_BUSY"
        );
        timer.timer(Duration::from_millis(5)).await;
    }
    let started = Instant::now();
    let marker = runtime::network()
        .spawn(move || {
            ureq::get(format!("http://{address}/marker"))
                .call()
                .map(|reply| reply.status().is_success())
        })
        .await;
    assert!(matches!(marker, Ok(true)), "loopback network marker failed");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "SQLite occupied the network worker"
    );
    assert_eq!(
        window.update(cx, |view, _, cx| view.lyrics_state_for_capture(cx)["lines"]
            .clone())?,
        0
    );
    release_writer.send(()).unwrap();

    let deadline = Instant::now() + TIMEOUT;
    loop {
        let state = window.update(cx, |view, _, cx| view.lyrics_state_for_capture(cx))?;
        if state["source"] == Source::Lrclib.label() && state["lines"] == 2 {
            assert_eq!(state["timed_lines"], 2);
            assert_eq!(state["plain_available"], true);
            return Ok(());
        }
        assert!(
            Instant::now() < deadline,
            "lyrics panel did not publish {state}"
        );
        timer.timer(Duration::from_millis(10)).await;
    }
}

fn entry() -> QueueEntry {
    QueueEntry {
        playlist: PlaylistKey::Local(1),
        playlist_revision: None,
        index: 0,
        recommendations: Vec::new(),
        track: PlaylistTrack {
            id: "lyrics-contention-fixture".into(),
            title: "Synthetic Track".into(),
            artist: "Example Artist".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: Some("Fixture Album".into()),
            album_ref: None,
            artwork: None,
            added: None,
            duration: Some(32),
            media: None,
        },
    }
}

fn serve(listener: TcpListener, database: PathBuf, wait_writer: mpsc::Receiver<()>) {
    let mut lyrics = read_request(&listener, "/api/get");
    let writer = Connection::open(database).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    respond(
        &mut lyrics,
        &json!({
            "trackName": "Synthetic Track",
            "artistName": "Example Artist",
            "albumName": "Fixture Album",
            "duration": 32,
            "syncedLyrics": "[00:01.00]First fixture line\n[00:03.00]Second fixture line",
            "plainLyrics": "First fixture line\nSecond fixture line",
        })
        .to_string(),
    );

    let mut marker = read_request(&listener, "/marker");
    assert!(Store::lyrics_snapshot_busy_observed());
    respond(&mut marker, "{}");
    wait_writer.recv_timeout(TIMEOUT).unwrap();
    writer.execute_batch("ROLLBACK").unwrap();
}

fn read_request(listener: &TcpListener, expected: &str) -> TcpStream {
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    assert!(reader.read_line(&mut line).unwrap() > 0);
    let target = line.split_whitespace().nth(1).unwrap();
    assert_eq!(target.split('?').next().unwrap(), expected);
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
            break;
        }
    }
    stream
}

fn respond(stream: &mut TcpStream, body: &str) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: public, max-age=600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
