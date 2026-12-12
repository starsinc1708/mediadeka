use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    thread,
};

use gpui::{InputEvent as _, KeyUpEvent, Keystroke};
use serde_json::json;

use crate::{
    music::region,
    playlist::Playlist,
    providers::{Capabilities, Credentials, Profile, Session, yandex::test_server},
    state::Intent,
};

use super::*;

const CHILD: &str = "MEDIADEKA_NATIVE_YANDEX_VISIBILITY_CHILD";
const EVIDENCE: &str = "MEDIADEKA_NATIVE_YANDEX_VISIBILITY_EVIDENCE";
const TEST: &str =
    "ui::playlist::loading::tests::visibility::native_yandex_playlist_visibility_menu";
const PROVIDER: ProviderId = ProviderId::YandexMusic;
const PROFILE: &str = "74371";
const TOKEN: &str = "fixture-native-yandex-visibility";
const SCENARIOS: [(&str, u64, u64, &str, Option<&str>); 3] = [
    (
        "74371:42",
        74371,
        42,
        "private",
        Some("Сделать общедоступным"),
    ),
    ("74371:43", 74371, 43, "public", Some("Сделать приватным")),
    ("another-owner:44", 74372, 44, "public", None),
];

#[test]
#[ignore = "renders an offscreen Windows GPUI window against loopback Yandex responses"]
fn native_yandex_playlist_visibility_menu() {
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", TEST, "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    test_server::use_loopback(listener.local_addr().unwrap());
    let store = Store::open_default().unwrap();
    assert!(
        store
            .use_account(
                &Session {
                    provider: PROVIDER,
                    profile: Profile {
                        id: PROFILE.into(),
                        name: "Visibility fixture".into()
                    },
                    credentials: Credentials::YandexMusic {
                        access_token: TOKEN.into(),
                        refresh_token: None,
                        access_expires_at: None,
                    },
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: false,
                    },
                },
                || Some(()),
                || {},
            )
            .unwrap()
    );
    let account = store.account(PROVIDER, PROFILE).unwrap().unwrap();
    for (id, _, _, _, _) in SCENARIOS {
        let playlist = Playlist {
            name: format!("Яндекс Музыка · {id}"),
            owner: None,
            artwork: None,
            link: Some(format!("https://example.invalid/{id}")),
            source_revision: None,
            tracks: Vec::new(),
        };
        assert!(
            store
                .save_music_snapshot(
                    PROVIDER,
                    Some(&account),
                    &region(),
                    &format!("playlist:{id}"),
                    &playlist,
                )
                .unwrap()
        );
    }

    let server = thread::spawn(move || {
        for (id, owner, kind, visibility, _) in SCENARIOS {
            let (alias, _) = id.split_once(':').unwrap();
            respond(
                &listener,
                "/account/status",
                &json!({"result":{"account":{"uid":74371,"displayName":"Fixture"}}}),
            );
            respond(
                &listener,
                &format!("/users/{alias}/playlists/{kind}"),
                &json!({
                    "result":{"owner":{"uid":owner},"kind":kind,"visibility":visibility}
                }),
            );
        }
    });
    let result = Arc::new(Mutex::new(None));
    let completion = Arc::clone(&result);
    let capture_store = store.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            *completion.lock().unwrap() = Some(verify(&capture_store, cx).await);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    store
        .disconnect_account(PROVIDER, PROFILE, || Some(()))
        .unwrap();
    result.lock().unwrap().take().unwrap().unwrap();
    server.join().unwrap();
}

fn respond(listener: &TcpListener, path: &str, response: &Value) {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut request = BufReader::new(&stream);
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), format!("GET {path} HTTP/1.1"));
    let mut authorized = false;
    loop {
        line.clear();
        request.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        authorized |= line
            .trim_end()
            .eq_ignore_ascii_case(&format!("Authorization: OAuth {TOKEN}"));
    }
    assert!(authorized);
    send_response(&mut stream, response).unwrap();
}

fn send_response(stream: &mut TcpStream, response: &Value) -> io::Result<()> {
    let body = response.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn verify(store: &Store, cx: &mut AsyncApp) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
        )
    })?;
    paging::enable_accessibility(window, cx)?;
    for (id, _, _, _, expected) in SCENARIOS {
        window.update(cx, |view, window, cx| {
            view.open_saved_playlist_for_capture(PROVIDER, id.into(), id.into(), window, cx)?;
            let request = view.state.begin(Intent::Startup);
            let preview = request
                .home_preview(store)
                .ok_or_else(|| io::Error::other("Missing connected startup preview"))?;
            check(
                view.state.set_home_preview(&request, preview),
                "Could not restore the connected profile",
            )
        })??;
        prefetch::wait_for_playlist(window, cx, |open| {
            open.complete_snapshot().is_some() && open.request.is_none()
        })
        .await?;
        let button = r#"Name("playlist-more")"#;
        let mut tree = capture_tree(window, None, cx)?;
        let stops = tree["frame"]["tab_stop_count"].as_u64().unwrap_or(64);
        for _ in 0..=stops {
            if tree["nodes"][tree["gpui_focus"].as_str().unwrap_or_default()]["element_id"]
                == button
            {
                break;
            }
            tree = capture_tree(window, Some("tab"), cx)?;
        }
        check(
            tree["nodes"][tree["gpui_focus"].as_str().unwrap_or_default()]["element_id"] == button,
            "Focus did not reach the playlist header menu",
        )?;
        let loading = capture_tree(window, Some("enter"), cx)?;
        check(
            menu_labels(&loading)?.contains(&"Проверка видимости…"),
            format!("{id}: no loading row in the opened menu"),
        )?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let settled = loop {
            let tree = capture_tree(window, None, cx)?;
            if !menu_labels(&tree)?.contains(&"Проверка видимости…") {
                break tree;
            }
            check(
                Instant::now() < deadline,
                format!("{id}: ownership request did not settle"),
            )?;
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        };
        let labels = menu_labels(&settled)?;
        check(
            labels.contains(&"Копировать ссылку"),
            format!("{id}: playlist menu did not stay open: {labels:?}"),
        )?;
        for action in ["Сделать общедоступным", "Сделать приватным"]
        {
            check(
                labels.contains(&action) == (expected == Some(action)),
                format!("{id}: unexpected visibility menu: {labels:?}"),
            )?;
        }
        if expected.is_none() {
            check(
                labels
                    .iter()
                    .all(|label| matches!(*label, "Обновить" | "Копировать ссылку")),
                format!("{id}: unexpected foreign playlist menu: {labels:?}"),
            )?;
        }
        println!("{id}: {labels:?}");
        if let Some(path) = env::var_os(EVIDENCE) {
            let directory = PathBuf::from(path);
            std::fs::create_dir_all(&directory)?;
            let stem = id.replace(':', "-");
            frame(window, cx, &directory.join(format!("{stem}.png")))?;
            std::fs::write(
                directory.join(format!("{stem}-a11y.json")),
                serde_json::to_vec_pretty(&settled)?,
            )?;
        }
        capture_tree(window, Some("escape"), cx)?;
    }
    Ok(())
}

fn menu_labels(tree: &Value) -> gpui::Result<Vec<&str>> {
    let nodes = tree["nodes"]
        .as_object()
        .ok_or_else(|| io::Error::other("Missing accessibility nodes"))?;
    check(
        nodes
            .values()
            .any(|node| node["element_id"] == r#"Name("playlist-menu")"#),
        "Playlist menu absent from accessibility tree",
    )?;
    Ok(nodes
        .values()
        .filter(|node| node["aria"]["role"] == "MenuItem")
        .filter_map(|node| node["aria"]["label"].as_str())
        .collect())
}

fn capture_tree(
    window: WindowHandle<MainView>,
    key: Option<&str>,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let key = key.map(Keystroke::parse).transpose()?;
    let tree = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
        if let Some(keystroke) = key {
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        }
        window.draw(cx).clear(cx);
        window
            .debug_a11y_tree_json()
            .ok_or_else(|| io::Error::other("Missing accessibility tree"))
    })??;
    Ok(serde_json::from_str(&tree)?)
}
