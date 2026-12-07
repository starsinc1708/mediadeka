use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, ScrollDelta, ScrollWheelEvent, WindowHandle, point,
    px,
};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{POLL, Scene, accessibility, activate_control, draw, fail, node, open_settings};
use crate::render_image;

const TIMEOUT: Duration = Duration::from_secs(30);
const PREAMP_DB: f64 = 0.;
const BANDS: [(f64, f64, f64); 3] = [(120., 6., 1.), (1_000., 3., 1.2), (6_000., 0., 1.)];
const PRESETS: [&str; 2] = ["Тёплый", "Студия"];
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
        return Err(io::Error::other("--eq-editor <каталог кадров>").into());
    };
    let output = PathBuf::from(output);
    fs::create_dir_all(&output)?;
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
    window.update(cx, |view, _, cx| view.load_sound_settings_for_capture(cx))?;
    wait_editor(window, raw, scene, cx, |state| {
        state["ready"] == json!(true)
    })
    .await?;
    activate_control(raw, "settings-sound-shortcut", cx)?;
    settle_scroll(window, cx).await?;

    edit(window, false, cx)?;
    scroll_plot_into_view(window, raw, scene, -70., cx).await?;
    let editable = frame(window, raw, scene, &directory, "eq-editor", cx)?;
    check_nodes(&editable)?;
    if editable["clipping"].as_str().is_none() {
        return Err(io::Error::other(format!("Нет предупреждения о клиппинге: {editable}")).into());
    }
    let tree = read_tree(&directory.join("eq-editor.json"))?;
    if node(&tree, "eq-bypassed").is_some() {
        return Err(io::Error::other("Обход DSP показан у редактируемого эквалайзера.").into());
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
    if node(&tree, "eq-bypassed").is_none() {
        return Err(io::Error::other("Bit-perfect не показал обход DSP.").into());
    }
    if node(&tree, "eq-preamp").is_some() || node(&tree, "eq-1-hz").is_some() {
        return Err(io::Error::other("Обход DSP оставил редактируемые поля.").into());
    }
    if bypassed["nodes"].as_array().is_none_or(|nodes| {
        nodes
            .iter()
            .any(|node| node["description"].as_str().is_none_or(str::is_empty))
    }) {
        return Err(io::Error::other("Узлы обхода DSP не объявили описание.").into());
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

    let evidence = json!({
        "scene": scene.name,
        "preamp_db": PREAMP_DB,
        "bands": BANDS,
        "presets": PRESETS,
        "editor": editable,
        "bypassed": bypassed,
        "readonly": readonly,
        "bands_frame": bands,
    });
    fs::write(
        directory.join("eq.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}: {}", scene.name, directory.display());
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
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
    let state = window.update(cx, |view, _, cx| view.equalizer_state_for_capture(cx))?;
    draw(raw, scene, Some(&directory.join(format!("{name}.png"))), cx)?;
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
                        "description": node["aria"]["description"],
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

fn check_nodes(frame: &Value) -> gpui::Result<()> {
    let plot = &frame["state"]["plot"];
    let (Some(left), Some(top), Some(width), Some(height)) = (
        plot["left"].as_f64(),
        plot["top"].as_f64(),
        plot["width"].as_f64(),
        plot["height"].as_f64(),
    ) else {
        return Err(io::Error::other(format!("Плот не отрисован: {plot}")).into());
    };
    if width < 200. || height < 100. {
        return Err(io::Error::other(format!("Плот сжат до {width}×{height}.")).into());
    }
    let nodes = plot["nodes"].as_array().cloned().unwrap_or_default();
    if nodes.len() != BANDS.len() {
        return Err(io::Error::other(format!(
            "Узлов {} вместо {}: {nodes:?}",
            nodes.len(),
            BANDS.len()
        ))
        .into());
    }
    for node in &nodes {
        let band = node["band"].as_u64().unwrap_or_default() as usize;
        let (node_left, node_top) = (
            node["left"].as_f64().unwrap_or_default(),
            node["top"].as_f64().unwrap_or_default(),
        );
        let center = (node_left + 12., node_top + 12.);
        if !(left..=left + width).contains(&center.0) || !(top..=top + height).contains(&center.1) {
            return Err(io::Error::other(format!("Узел {band} вне плота: {node}")).into());
        }
        let expected = top + height * (12. - BANDS[band].1) / 24.;
        if (center.1 - expected).abs() > 1. {
            return Err(io::Error::other(format!(
                "Узел {band} стоит на {} вместо {expected}.",
                center.1
            ))
            .into());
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
