use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, InputEvent, KeyUpEvent, Keystroke, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETOBJECT};

use crate::{
    music::{ObjectKind, ObjectRef},
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{
        Capabilities, Credentials, Profile, ProviderId, Session, SpotifySessionCredentials,
        epoch_seconds, use_spotify_loopback_for_test, yandex::test_server,
    },
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{Account, Store},
    ui::{CaptureLayout, MainView, application, open_capture_window, workspace::MusicTarget},
};

use super::LikeIdentity;

mod spotify;

const TEST: &str = "ui::likes::native::optimistic_like_follows_delayed_native_yandex_writes";
const CHILD: &str = "MEDIADEKA_OPTIMISTIC_LIKE_CHILD";
const EVIDENCE: &str = "MEDIADEKA_OPTIMISTIC_LIKE_EVIDENCE";
const PROVIDER: ProviderId = ProviderId::YandexMusic;
const PROFILE: &str = "43692179";
const TRACK: &str = "634921";
const TITLE: &str = "Трек для проверки лайков";
const HEART: &str = "music-object-track-like";
const LOCAL: &str = "like-destination-mediadeka";
const REMOTE: &str = "like-destination-yandex-music";
const JELLYFIN_USER: &str = "11111111111111111111111111111111";
const JELLYFIN_TRACK: &str = "22222222222222222222222222222222";
const JELLYFIN: &str = "like-destination-jellyfin";
const SPOTIFY_TRACK: &str = "4uLU6hMCjMI75M1A2tKUQC";
const SPOTIFY: &str = "like-destination-spotify";
const DEFAULTS: [Option<ProviderId>; 3] = [None, Some(PROVIDER), Some(ProviderId::Jellyfin)];

#[test]
#[ignore = "uses a native GPUI window and a delayed loopback for real Yandex writes"]
fn optimistic_like_follows_delayed_native_yandex_writes() {
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        assert!(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST, "--ignored", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_NATIVE_E2E", "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let evidence = PathBuf::from(env::var_os(EVIDENCE).unwrap());
    fs::create_dir_all(&evidence).unwrap();
    let store = Store::open_default().unwrap();
    let session = Session {
        provider: PROVIDER,
        profile: Profile {
            id: PROFILE.into(),
            name: "Native likes fixture".into(),
        },
        credentials: Credentials::YandexMusic {
            access_token: "fixture-native-likes".into(),
            refresh_token: None,
            access_expires_at: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    };
    store.connect_account(&session, || Some(()), || {}).unwrap();
    let account = store.account(PROVIDER, PROFILE).unwrap().unwrap();
    store.set_like_defaults(&DEFAULTS).unwrap();
    let key = PlaylistKey::Source {
        provider: PROVIDER,
        profile: Some(PROFILE.into()),
        id: TRACK.into(),
    };
    let track = PlaylistTrack {
        id: TRACK.into(),
        title: TITLE.into(),
        artist: String::new(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(180),
        media: Some(Media::Provider {
            provider: PROVIDER,
            id: TRACK.into(),
        }),
    };
    let identity = LikeIdentity::from_track(&key, &track).unwrap();
    store
        .set_local_like(&identity, &track, true, &AtomicBool::new(false))
        .unwrap();
    seed_unliked(&store, &account, &track);

    let yandex = loopback();
    test_server::use_loopback(yandex.local_addr().unwrap());
    let other = loopback();
    let address = format!("http://{}/", other.local_addr().unwrap());
    use_spotify_loopback_for_test(address.trim_end_matches('/').into());
    let spotify_profile = "spotify-unselected-fixture";
    let capabilities = Capabilities {
        device_code: false,
        ..session.capabilities
    };
    let [successful, untouched] = [
        (
            Session {
                provider: ProviderId::Jellyfin,
                profile: Profile {
                    id: format!("{address}#{JELLYFIN_USER}"),
                    name: "Successful fixture".into(),
                },
                credentials: Credentials::Jellyfin {
                    server: address,
                    device: "fixture".into(),
                    access_token: "fixture".into(),
                },
                capabilities,
            },
            JELLYFIN_TRACK,
        ),
        (
            Session {
                provider: ProviderId::Spotify,
                profile: Profile {
                    id: spotify_profile.into(),
                    name: "Unselected fixture".into(),
                },
                credentials: Credentials::Spotify {
                    client_id: "fixture-client".into(),
                    access_token: "fixture-access".into(),
                    refresh_token: "fixture-refresh".into(),
                    access_expires_at: Some(epoch_seconds().unwrap() + 3600),
                    scope: None,
                    librespot: Some(SpotifySessionCredentials {
                        username: spotify_profile.into(),
                        auth_data: vec![1],
                        binding: None,
                    }),
                },
                capabilities,
            },
            SPOTIFY_TRACK,
        ),
    ]
    .map(|(session, id)| {
        store.connect_account(&session, || Some(()), || {}).unwrap();
        let account = store
            .account(session.provider, &session.profile.id)
            .unwrap()
            .unwrap();
        let target = LikeIdentity {
            provider: Some(session.provider),
            profile: Some(session.profile.id),
            id: id.into(),
        };
        store
            .remember_track_confirmation(&identity, &target, &account)
            .unwrap();
        seed_unliked(
            &store,
            &account,
            &PlaylistTrack {
                id: id.into(),
                media: Some(Media::Provider {
                    provider: session.provider,
                    id: id.into(),
                }),
                ..track.clone()
            },
        );
        account
    });
    let accounts = store.accounts().unwrap();
    let (writes, requests) = mpsc::channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let mutations = Arc::new(Mutex::new(Vec::new()));
    let servers = [yandex, other].map(|listener| {
        let stop = stopped.clone();
        let writes = writes.clone();
        let mutations = mutations.clone();
        thread::spawn(move || serve(listener, &stop, &writes, &mutations))
    });
    let result = Arc::new(Mutex::new(None));
    let outcome = result.clone();
    let cleanup = [
        (account.provider, account.profile.id.clone()),
        (successful.provider, successful.profile.id.clone()),
        (untouched.provider, untouched.profile.id.clone()),
    ];
    let native = Fixture {
        store: store.clone(),
        account,
        successful,
        untouched,
        identity,
        requests,
        mutations,
        evidence,
    };
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let checked = async {
                let main = cx.update(|cx| {
                    open_capture_window(
                        cx,
                        CaptureLayout {
                            width: 800.,
                            height: 400.,
                            reduced_motion: true,
                        },
                    )
                })?;
                main.update(cx, |view, window, cx| {
                    let startup = view.state.begin(Intent::Startup);
                    assert!(view.state.finish(
                        &startup,
                        Screen::Home(HomeView {
                            session: ActiveSession::Guest,
                            content: HomeContent::Loading,
                            accounts,
                            switch_issue: None,
                        })
                    ));
                    view.sync_like_accounts(cx);
                    view.load_like_defaults(cx);
                    view.open_music_target(
                        MusicTarget {
                            object: ObjectRef::native(PROVIDER, ObjectKind::Track, TRACK.into())
                                .unwrap(),
                            profile: Some(PROFILE.into()),
                            title: String::new(),
                            artwork: None,
                        },
                        window,
                        cx,
                    );
                })?;
                check(main, cx, native).await
            }
            .await;
            *outcome.lock().unwrap() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    stopped.store(true, Ordering::Relaxed);
    for server in servers {
        server.join().unwrap();
    }
    for (provider, id) in cleanup {
        store
            .disconnect_account(provider, &id, || Some(()))
            .unwrap();
    }
    result.lock().unwrap().take().unwrap().unwrap();
}

fn seed_unliked(store: &Store, account: &Account, track: &PlaylistTrack) {
    let written = store
        .record_remote_like_intent(account, track, false)
        .unwrap();
    assert!(
        store
            .confirm_pending_like(account, &track.id, written)
            .unwrap()
    );
}

fn loopback() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

struct Fixture {
    store: Store,
    account: Account,
    successful: Account,
    untouched: Account,
    identity: LikeIdentity,
    requests: Receiver<WriteRequest>,
    mutations: Arc<Mutex<Vec<String>>>,
    evidence: PathBuf,
}

struct WriteRequest {
    liked: bool,
    response: Sender<bool>,
}

fn serve(
    listener: TcpListener,
    stopped: &AtomicBool,
    writes: &Sender<WriteRequest>,
    mutations: &Mutex<Vec<String>>,
) {
    while !stopped.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => respond(stream, writes, mutations).unwrap(),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("{error}"),
        }
    }
}

fn respond(
    mut stream: TcpStream,
    writes: &Sender<WriteRequest>,
    mutations: &Mutex<Vec<String>>,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let request = line.trim().to_owned();
    let mut length = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().unwrap();
        }
    }
    let mut received = vec![0; length];
    reader.read_exact(&mut received)?;
    let path = request.split_whitespace().nth(1).unwrap_or_default();
    if matches!(
        request.split_whitespace().next(),
        Some("POST" | "PUT" | "PATCH" | "DELETE")
    ) {
        mutations.lock().unwrap().push(request.clone());
    }
    let mutation_path = format!("/users/{PROFILE}/likes/tracks/");
    let (status, value) = if let Some(action) = path.strip_prefix(&mutation_path) {
        assert!(request.starts_with("POST "));
        assert_eq!(received, format!("track-ids={TRACK}").as_bytes());
        let liked = match action {
            "add-multiple" => true,
            "remove" => false,
            _ => panic!("unrecognized like operation"),
        };
        let (response, result) = mpsc::channel();
        let ok = writes.send(WriteRequest { liked, response }).is_ok()
            && result.recv_timeout(Duration::from_secs(8)).unwrap_or(false);
        if ok {
            ("200 OK", json!({"result":{"revision":3}}))
        } else {
            ("503 Service Unavailable", json!({}))
        }
    } else if request.starts_with("GET ") && path == "/Users/Me" {
        (
            "200 OK",
            json!({"Id":JELLYFIN_USER,"Name":"Successful fixture"}),
        )
    } else if request.starts_with("POST ")
        && path == format!("/UserFavoriteItems/{JELLYFIN_TRACK}?userId={JELLYFIN_USER}")
    {
        ("200 OK", json!({"IsFavorite":true}))
    } else if path == "/account/status" {
        (
            "200 OK",
            json!({"result":{"account":{"uid":PROFILE,"displayName":"Native likes fixture"}}}),
        )
    } else if path == format!("/tracks/{TRACK}") {
        (
            "200 OK",
            json!({"result":[{"id":TRACK,"title":TITLE,"durationMs":180000,"artists":[],"albums":[]}]}),
        )
    } else if path == format!("/users/{PROFILE}/likes/tracks") {
        ("200 OK", json!({"result":{"library":{"tracks":[]}}}))
    } else {
        ("404 Not Found", json!({}))
    };
    let body = value.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn check(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    fixture: Fixture,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(main);
    raw.update(cx, |_, window, _| -> gpui::Result<()> {
        let handle = window.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("expected Win32").into());
        };
        unsafe { SendMessageW(handle.hwnd.get() as _, WM_GETOBJECT, 0, -25) };
        Ok(())
    })??;
    wait_tree(raw, cx, |tree| !node(tree, HEART).is_null()).await?;
    assert!(main.update(cx, |view, _, _| {
        view.likes.defaults == DEFAULTS && view.sidebar_home_source() == (None, None)
    })?);
    focus(raw, HEART, cx)?;
    press(raw, "shift-f10", cx)?;
    wait_tree(raw, cx, |tree| {
        [REMOTE, JELLYFIN, SPOTIFY]
            .into_iter()
            .all(|id| node(tree, id)["toggled"] == "False")
    })
    .await?;
    press(raw, "escape", cx)?;
    focus(raw, HEART, cx)?;
    press(raw, "enter", cx)?;

    for (liked, accepted, caption) in [
        (true, false, "add-rejected"),
        (true, true, "add-confirmed"),
        (false, false, "remove-rejected"),
        (false, true, "remove-confirmed"),
    ] {
        if caption != "add-rejected" {
            focus(raw, REMOTE, cx)?;
            press(raw, "enter", cx)?;
        }
        let request = wait_write(&fixture.requests, cx).await?;
        assert_eq!(request.liked, liked);
        assert_eq!(
            fixture
                .store
                .remote_like_override(&fixture.account, TRACK)?,
            Some(!liked)
        );
        assert!(fixture.store.local_like(&fixture.identity)?);
        assert!(main.update(cx, |view, _, _| {
            view.likes
                .pending_mark(&fixture.identity, Some(PROVIDER), Some(PROFILE))
                == Some(liked)
                && view
                    .likes
                    .pending_mark(&fixture.identity, Some(PROVIDER), Some("another-profile"))
                    .is_none()
        })?);
        if caption == "add-rejected" {
            wait_tree(raw, cx, |tree| {
                node(tree, HEART)["toggled"] == "True"
                    && node(tree, HEART)["label"]
                        .as_str()
                        .is_some_and(|text| text.contains("ожидает"))
            })
            .await?;
            capture(raw, cx, &fixture.evidence, "quick-add-pending")?;
            press(raw, "enter", cx)?;
            press(raw, "shift-f10", cx)?;
        }
        let state = if liked { "True" } else { "False" };
        let verb = if liked {
            "Сохраняем…"
        } else {
            "Убираем…"
        };
        wait_tree(raw, cx, |tree| {
            node(tree, LOCAL)["toggled"] == "True"
                && node(tree, JELLYFIN)["toggled"] == "True"
                && node(tree, JELLYFIN)["label"]
                    .as_str()
                    .is_some_and(|label| label.ends_with(crate::tr!("likes.saved")))
                && node(tree, SPOTIFY)["toggled"] == "False"
                && node(tree, REMOTE)["toggled"] == state
                && node(tree, REMOTE)["label"]
                    .as_str()
                    .is_some_and(|text| text.contains(verb))
                && node(tree, HEART)["toggled"] == "True"
                && node(tree, HEART)["label"] == crate::tr!("likes.pending")
        })
        .await?;
        capture(raw, cx, &fixture.evidence, &format!("{caption}-pending"))?;
        press(raw, "enter", cx)?;
        assert!(
            fixture.requests.try_recv().is_err(),
            "repeated action while pending"
        );
        request.response.send(accepted).unwrap();
        let committed = if accepted { liked } else { !liked };
        let state = if committed { "True" } else { "False" };
        wait_tree(raw, cx, |tree| {
            node(tree, LOCAL)["toggled"] == "True"
                && node(tree, JELLYFIN)["toggled"] == "True"
                && node(tree, SPOTIFY)["toggled"] == "False"
                && node(tree, REMOTE)["toggled"] == state
                && node(tree, HEART)["toggled"] == "True"
                && node(tree, HEART)["label"] != crate::tr!("likes.pending")
                && !node(tree, REMOTE)["label"]
                    .as_str()
                    .is_some_and(|text| text.contains(verb))
                && node(tree, REMOTE)["label"]
                    .as_str()
                    .is_some_and(|label| label.ends_with(crate::tr!("action.retry")) != accepted)
                && node(tree, "like-error-yandex-music").is_null() == accepted
        })
        .await?;
        capture(raw, cx, &fixture.evidence, caption)?;
        assert_eq!(
            fixture
                .store
                .remote_like_override(&fixture.account, TRACK)?,
            Some(committed)
        );
        assert_eq!(
            fixture
                .store
                .remote_like_override(&fixture.successful, JELLYFIN_TRACK)?,
            Some(true)
        );
        assert_eq!(
            fixture
                .store
                .remote_like_override(&fixture.untouched, SPOTIFY_TRACK)?,
            Some(false)
        );
        assert!(
            fixture
                .store
                .pending_remote_likes(&fixture.untouched)?
                .is_empty()
        );
        assert!(fixture.store.local_like(&fixture.identity)?);
    }
    assert!(fixture.requests.try_recv().is_err());
    let mutations = fixture.mutations.lock().unwrap();
    let yandex = format!("POST /users/{PROFILE}/likes/tracks/");
    let jellyfin =
        format!("POST /UserFavoriteItems/{JELLYFIN_TRACK}?userId={JELLYFIN_USER} HTTP/1.1");
    let yandex_actions = mutations
        .iter()
        .filter_map(|request| request.strip_prefix(&yandex))
        .collect::<Vec<_>>();
    assert_eq!(
        yandex_actions,
        [
            "add-multiple HTTP/1.1",
            "add-multiple HTTP/1.1",
            "remove HTTP/1.1",
            "remove HTTP/1.1"
        ]
    );
    assert_eq!(mutations.len(), 5);
    assert_eq!(
        mutations
            .iter()
            .filter(|request| **request == jellyfin)
            .count(),
        1
    );
    fs::write(
        fixture.evidence.join("like-http-mutations.json"),
        serde_json::to_string_pretty(&*mutations)?,
    )?;
    fs::write(
        fixture.evidence.join("optimistic-likes.txt"),
        "All: Jellyfin added once (200), Yandex add and remove each failed first (503) then succeeded on explicit retry (200). Each failure rolled back its optimistic mark. The Mediadeka mark and the successful Jellyfin mark stayed enabled. Unselected Spotify stayed unmarked without a write or pending intent. Only the failed profile was retried.\n",
    )?;
    Ok(())
}

async fn wait_write(
    requests: &Receiver<WriteRequest>,
    cx: &mut AsyncApp,
) -> gpui::Result<WriteRequest> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(request) = requests.try_recv() {
            return Ok(request);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Yandex like request did not arrive").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

async fn wait_tree(
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let tree = frame(raw, cx, None)?;
        if ready(&tree) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Like states: heart {}, remote {}, local {}",
                node(&tree, HEART),
                node(&tree, REMOTE),
                node(&tree, LOCAL)
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

fn focus(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let expected = format!("Name(\"{id}\")");
    for _ in 0..50 {
        let tree = frame(raw, cx, None)?;
        let current = tree["gpui_focus"].as_str().unwrap_or_default();
        if tree["nodes"][current]["element_id"] == expected {
            return Ok(());
        }
        press(raw, "tab", cx)?;
    }
    Err(io::Error::other(format!("no keyboard focus for {id}")).into())
}

fn press(raw: AnyWindowHandle, key: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        let key = Keystroke::parse(key).unwrap();
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
    })
}

fn node<'a>(tree: &'a Value, id: &str) -> &'a Value {
    let expected = format!("Name(\"{id}\")");
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|node| node["element_id"] == expected)
        .map_or(&Value::Null, |node| &node["aria"])
}

fn capture(
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    evidence: &Path,
    name: &str,
) -> gpui::Result<()> {
    fs::write(
        evidence.join(format!("{name}-a11y.json")),
        serde_json::to_string_pretty(&frame(
            raw,
            cx,
            Some(&evidence.join(format!("{name}.png"))),
        )?)?,
    )?;
    Ok(())
}

fn frame(raw: AnyWindowHandle, cx: &mut AsyncApp, output: Option<&Path>) -> gpui::Result<Value> {
    raw.update(cx, |_, window, cx| -> gpui::Result<Value> {
        window.draw(cx).clear(cx);
        if let Some(path) = output {
            window.render_to_image()?.save(path)?;
        }
        let tree = window
            .debug_a11y_tree_json()
            .ok_or_else(|| io::Error::other("missing accessibility tree"))?;
        Ok(serde_json::from_str(&tree)?)
    })?
}
