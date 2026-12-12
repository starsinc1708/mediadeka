use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, KeyUpEvent, Keystroke, QuitMode, WindowHandle,
};
use mediadeka::{CaptureLayout, MainView, providers::ProviderId};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use super::{
    Scene, draw,
    home::activate_control,
    live_motion::hwnd,
    native_dpi_change,
    sound::{accessibility, activate_accessibility},
    stand::{ALPHA, BETA, Stand},
};

const SCENE: Scene = Scene {
    name: "profile-resilience-800x400",
    width: 800.,
    height: 400.,
    dpi: 96,
    reduced: true,
};
const DESKTOP: Scene = Scene {
    name: "profile-resilience-1920x1080",
    width: 1920.,
    height: 1080.,
    ..SCENE
};
const READY: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(25);

pub(super) fn run(case: &OsStr, mut args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let desktop = case == "--profile-resilience-desktop";
    let scene = if desktop { DESKTOP } else { SCENE };
    let output = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("--profile-resilience <каталог кадров>"))?;
    let reopen = match (args.next(), args.next()) {
        (None, None) => None,
        (Some(mode), Some(root)) if mode == "reopen" => Some(PathBuf::from(root)),
        _ => return Err(io::Error::other("Некорректный аргумент проверки профиля.").into()),
    };
    fs::create_dir_all(&output)?;
    if let Some(root) = reopen {
        if args.next().is_some()
            || env::var_os("MEDIADEKA_PROFILE_DIR").as_deref() != Some(root.as_os_str())
            || !root.join("profile-resilience-fixture").is_file()
        {
            return Err(io::Error::other("Missing isolated resilience profile").into());
        }
        return with_window(scene, move |view, mut cx| async move {
            let raw = AnyWindowHandle::from(view);
            raw.update(&mut cx, |_, window, _| native_dpi_change(window, scene))??
                .apply();
            activate_accessibility(raw, &mut cx)?;
            let state = await_state(view, &mut cx, "restored profile", |state| {
                state["ready"] == true && state["account"] == BETA && state["dormant"] == true
            })
            .await?;
            let saved: Value =
                serde_json::from_slice(&fs::read(output.join("before-close.json"))?)?;
            let persisted: Value =
                serde_json::from_slice(&fs::read(output.join("sqlite-after-close.json"))?)?;
            require(
                state["queue"] == saved["queue"]
                    && state["current"] == saved["current"]
                    && state["pins"] == saved["pins"]
                    && state["lyrics_size"] == saved["lyrics_size"]
                    && state["lyrics_size"] == "large"
                    && state["local_sound"] == false,
                "Restart lost the queue, pinned playlist, or saved lyrics size",
                &state,
            )?;
            let position = |state: &Value| state["position_seconds"].as_f64().unwrap_or_default();
            let checkpoint_ms = persisted["queue_position_ms"].as_u64().unwrap_or_default();
            require(
                checkpoint_ms > 0
                    && (position(&state) * 1_000.).round() as u64 == checkpoint_ms
                    && (position(&state) - position(&saved)).abs() <= 0.001,
                "Restart lost the committed playback position",
                &json!({ "before_close": position(&saved), "persisted_ms": checkpoint_ms, "restored": position(&state) }),
            )?;
            checkpoint(view, scene, &output, "reopened", &state, &mut cx)?;
            require(
                persisted["space_selection"]["kind"] == "profile"
                    && persisted["space_selection"]["provider"] == "jellyfin"
                    && persisted["space_selection"]["account"] == BETA
                    && state["library_accounts"] == json!([BETA]),
                "Restart did not restore the persisted music space",
                &json!({ "persisted": persisted["space_selection"], "restored": state["library_accounts"] }),
            )?;
            click(raw, "studio-library", &mut cx)?;
            let scope = await_library(view, &mut cx, "reopened account projection", |state| {
                state["pending"] == false
                    && state["tracks"] == 2
                    && state["sources"] == json!(["Jellyfin"])
            })
            .await?;
            let tree = accessibility(
                raw,
                &output.join("reopened-account-scope-a11y.json"),
                &mut cx,
            )?;
            require_track_markers(&tree, "Профиль B")?;
            checkpoint(
                view,
                scene,
                &output,
                "reopened-account-scope",
                &scope,
                &mut cx,
            )
        });
    }

    let profile = tempfile::tempdir()?;
    fs::write(profile.path().join("profile-resilience-fixture"), [])?;
    let disk = profile.path().join("mounted");
    fs::create_dir_all(&disk)?;
    let audio = profile.path().join("Контрольная запись.wav");
    let other = profile.path().join("Вторая запись.wav");
    for path in [&audio, &other, &disk.join("Съёмная запись.wav")] {
        super::shell::write_silence(path)?;
    }
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        env::set_var("MEDIADEKA_STRICT_EXECUTORS", "1");
        env::set_var("MEDIADEKA_LOCALIZATION_CAPTURE", "1");
        env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        env::set_var("ALL_PROXY", "http://127.0.0.1:9");
        env::set_var("NO_PROXY", "127.0.0.1,localhost");
    }
    let playlist = mediadeka::seed_playlist_capture(profile.path(), &[audio, other])?;
    let folder = MainView::seed_resilience_folder_for_capture(&disk, playlist)?;
    let stand = Arc::new(Stand::start_with_account_markers(&[ALPHA, BETA], true));
    stand.release(usize::MAX);
    let loopback = Arc::clone(&stand);
    let stages = output.clone();
    let exercise_result = with_window(scene, move |view, mut cx| async move {
        exercise(
            view,
            scene,
            &mut cx,
            &stages,
            &loopback,
            (playlist, folder, &disk),
        )
        .await
    })
    .and_then(|()| restart(case, &output, profile.path(), &stand));
    let server = stand.server();
    let cleanup = MainView::clean_resilience_accounts_for_capture(
        profile.path(),
        &[
            (ProviderId::Jellyfin, format!("{server}#{ALPHA}")),
            (ProviderId::Jellyfin, format!("{server}#{BETA}")),
            (ProviderId::OpenSubsonic, format!("{server}#sonic")),
        ],
    )
    .and_then(|()| verify_fixture_cleanup(&output, profile.path()));
    if let Err(error) = &cleanup {
        eprintln!("Profile resilience fixture cleanup: {error}");
    }
    exercise_result.and(cleanup)
}

fn restart(case: &OsStr, output: &Path, profile: &Path, stand: &Stand) -> gpui::Result<()> {
    let checkpoint = integrity(profile)?;
    write(output, "sqlite-after-close", &checkpoint)?;
    stand.release(usize::MAX);
    let restarted = Command::new(env::current_exe()?)
        .arg(case)
        .arg(output)
        .arg("reopen")
        .arg(profile)
        .output()?;
    fs::write(output.join("restart.stdout.log"), restarted.stdout)?;
    fs::write(output.join("restart.stderr.log"), restarted.stderr)?;
    require(
        restarted.status.success(),
        "Separate restarted process failed",
        &json!({ "exit": restarted.status.code() }),
    )?;
    write(output, "sqlite-after-restart", &integrity(profile)?)?;
    Ok(())
}

fn with_window<F, Fut>(scene: Scene, check: F) -> gpui::Result<()>
where
    F: FnOnce(WindowHandle<MainView>, AsyncApp) -> Fut + 'static,
    Fut: Future<Output = gpui::Result<()>> + 'static,
{
    let result = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&result);
    mediadeka::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let view = mediadeka::open_capture_window_visible(
                cx,
                CaptureLayout {
                    width: scene.width,
                    height: scene.height,
                    reduced_motion: scene.reduced,
                },
            )
            .unwrap_or_else(|error| super::fail(error));
            cx.activate(true);
            cx.spawn(async move |cx| {
                let outcome = check(view, cx.clone()).await;
                *completed.lock().unwrap() = Some(outcome);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result.lock().unwrap().take().unwrap_or_else(|| {
        Err(io::Error::other("Native event loop stopped before the resilience checkpoint").into())
    })
}

async fn exercise(
    view: WindowHandle<MainView>,
    scene: Scene,
    cx: &mut AsyncApp,
    output: &Path,
    stand: &Stand,
    fixture: (i64, i64, &Path),
) -> gpui::Result<()> {
    let (playlist, folder, disk) = fixture;
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    activate_accessibility(raw, cx)?;
    await_state(view, cx, "guest startup", |state| state["ready"] == true).await?;

    eprintln!("profile resilience: guest workspace ready");
    let server = stand.server();
    let alpha = MainView::connect_jellyfin_stand_for_capture(server.clone(), ALPHA.into())
        .await
        .map_err(io::Error::other)?;
    MainView::connect_opensubsonic_stand_for_capture(server.clone(), "sonic".into())
        .await
        .map_err(io::Error::other)?;
    eprintln!("profile resilience: synthetic accounts connected");
    view.update(cx, |view, _, cx| {
        view.switch_resilience_account_for_capture(alpha, cx);
    })?;
    await_state(view, cx, "first account", |state| {
        state["ready"] == true && state["account"] == ALPHA
    })
    .await?;

    for _ in 0..2 {
        click(raw, "home-page", cx)?;
        click(raw, "home-history", cx)?;
        click(raw, "studio-library", cx)?;
    }
    await_library(view, cx, "initial collection", |state| {
        state["pending"] == false && state["tracks"].as_u64().unwrap_or(0) >= 3
    })
    .await?;
    click(raw, "tracks-filters-trigger", cx)?;
    let source_tree = accessibility(raw, &output.join("library-account-controls-a11y.json"), cx)?;
    require(
        super::sound::node(&source_tree, "liked-source-jellyfin").is_some()
            && super::sound::node(&source_tree, "liked-source-opensubsonic").is_some(),
        "Track source filters did not expose both linked sources",
        &json!({ "expected_profiles": 2 }),
    )?;
    click(raw, "liked-source-jellyfin", cx)?;
    let first_scope = await_library(view, cx, "first profile projection", |state| {
        state["pending"] == false && state["tracks"] == 2 && state["sources"] == json!(["Jellyfin"])
    })
    .await?;
    let first_tree = accessibility(raw, &output.join("first-account-scope-a11y.json"), cx)?;
    require_track_markers(&first_tree, "Профиль A")?;
    write(output, "first-account-scope", &first_scope)?;
    click(raw, "liked-source-jellyfin", cx)?;
    click(raw, "liked-source-local", cx)?;
    await_library(view, cx, "local scope", |state| {
        state["pending"] == false && state["sources"] == json!(["Mediadeka"])
    })
    .await?;
    key(raw, "escape", cx)?;
    let filters_requests = stand.items_requests();
    click(raw, "tracks-search-trigger", cx)?;
    for letter in "контрольная".chars() {
        key(raw, &letter.to_string(), cx)?;
    }
    let filtered = await_library(view, cx, "latest rapid filter", |state| {
        state["pending"] == false && state["query"] == "контрольная" && state["tracks"] == 1
    })
    .await?;
    let queries_after = stand.items_requests();
    require(
        queries_after == filters_requests,
        "Editing a local filter dispatched a collection HTTP request",
        &json!({ "before": filters_requests, "after": queries_after }),
    )?;
    checkpoint(
        view,
        scene,
        output,
        "fast-filter",
        &json!({ "collection": filtered, "requests_before": filters_requests, "requests_after": queries_after }),
        cx,
    )?;
    click(raw, "music-filter-clear", cx)?;
    click(raw, "tracks-filters-trigger", cx)?;
    click(raw, "liked-source-local", cx)?;
    key(raw, "escape", cx)?;
    await_library(view, cx, "all sources and cleared query", |state| {
        state["pending"] == false
            && state["query"] == ""
            && state["sources"] == json!([])
            && state["tracks"].as_u64().unwrap_or_default() >= 3
    })
    .await?;

    view.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(playlist, window, cx)
    })?;
    wait_for(view, cx, "local playlist", |view, _| {
        json!({ "loaded": view.playlist_status_for_capture().is_some_and(|state| state.ok() == Some(2)) })
    }, |state| state["loaded"] == true).await?;
    view.update(cx, |view, _, cx| {
        view.play_playlist_track_for_capture(1, cx)
    })?;
    let playing = await_state(view, cx, "local playback", |state| {
        state["local_sound"] == true
            && state["current"] == 1
            && state["position_seconds"].as_f64().unwrap_or_default() > 0.1
    })
    .await?;
    checkpoint(view, scene, output, "local-playback", &playing, cx)?;
    click(raw, "player-play", cx)?;
    let paused_player = await_state(view, cx, "pause local playback", |state| {
        state["paused"] == true
    })
    .await?;

    let offline_disk = disk.with_file_name("disconnected");
    fs::rename(disk, &offline_disk)?;
    let detached = MainView::scan_resilience_folder_for_capture(folder, disk.to_owned()).await?;
    require(
        detached["mount_present"] == false
            && detached["files_present"] == 0
            && detached["scan_unchanged"] == true
            && detached["same_tracks"] == true
            && detached["tracks"] == 1,
        "Unavailable disk dropped the cached index",
        &detached,
    )?;
    fs::rename(&offline_disk, disk)?;
    let attached = MainView::scan_resilience_folder_for_capture(folder, disk.to_owned()).await?;
    require(
        attached["mount_present"] == true
            && attached["files_present"] == 1
            && attached["scan_unchanged"] == true
            && attached["same_tracks"] == true,
        "Disk reattachment did not restore the indexed file",
        &attached,
    )?;
    write(
        output,
        "disk",
        &json!({ "detached": detached, "reattached": attached }),
    )?;

    click(raw, "home-settings", cx)?;
    click(raw, "settings-appearance-shortcut", cx)?;
    draw(raw, scene, None, cx)?;
    view.update(cx, |view, window, cx| {
        view.reveal_lyrics_typography_for_capture(window, cx)
    })?;
    click(raw, "settings-lyrics-size-large", cx)?;
    await_state(view, cx, "updated setting", |state| {
        state["lyrics_size"] == "large"
    })
    .await?;

    view.update(cx, |view, window, cx| {
        view.open_albums_page_for_capture(window, cx)
    })?;
    await_sync(view, cx, "album sync ready", |state| {
        state["loading"] == false
            && state["errors"] == json!([])
            && state["rows"].as_u64().unwrap_or_default() == 3
    })
    .await?;
    stand.fail_items_for(ALPHA);
    refresh(view, cx)?;
    let partial = await_sync(view, cx, "partial provider error", |state| {
        state["loading"] == false && error_provider(state, "jellyfin")
    })
    .await?;
    require(
        partial["rows"].as_u64().unwrap_or(0) > 0 && !error_provider(&partial, "opensubsonic"),
        "Partial failure discarded the healthy provider collection",
        &partial,
    )?;
    checkpoint(view, scene, output, "partial", &partial, cx)?;
    let tree: Value = serde_json::from_slice(&fs::read(output.join("partial-a11y.json"))?)?;
    let healthy_album = tree["nodes"].as_object().is_some_and(|nodes| {
        nodes
            .values()
            .any(|node| node["aria"]["label"] == "Стендовый альбом · Стенд · OpenSubsonic")
    });
    require(
        healthy_album,
        "Healthy OpenSubsonic album was absent during Jellyfin failure",
        &partial,
    )?;

    stand.fail_items_for("no-match");
    stand.set_offline(true);
    refresh(view, cx)?;
    let offline = await_sync(view, cx, "offline refresh", |state| {
        state["loading"] == false
            && error_provider(state, "jellyfin")
            && error_provider(state, "opensubsonic")
    })
    .await?;
    require(
        offline["rows"].as_u64().unwrap_or(0) > 0,
        "Offline refresh lost cached rows",
        &offline,
    )?;
    checkpoint(view, scene, output, "offline", &offline, cx)?;
    stand.set_offline(false);
    refresh(view, cx)?;
    let recovered = await_sync(view, cx, "network recovery", |state| {
        state["loading"] == false
            && state["errors"] == json!([])
            && state["rows"].as_u64().unwrap_or(0) > 0
    })
    .await?;
    checkpoint(view, scene, output, "recovered", &recovered, cx)?;

    click(raw, "library-source-select", cx)?;
    choose_scope(raw, "library-space-jellyfin", cx)?;
    let alpha_selected = await_state(view, cx, "first account space", |state| {
        state["library_accounts"] == json!([ALPHA])
    })
    .await?;
    stand.hold_account(Some(ALPHA));
    let before_switch = stand.held_account_requests();
    refresh(view, cx)?;
    let held = wait_for(view, cx, "in-flight refresh before account replacement", |view, _| {
        json!({ "sync": view.sync_audit_for_capture(), "held": stand.held_account_requests() })
    }, |state| state["sync"]["loading"] == true && state["held"].as_u64().unwrap_or(0) > before_switch as u64)
        .await?;
    view.update(cx, |view, _, cx| {
        view.disconnect_resilience_account_for_capture(cx)
    })?;
    let disconnected = await_state(view, cx, "first account disconnected", |state| {
        state["ready"] == true && state["jellyfin_connected"] == false
    })
    .await?;
    require(
        disconnected["library_accounts"] == json!([]),
        "Disconnected profile remained in the music space",
        &disconnected,
    )?;
    let beta = MainView::connect_jellyfin_stand_for_capture(server, BETA.into())
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, _, cx| {
        view.switch_resilience_account_for_capture(beta, cx)
    })?;
    let switched = await_state(view, cx, "second account", |state| {
        state["ready"] == true && state["account"] == BETA
    })
    .await?;
    stand.hold_account(None);
    let response_write = wait_for(
        view,
        cx,
        "stand finished the released old-account response",
        |_, _| {
            let (completed, failed) = stand.held_account_writes();
            json!({ "completed": completed, "failed": failed })
        },
        |state| {
            state["completed"].as_u64().unwrap_or_default()
                + state["failed"].as_u64().unwrap_or_default()
                > 0
        },
    )
    .await?;
    click(raw, "studio-library", cx)?;
    click(raw, "library-source-select", cx)?;
    choose_scope(raw, "library-space-jellyfin", cx)?;
    let scope = await_library(view, cx, "new profile projection", |state| {
        state["pending"] == false && state["tracks"] == 2 && state["sources"] == json!(["Jellyfin"])
    })
    .await?;
    let selected = view.update(cx, |view, _, cx| view.resilience_state_for_capture(cx))?;
    require(
        selected["library_accounts"] == json!([BETA]),
        "New account was not selected as the sole library scope",
        &selected,
    )?;
    require(
        ["queue", "current", "position_seconds", "paused"]
            .iter()
            .all(|key| selected[*key] == paused_player[*key]),
        "Account replacement or switching space changed playback",
        &json!({ "before": paused_player, "after": selected }),
    )?;
    let tree = accessibility(raw, &output.join("account-scope-a11y.json"), cx)?;
    require_track_markers(&tree, "Профиль B")?;
    checkpoint(
        view,
        scene,
        output,
        "account-switched",
        &json!({
            "ui": switched,
            "collection": scope,
            "first_account_space": alpha_selected,
            "held_before_disconnect": held,
            "old_account_response_socket_write": response_write,
            "disconnected": disconnected,
            "player_before": paused_player,
            "player_after": selected,
        }),
        cx,
    )?;

    view.update(cx, |view, window, cx| {
        view.open_albums_page_for_capture(window, cx)
    })?;
    await_sync(view, cx, "album route before close", |state| {
        state["loading"] == false
    })
    .await?;
    stand.release(0);
    let before_close = stand.items_requests();
    refresh(view, cx)?;
    await_http(
        view,
        cx,
        stand,
        before_close,
        "in-flight refresh before close",
    )
    .await?;
    let saved = view.update(cx, |view, _, cx| view.resilience_state_for_capture(cx))?;
    require(
        saved["queue"]
            .as_array()
            .is_some_and(|queue| queue.len() == 2)
            && saved["current"] == 1
            && saved["position_seconds"].as_f64().unwrap_or_default() > 0.
            && saved["pins"].as_array().is_some_and(|pins| pins.len() == 1)
            && saved["lyrics_size"] == "large",
        "No durable queue, settings and pin to check after close",
        &saved,
    )?;
    checkpoint(view, scene, output, "before-close", &saved, cx)?;
    let handle = raw.update(cx, |_, window, _| hwnd(window))??;
    if unsafe { PostMessageW(handle, WM_CLOSE, 0, 0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let began = Instant::now();
    while view.update(cx, |_, _, _| ()).is_ok() {
        if began.elapsed() >= READY {
            return Err(
                io::Error::other("Window did not close during the held loopback request").into(),
            );
        }
        cx.background_executor().timer(POLL).await;
    }
    write(
        output,
        "native-close",
        &json!({
            "closed": true,
            "duration_ms": began.elapsed().as_millis(),
            "collection_requests_at_close": stand.items_requests(),
        }),
    )
}

fn click(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    activate_control(raw, id, cx)?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))
}

fn key(raw: AnyWindowHandle, value: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let keystroke = Keystroke::parse(value)?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    })
}

fn choose_scope(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    for _ in 0..8 {
        let tree = raw.update(cx, |_, window, _| window.debug_a11y_tree_json())?;
        let tree: Value = serde_json::from_str(tree.as_deref().unwrap_or("null"))?;
        if tree["active_descendant_focus"]
            .as_str()
            .is_some_and(|item| tree["nodes"][item]["element_id"] == format!("Name({id:?})"))
        {
            return key(raw, "enter", cx);
        }
        key(raw, "down", cx)?;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    Err(io::Error::other("Account scope not reached by Down").into())
}

fn refresh(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    view.update(cx, |view, _, cx| view.refresh_sync_library_for_capture(cx))
}

fn error_provider(state: &Value, provider: &str) -> bool {
    state["errors"]
        .as_array()
        .is_some_and(|errors| errors.iter().any(|error| error["provider"] == provider))
}

fn require_track_markers(tree: &Value, marker: &str) -> gpui::Result<()> {
    let labels: Vec<_> = tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| {
            node["element_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("Name(\"library-row-"))
        })
        .filter_map(|node| node["aria"]["label"].as_str())
        .collect();
    require(
        labels.len() == 2 && labels.iter().all(|label| label.contains(marker)),
        "Library rows did not belong to the selected account",
        &json!({ "expected": marker, "visible": labels }),
    )
}

async fn await_http(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    stand: &Stand,
    before: usize,
    step: &str,
) -> gpui::Result<Value> {
    wait_for(view, cx, step, |view, _| {
        json!({ "sync": view.sync_audit_for_capture(), "requests": stand.items_requests() })
    }, |state| state["sync"]["loading"] == true && state["requests"].as_u64().unwrap_or(0) > before as u64)
    .await
}

async fn await_state(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    step: &str,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    wait_for(
        view,
        cx,
        step,
        |view, app| view.resilience_state_for_capture(app),
        ready,
    )
    .await
}

async fn await_library(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    step: &str,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    wait_for(
        view,
        cx,
        step,
        |view, _| view.liked_audit_for_capture(),
        ready,
    )
    .await
}

async fn await_sync(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    step: &str,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    wait_for(
        view,
        cx,
        step,
        |view, _| view.sync_audit_for_capture(),
        ready,
    )
    .await
}

async fn wait_for(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    step: &str,
    read: impl Fn(&MainView, &gpui::App) -> Value,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    let began = Instant::now();
    let raw = AnyWindowHandle::from(view);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let state = view.update(cx, |view, _, cx| read(view, cx))?;
        if ready(&state) {
            return Ok(state);
        }
        require(began.elapsed() < READY, step, &state)?;
        cx.background_executor().timer(POLL).await;
    }
}

fn checkpoint(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    name: &str,
    state: &Value,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    draw(raw, scene, Some(&output.join(format!("{name}.png"))), cx)?;
    accessibility(raw, &output.join(format!("{name}-a11y.json")), cx)?;
    write(output, name, state)
}

fn integrity(profile: &Path) -> gpui::Result<Value> {
    let database = Connection::open_with_flags(
        profile.join("mediadeka.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let integrity =
        database.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))?;
    let foreign_key_violations = database
        .prepare("PRAGMA foreign_key_check")?
        .query_map([], |_| Ok(()))?
        .collect::<Result<Vec<_>, _>>()?
        .len();
    let queue_position_ms: i64 = database.query_row(
        "SELECT json_extract(progress, '$.position_ms') FROM queue_resume WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?;
    let space_selection = database.query_row(
        "SELECT scope_kind, provider, profile_id FROM space_selection WHERE id = 1",
        [],
        |row| {
            let profile: String = row.get(2)?;
            Ok(json!({
                "kind": row.get::<_, String>(0)?,
                "provider": row.get::<_, String>(1)?,
                "account": profile.rsplit_once('#').map(|(_, account)| account),
            }))
        },
    )?;
    let summary = json!({
        "integrity": integrity,
        "space_selection": space_selection,
        "foreign_key_violations": foreign_key_violations,
        "queue_position_ms": queue_position_ms,
    });
    require(
        integrity == "ok" && foreign_key_violations == 0,
        "Invalid profile database",
        &summary,
    )?;
    Ok(summary)
}

fn verify_fixture_cleanup(output: &Path, profile: &Path) -> gpui::Result<()> {
    let database = Connection::open_with_flags(
        profile.join("mediadeka.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let remaining: i64 = database.query_row(
        "SELECT (SELECT COUNT(*) FROM account_source) +
                (SELECT COUNT(*) FROM credential_cleanup) +
                (SELECT COUNT(*) FROM credential_staging)",
        [],
        |row| row.get(0),
    )?;
    let summary = json!({ "remaining_account_and_credential_references": remaining });
    write(output, "fixture-cleanup", &summary)?;
    require(
        remaining == 0,
        "Synthetic account cleanup was incomplete",
        &summary,
    )
}

fn write(output: &Path, name: &str, state: &Value) -> gpui::Result<()> {
    fs::write(
        output.join(format!("{name}.json")),
        serde_json::to_vec_pretty(state)?,
    )?;
    Ok(())
}

fn require(condition: bool, message: &str, state: &Value) -> gpui::Result<()> {
    if !condition {
        return Err(io::Error::other(format!("{message}: {state}")).into());
    }
    Ok(())
}
