use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Point, ScrollDelta, ScrollWheelEvent,
    WindowHandle, point, px,
};
use mediadeka::{EQ_PLOT_INSET, MainView};
use serde_json::{Value, json};

use super::{POLL, Scene, accessibility, draw, fail, node, open_settings};
use crate::render_image;

const TIMEOUT: Duration = Duration::from_secs(30);
const PREAMP_DB: f64 = 0.;
const BANDS: [(f64, f64, f64); 5] = [
    (20., 12., 1.),
    (120., 6., 1.),
    (1_000., 3., 1.2),
    (6_000., 0., 1.),
    (20_000., -12., 1.),
];
const PRESETS: [&str; 2] = ["Тёплый", "Студия"];
const EQ_NODE: f64 = 24.0;
const EQ_MARGIN: f64 = EQ_PLOT_INSET as f64 - EQ_NODE * 0.5;
const SAVED: &str = "Сцена G";
const PROFILE_ENV: &str = "MEDIADEKA_EQ_REOPEN_PROFILE";
const DEVICE_A: (&str, &str) = ("wasapi/lab-main", "Студийные наушники");
const DEVICE_B: (&str, &str) = ("wasapi/lab-alt", "Мониторы");
const AUTOEQ: &str = "# AutoEQ profile\nPreamp: -6.2 dB\n\
    Filter 1: ON PK Fc 105 Hz Gain 5.8 dB Q 0.70\n\
    Filter 2: ON PK Fc 1000 Hz Gain -2.4 dB Q 1.41\n\
    Filter 3: ON PK Fc 8000 Hz Gain 3.0 dB Q 2.00\n";
const REW: &str = "Filter 1: ON PK Fc 105.0 Hz Gain 5.8 dB Q 0.700\n\
    Filter 2: ON None\n\
    Filter 3: ON PK Fc 8000.0 Hz Gain 3.0 dB Q 2.000\n";
const SCENES: [Scene; 3] = [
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
    Scene {
        name: "800x400-150",
        width: 800.,
        height: 400.,
        dpi: 144,
        reduced: true,
    },
];

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let arguments = arguments.collect::<Vec<_>>();
    let [output] = arguments.as_slice() else {
        return Err(io::Error::other("--eq-editor <каталог кадров>").into());
    };
    let output = PathBuf::from(output);
    fs::create_dir_all(&output)?;
    if let Some(profile) = env::var_os(PROFILE_ENV) {
        unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile) };
        return reopen(output);
    }
    let profile = tempfile::tempdir()?;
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
            let mut saved = None;
            for scene in SCENES {
                match capture(scene, &output, cx).await {
                    Ok(evidence) if saved.is_none() => saved = evidence,
                    Ok(_) => {}
                    Err(error) => fail(error),
                }
            }
            if let Some(saved) = saved {
                let bytes = match serde_json::to_vec_pretty(&saved) {
                    Ok(bytes) => bytes,
                    Err(error) => fail(error),
                };
                if let Err(error) = fs::write(output.join("eq-save.json"), bytes) {
                    fail(error);
                }
            }
            if let Err(error) = restart_equalizer(profile.path(), &output) {
                fail(error);
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

fn reopen(output: PathBuf) -> gpui::Result<()> {
    let expected = serde_json::from_slice::<Value>(&fs::read(output.join("eq-save.json"))?)?;
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                if let Err(error) = capture_reopen(&output, &expected, cx).await {
                    fail(error);
                }
            })
            .detach();
        });
    Ok(())
}

async fn capture_reopen(output: &Path, expected: &Value, cx: &mut AsyncApp) -> gpui::Result<()> {
    let scene = SCENES[0];
    let window = open_settings(scene, true, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, _, cx| view.load_sound_settings_for_capture(cx))?;
    wait_editor(window, raw, scene, cx, |state| {
        state["ready"] == json!(true)
    })
    .await?;
    super::open_section(raw, "settings-sound-shortcut", cx)?;
    let loaded = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    require_preset(&loaded, expected)?;
    let selected = window.update(cx, |view, _, cx| {
        view.select_equalizer_preset_for_capture(SAVED, cx)
    })?;
    if !selected {
        return Err(io::Error::other("Сохранённый пресет не выбирается после перезапуска.").into());
    }
    draw(raw, scene, None, cx)?;
    let restored = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    require_preset(&restored, expected)?;
    if restored["selected"] != json!(SAVED) {
        return Err(io::Error::other("Выбранный после перезапуска пресет не отмечен.").into());
    }
    if restored["bands"] != expected["bands"]
        || restored["preamp_db"] != expected["preset"]["preamp_db"]
    {
        return Err(io::Error::other(format!(
            "Редактор после перезапуска не заполнился пресетом: {restored}"
        ))
        .into());
    }
    let directory = output;
    fs::create_dir_all(directory)?;
    draw(raw, scene, Some(&directory.join("eq-reopen.png")), cx)?;
    accessibility(raw, &directory.join("eq-reopen-a11y.json"), cx)?;
    fs::write(
        directory.join("eq-reopen.json"),
        serde_json::to_vec_pretty(&json!({
            "loaded": loaded,
            "restored": restored,
            "expected": expected,
        }))?,
    )?;
    println!("{}: {}", scene.name, directory.display());
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn require_preset(state: &Value, expected: &Value) -> gpui::Result<()> {
    let saved = &state["preset_profiles"][SAVED];
    if saved.is_null() {
        return Err(io::Error::other("Пресет не восстановлен из профиля.").into());
    }
    if saved != &expected["preset"] {
        return Err(io::Error::other(format!(
            "Пресет после перезапуска отличается: {saved} вместо {}.",
            expected["preset"]
        ))
        .into());
    }
    if state["outputs"][DEVICE_A.0] != json!(SAVED) {
        return Err(io::Error::other("Привязка пресета к устройству не восстановлена.").into());
    }
    Ok(())
}

fn restart_equalizer(profile: &Path, output: &Path) -> gpui::Result<()> {
    let directory = output.join("reopen");
    fs::create_dir_all(&directory)?;
    fs::copy(output.join("eq-save.json"), directory.join("eq-save.json"))?;
    let result = Command::new(env::current_exe()?)
        .arg("--eq-editor")
        .arg(&directory)
        .env(PROFILE_ENV, profile)
        .output()?;
    fs::write(directory.join("stdout.txt"), &result.stdout)?;
    fs::write(directory.join("stderr.txt"), &result.stderr)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Проверка эквалайзера после перезапуска завершилась с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr),
        ))
        .into());
    }
    Ok(())
}

async fn capture(scene: Scene, output: &Path, cx: &mut AsyncApp) -> gpui::Result<Option<Value>> {
    let directory = output.join(scene.name);
    fs::create_dir_all(&directory)?;
    let window = open_settings(scene, false, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, _, cx| view.load_sound_settings_for_capture(cx))?;
    wait_editor(window, raw, scene, cx, |state| {
        state["ready"] == json!(true)
    })
    .await?;
    super::open_section(raw, "settings-sound-shortcut", cx)?;
    settle_scroll(window, cx).await?;
    window.update(cx, |view, _, cx| {
        view.set_equalizer_output_for_capture(DEVICE_A.0, DEVICE_A.1, cx)
    })?;

    edit(window, false, cx)?;
    scroll_plot_into_view(window, raw, scene, -70., cx).await?;
    let editable = frame(window, raw, scene, &directory, "eq-editor", cx)?;
    check_nodes(&editable)?;
    if editable["clipping"].as_str().is_none() {
        return Err(io::Error::other(format!("Нет предупреждения о клиппинге: {editable}")).into());
    }
    let tree = read_tree(&directory.join("eq-editor.json"))?;
    if node(&tree, "eq-bypassed").is_some() || node(&tree, "eq-unsupported").is_some() {
        return Err(io::Error::other("Редактируемый эквалайзер помечен недоступным.").into());
    }
    for id in ["eq-preamp", "eq-1-hz", "eq-1-db", "eq-1-q"] {
        if node(&tree, id).is_none() {
            return Err(io::Error::other(format!("В редакторе нет поля {id}.")).into());
        }
    }
    if count_presets(&tree) != PRESETS.len() {
        return Err(io::Error::other(format!(
            "Ряд пресетов показал {} из {}.",
            count_presets(&tree),
            PRESETS.len()
        ))
        .into());
    }

    let drag = drag_plot(window, raw, scene, &directory, cx)?;
    let keyboard = keyboard_plot(window, raw, scene, &directory, cx)?;

    let first = scene.name == SCENES[0].name;
    let persistence = if first {
        Some(persist_and_bind(window, raw, scene, &directory, cx).await?)
    } else {
        None
    };
    let imported = if first {
        Some(import_profiles(window, raw, scene, &directory, cx)?)
    } else {
        None
    };
    edit(window, false, cx)?;

    let height = editable["state"]["plot"]["height"]
        .as_f64()
        .ok_or_else(|| io::Error::other("У плота нет высоты."))?;
    scroll_plot_into_view(window, raw, scene, height + 32., cx).await?;
    let controls = frame(window, raw, scene, &directory, "eq-controls", cx)?;
    if controls["presets"].as_u64().unwrap_or_default() as usize != PRESETS.len() {
        return Err(io::Error::other("Ряд пресетов пропал над полосами.").into());
    }
    let tree = read_tree(&directory.join("eq-controls.json"))?;
    for id in ["eq-preamp", "eq-1-hz", "eq-add-band", "eq-save-preset"] {
        if node(&tree, id).is_none() {
            return Err(io::Error::other(format!("В редакторе полос нет {id}.")).into());
        }
    }

    scroll_plot_into_view(window, raw, scene, height + 170., cx).await?;
    let bands = frame(window, raw, scene, &directory, "eq-bands", cx)?;
    let tree = read_tree(&directory.join("eq-bands.json"))?;
    for id in ["eq-add-band", "eq-import-file", "eq-save-preset"] {
        if node(&tree, id).is_none() {
            return Err(io::Error::other(format!("Полос нет {id}.")).into());
        }
    }
    let rows = tree["nodes"]
        .as_object()
        .map(|nodes| {
            nodes
                .values()
                .filter(|node| is_node(node, "eq-band"))
                .count()
        })
        .unwrap_or_default();
    if rows != BANDS.len() {
        return Err(io::Error::other(format!("Полос {rows} вместо {}.", BANDS.len())).into());
    }

    edit(window, true, cx)?;
    scroll_plot_into_view(window, raw, scene, 0., cx).await?;
    let bypassed = frame(window, raw, scene, &directory, "eq-bypassed", cx)?;
    check_nodes(&bypassed)?;
    let tree = read_tree(&directory.join("eq-bypassed.json"))?;
    let notice = node(&tree, "eq-bypassed")
        .and_then(|notice| notice["aria"]["label"].as_str())
        .filter(|notice| !notice.is_empty());
    if notice.is_none() || node(&tree, "eq-unsupported").is_some() {
        return Err(io::Error::other("Bit-perfect не показал обход DSP.").into());
    }
    if node(&tree, "eq-preamp").is_some() || node(&tree, "eq-1-hz").is_some() {
        return Err(io::Error::other("Обход DSP оставил редактируемые поля.").into());
    }
    let description = node(&tree, "eq-plot").and_then(|plot| plot["aria"]["description"].as_str());
    let adjustable = tree["nodes"].as_object().is_none_or(|nodes| {
        nodes
            .values()
            .filter(|node| is_node(node, "eq-node"))
            .any(|node| {
                node["aria"]["role"] != "Group"
                    || !node["aria"]["numeric_value"].is_null()
                    || !node["aria"]["on_action"].is_null()
            })
    });
    if description != notice
        || adjustable
        || bypassed["nodes"].as_array().map(Vec::len) != Some(BANDS.len())
    {
        return Err(io::Error::other(
            "График должен озвучивать обход DSP, а узлы оставаться доступными только для чтения.",
        )
        .into());
    }

    scroll_plot_into_view(window, raw, scene, height + 8., cx).await?;
    let readonly = frame(window, raw, scene, &directory, "eq-readonly", cx)?;
    let tree = read_tree(&directory.join("eq-readonly.json"))?;
    if node(&tree, "eq-bypassed").is_none() {
        return Err(io::Error::other("Обход DSP не показал пояснение.").into());
    }
    if node(&tree, "eq-1-hz").is_some() || node(&tree, "eq-add-band").is_some() {
        return Err(io::Error::other("Обход DSP оставил редактирование полос.").into());
    }
    if count_presets(&tree) != PRESETS.len() {
        return Err(io::Error::other("Обход DSP потерял ряд пресетов.").into());
    }
    require_read_only(&tree)?;

    if first {
        for bypassed in [true, false] {
            edit(window, bypassed, cx)?;
            window.update(cx, |view, _, cx| {
                view.clear_equalizer_output_for_capture(cx)
            })?;
            scroll_plot_into_view(window, raw, scene, height + 8., cx).await?;
            let name = if bypassed {
                "eq-unsupported-bit-perfect"
            } else {
                "eq-unsupported"
            };
            let unsupported = frame(window, raw, scene, &directory, name, cx)?;
            check_nodes(&unsupported)?;
            let tree = read_tree(&directory.join(format!("{name}.json")))?;
            if node(&tree, "eq-unsupported").is_none()
                || node(&tree, "eq-bypassed").is_some()
                || node(&tree, "eq-preamp").is_some()
                || node(&tree, "eq-1-hz").is_some()
                || node(&tree, "eq-add-band").is_some()
                || count_presets(&tree) != PRESETS.len()
                || unsupported["state"]["curve"] != readonly["state"]["curve"]
            {
                return Err(
                    io::Error::other(format!("Неверное состояние маршрута: {name}.")).into(),
                );
            }
            require_read_only(&tree)?;
        }
    }

    let evidence = json!({
        "scene": scene.name,
        "dpi": scene.dpi,
        "preamp_db": PREAMP_DB,
        "bands": BANDS,
        "presets": PRESETS,
        "editor": editable,
        "drag": drag,
        "keyboard": keyboard,
        "persistence": persistence,
        "imported": imported,
        "bypassed": bypassed,
        "readonly": readonly,
        "unsupported": first.then_some(["eq-unsupported-bit-perfect.json", "eq-unsupported.json"]),
        "bands_frame": bands,
        "controls": controls,
    });
    fs::write(
        directory.join("eq.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}: {}", scene.name, directory.display());
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(persistence.map(|persistence| {
        json!({
            "name": SAVED,
            "preset": persistence["profile"],
            "bands": persistence["bands"],
        })
    }))
}

fn drag_plot(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    let geometry = plot_geometry(&state)?;
    let node = band_node(&state, 2)?;
    let (start_x, start_y) = node_center(node);
    let target_x = start_x + geometry.axis_width * 0.1;
    let target_y = start_y + geometry.axis_height * 0.1;
    drag_pointer(
        raw,
        point(px(start_x as f32), px(start_y as f32)),
        point(px(target_x as f32), px(target_y as f32)),
        cx,
    )?;
    let dragged = frame(window, raw, scene, directory, "eq-drag", cx)?;
    check_nodes(&dragged)?;
    let bands = state_bands(&dragged["state"])?;
    let (frequency_hz, gain_db, _) = bands[2];
    let expected_frequency = 1_000.0 * 1_000f64.powf(0.1);
    let expected_gain = 3.0 - 0.1 * 24.0;
    if (frequency_hz - expected_frequency).abs() > 1.0 || (gain_db - expected_gain).abs() > 0.15 {
        return Err(io::Error::other(format!(
            "Перетаскивание дало {frequency_hz} Гц и {gain_db} дБ вместо {expected_frequency:.2} Гц и {expected_gain:.2} дБ."
        ))
        .into());
    }

    let node = band_node(&dragged["state"], 2)?;
    let (start_x, start_y) = node_center(node);
    let target_x = geometry.axis_left + geometry.axis_width + 5.;
    let target_y = geometry.axis_top - 5.;
    drag_pointer(
        raw,
        point(px(start_x as f32), px(start_y as f32)),
        point(px(target_x as f32), px(target_y as f32)),
        cx,
    )?;
    let limited = frame(window, raw, scene, directory, "eq-drag-limit", cx)?;
    check_nodes(&limited)?;
    let (limited_frequency, limited_gain, _) = state_bands(&limited["state"])?[2];
    if (limited_frequency - 20_000.0).abs() > 0.01 || (limited_gain - 12.0).abs() > 0.01 {
        return Err(io::Error::other(format!(
            "Перетаскивание за границу не ограничилось: {limited_frequency} Гц и {limited_gain} дБ."
        ))
        .into());
    }
    Ok(json!({
        "band": 2,
        "after_drag": [frequency_hz, gain_db],
        "expected_after_drag": [expected_frequency, expected_gain],
        "limited_to": [limited_frequency, limited_gain],
        "limits": {"frequency_hz": [20.0, 20_000.0], "gain_db": [-12.0, 12.0]},
    }))
}

fn keyboard_plot(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let focused = window.update(cx, |view, window, cx| {
        view.focus_equalizer_band_for_capture(3, window, cx)
    })?;
    if !focused {
        return Err(io::Error::other("Узел полосы не получил фокус.").into());
    }
    draw(raw, scene, None, cx)?;
    for key in ["right", "up", "shift-right", "shift-up"] {
        let keystroke = Keystroke::parse(key)?;
        raw.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke.clone(), cx);
        })?;
        draw(raw, scene, None, cx)?;
    }
    let state = frame(window, raw, scene, directory, "eq-keyboard", cx)?;
    check_nodes(&state)?;
    let (frequency_hz, gain_db, _) = state_bands(&state["state"])?[3];
    let expected_frequency = 6_000.0 * 1.1f64.powf(5.0);
    let expected_gain = 2.5;
    if (frequency_hz - expected_frequency).abs() > 1.5 || (gain_db - expected_gain).abs() > 0.01 {
        return Err(io::Error::other(format!(
            "Клавиатура дала {frequency_hz} Гц и {gain_db} дБ вместо {expected_frequency:.2} Гц и {expected_gain:.2} дБ."
        ))
        .into());
    }
    Ok(json!({
        "band": 3,
        "keys": ["right", "up", "shift-right", "shift-up"],
        "observed": [frequency_hz, gain_db],
        "expected": [expected_frequency, expected_gain],
    }))
}

async fn persist_and_bind(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    window.update(cx, |view, _, cx| {
        view.save_equalizer_preset_for_capture(SAVED, cx)
    })?;
    wait_saving(window, raw, scene, cx).await?;
    let saved = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    if saved["selected"] != json!(SAVED)
        || saved["presets"]
            .as_array()
            .is_none_or(|presets| !presets.iter().any(|preset| preset == SAVED))
    {
        return Err(io::Error::other(format!("Пресет не сохранился: {saved}")).into());
    }
    let expected = json!({
        "preamp_db": saved["preamp_db"],
        "bands": saved["bands"],
    });
    window.update(cx, |view, _, cx| {
        view.assign_equalizer_for_capture(DEVICE_A.0, Some(SAVED.to_owned()), cx)
    })?;
    wait_saving(window, raw, scene, cx).await?;
    let assigned = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    if assigned["outputs"][DEVICE_A.0] != json!(SAVED) || assigned["assigned"] != json!(SAVED) {
        return Err(
            io::Error::other(format!("Пресет не привязался к устройству: {assigned}")).into(),
        );
    }
    window.update(cx, |view, _, cx| {
        view.set_equalizer_output_for_capture(DEVICE_B.0, DEVICE_B.1, cx)
    })?;
    draw(raw, scene, None, cx)?;
    let switched = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    if switched["output"]["id"] != json!(DEVICE_B.0) || !switched["assigned"].is_null() {
        return Err(io::Error::other(format!(
            "Другое устройство унаследовало чужую привязку: {switched}"
        ))
        .into());
    }
    window.update(cx, |view, _, cx| {
        view.assign_equalizer_for_capture(DEVICE_B.0, Some(PRESETS[1].to_owned()), cx)
    })?;
    wait_saving(window, raw, scene, cx).await?;
    window.update(cx, |view, _, cx| {
        view.set_equalizer_output_for_capture(DEVICE_A.0, DEVICE_A.1, cx)
    })?;
    draw(raw, scene, None, cx)?;
    let returned = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    if returned["output"]["id"] != json!(DEVICE_A.0) || returned["assigned"] != json!(SAVED) {
        return Err(io::Error::other(format!(
            "Возврат на устройство потерял привязку: {returned}"
        ))
        .into());
    }
    let frame = frame(window, raw, scene, directory, "eq-device", cx)?;
    fs::write(
        directory.join("eq-save.json"),
        serde_json::to_vec_pretty(&json!({
            "preset": expected,
            "outputs": returned["outputs"],
            "saved": saved,
        }))?,
    )?;
    Ok(json!({
        "preset": SAVED,
        "preamp_db": expected["preamp_db"],
        "bands": expected["bands"],
        "profile": saved["preset_profiles"][SAVED],
        "outputs": returned["outputs"],
        "device_frame": frame["state"]["output"],
    }))
}

fn import_profiles(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    for (format, text, bands) in [("AutoEQ", AUTOEQ, 3), ("REW", REW, 2)] {
        let imported = window.update(cx, |view, _, cx| {
            view.import_equalizer_for_capture(text, cx)
        })?;
        if !imported {
            return Err(io::Error::other(format!("Импорт {format} отклонён.")).into());
        }
        let state = frame(
            window,
            raw,
            scene,
            directory,
            &format!("eq-import-{}", format.to_ascii_lowercase()),
            cx,
        )?;
        check_nodes(&state)?;
        let imported_bands = state_bands(&state["state"])?;
        if imported_bands.len() != bands {
            return Err(io::Error::other(format!(
                "Импорт {format} дал {} полос вместо {bands}.",
                imported_bands.len()
            ))
            .into());
        }
        match format {
            "AutoEQ" => {
                if (state["state"]["preamp_db"].as_f64().unwrap_or_default() + 6.2).abs() > 1e-9
                    || (imported_bands[0].0 - 105.0).abs() > 1e-9
                    || (imported_bands[0].1 - 5.8).abs() > 1e-9
                {
                    return Err(io::Error::other(format!(
                        "Импорт AutoEQ исказил профиль: {state}"
                    ))
                    .into());
                }
            }
            "REW"
                if (imported_bands[0].0 - 105.0).abs() > 1e-9
                    || (imported_bands[1].0 - 8_000.0).abs() > 1e-9 =>
            {
                return Err(io::Error::other(format!(
                    "Импорт REW исказил пиковые фильтры: {state}"
                ))
                .into());
            }
            _ => {}
        }
    }
    let imported = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    Ok(json!({
        "autoeq": {"bands": 3, "preamp_db": -6.2},
        "rew": {"bands": 2},
        "final": imported["bands"],
    }))
}

fn edit(window: WindowHandle<MainView>, bypassed: bool, cx: &mut AsyncApp) -> gpui::Result<()> {
    window.update(cx, |view, _, cx| {
        view.edit_equalizer_for_capture(BANDS.to_vec(), PREAMP_DB, &PRESETS, bypassed, cx)
    })?;
    Ok(())
}

fn frame(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    directory: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    draw(raw, scene, Some(&directory.join(format!("{name}.png"))), cx)?;
    let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    let tree = accessibility(raw, &directory.join(format!("{name}.json")), cx)?;
    let nodes = tree["nodes"]
        .as_object()
        .map(|nodes| {
            nodes
                .values()
                .filter(|node| is_node(node, "eq-node"))
                .map(|node| {
                    json!({
                        "label": node["aria"]["label"],
                        "numeric": node["aria"]["numeric_value"],
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(json!({
        "scene": scene.name,
        "frame": format!("{name}.png"),
        "state": state,
        "clipping": node(&tree, "eq-clipping").and_then(|node| node["aria"]["label"].as_str()),
        "bypassed_notice": node(&tree, "eq-bypassed").and_then(|node| node["aria"]["label"].as_str()),
        "presets": count_presets(&tree),
        "nodes": nodes,
    }))
}

fn is_node(node: &Value, id: &str) -> bool {
    node["element_id"].as_str().is_some_and(|element| {
        element == format!("Name({id:?})") || element.starts_with(&format!("NamedInteger({id:?}, "))
    })
}

fn count_presets(tree: &Value) -> usize {
    tree["nodes"]
        .as_object()
        .map(|nodes| {
            nodes
                .values()
                .filter(|node| preset_index(node).is_some())
                .count()
        })
        .unwrap_or_default()
}

fn preset_index(node: &Value) -> Option<usize> {
    node["element_id"]
        .as_str()?
        .strip_prefix("Name(\"eq-preset-")?
        .strip_suffix("\")")?
        .parse()
        .ok()
}

fn require_read_only(tree: &Value) -> gpui::Result<()> {
    for id in [
        "eq-new-preset",
        "eq-delete-preset",
        "eq-save-preset",
        "eq-import-file",
        "eq-import-autoeq",
    ] {
        if node(tree, id).is_none() {
            return Err(io::Error::other(format!("В дереве доступности нет {id}.")).into());
        }
    }
    let nodes = tree["nodes"]
        .as_object()
        .ok_or_else(|| io::Error::other("Нет дерева доступности эквалайзера."))?;
    for control in nodes.values().filter(|node| {
        node["element_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("Name(\"eq-") || id.starts_with("NamedInteger(\"eq-"))
    }) {
        if control["aria"]["on_action"]
            .as_array()
            .is_some_and(|actions| {
                actions.iter().any(|action| {
                    matches!(
                        action.as_str(),
                        Some("Click" | "Increment" | "Decrement" | "SetValue")
                    )
                })
            })
        {
            return Err(io::Error::other(format!(
                "EQ оставил действие в режиме чтения: {control}"
            ))
            .into());
        }
    }
    Ok(())
}

struct PlotGeometry {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    axis_left: f64,
    axis_top: f64,
    axis_width: f64,
    axis_height: f64,
}

fn plot_geometry(state: &Value) -> gpui::Result<PlotGeometry> {
    let plot = &state["plot"];
    let axis = &plot["axis"];
    let value = |value: &Value, key: &str| {
        value[key]
            .as_f64()
            .ok_or_else(|| io::Error::other(format!("У плота нет {key}: {plot}")))
    };
    Ok(PlotGeometry {
        left: value(plot, "left")?,
        top: value(plot, "top")?,
        width: value(plot, "width")?,
        height: value(plot, "height")?,
        axis_left: value(axis, "left")?,
        axis_top: value(axis, "top")?,
        axis_width: value(axis, "width")?,
        axis_height: value(axis, "height")?,
    })
}

fn state_bands(state: &Value) -> gpui::Result<Vec<(f64, f64, f64)>> {
    let bands = state["bands"]
        .as_array()
        .ok_or_else(|| io::Error::other(format!("Нет полос в состоянии: {state}")))?;
    bands
        .iter()
        .map(|band| -> gpui::Result<(f64, f64, f64)> {
            let values = band
                .as_array()
                .filter(|values| values.len() == 3)
                .ok_or_else(|| io::Error::other(format!("Полоса без трёх значений: {band}")))?;
            Ok((
                values[0].as_f64().unwrap_or_default(),
                values[1].as_f64().unwrap_or_default(),
                values[2].as_f64().unwrap_or_default(),
            ))
        })
        .collect()
}

fn band_node(state: &Value, band: usize) -> gpui::Result<&Value> {
    state["plot"]["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["band"] == json!(band)))
        .ok_or_else(|| io::Error::other(format!("Нет узла полосы {band}: {state}")).into())
}

fn node_center(node: &Value) -> (f64, f64) {
    (
        node["left"].as_f64().unwrap_or_default() + node["width"].as_f64().unwrap_or_default() / 2.,
        node["top"].as_f64().unwrap_or_default() + node["height"].as_f64().unwrap_or_default() / 2.,
    )
}

fn frequency_fraction(frequency_hz: f64) -> f64 {
    let min = 20f64;
    let max = 20_000f64;
    ((frequency_hz.clamp(min, max).ln() - min.ln()) / (max / min).ln()).clamp(0., 1.)
}

fn check_nodes(frame: &Value) -> gpui::Result<()> {
    let state = &frame["state"];
    let geometry = plot_geometry(state)?;
    if geometry.width < 200. || geometry.height < 100. {
        return Err(io::Error::other(format!(
            "Плот сжат до {}×{}.",
            geometry.width, geometry.height
        ))
        .into());
    }
    if (geometry.axis_left - geometry.left - EQ_PLOT_INSET as f64).abs() > 0.5
        || (geometry.axis_top - geometry.top - EQ_PLOT_INSET as f64).abs() > 0.5
        || (geometry.left + geometry.width
            - geometry.axis_left
            - geometry.axis_width
            - EQ_PLOT_INSET as f64)
            .abs()
            > 0.5
        || (geometry.top + geometry.height
            - geometry.axis_top
            - geometry.axis_height
            - EQ_PLOT_INSET as f64)
            .abs()
            > 0.5
    {
        return Err(io::Error::other(format!(
            "Ось не имеет внутреннего отступа {EQ_PLOT_INSET} DIP: {:?}",
            state["plot"]
        ))
        .into());
    }
    let bands = state_bands(state)?;
    let nodes = frame["state"]["plot"]["nodes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if nodes.len() != bands.len() {
        return Err(io::Error::other(format!(
            "Узлов {} вместо {}: {nodes:?}",
            nodes.len(),
            bands.len()
        ))
        .into());
    }
    for node in &nodes {
        let band = node["band"].as_u64().unwrap_or_default() as usize;
        let (frequency_hz, gain_db, _) = *bands
            .get(band)
            .ok_or_else(|| io::Error::other(format!("Узел ссылается на полосу {band}.")))?;
        let (node_left, node_top) = (
            node["left"].as_f64().unwrap_or_default(),
            node["top"].as_f64().unwrap_or_default(),
        );
        let (node_width, node_height) = (
            node["width"].as_f64().unwrap_or_default(),
            node["height"].as_f64().unwrap_or_default(),
        );
        if (node_width - EQ_NODE).abs() > 0.75 || (node_height - EQ_NODE).abs() > 0.75 {
            return Err(io::Error::other(format!(
                "Узел {band} не 24×24: {node_width}×{node_height}."
            ))
            .into());
        }
        let inset = 0.5;
        if node_left < geometry.left + inset
            || node_top < geometry.top + inset
            || node_left + node_width > geometry.left + geometry.width - inset
            || node_top + node_height > geometry.top + geometry.height - inset
        {
            return Err(io::Error::other(format!(
                "Узел {band} выходит за плот или не имеет запаса 0,5 DIP: {node} при {:?}",
                state["plot"]
            ))
            .into());
        }
        let center = (node_left + node_width / 2., node_top + node_height / 2.);
        let expected_x =
            geometry.axis_left + geometry.axis_width * frequency_fraction(frequency_hz);
        let expected_y = geometry.axis_top + geometry.axis_height * (12. - gain_db) / 24.;
        if (center.0 - expected_x).abs() > 1.0 || (center.1 - expected_y).abs() > 1.0 {
            return Err(io::Error::other(format!(
                "Узел {band} стоит на {center:?} вместо ({expected_x}, {expected_y}) для {frequency_hz} Гц и {gain_db} дБ."
            ))
            .into());
        }
        let min_margin = 0.5;
        let max_margin = EQ_MARGIN + 1.0;
        let edge_margin = |margin: f64| (min_margin..=max_margin).contains(&margin);
        if frequency_hz <= 20.000_001 {
            let margin = node_left - geometry.left;
            if !edge_margin(margin) {
                return Err(io::Error::other(format!(
                    "Узел {band} на 20 Гц имеет запас слева {margin} DIP вместо {min_margin}–{max_margin} DIP."
                ))
                .into());
            }
        }
        if frequency_hz >= 19_999.999 {
            let margin = geometry.left + geometry.width - node_left - node_width;
            if !edge_margin(margin) {
                return Err(io::Error::other(format!(
                    "Узел {band} на 20 кГц имеет запас справа {margin} DIP вместо {min_margin}–{max_margin} DIP."
                ))
                .into());
            }
        }
        if gain_db >= 11.999 {
            let margin = node_top - geometry.top;
            if !edge_margin(margin) {
                return Err(io::Error::other(format!(
                    "Узел {band} на +12 дБ имеет запас сверху {margin} DIP вместо {min_margin}–{max_margin} DIP."
                ))
                .into());
            }
        }
        if gain_db <= -11.999 {
            let margin = geometry.top + geometry.height - node_top - node_height;
            if !edge_margin(margin) {
                return Err(io::Error::other(format!(
                    "Узел {band} на −12 дБ имеет запас снизу {margin} DIP вместо {min_margin}–{max_margin} DIP."
                ))
                .into());
            }
        }
    }
    Ok(())
}

fn read_tree(path: &Path) -> gpui::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

async fn wait_editor(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    cx: &mut AsyncApp,
    ready: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
        if ready(&state) {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Настройки звука не загрузились: {state}")).into(),
            );
        }
        render_image(raw, scene, cx)?;
        cx.background_executor().timer(POLL).await;
    }
}

async fn wait_saving(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        draw(raw, scene, None, cx)?;
        let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
        if state["saving"] == json!(false) && state["pending"] == json!(false) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Настройки эквалайзера не записались: {state}")).into(),
            );
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn scroll_plot_into_view(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    above: f64,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        render_image(raw, scene, cx)?;
        let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
        let plot = &state["plot"];
        let (Some(top), Some(height)) = (plot["top"].as_f64(), plot["height"].as_f64()) else {
            return Err(io::Error::other(format!("Плот не отрисован: {plot}")).into());
        };
        let viewport = window.update(cx, |view, _, _| view.home_scroll_bounds_for_capture())?;
        let view_top = f64::from(f32::from(viewport.origin.y)) + 8.;
        let view_bottom = f64::from(f32::from(viewport.bottom())) - 8.;
        let target = view_top - above;
        if height > view_bottom - view_top {
            return Err(io::Error::other(format!(
                "Плот высотой {height} не помещается в {view_top}–{view_bottom}."
            ))
            .into());
        }
        if (top - target).abs() <= 8. {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Плот {top} не встал на {target} в {view_top}–{view_bottom}."
            ))
            .into());
        }
        let offset = window.update(cx, |view, _, _| view.home_scroll_offset_for_capture())?;
        let extent = window.update(cx, |view, _, _| view.home_scroll_extent_for_capture())?;
        if -offset >= extent - 1. {
            return Ok(());
        }
        wheel(raw, viewport.center(), (target - top) as f32, cx)?;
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

fn drag_pointer(
    raw: AnyWindowHandle,
    from: Point<gpui::Pixels>,
    to: Point<gpui::Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    pointer(
        raw,
        [
            MouseMoveEvent {
                position: from,
                ..Default::default()
            }
            .to_platform_input(),
            MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }
            .to_platform_input(),
            MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
        ],
        cx,
    )
}

fn pointer(
    raw: AnyWindowHandle,
    inputs: impl IntoIterator<Item = PlatformInput>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for input in inputs {
            window.dispatch_event(input, cx);
        }
    })
}

fn wheel(
    raw: AnyWindowHandle,
    position: gpui::Point<gpui::Pixels>,
    delta: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        window.dispatch_event(
            ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })
}
