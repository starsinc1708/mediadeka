use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

use crate::{
    providers::{
        Capabilities, ErrorKind, Profile, Session,
        yandex::{PlaylistVisibility, set_playlist_visibility, suppression, test_server},
    },
    state::{Intent, Issue, Screen, State},
};

use super::*;

const PROVIDER: ProviderId = ProviderId::YandexMusic;
const PROFILE: &str = "7";
const TOKEN: &str = "fixture-yandex-old";
const STATUS: &str = "GET /account/status";
const PLAYLIST: &str = "GET /users/7/playlists/42";
const ACCOUNT_REPLY: &str = r#"{"result":{"account":{"uid":7,"displayName":"Fixture"}}}"#;
const WAIT: Duration = Duration::from_secs(8);

#[test]
fn yandex_mutations_share_connection_order_with_disconnect_and_reconnect() {
    const CHILD: &str = "MEDIADEKA_TEST_YANDEX_CONNECTION_ORDER";
    if std::env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    "ui::connections::yandex::tests::",
                    "yandex_mutations_share_connection_order_with_disconnect_and_reconnect"
                ),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let store = Store::open_default().unwrap();
    let _cleanup = DisconnectOnDrop(&store);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    test_server::use_loopback(listener.local_addr().unwrap());

    let (mut state, old) = connected_guest(&store);
    let expected = old.clone();
    let disconnected = Intent::Disconnect(PROVIDER);
    let visibility = during_remote_check(
        &listener,
        PLAYLIST,
        &[
            (STATUS, "", ACCOUNT_REPLY),
            (
                PLAYLIST,
                "",
                r#"{"result":{"uid":7,"kind":42,"visibility":"private"}}"#,
            ),
            (
                "POST /users/7/playlists/42/visibility",
                "value=public",
                r#"{"result":{"uid":7,"kind":42,"visibility":"public"}}"#,
            ),
        ],
        move || {
            write(&expected, |account, credentials, cancelled| {
                set_playlist_visibility(
                    credentials,
                    &account.profile,
                    "7:42",
                    PlaylistVisibility::Public,
                    cancelled,
                )
                .map_err(|error| error.to_string())
            })
        },
        || {
            let request = state.begin(disconnected);
            let screen = request.run(&store);
            assert_busy(&screen);
            assert!(current(&store, PROFILE, Some(&old)).is_ok());
            assert!(state.finish(&request, screen));
        },
    );
    assert_eq!(visibility, PlaylistVisibility::Public);
    let request = state.begin(disconnected);
    let screen = request.run(&store);
    assert!(matches!(screen, Screen::Home(_)));
    assert!(state.finish(&request, screen));
    assert!(store.account(PROVIDER, PROFILE).unwrap().is_none());
    assert_no_remote_write(&old);

    let (mut state, old) = connected_guest(&store);
    let expected = old.clone();
    let connected = Intent::Connect(PROVIDER);
    let replacement = session("fixture-yandex-new");
    during_remote_check(
        &listener,
        STATUS,
        &[
            (STATUS, "", ACCOUNT_REPLY),
            (
                "POST /users/7/dislikes/tracks/remove",
                "track-ids=11",
                r#"{"result":{"revision":12}}"#,
            ),
        ],
        move || {
            write(&expected, |account, credentials, cancelled| {
                suppression::remove(
                    credentials,
                    &account.profile,
                    suppression::Kind::Track,
                    "11",
                    cancelled,
                )
                .map_err(|error| error.to_string())
            })
        },
        || {
            let request = state.begin(connected);
            assert!(request.login_preparation_failure(&store).is_none());
            let screen = request.finish_login(&store, Ok(replacement.clone()));
            assert_busy(&screen);
            assert!(current(&store, PROFILE, Some(&old)).is_ok());
            assert!(state.finish(&request, screen));
        },
    );
    let request = state.begin(connected);
    assert!(request.login_preparation_failure(&store).is_none());
    let screen = request.finish_login(&store, Ok(replacement.clone()));
    assert!(matches!(screen, Screen::Home(_)));
    assert_eq!(request.reconnected_provider(), Some(PROVIDER));
    assert_no_remote_write(&old);

    let current = current(&store, PROFILE, None).unwrap();
    assert!(store.credentials(&current).unwrap() == Some(replacement.credentials));
    assert!(store.forget_music_account(&current).unwrap());
    assert_no_remote_write(&current);
}

fn connected_guest(store: &Store) -> (State, Account) {
    assert!(
        store
            .use_account(&session(TOKEN), || Some(()), || {})
            .unwrap()
    );
    assert!(store.use_guest(|| Some(())).unwrap());
    let mut state = State::default();
    let startup = state.begin(Intent::Startup);
    let home = startup.home_preview(store).unwrap();
    assert!(state.finish(&startup, Screen::Home(home)));
    (state, current(store, PROFILE, None).unwrap())
}

fn session(token: &str) -> Session {
    Session {
        provider: PROVIDER,
        profile: Profile {
            id: PROFILE.into(),
            name: "Fixture".into(),
        },
        credentials: Credentials::YandexMusic {
            access_token: token.into(),
            refresh_token: None,
            access_expires_at: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    }
}

struct DisconnectOnDrop<'a>(&'a Store);

impl Drop for DisconnectOnDrop<'_> {
    fn drop(&mut self) {
        let _ = self.0.disconnect_account(PROVIDER, PROFILE, || Some(()));
    }
}

fn assert_busy(screen: &Screen) {
    assert!(
        matches!(screen, Screen::Failed(failure)
            if matches!(&failure.issue, Issue::Provider(error) if error.kind == ErrorKind::Unavailable)),
        "{screen:?}"
    );
}

fn assert_no_remote_write(binding: &Account) {
    assert!(
        write::<()>(binding, |_, _, _| panic!(
            "stale credentials reached the provider"
        ))
        .is_err()
    );
}

fn during_remote_check<T: Send + 'static>(
    listener: &TcpListener,
    pause: &'static str,
    steps: &'static [(&'static str, &'static str, &'static str)],
    operation: impl FnOnce() -> Result<T, String> + Send + 'static,
    during: impl FnOnce(),
) -> T {
    let listener = listener.try_clone().unwrap();
    let (arrived, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        for &(request, form, response) in steps {
            let stream = listener.accept().unwrap().0;
            reply(stream, request, form, response, || {
                if request == pause {
                    arrived.send(()).unwrap();
                    resume.recv_timeout(WAIT).unwrap();
                }
            });
        }
        done.send(()).unwrap();
    });
    let worker = thread::spawn(operation);
    waiting.recv_timeout(WAIT).unwrap();
    during();
    release.send(()).unwrap();
    finished.recv_timeout(WAIT).unwrap();
    worker.join().unwrap().unwrap()
}

fn reply(
    mut stream: TcpStream,
    request: &str,
    form: &str,
    response: &str,
    before_reply: impl FnOnce(),
) {
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end().strip_suffix(" HTTP/1.1"), Some(request));
    let mut authorized = false;
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if line.eq_ignore_ascii_case("Authorization: OAuth fixture-yandex-old") {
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
    before_reply();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
}
