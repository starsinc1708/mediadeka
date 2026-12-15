use std::{
    env, fs, io,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, QuitMode, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageW, WM_CLOSE, WM_GETOBJECT,
};

use crate::{
    music::ObjectKind,
    providers::{Capabilities, Credentials, Profile, ProviderId, Session},
    state::{Intent, Screen},
    telemetry,
    ui::{
        CaptureLayout, application, open_capture_window, open_capture_window_visible,
        workspace::{Page, Target, pins::pin_of_target},
    },
};

use super::{LibraryTab, MainView, Route, SHUTDOWN_GRACE, Store};

mod queue_resume;

#[test]
fn tray_transport_preserves_the_pending_queue_restore() {
    use crate::{
        playback::{Playback, QueueResume},
        ui::tray::TrayCommand,
    };

    let mut fixture = Playback::new();
    fixture.silent_capture_state(true);
    let saved = fixture.queue_resume_update(None).unwrap();
    let restored = QueueResume {
        plan: (*saved.plan).clone(),
        progress: saved.progress,
    };

    let context = gpui::TestAppContext::single();
    context.update(|cx| {
        let handle = open_capture_window(
            cx,
            CaptureLayout {
                width: 900.,
                height: 600.,
                reduced_motion: true,
            },
        )
        .unwrap();
        handle
            .update(cx, |view, window, cx| {
                view.workspace.startup.waiting_for_frame = true;
                view.player.update(cx, |bar, _| bar.begin_queue_restore());

                view.handle_tray_command(TrayCommand::Next, window, cx);
                view.player
                    .update(cx, |bar, cx| bar.finish_queue_restore(Some(restored), cx));

                let bar = view.player.read(cx);
                assert!(bar.dormant());
                assert_eq!(
                    bar.current().map(|entry| entry.track.title.as_str()),
                    Some("Track 1")
                );

                assert!(view.waiting_for_workspace_frame());
                view.player
                    .update(cx, |bar, cx| bar.set_silent_capture(true, cx));
                view.handle_tray_command(TrayCommand::Next, window, cx);
                assert_eq!(
                    view.player
                        .read(cx)
                        .current()
                        .map(|entry| entry.track.title.as_str()),
                    Some("Track 2")
                );
            })
            .unwrap();
    });
}

#[test]
#[ignore = "uses a fresh MEDIADEKA_PROFILE_DIR and an offscreen Windows window"]
fn native_first_launch_opens_all_music_without_a_provider() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let outcome = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&outcome);
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                let result = check_independent_startup(cx).await;
                *completed.lock().unwrap() = Some(result);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    outcome.lock().unwrap().take().unwrap().unwrap();
    let saved_accounts = crate::runtime::wait(
        crate::runtime::database().spawn(move || Store::open(&profile)?.accounts()),
    )
    .unwrap();
    assert!(saved_accounts.is_empty());
}

async fn check_independent_startup(cx: &mut AsyncApp) -> gpui::Result<()> {
    let began = Instant::now();
    let requests = telemetry::received().api_requests;
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 900.0,
                height: 600.0,
                reduced_motion: true,
            },
        )
    })?;
    window.update(cx, |view, window, cx| view.start_desktop(began, window, cx))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        })?;
        let (ready, diagnostic) = window.update(cx, |view, _, cx| {
            let player = view.player.read(cx);
            let home = view.home_status_for_capture();
            let frame_drawn = view.startup_screen_timing_for_capture().is_some();
            let library_tab = view.music_page().library_tab();
            let source = view.sidebar_home_source();
            let independent_search = view.independent_search_scope(cx);
            let queue_restore_pending = player.queue_restore_pending();
            let queue_len = player.queue_len();
            let current_track = player.current().is_some();
            let status = &view.player_snapshot.status;
            let ready = home == Some("independent")
                && frame_drawn
                && library_tab == Some(LibraryTab::Tracks)
                && source == (None, None)
                && independent_search
                && !queue_restore_pending
                && queue_len == 0
                && !current_track
                && matches!(status, crate::playback::Status::Idle);
            let diagnostic = (ready || Instant::now() >= deadline).then(|| {
                let dormant = player.dormant();
                format!(
                    "home={home:?}, frame_drawn={frame_drawn}, library_tab={library_tab:?}, source={source:?}, \
                     independent_search={independent_search}, queue_restore_pending={queue_restore_pending}, \
                     queue_len={queue_len}, current_track={current_track}, status={status:?}, dormant={dormant}"
                )
            });
            (ready, diagnostic)
        })?;
        if let Some(diagnostic) = diagnostic {
            if !ready {
                return Err(io::Error::other(format!(
                    "Independent workspace did not open ({diagnostic})"
                ))
                .into());
            }
            println!("Independent startup ({diagnostic})");
            assert_eq!(telemetry::received().api_requests, requests);
            window.update(cx, |_, window, _| window.remove_window())?;
            return Ok(());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

#[test]
#[ignore = "uses a fresh profile and a native Windows window"]
fn native_shutdown_closes_when_remote_login_is_still_pending() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let result = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&result);
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                let outcome = check_remote_login_shutdown(cx).await;
                *completed.lock().unwrap() = Some(outcome);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result.lock().unwrap().take().unwrap().unwrap();
}

async fn check_remote_login_shutdown(cx: &mut AsyncApp) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window_visible(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
        )
    })?;
    let startup_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ready = window.update(cx, |view, _, _| {
            if matches!(view.state.screen(), Screen::Failed(_)) {
                return Err(io::Error::other(
                    "Native window failed to restore the test profile",
                ));
            }
            Ok(!view.workspace.startup.loading)
        })??;
        if ready {
            break;
        }
        if Instant::now() >= startup_deadline {
            return Err(
                io::Error::other("Native window did not finish reading the test profile").into(),
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let began = Instant::now();
    let request = window.update(cx, |view, window, _| -> gpui::Result<_> {
        let request = view.state.begin(Intent::SignIn(ProviderId::Spotify));
        let RawWindowHandle::Win32(handle) =
            window.window_handle().map_err(io::Error::other)?.as_raw()
        else {
            return Err(io::Error::other("Expected a Win32 window").into());
        };
        if unsafe { PostMessageW(handle.hwnd.get() as _, WM_CLOSE, 0, 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(request)
    })??;

    let mut observed_grace = false;
    let deadline = began + SHUTDOWN_GRACE + Duration::from_secs(5);
    while let Ok(waiting) = window.update(cx, |view, _, _| view.shutdown_window.is_some()) {
        observed_grace |= waiting;
        if Instant::now() >= deadline {
            return Err(io::Error::other("Window stayed open waiting for remote login").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    assert!(observed_grace);
    assert!(began.elapsed() >= SHUTDOWN_GRACE);
    assert!(request.is_cancelled());
    Ok(())
}

#[test]
#[ignore = "uses a fresh profile, the production database executor and a native Windows window"]
fn native_shutdown_defers_when_a_local_write_outlasts_the_grace() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let store = Store::open(&profile).unwrap();
    let database = profile.join("mediadeka.sqlite3");
    let (begin, held) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let blocker = std::thread::spawn(move || {
        let mut connection = rusqlite::Connection::open(database).unwrap();
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        begin.send(()).unwrap();
        let _ = released.recv();
        transaction.commit().unwrap();
    });
    held.recv_timeout(Duration::from_secs(3)).unwrap();

    let result = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&result);
    let writer_store = store.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let outcome = check_shutdown_wait(cx, writer_store, release).await;
            *completed.lock().unwrap() = Some(outcome);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    blocker.join().unwrap();
    result.lock().unwrap().take().unwrap().unwrap();
    let saved =
        std::thread::spawn(move || Store::open(&profile).unwrap().workspace_route().unwrap())
            .join()
            .unwrap();
    assert_eq!(saved.as_deref(), Some("history"));
}

async fn check_shutdown_wait(
    cx: &mut AsyncApp,
    store: Store,
    release: std::sync::mpsc::Sender<()>,
) -> gpui::Result<()> {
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
    window.update(cx, |view, window, cx| {
        view.workspace.startup.writer = Some(cx.spawn(async move |view, cx| {
            let saved = crate::runtime::database()
                .spawn(move || {
                    store.write_local_change(crate::storage::LocalChange::WorkspaceRoute(
                        "history".into(),
                    ))
                })
                .await;
            assert!(matches!(
                saved,
                Ok(crate::storage::LocalChangeState::Applied)
            ));
            view.update(cx, |view, cx| {
                view.workspace.startup.writer = None;
                view.finish_shutdown(cx);
            })
            .unwrap();
        }));
        assert!(!view.close_after_saved_route(window, cx));
    })?;

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let deferred = window.update(cx, |view, _, _| {
            assert!(view.workspace.startup.writer.is_some());
            view.shutdown_window.is_none()
        })?;
        if deferred {
            break;
        }
        assert!(Instant::now() < deadline, "close was not deferred");
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    release.send(()).unwrap();
    loop {
        let closed = window.update(cx, |view, window, cx| {
            if view.workspace.startup.writer.is_some() {
                return false;
            }
            assert!(view.close_after_saved_route(window, cx));
            window.remove_window();
            true
        })?;
        if closed {
            return Ok(());
        }
        assert!(
            Instant::now() < deadline,
            "write did not drain before retrying close"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

#[test]
#[ignore = "uses a fresh MEDIADEKA_PROFILE_DIR and offscreen Windows D3D11"]
fn performance_startup_search_and_pins() {
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(!profile.join("mediadeka.sqlite3").exists());
    let evidence = PathBuf::from(env::var_os("MEDIADEKA_WORKSPACE_EVIDENCE").unwrap());
    fs::create_dir_all(&evidence).unwrap();
    let store = Store::open(&profile).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let provider = ProviderId::Jellyfin;
    let id = format!("http://{address}/#performance");
    store
        .use_account(
            &Session {
                provider,
                profile: Profile {
                    id: id.clone(),
                    name: "Performance fixture".into(),
                },
                capabilities: Capabilities {
                    home: true,
                    profile_selection: false,
                    device_code: false,
                },
                credentials: Credentials::Jellyfin {
                    server: format!("http://{address}"),
                    device: "startup-performance".into(),
                    access_token: "fixture".into(),
                },
            },
            || Some(()),
            || {},
        )
        .unwrap();
    store
        .save_workspace_route(&serde_json::to_string(&Route::History).unwrap())
        .unwrap();
    for index in 0..128 {
        let title = format!("Fixture playlist {index:03}");
        let playlist = store.create_local_playlist(&title, &[]).unwrap();
        store
            .pin_object(&pin_of_target(&Target::local(playlist, title)).into_storage())
            .unwrap();
    }

    let outcome = Arc::new(Mutex::new(None));
    let result = Arc::clone(&outcome);
    let check_store = store.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let checked = capture(cx, &check_store, &evidence).await;
            *result.lock().unwrap() = Some(checked);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    drop(listener);
    store
        .disconnect_account(provider, &id, || Some(()))
        .unwrap();
    outcome.lock().unwrap().take().unwrap().unwrap();
}

async fn capture(cx: &mut AsyncApp, store: &Store, evidence: &Path) -> gpui::Result<()> {
    let began = Instant::now();
    let initial_requests = telemetry::received().api_requests;
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 1200.,
                height: 720.,
                reduced_motion: true,
            },
        )
    })?;
    window.update(cx, |view, window, cx| {
        view.start_desktop(began, window, cx);
        view.load_pins(cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if window.update(cx, |view, _, _| {
            view.music_page() == Page::History && view.has_pins()
        })? {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the initial route or pins did not load"
        );
        cx.background_executor()
            .timer(Duration::from_millis(5))
            .await;
    }
    let elapsed = window.update(cx, |view, window, cx| {
        assert!(matches!(
            view.state.screen(),
            Screen::Pending(Intent::Startup)
        ));
        view.focus_global_search(window, cx);
        assert!(view.workspace.search.is_focused(window, cx));
        view.startup_first_action().unwrap()
    })?;
    let history = frame(window, cx, evidence, "restored-history")?;
    assert!(history.contains("history-title"));
    let pins = history.match_indices("home-pinned-item").count();
    assert!(history.contains("Fixture playlist 000") && !history.contains("Fixture playlist 127"));

    window.update(cx, |view, window, cx| {
        view.submit_catalog(
            ObjectKind::Playlist,
            "Fixture playlist 000".into(),
            window,
            cx,
        );
        view.submit_catalog(
            ObjectKind::Playlist,
            "Fixture playlist 127".into(),
            window,
            cx,
        );
    })?;
    loop {
        let search = frame(window, cx, evidence, "local-search")?;
        if search.contains("music-search-saved") && search.contains("Fixture playlist 127") {
            assert!(!search.contains("music-catalog-result-jellyfin"));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the saved search result did not render"
        );
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    loop {
        if store
            .workspace_route()?
            .is_some_and(|payload| payload.contains("Fixture playlist 127"))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the accepted search route was not persisted"
        );
        cx.background_executor()
            .timer(Duration::from_millis(5))
            .await;
    }
    let report = format!(
        "first accepted workspace action: {:.2} ms; visible pins: {pins}/128; HTTP requests during restore and two rapid search submissions: {}\n",
        elapsed.as_secs_f64() * 1000.,
        telemetry::received()
            .api_requests
            .saturating_sub(initial_requests),
    );
    print!("{report}");
    fs::write(evidence.join("startup.txt"), report)?;
    Ok(())
}

fn frame(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    evidence: &Path,
    name: &str,
) -> gpui::Result<String> {
    AnyWindowHandle::from(window).update(cx, |_, window, cx| {
        let handle = window.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("expected a Win32 capture window").into());
        };
        const UIA_ROOT: isize = -25;
        unsafe { SendMessageW(handle.hwnd.get() as _, WM_GETOBJECT, 0, UIA_ROOT) };
        window.draw(cx).clear(cx);
        let tree = window
            .debug_a11y_tree_json()
            .ok_or_else(|| io::Error::other("missing accessibility tree"))?;
        window
            .render_to_image()?
            .save(evidence.join(format!("{name}.png")))?;
        fs::write(evidence.join(format!("{name}-a11y.json")), &tree)?;
        Ok(tree)
    })?
}
