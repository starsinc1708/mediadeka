use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::{CaptureLayout, MainView};
use serde_json::{Value, json};

use super::{Scene, draw};
use super::{
    fail, native_dpi_change,
    sound::{accessibility, activate_accessibility, node, node_label},
    stand::{ALPHA, BETA, Stand},
};

const TRACKS: [&str; 2] = [ALPHA, BETA];

pub(super) fn run(mut arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let output = arguments
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("--sync-indicator <каталог кадров>"))?;
    if arguments.next().is_some() {
        return Err(io::Error::other("Лишний аргумент проверки синхронизации.").into());
    }
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let stand = Stand::start(&TRACKS);
    let server = stand.server();
    // This process owns the profile; the library adapter reads the loopback stand.
    unsafe {
        std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        std::env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    }
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(
            cx,
            CaptureLayout {
                width: 1500.,
                height: 850.,
                reduced_motion: true,
            },
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            let result: gpui::Result<()> = async {
                let scene = Scene {
                    name: "sync-100",
                    width: 1500.,
                    height: 850.,
                    dpi: 96,
                    reduced: true,
                };
                let view = cx.update(|cx| {
                    mediadeka::open_capture_window(
                        cx,
                        CaptureLayout {
                            width: scene.width,
                            height: scene.height,
                            reduced_motion: true,
                        },
                    )
                })?;
                let raw = AnyWindowHandle::from(view);
                raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
                    .apply();
                let directory = output.join("sync");
                fs::create_dir_all(&directory)?;
                check(view, raw, scene, &directory, &server, &stand, cx).await?;
                view.update(cx, |_, window, _| window.remove_window())?;
                anchor.update(cx, |_, window, _| window.remove_window())?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

async fn check(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    server: &str,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let alpha = MainView::connect_jellyfin_stand_for_capture(server.into(), ALPHA.into())
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, _, cx| {
        view.show_capture_accounts_for_capture(
            vec![(mediadeka::providers::ProviderId::Jellyfin, alpha.clone())],
            cx,
        )
    })?;
    view.update(cx, |view, window, cx| {
        view.open_albums_page_for_capture(window, cx)
    })?;
    await_label(view, raw, cx, "Загружаем коллекции…").await?;
    let unknown = snapshot(view, cx)?;
    draw_frame(raw, scene, &directory.join("unknown-progress.png"), cx)?;
    if unknown["caption"] != Value::Null || unknown["rows"] != 0 {
        return Err(io::Error::other(format!(
            "Неопределённый прогресс показан цифрами: {unknown}"
        ))
        .into());
    }
    stand.release(usize::MAX);
    await_rows(view, raw, cx, TRACKS.len()).await?;
    write(directory, "unknown", &unknown)?;

    stand.release(0);
    let items_before = stand.items_requests();

    let sonic = MainView::connect_opensubsonic_stand_for_capture(server.into(), "sonic".into())
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, _, cx| {
        view.show_capture_accounts_for_capture(
            vec![
                (mediadeka::providers::ProviderId::Jellyfin, alpha.clone()),
                (
                    mediadeka::providers::ProviderId::OpenSubsonic,
                    sonic.clone(),
                ),
            ],
            cx,
        );
        view.refresh_sync_library_for_capture(cx);
    })?;
    await_label_contains(view, raw, cx, "0 из 2").await?;
    let zero = snapshot(view, cx)?;
    draw_frame(raw, scene, &directory.join("progress-0.png"), cx)?;
    stand.release(1);
    await_label_contains(view, raw, cx, "1 из 2").await?;
    let one = snapshot(view, cx)?;
    draw_frame(raw, scene, &directory.join("progress-1.png"), cx)?;
    stand.release(usize::MAX);
    await_rows(view, raw, cx, TRACKS.len() + 1).await?;
    let parallel_items = stand.items_requests() - items_before;
    if parallel_items < 2 {
        return Err(io::Error::other(format!(
            "Параллельное обновление отправило {parallel_items} запросов вместо двух."
        ))
        .into());
    }
    write(
        directory,
        "progress",
        &json!({ "zero": zero, "one": one, "parallel_items": parallel_items }),
    )?;

    stand.fail_items_for(ALPHA);
    view.update(cx, |view, _, cx| view.refresh_sync_library_for_capture(cx))?;
    let partial = await_error(view, raw, cx, "jellyfin").await?;
    activate_accessibility(raw, cx)?;
    draw(raw, scene, None, cx)?;
    let tree = accessibility(raw, &directory.join("partial-a11y.json"), cx)?;
    let retry = node_label(&tree, "collection-retry");
    if retry.is_none() {
        return Err(io::Error::other("В шапке нет команды повтора обновления.").into());
    }
    draw_frame(raw, scene, &directory.join("partial.png"), cx)?;

    stand.fail_items_for("absent");
    view.update(cx, |view, _, cx| view.refresh_sync_library_for_capture(cx))?;
    await_updated(view, raw, cx).await?;
    let complete = snapshot(view, cx)?;
    draw(raw, scene, None, cx)?;
    let tree = accessibility(raw, &directory.join("complete-a11y.json"), cx)?;
    let synced = node_label(&tree, "collection-synced");
    if synced.is_none() {
        return Err(io::Error::other("Нет сообщения «Коллекции обновлены».").into());
    }
    draw_frame(raw, scene, &directory.join("complete.png"), cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let cleared = loop {
        let state = snapshot(view, cx)?;
        if state["updated"] == false && state["loading"] == false {
            break state;
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Индикатор не исчез после завершения: {state}")).into(),
            );
        }
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    };
    draw(raw, scene, None, cx)?;
    let tree = accessibility(raw, &directory.join("cleared-a11y.json"), cx)?;
    if node(&tree, "collection-synced").is_some() {
        return Err(io::Error::other("Индикатор синхронизации остался в шапке.").into());
    }
    draw_frame(raw, scene, &directory.join("cleared.png"), cx)?;
    write(
        directory,
        "sync",
        &json!({
            "unknown": unknown,
            "zero": zero,
            "one": one,
            "partial": partial,
            "complete": complete,
            "cleared": cleared,
            "retry": retry,
            "synced": synced,
            "requests": stand.requests(),
        }),
    )?;
    println!(
        "синхронизация: неопределённый прогресс, 0 из 2, 1 из 2, частичная ошибка и очистка индикатора"
    );
    Ok(())
}

fn snapshot(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<Value> {
    view.update(cx, |view, _, _| view.sync_audit_for_capture())
}

fn write(directory: &Path, name: &str, value: &Value) -> gpui::Result<()> {
    fs::write(
        directory.join(format!("{name}.json")),
        serde_json::to_vec_pretty(value)?,
    )?;
    Ok(())
}

fn draw_frame(
    raw: AnyWindowHandle,
    scene: Scene,
    path: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    draw(raw, scene, Some(path), cx)
}

async fn await_label(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    label: &str,
) -> gpui::Result<()> {
    await_until(view, raw, cx, |state| {
        state["loading_label"].as_str() == Some(label)
    })
    .await
}

async fn await_label_contains(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    text: &str,
) -> gpui::Result<()> {
    await_until(view, raw, cx, |state| {
        state["loading_label"]
            .as_str()
            .is_some_and(|label| label.contains(text))
    })
    .await
}

async fn await_rows(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    rows: usize,
) -> gpui::Result<()> {
    await_until(view, raw, cx, |state| {
        state["rows"].as_u64() == Some(rows as u64) && state["loading"] == false
    })
    .await
}

async fn await_error(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    provider: &str,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = snapshot(view, cx)?;
        if state["errors"].as_array().is_some_and(|errors| {
            errors
                .iter()
                .any(|error| error["provider"].as_str() == Some(provider))
        }) && state["loading"] == false
        {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("Ошибка площадки не появилась: {state}")).into());
        }
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

async fn await_updated(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    await_until(view, raw, cx, |state| {
        state["updated"] == true && state["loading"] == false
    })
    .await
}

async fn await_until(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let state = snapshot(view, cx)?;
        if ready(&state) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Состояние синхронизации не наступило: {state}")).into(),
            );
        }
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}
