use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    sync::atomic::{AtomicU8, Ordering},
    thread,
};

use super::*;

const PROVIDER: ProviderId = ProviderId::Jellyfin;
const USER: &str = "24000000000000000000000000000001";
const TRACK: &str = "24000000000000000000000000000002";

#[test]
#[ignore = "uses a fresh profile and a Windows offscreen window with production executors"]
fn startup_refresh_and_reconnect_use_the_native_routes() {
    assert_eq!(env::var("MEDIADEKA_STRICT_EXECUTORS").as_deref(), Ok("1"));
    assert_eq!(env::var("MEDIADEKA_NATIVE_E2E").as_deref(), Ok("1"));
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let store = Store::open(&profile).unwrap();
    store
        .save_workspace_route(
            &serde_json::to_string(&crate::ui::workspace::Route::History).unwrap(),
        )
        .unwrap();

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let id = format!("{address}/#{USER}");
    let session = Session {
        provider: PROVIDER,
        profile: Profile {
            id: id.clone(),
            name: "Synthetic account".into(),
        },
        credentials: Credentials::Jellyfin {
            server: address.clone(),
            device: "native-transitions".into(),
            access_token: "fixture-old".into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let initial = store.account(PROVIDER, &id).unwrap().unwrap();

    let (stop, running) = async_channel::bounded::<()>(1);
    let phase = Arc::new(AtomicU8::new(1));
    let current_phase = Arc::clone(&phase);
    let server = thread::spawn(move || {
        while !running.is_closed() {
            match listener.accept() {
                Ok((stream, _)) => serve(&stream, current_phase.load(Ordering::Acquire)).unwrap(),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("Fixture listener: {error}"),
            }
        }
    });
    let outcome = Arc::new(Mutex::new(None));
    let result = Arc::clone(&outcome);
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let checked = run_routes(cx, phase, address).await;
            *result.lock().unwrap() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    stop.close();
    server.join().unwrap();

    let persisted = crate::runtime::wait(crate::runtime::database().spawn(move || {
        let reopened = Store::open(&profile).unwrap();
        let current = reopened.account(PROVIDER, &id).unwrap().unwrap();
        let has_rotated_binding = !initial.same_binding(&current);
        let token_updated = matches!(
            reopened.credentials(&current).unwrap(),
            Some(Credentials::Jellyfin { access_token, .. }) if access_token == "fixture-new"
        );
        let stale_selection = reopened
            .select_account_with_receipt(&initial, false, || Some(()))
            .unwrap();
        let revoked = reopened.forget_music_account(&current).unwrap();
        let stale_success = reopened
            .select_account_with_receipt(&current, false, || Some(()))
            .unwrap();
        let current_revoked = reopened
            .select_account_with_receipt(&current, true, || Some(()))
            .unwrap();
        reopened
            .disconnect_account(PROVIDER, &id, || Some(()))
            .unwrap();
        has_rotated_binding
            && token_updated
            && !stale_selection
            && revoked
            && !stale_success
            && current_revoked
    }));

    outcome.lock().unwrap().take().unwrap().unwrap();
    assert!(persisted);
    println!(
        "Native startup, manual refresh, and reconnect completed through loopback in a strict executor profile"
    );
}

async fn run_routes(cx: &mut AsyncApp, phase: Arc<AtomicU8>, address: String) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 800.,
                height: 600.,
                reduced_motion: true,
            },
        )
    })?;
    window.update(cx, |view, window, cx| {
        view.start_desktop(Instant::now(), window, cx)
    })?;
    wait_for_feed(window, cx, "startup fixture").await?;

    phase.store(2, Ordering::Release);
    window.update(cx, |view, _, cx| view.run(Intent::Refresh, cx))?;
    wait_for_feed(window, cx, "refresh fixture").await?;

    phase.store(3, Ordering::Release);
    window.update(cx, |view, window, cx| {
        view.show_music_page(crate::ui::workspace::Page::Settings, window, cx);
        view.open_settings_connection(PROVIDER, window, cx);
        assert!(view.is_settings_login());
        view.submit_connection(
            LoginInput::JellyfinPassword {
                server: address,
                username: "fixture".into(),
                password: "fixture".into(),
            },
            window,
            cx,
        );
    })?;
    wait_for_feed(window, cx, "reconnect fixture").await
}

async fn wait_for_feed(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    expected: &str,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        })?;
        let ready = window.update(cx, |view, _, _| {
            matches!(view.state.home_view(), Some((home, false))
                if matches!(&home.session, ActiveSession::Account { provider: PROVIDER, .. })
                    && matches!(&home.content, HomeContent::Fresh(snapshot)
                        if snapshot.home.items.iter().any(|item| item.title == expected)))
        })?;
        if ready {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let screen = window.update(cx, |view, _, _| match view.state.screen() {
                Screen::Pending(intent) => format!("pending {intent:?}"),
                Screen::Failed(failure) => format!("failed {:?}", failure.issue),
                Screen::Home(home) => format!("Home {:?}", home.content),
                _ => "no active Home".into(),
            })?;
            return Err(io::Error::other(format!(
                "Missing {expected} in completed Home ({screen})"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

fn serve(mut stream: &TcpStream, phase: u8) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let target = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut body_len = 0;
    let mut new_token = false;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                body_len = value.trim().parse::<usize>().unwrap_or_default();
            } else if name.eq_ignore_ascii_case("authorization") {
                new_token = value.contains("fixture-new");
            }
        }
    }
    if body_len > 4096 {
        return Err(io::Error::other("Unexpected fixture request body size"));
    }
    reader.read_exact(&mut vec![0; body_len])?;

    let (status, data) = match target.split('?').next().unwrap_or_default() {
        "/Users/AuthenticateByName" if phase == 3 => {
            ("200 OK", serde_json::json!({"AccessToken":"fixture-new"}))
        }
        "/Users/Me" => (
            "200 OK",
            serde_json::json!({"Id": USER,"Name":"Synthetic account"}),
        ),
        "/Items" if target.contains("IncludeItemTypes=Audio") => {
            let title = match phase {
                1 => "startup fixture",
                2 => "refresh fixture",
                3 if new_token => "reconnect fixture",
                _ => "incorrect binding",
            };
            (
                "200 OK",
                serde_json::json!({"Items":[{"Id": TRACK,"Name":title,"Artists":["Synthetic"]}]}),
            )
        }
        "/Items" => ("200 OK", serde_json::json!({"Items":[]})),
        _ => ("404 Not Found", serde_json::json!({})),
    };
    let body = data.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
