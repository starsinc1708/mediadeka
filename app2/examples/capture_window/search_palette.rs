use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, Keystroke, WindowHandle};
use mediadeka::{CaptureLayout, MainView};
use serde_json::{Value, json};

use super::{Scene, fail, native_dpi_change, pixels, render_image};

const QUERY: &str = "зим";
const ROWS: usize = 3;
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

pub(super) fn run(arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let arguments = arguments.collect::<Vec<_>>();
    let [output] = arguments.as_slice() else {
        return Err(io::Error::other("--search-palette <каталог кадров>").into());
    };
    let output = PathBuf::from(output);
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    mediadeka::seed_local_search_capture(
        profile.path(),
        "Зимний сборник",
        &[
            ("Огни", "Фонари", "Зима"),
            ("Первый снег", "Фонари", "Зима"),
            ("Северный ветер", "Зимний свет", "Горизонт"),
            ("Тихий вечер", "Зимний свет", "Горизонт"),
        ],
    )?;
    unsafe { std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(cx, layout(SCENES[0]))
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

fn layout(scene: Scene) -> CaptureLayout {
    CaptureLayout {
        width: scene.width,
        height: scene.height,
        reduced_motion: scene.reduced,
    }
}

async fn capture(scene: Scene, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let directory = output.join(scene.name);
    fs::create_dir_all(&directory)?;
    let window = cx.update(|cx| mediadeka::open_capture_window(cx, layout(scene)))?;
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    super::sound::activate_accessibility(raw, cx)?;
    window.update(cx, |view, window, cx| {
        view.start_home_for_capture(false, window, cx)
    })?;
    let deadline = Instant::now() + Duration::from_secs(45);
    while window
        .update(cx, |view, _, _| view.home_status_for_capture())?
        .is_none()
    {
        if Instant::now() >= deadline {
            return Err(io::Error::other("Главная не открылась до палитры Ctrl+K.").into());
        }
        render_image(raw, scene, cx)?;
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
    }

    let focused = |window: WindowHandle<MainView>, cx: &mut AsyncApp| {
        window.update(cx, |view, window, cx| {
            view.home_search_focused_for_capture(window, cx)
        })
    };
    if focused(window, cx)? {
        return Err(io::Error::other("Поле поиска уже было в фокусе до Ctrl+K.").into());
    }
    press(raw, "ctrl-k", cx)?;
    let opened = render_image(raw, scene, cx)?;
    opened.save(directory.join("palette-open.png"))?;
    if !focused(window, cx)? {
        return Err(io::Error::other("Ctrl+K не переместил фокус в поле поиска.").into());
    }
    let before = window.update(cx, |view, _, cx| view.search_palette_for_capture(cx))?;
    if before["rows"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
    {
        return Err(io::Error::other(format!("Пустое поле показало палитру: {before}")).into());
    }

    window.update(cx, |view, window, cx| {
        view.type_search_query_for_capture(QUERY, window, cx)
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let results = loop {
        let state = window.update(cx, |view, _, cx| view.search_palette_for_capture(cx))?;
        let rows = state["rows"].as_array().map_or(0, Vec::len);
        if state["pending"] == json!(false) && rows >= ROWS {
            break state;
        }
        if state["pending"] == json!(false) && state["error"].is_string() {
            return Err(io::Error::other(format!("Палитра вернула ошибку: {state}")).into());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("Палитра не наполнилась: {state}")).into());
        }
        render_image(raw, scene, cx)?;
        cx.background_executor()
            .timer(Duration::from_millis(70))
            .await;
    };
    let groups = results["groups"].as_array().cloned().unwrap_or_default();
    if groups.len() < 2 {
        return Err(
            io::Error::other(format!("Палитра не сгруппировала результаты: {results}")).into(),
        );
    }
    let empty = render_image(raw, scene, cx)?;
    empty.save(directory.join("palette-results.png"))?;

    let mut moves = Vec::new();
    for index in 0..ROWS {
        press(raw, "down", cx)?;
        let frame = render_image(raw, scene, cx)?;
        frame.save(directory.join(format!("palette-row-{index}.png")))?;
        let state = window.update(cx, |view, _, cx| view.search_palette_for_capture(cx))?;
        if state["highlighted"] != json!(index) {
            return Err(io::Error::other(format!(
                "Стрелка вниз не выбрала строку {index}: {state}"
            ))
            .into());
        }
        let region = selected_row_region(&empty, &frame).ok_or_else(|| {
            io::Error::other(format!("Строка {index} палитры не изменилась на экране"))
        })?;
        moves.push(json!({
            "row": index,
            "left": region.left,
            "top": region.top,
            "width": region.width(),
            "height": region.height(),
            "ink": pixels::ink_count(&empty, region, 120),
        }));
        if !(18..=52).contains(&region.height()) {
            return Err(io::Error::other(format!(
                "Строка {index} палитры имеет высоту {} пикселей",
                region.height()
            ))
            .into());
        }
    }
    let tree = super::sound::accessibility(raw, &directory.join("palette-a11y.json"), cx)?;
    let options = option_nodes(&tree);
    let expected_options = groups.iter().map(group_rows).sum::<usize>() + 1;
    let full_search = format!("Искать «{QUERY}» · Ctrl+Enter");
    if options.len() != expected_options
        || !options
            .iter()
            .any(|option| option["aria"]["label"] == full_search)
    {
        return Err(io::Error::other(format!(
            "Палитра показала {} пунктов вместо {expected_options} или пропустила полный поиск",
            options.len(),
        ))
        .into());
    }
    let selected = options
        .iter()
        .filter(|node| node["aria"]["selected"] == json!(true))
        .count();
    if selected != 1 {
        return Err(
            io::Error::other(format!("Выбрана {selected} строка палитры вместо одной")).into(),
        );
    }
    let status = status_node(&tree)
        .ok_or_else(|| io::Error::other("Палитра не объявила live-статус выбранной строки"))?;
    let selected_title = results["rows"]
        .as_array()
        .and_then(|rows| rows.get(2))
        .and_then(|row| row["title"].as_str())
        .unwrap_or_default()
        .to_owned();
    let status_label = status["aria"]["label"].as_str().unwrap_or_default();
    if selected_title.is_empty()
        || !status_label.contains(&selected_title)
        || !status_label.ends_with(&format!(" · {ROWS} из {expected_options}"))
    {
        return Err(io::Error::other(format!(
            "Live-статус палитры не совпал с выбранной строкой: {status}"
        ))
        .into());
    }
    for pair in moves.windows(2) {
        let step = pair[1]["top"].as_u64().unwrap_or(0) as i64
            - pair[0]["top"].as_u64().unwrap_or(0) as i64;
        let height = pair[0]["height"].as_u64().unwrap_or(0) as i64;
        if !(18..=46).contains(&step) || (step - height).abs() > 6 {
            return Err(io::Error::other(format!(
                "Строки палитры нарисованы с шагом {step} при высоте {height}: {moves:?}"
            ))
            .into());
        }
    }

    press(raw, "up", cx)?;
    let moved_back = window.update(cx, |view, _, cx| view.search_palette_for_capture(cx))?;
    if moved_back["highlighted"] != json!(1) {
        return Err(io::Error::other(format!(
            "Стрелка вверх не вернула выбор на строку 1: {moved_back}"
        ))
        .into());
    }
    press(raw, "escape", cx)?;
    let dismissed = render_image(raw, scene, cx)?;
    dismissed.save(directory.join("palette-dismissed.png"))?;
    let after = window.update(cx, |view, _, cx| view.search_palette_for_capture(cx))?;
    if focused(window, cx)?
        || after["rows"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    {
        return Err(
            io::Error::other(format!("Esc не закрыл палитру и не вернул фокус: {after}")).into(),
        );
    }
    let evidence = json!({
        "scene": scene.name,
        "query": QUERY,
        "groups": groups,
        "rows": results["rows"],
        "a11y_rows": options.len(),
        "a11y_status": status,
        "selection": moves,
        "escape": { "focused": focused(window, cx)?, "state": after },
    });
    fs::write(
        directory.join("palette.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}: {evidence}", scene.name);
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn press(raw: AnyWindowHandle, key: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let keystroke = Keystroke::parse(key)?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx);
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

fn selected_row_region(
    rest: &image::RgbaImage,
    active: &image::RgbaImage,
) -> Option<pixels::Region> {
    let threshold = 8;
    let row_changed = |y| {
        (0..rest.width())
            .filter(|&x| {
                let before = rest.get_pixel(x, y).0;
                let after = active.get_pixel(x, y).0;
                (0..3).any(|channel| before[channel].abs_diff(after[channel]) > threshold)
            })
            .nth(199)
            .is_some()
    };
    let mut rows = (60..rest.height()).skip_while(|&y| !row_changed(y));
    let top = rows.next()?;
    let height = rows.find(|&y| !row_changed(y)).unwrap_or(rest.height()) - top;
    let before = image::imageops::crop_imm(rest, 0, top, rest.width(), height).to_image();
    let after = image::imageops::crop_imm(active, 0, top, active.width(), height).to_image();
    let mut region = pixels::changed_region(&before, &after, 0, threshold)?;
    region.top += top;
    region.bottom += top;
    Some(region)
}

fn status_node(tree: &Value) -> Option<Value> {
    tree["nodes"]
        .as_object()?
        .values()
        .find(|node| {
            node["element_id"]
                .as_str()
                .is_some_and(|id| id.contains("workspace-search-palette-status"))
        })
        .cloned()
}

fn option_nodes(tree: &Value) -> Vec<Value> {
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| {
            node["element_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("NamedInteger(\"workspace-search-palette-row\""))
        })
        .cloned()
        .collect()
}

fn group_rows(group: &Value) -> usize {
    group["rows"].as_array().map_or(0, Vec::len)
}
