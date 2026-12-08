use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{POLL, Scene, accessibility, activate_control, draw, fail, node, open_settings};

const TIMEOUT: Duration = Duration::from_secs(30);
const SCENES: [Scene; 2] = [
    Scene {
        name: "1440x900",
        width: 1440.,
        height: 900.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "800x400",
        width: 800.,
        height: 400.,
        dpi: 96,
        reduced: true,
    },
];

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let arguments = arguments.collect::<Vec<_>>();
    let [output] = arguments.as_slice() else {
        return Err(io::Error::other("--backup-settings <каталог кадров>").into());
    };
    let output = PathBuf::from(output);
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let media = profile.path().join("Музыка");
    fs::create_dir_all(&media)?;
    let files = [media.join("Первый трек.wav"), media.join("Второй трек.wav")];
    for file in &files {
        mediadeka::write_capture_silence(file)?;
    }
    mediadeka::seed_playlist_capture(profile.path(), &files)?;
    for file in &files {
        fs::remove_file(file)?;
    }
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(
            cx,
            mediadeka::CaptureLayout {
                width: SCENES[0].width,
                height: SCENES[0].height,
                reduced_motion: true,
            },
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            for scene in SCENES {
                if let Err(error) = capture(scene, &output, cx).await {
                    fail(error);
                }
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

async fn capture(scene: Scene, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let directory = output.join(scene.name);
    fs::create_dir_all(&directory)?;
    let window = open_settings(scene, false, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    activate_control(raw, "settings-backup-shortcut", cx)?;
    settle_scroll(window, cx).await?;
    align_panel(window, raw, scene, false, cx).await?;

    let archive = directory.join("Mediadeka.mediadeka-backup");
    let ignored = directory.join("ignored.mediadeka-backup");
    let mut evidence = json!({ "scene": scene.name });
    evidence["empty"] = frame(window, raw, scene, &directory, "backup-empty", cx)?;

    let busy = window.update(cx, |view, _, cx| {
        view.export_backup_for_capture(archive.clone(), cx);
        view.export_backup_for_capture(ignored.clone(), cx);
        view.backup_state_for_capture(cx)
    })?;
    if busy["operation"]["busy"] != json!(true) {
        return Err(io::Error::other("Повторный экспорт не заблокирован занятостью.").into());
    }
    if busy["operation"]["progress"].is_null() {
        return Err(io::Error::other("Экспорт не показал состояние занятости.").into());
    }
    evidence["busy"] = json!({
        "busy": busy["operation"]["busy"].clone(),
        "progress": busy["operation"]["progress"].clone(),
    });
    wait_backup(
        window,
        raw,
        scene,
        "экспорт резервной копии",
        cx,
        |state| state["outcome"].is_string() && state["busy"] == json!(false),
    )
    .await?;
    if !archive.is_file() {
        return Err(io::Error::other("Экспорт не создал архив.").into());
    }
    if ignored.exists() {
        return Err(io::Error::other("Повторный экспорт создал второй архив.").into());
    }
    evidence["archive"] = archive_evidence(&archive)?;
    evidence["exported"] = frame(window, raw, scene, &directory, "backup-exported", cx)?;

    window.update(cx, |view, _, cx| {
        view.open_backup_for_capture(archive.clone(), false, cx)
    })?;
    let preview = wait_backup(
        window,
        raw,
        scene,
        "предпросмотр архива",
        cx,
        |state| state["preview"].is_object() && state["busy"] == json!(false),
    )
    .await?;
    align_panel(window, raw, scene, false, cx).await?;
    evidence["merge"] = frame(window, raw, scene, &directory, "backup-report", cx)?;
    evidence["merge"]["preview"] = preview["operation"]["preview"].clone();
    let warnings = preview["operation"]["preview"]["warnings"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !warnings
        .iter()
        .any(|warning| warning["warning"] == json!("missing-local-files"))
    {
        return Err(io::Error::other(format!(
            "Архив не показал отсутствующие локальные файлы: {warnings:?}"
        ))
        .into());
    }
    if preview["operation"]["preview"]["sections"]
        .as_array()
        .is_none_or(|sections| sections.is_empty())
    {
        return Err(io::Error::other("Отчёт архива не показал разделы.").into());
    }
    evidence["panel"] = preview["panel"].clone();
    align_panel(window, raw, scene, true, cx).await?;
    evidence["warning"] = frame(window, raw, scene, &directory, "backup-warning", cx)?;

    let junk = directory.join("broken.mediadeka-backup");
    fs::write(&junk, b"not a backup")?;
    window.update(cx, |view, _, cx| {
        view.open_backup_for_capture(junk.clone(), false, cx)
    })?;
    wait_backup(
        window,
        raw,
        scene,
        "ошибка чтения архива",
        cx,
        |state| state["error"].is_string() && state["busy"] == json!(false),
    )
    .await?;
    align_panel(window, raw, scene, true, cx).await?;
    let broken = frame(window, raw, scene, &directory, "backup-error", cx)?;
    if broken["state"]["operation"]["preview"].is_object()
        || broken["state"]["operation"]["archive"] != json!(false)
        || broken["import"] != json!(false)
        || broken["error"]
            .as_str()
            .is_none_or(|error| error.is_empty())
    {
        return Err(io::Error::other(
            "Ошибка чтения оставила прежний архив, предпросмотр или импорт.",
        )
        .into());
    }
    evidence["broken"] = broken;

    window.update(cx, |view, _, cx| {
        view.open_backup_for_capture(archive.clone(), false, cx)
    })?;
    wait_backup(
        window,
        raw,
        scene,
        "предпросмотр после ошибки",
        cx,
        |state| state["preview"].is_object() && state["busy"] == json!(false),
    )
    .await?;

    window.update(cx, |view, _, cx| view.import_backup_for_capture(cx))?;
    let merged = wait_backup(
        window,
        raw,
        scene,
        "слияние архива",
        cx,
        |state| {
            state["busy"] == json!(false)
                && state["outcome"]
                    .as_str()
                    .is_some_and(|outcome| outcome.contains("Перезапустите"))
        },
    )
    .await?;
    align_panel(window, raw, scene, true, cx).await?;
    evidence["merged"] = frame(window, raw, scene, &directory, "backup-merged", cx)?;
    evidence["merged"]["outcome"] = merged["operation"]["outcome"].clone();

    window.update(cx, |view, _, cx| {
        view.open_backup_for_capture(archive.clone(), false, cx)
    })?;
    wait_backup(
        window,
        raw,
        scene,
        "повторный предпросмотр архива",
        cx,
        |state| state["preview"].is_object() && state["busy"] == json!(false),
    )
    .await?;
    align_panel(window, raw, scene, true, cx).await?;
    window.update(cx, |view, _, cx| {
        view.set_backup_replace_for_capture(true, cx)
    })?;
    let replace = wait_backup(window, raw, scene, "режим замены", cx, |state| {
        state["replace"] == json!(true)
            && state["preview"].is_object()
            && state["busy"] == json!(false)
    })
    .await?;
    if replace["operation"]["preview"]["warnings"]
        .as_array()
        .is_none_or(|warnings| warnings.is_empty())
    {
        return Err(io::Error::other("Замена не показала предупреждений архива.").into());
    }

    window.update(cx, |view, _, cx| view.import_backup_for_capture(cx))?;
    wait_backup(
        window,
        raw,
        scene,
        "подтверждение замены",
        cx,
        |state| state["confirm"] == json!(true),
    )
    .await?;
    align_panel(window, raw, scene, true, cx).await?;
    evidence["confirm"] = frame(window, raw, scene, &directory, "backup-confirm", cx)?;

    let tree = accessibility(raw, &directory.join("backup-confirm.json"), cx)?;
    for id in ["settings-backup-cancel", "settings-backup-confirm"] {
        if node(&tree, id).is_none() {
            return Err(io::Error::other(format!(
                "Подтверждение замены не показало действие {id}."
            ))
            .into());
        }
    }

    window.update(cx, |view, _, cx| view.cancel_backup_for_capture(cx))?;
    let cancelled = wait_backup(
        window,
        raw,
        scene,
        "отмена замены",
        cx,
        |state| {
            state["confirm"] == json!(false)
                && state["busy"] == json!(false)
                && state["preview"].is_object()
        },
    )
    .await?;
    if cancelled["operation"]["outcome"].is_string() {
        return Err(io::Error::other("Отмена замены всё равно импортировала архив.").into());
    }
    align_panel(window, raw, scene, true, cx).await?;
    evidence["cancel"] = frame(window, raw, scene, &directory, "backup-cancel", cx)?;

    window.update(cx, |view, _, cx| view.import_backup_for_capture(cx))?;
    wait_backup(
        window,
        raw,
        scene,
        "повторное подтверждение замены",
        cx,
        |state| state["confirm"] == json!(true),
    )
    .await?;
    window.update(cx, |view, _, cx| view.import_backup_for_capture(cx))?;
    wait_backup(
        window,
        raw,
        scene,
        "импорт архива",
        cx,
        |state| {
            state["busy"] == json!(false)
                && state["outcome"]
                    .as_str()
                    .is_some_and(|outcome| outcome.contains("Перезапустите"))
        },
    )
    .await?;
    align_panel(window, raw, scene, true, cx).await?;
    evidence["imported"] = frame(window, raw, scene, &directory, "backup-outcome", cx)?;

    window.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(100_000., cx)
    })?;
    evidence["bottom"] = frame(window, raw, scene, &directory, "settings-bottom", cx)?;
    evidence["bottom"]["extent"] =
        json!(window.update(cx, |view, _, _| view.home_scroll_extent_for_capture())?);
    fs::write(
        directory.join("backup.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}: {}", scene.name, directory.display());
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn archive_evidence(path: &Path) -> gpui::Result<Value> {
    let text = fs::read_to_string(path)?;
    let value: Value = serde_json::from_str(&text)?;
    let digest = value["integrity"]["digest"].as_str().unwrap_or_default();
    if value["format"] != json!("mediadeka-profile-backup")
        || value["format_version"] != json!(2)
        || value["integrity"]["algorithm"] != json!("sha256")
        || digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(io::Error::other("Экспортированный архив не соответствует формату.").into());
    }
    let lowered = text.to_ascii_lowercase();
    for marker in [
        "credential_ref",
        "refresh_token",
        "access_token",
        "cookie",
        "vault",
        "secret",
    ] {
        if lowered.contains(marker) {
            return Err(io::Error::other(format!(
                "В экспортированном архиве найдено секретное поле {marker}."
            ))
            .into());
        }
    }
    let sections = value["sections"].as_object().cloned().unwrap_or_default();
    Ok(json!({
        "bytes": text.len(),
        "format": value["format"].clone(),
        "format_version": value["format_version"].clone(),
        "schema_version": value["schema_version"].clone(),
        "digest": digest,
        "sections": sections.keys().cloned().collect::<Vec<_>>(),
        "credential_markers": false,
    }))
}

fn frame(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let state = window.update(cx, |view, _, cx| view.backup_state_for_capture(cx))?;
    draw(raw, scene, Some(&directory.join(format!("{name}.png"))), cx)?;
    let tree = accessibility(raw, &directory.join(format!("{name}.json")), cx)?;
    Ok(json!({
        "scene": scene.name,
        "frame": format!("{name}.png"),
        "state": state,
        "outcome": label(&tree, "settings-backup-outcome"),
        "error": label(&tree, "settings-backup-error")
            .map(str::to_owned)
            .or_else(|| state["operation"]["error"].as_str().map(str::to_owned)),
        "progress": label(&tree, "settings-backup-progress"),
        "import": node(&tree, "settings-backup-import").is_some(),
        "replace": aria(&tree, "settings-backup-replace"),
        "merge": aria(&tree, "settings-backup-merge"),
    }))
}

fn aria(tree: &Value, id: &str) -> Value {
    node(tree, id)
        .map(|node| node["aria"].clone())
        .unwrap_or(Value::Null)
}

fn label<'a>(tree: &'a Value, id: &str) -> Option<&'a str> {
    node(tree, id)?["aria"]["label"].as_str()
}

async fn wait_backup(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    what: &str,
    cx: &mut AsyncApp,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let state = window.update(cx, |view, _, cx| view.backup_state_for_capture(cx))?;
        if ready(&state["operation"]) {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("{what}: {state}")).into());
        }
        super::super::render_image(raw, scene, cx)?;
        cx.background_executor().timer(POLL).await;
    }
}

async fn settle_scroll(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut previous = f32::NAN;
    loop {
        let offset = window.update(cx, |view, _, _| view.home_scroll_offset_for_capture())?;
        if (offset - previous).abs() < 0.5 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Страница настроек не перестала прокручиваться.").into());
        }
        previous = offset;
        cx.background_executor().timer(POLL).await;
    }
}

async fn align_panel(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    bottom: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        super::super::render_image(raw, scene, cx)?;
        let state = window.update(cx, |view, _, cx| view.backup_state_for_capture(cx))?;
        let panel = &state["panel"];
        let (Some(top), Some(height)) = (panel["top"].as_f64(), panel["height"].as_f64()) else {
            return Err(io::Error::other(format!("Панель копии не отрисована: {panel}")).into());
        };
        if height < 40. {
            return Err(io::Error::other(format!("Панель копии схлопнута: {panel}")).into());
        }
        let viewport = window.update(cx, |view, _, _| view.home_scroll_bounds_for_capture())?;
        let view_top = f64::from(f32::from(viewport.origin.y)) + 8.;
        let view_bottom = f64::from(f32::from(viewport.bottom())) - 8.;
        let fits = height <= view_bottom - view_top;
        let aligned = if fits {
            top >= view_top - 0.5 && top + height <= view_bottom + 0.5
        } else if bottom {
            (top + height - view_bottom).abs() < 0.5
        } else {
            (top - view_top).abs() < 0.5
        };
        if aligned {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Панель {top}–{} не встала в {view_top}–{view_bottom}.",
                top + height
            ))
            .into());
        }
        let offset = window.update(cx, |view, _, _| view.home_scroll_offset_for_capture())?;
        let delta = if fits || !bottom {
            top - view_top
        } else {
            top + height - view_bottom
        };
        window.update(cx, |view, _, cx| {
            view.set_home_scroll_offset_for_capture(offset + delta as f32, cx)
        })?;
        cx.background_executor().timer(POLL).await;
    }
}
