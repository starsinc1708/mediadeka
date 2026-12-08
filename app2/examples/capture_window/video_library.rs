use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::{CaptureLayout, MainView, video::VideoSection};
use serde_json::{Value, json};

use super::{Scene, fail, native_dpi_change, pixels, render_image};

const POSTER_RATIO: f32 = 2. / 3.;
const SCENES: [Scene; 4] = [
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
        name: "1920x1080",
        width: 1920.,
        height: 1080.,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Empty,
    Seeded,
}

pub(super) fn run(arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let arguments = arguments.collect::<Vec<_>>();
    let [output, mode] = arguments.as_slice() else {
        return Err(usage().into());
    };
    let output = PathBuf::from(output);
    let mode = match mode.to_str() {
        Some("empty") => Mode::Empty,
        Some("seeded") => Mode::Seeded,
        _ => return Err(usage().into()),
    };
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let media = tempfile::tempdir()?;
    if mode == Mode::Seeded {
        let folder = media.path().join("Видео");
        write_fixtures(&folder)?;
        mediadeka::seed_video_folder_capture(profile.path(), &folder)?;
    }
    unsafe { std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(cx, layout(SCENES[0]))
            .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            let _media = media;
            for scene in SCENES {
                if let Err(error) = capture(scene, mode, &output, cx).await {
                    fail(error);
                }
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

fn usage() -> io::Error {
    io::Error::other("--video-library <каталог кадров> [empty|seeded]")
}

fn layout(scene: Scene) -> CaptureLayout {
    CaptureLayout {
        width: scene.width,
        height: scene.height,
        reduced_motion: scene.reduced,
    }
}

fn write_fixtures(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join("Дорога домой 2019.mkv"), b"fixture")?;
    fs::write(
        folder.join("Северный ветер S01E01 Первый снег.mkv"),
        b"fixture",
    )?;
    image::RgbaImage::from_pixel(2, 3, image::Rgba([40, 220, 40, 255]))
        .save(folder.join("poster.png"))
        .map_err(|error| io::Error::other(error.to_string()))
}

async fn capture(scene: Scene, mode: Mode, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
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
            return Err(io::Error::other("Главная не открылась до раздела «Видео».").into());
        }
        shot(raw, scene, None, cx)?;
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
    }
    shot(raw, scene, None, cx)?;
    super::home::activate_control(raw, "app-section-video", cx)?;

    let scale = scene.dpi as f32 / 96.;
    let rail = window
        .update(cx, |view, window, _| {
            view.workspace_layout_for_capture(window)
        })?
        .0;
    let mut evidence = json!({ "scene": scene.name, "mode": mode_name(mode) });
    match mode {
        Mode::Empty => {
            let state = wait_library(
                window,
                raw,
                scene,
                "пустой раздел «Видео»",
                |state| state["loading"] == json!(false) && state["section"] == json!("overview"),
                cx,
            )
            .await?;
            let empty = render_image(raw, scene, cx)?;
            empty.save(directory.join("video-empty.png"))?;
            let viewport = library_viewport(window, scale, cx)?;
            let ink = pixels::ink_count(&empty, viewport, 140);
            if ink < 200 {
                return Err(io::Error::other(format!(
                    "Пустое состояние «Видео» не нарисовало текст: {ink} пикселей в {viewport:?}"
                ))
                .into());
            }
            let tree =
                super::sound::accessibility(raw, &directory.join("video-empty-a11y.json"), cx)?;
            if !card_nodes(&tree).is_empty()
                || !state["error"].is_null()
                || state["title_open"] != json!(false)
                || state["movies"] != json!([])
                || state["series"] != json!([])
                || state["folders"] != json!([])
                || state["continue"] != json!(0)
                || state["history"] != json!(0)
            {
                return Err(io::Error::other(format!(
                    "Пустая медиатека показала карточки или неверное состояние: {state}"
                ))
                .into());
            }
            evidence["empty_ink"] = json!(ink);
            evidence["state"] = state;
        }
        Mode::Seeded => {
            let overview = wait_library(
                window,
                raw,
                scene,
                "сетку модулей",
                |state| {
                    state["loading"] == json!(false)
                        && state["movies"]
                            .as_array()
                            .is_some_and(|rows| rows.len() == 1)
                        && state["series"]
                            .as_array()
                            .is_some_and(|rows| rows.len() == 1)
                },
                cx,
            )
            .await?;
            evidence["overview"] = overview.clone();
            evidence["posters"] = json!([]);
            wait_poster_visible(raw, scene, cx).await?;
            let frame = render_image(raw, scene, cx)?;
            let viewport = library_viewport(window, scale, cx)?;
            drop(frame);

            let mut posters = Vec::new();
            for (name, offset) in [
                ("video-overview.png", 0.),
                ("video-overview-scrolled.png", 240.),
            ] {
                window.update(cx, |view, _, cx| {
                    view.scroll_video_library_for_capture(offset, cx)
                })?;
                let frame = render_image(raw, scene, cx)?;
                frame.save(directory.join(name))?;
                println!("{}: {}", scene.name, directory.join(name).display());
                posters.extend(measure_posters(
                    &frame,
                    viewport,
                    rail * scale,
                    name,
                    scene.width <= 800.,
                    scale,
                )?);
            }
            posters.sort_by_key(|poster| poster["top"].as_u64().unwrap_or(0));
            posters.dedup_by_key(|poster| poster["top"].as_u64().unwrap_or(0));
            let full = posters
                .iter()
                .filter(|poster| poster["full"] == json!(true))
                .count();
            if posters.is_empty() || (scene.width > 800. && posters.len() < 2) {
                return Err(io::Error::other(format!(
                    "Сетка показала {} карточек: {posters:?}",
                    posters.len()
                ))
                .into());
            }
            if scene.width > 800. && full < 1 {
                return Err(io::Error::other(format!(
                    "Сетка не показала ни одного постера 2:3 целиком: {posters:?}"
                ))
                .into());
            }
            if scene.width <= 800. && full < 1 {
                return Err(io::Error::other(format!(
                    "Компактная сетка обрезала единственную доступную карточку: {posters:?}"
                ))
                .into());
            }
            let tree =
                super::sound::accessibility(raw, &directory.join("video-overview-a11y.json"), cx)?;
            let cards = card_nodes(&tree);
            if cards.len() != 2 || cards.iter().any(|label| label.is_empty()) {
                return Err(io::Error::other(format!(
                    "Сетка не объявила две карточки с подписями: {cards:?}"
                ))
                .into());
            }
            evidence["cards"] = json!(cards);
            evidence["posters"] = json!(posters);

            window.update(cx, |view, _, cx| {
                view.select_video_section_for_capture(VideoSection::Movies, cx)
            })?;
            wait_library(
                window,
                raw,
                scene,
                "вкладку «Фильмы»",
                |state| state["loading"] == json!(false) && state["section"] == json!("movies"),
                cx,
            )
            .await?;
            shot(raw, scene, Some(&directory.join("video-movies.png")), cx)?;

            window.update(cx, |view, _, cx| {
                view.select_video_section_for_capture(VideoSection::Folders, cx)
            })?;
            let folders = wait_library(
                window,
                raw,
                scene,
                "вкладку «Папки»",
                |state| {
                    state["loading"] == json!(false)
                        && state["section"] == json!("folders")
                        && state["folders"]
                            .as_array()
                            .is_some_and(|rows| rows.len() == 1)
                },
                cx,
            )
            .await?;
            shot(raw, scene, Some(&directory.join("video-folders.png")), cx)?;
            evidence["folders"] = folders["folders"].clone();

            window.update(cx, |view, _, cx| {
                view.select_video_section_for_capture(VideoSection::History, cx)
            })?;
            let history = wait_library(
                window,
                raw,
                scene,
                "вкладку «История»",
                |state| {
                    state["loading"] == json!(false)
                        && state["section"] == json!("history")
                        && state["history"] == json!(0)
                },
                cx,
            )
            .await?;
            shot(raw, scene, Some(&directory.join("video-history.png")), cx)?;
            evidence["history"] = history["history"].clone();

            window.update(cx, |view, _, cx| {
                view.select_video_section_for_capture(VideoSection::Movies, cx)
            })?;
            wait_library(
                window,
                raw,
                scene,
                "вкладку «Фильмы»",
                |state| state["loading"] == json!(false) && state["section"] == json!("movies"),
                cx,
            )
            .await?;
            if !window.update(cx, |view, _, cx| {
                view.open_video_title_for_capture("Дорога домой", cx)
            })? {
                return Err(io::Error::other("В сетке нет фильма «Дорога домой».").into());
            }
            let movie = wait_library(
                window,
                raw,
                scene,
                "страницу фильма",
                |state| state["loading"] == json!(false) && state["detail"].is_object(),
                cx,
            )
            .await?;
            shot(raw, scene, Some(&directory.join("video-movie.png")), cx)?;
            let movie_rows = play_rows(super::sound::accessibility(
                raw,
                &directory.join("video-movie-a11y.json"),
                cx,
            )?);
            evidence["movie"] = json!({ "detail": movie["detail"], "rows": movie_rows });

            window.update(cx, |view, _, cx| {
                view.select_video_section_for_capture(VideoSection::Series, cx)
            })?;
            wait_library(
                window,
                raw,
                scene,
                "вкладку «Сериалы»",
                |state| {
                    state["loading"] == json!(false)
                        && state["section"] == json!("series")
                        && state["title_open"] == json!(false)
                },
                cx,
            )
            .await?;
            if !window.update(cx, |view, _, cx| {
                view.open_video_title_for_capture("Северный ветер", cx)
            })? {
                return Err(io::Error::other("В сетке нет сериала «Северный ветер».").into());
            }
            let series = wait_library(
                window,
                raw,
                scene,
                "страницу сериала",
                |state| state["loading"] == json!(false) && state["detail"].is_object(),
                cx,
            )
            .await?;
            shot(raw, scene, Some(&directory.join("video-series.png")), cx)?;
            let series_rows = play_rows(super::sound::accessibility(
                raw,
                &directory.join("video-series-a11y.json"),
                cx,
            )?);
            let seasons = series["detail"]["seasons"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if seasons.len() != 1
                || seasons[0]["episodes"]
                    .as_array()
                    .is_none_or(|rows| rows.len() != 1)
                || series_rows.len() != 1
            {
                return Err(io::Error::other(format!(
                    "Экран сериала не показал сезон и эпизод: {series}"
                ))
                .into());
            }
            evidence["series"] = json!({ "detail": series["detail"], "rows": series_rows });
            if movie_rows.len() != 1 || movie_rows[0].1 != "Дорога домой 2019.mkv" {
                return Err(io::Error::other(format!(
                    "Экран фильма не показал имя файла: {movie_rows:?}"
                ))
                .into());
            }
        }
    }
    let before = window.update(cx, |view, _, _| view.video_library_for_capture())?;
    super::home::activate_control(raw, "app-section-music", cx)?;
    shot(raw, scene, Some(&directory.join("global-music.png")), cx)?;
    let music_tree =
        super::sound::accessibility(raw, &directory.join("global-music-a11y.json"), cx)?;
    if !selected_global_tab(&music_tree, "app-section-music")
        || selected_global_tab(&music_tree, "app-section-video")
    {
        return Err(io::Error::other("Музыкальная вкладка не отразила выбранный раздел.").into());
    }
    super::home::activate_control(raw, "app-section-video", cx)?;
    let returned = wait_library(
        window,
        raw,
        scene,
        "возврат глобальной вкладкой в видео",
        |state| {
            state["loading"] == json!(false)
                && state["title_open"] == before["title_open"]
                && state["section"] == before["section"]
        },
        cx,
    )
    .await?;
    shot(
        raw,
        scene,
        Some(&directory.join("global-video-return.png")),
        cx,
    )?;
    let video_tree =
        super::sound::accessibility(raw, &directory.join("global-video-return-a11y.json"), cx)?;
    if !selected_global_tab(&video_tree, "app-section-video")
        || selected_global_tab(&video_tree, "app-section-music")
    {
        return Err(io::Error::other("Видео-вкладка не восстановила выбранный раздел.").into());
    }
    evidence["global_sections"] = json!({
        "keyboard_tab_enter": true, "before": before, "returned": returned,
    });
    fs::write(
        directory.join("video.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{}: {evidence}", scene.name);
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn selected_global_tab(tree: &Value, id: &str) -> bool {
    let expected = format!("Name({id:?})");
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .any(|node| {
            node["element_id"] == expected
                && node["aria"]["role"] == "Tab"
                && node["aria"]["selected"] == true
        })
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Empty => "empty",
        Mode::Seeded => "seeded",
    }
}

async fn wait_poster_visible(
    raw: AnyWindowHandle,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let frame = render_image(raw, scene, cx)?;
        let green = frame
            .pixels()
            .filter(|pixel| {
                let [red, green, blue, _] = pixel.0;
                green > 150
                    && i16::from(green) - i16::from(red) > 60
                    && i16::from(green) - i16::from(blue) > 60
            })
            .count();
        if green > 100 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Постер из локального кэша не отрисовался.").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
}

async fn wait_library(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    stage: &str,
    ready: impl Fn(&Value) -> bool,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let state = window.update(cx, |view, _, _| view.video_library_for_capture())?;
        if ready(&state) {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("{stage}: {state}")).into());
        }
        shot(raw, scene, None, cx)?;
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
    }
}

fn shot(
    raw: AnyWindowHandle,
    scene: Scene,
    path: Option<&Path>,
    cx: &mut AsyncApp,
) -> gpui::Result<image::RgbaImage> {
    let frame = render_image(raw, scene, cx)?;
    if let Some(path) = path {
        frame.save(path)?;
        println!("{} × {} {}", frame.width(), frame.height(), path.display());
    }
    Ok(frame)
}

fn library_viewport(
    window: WindowHandle<MainView>,
    scale: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<pixels::Region> {
    let (left, top, width, height) =
        window.update(cx, |view, _, _| view.video_library_viewport_for_capture())?;
    Ok(pixels::Region {
        area: 0,
        left: (left * scale) as u32 + 4,
        top: (top * scale) as u32 + 4,
        right: (((left + width) * scale) as u32).saturating_sub(4),
        bottom: ((top + height) * scale) as u32,
    })
}

fn poster_regions(
    frame: &image::RgbaImage,
    viewport: pixels::Region,
    compact: bool,
) -> Vec<pixels::Region> {
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for y in (0..frame.height()).step_by(2) {
        for x in (0..frame.width()).step_by(2) {
            let pixel = frame.get_pixel(x, y).0;
            *counts.entry([pixel[0], pixel[1], pixel[2]]).or_default() += 1;
        }
    }
    let mut candidates: Vec<([u8; 3], usize)> = counts.into_iter().collect();
    candidates.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let mut posters = Vec::new();
    let min_width = if compact { 48 } else { 140 };
    let min_area = if compact { 1_500 } else { 8_000 };
    for (color, count) in candidates.into_iter().take(64) {
        if count < 300 {
            break;
        }
        for region in pixels::color_regions(frame, color, 160, min_area) {
            let filled = region.area as f32 / (region.width() * region.height()) as f32;
            if filled < 0.85
                || region.height() < 60
                || region.width() < min_width
                || region.left < viewport.left
                || region.right > viewport.right
                || region.top < viewport.top
                || region.bottom > viewport.bottom
            {
                continue;
            }
            posters.push(region);
        }
    }
    posters.sort_by_key(|region| (region.top, region.left));
    posters.dedup();
    posters
}

fn measure_posters(
    frame: &image::RgbaImage,
    viewport: pixels::Region,
    content_left: f32,
    name: &str,
    compact: bool,
    scale: f32,
) -> gpui::Result<Vec<Value>> {
    let mut measured = Vec::new();
    for poster in poster_regions(frame, viewport, compact) {
        let ratio = poster.ratio();
        if (poster.left as f32) < content_left - 2. {
            return Err(io::Error::other(format!(
                "{name}: постер выходит за левую границу содержимого: {poster:?}"
            ))
            .into());
        }
        if poster.right + 2 >= frame.width() {
            return Err(io::Error::other(format!(
                "{name}: постер обрезан правой границей окна: {poster:?}"
            ))
            .into());
        }
        let width = poster.width();
        let width_dip = width as f32 / scale;
        let width_ok = if compact {
            (48. ..=120.).contains(&width_dip)
        } else {
            (140. ..=156.).contains(&width_dip)
        };
        if !width_ok {
            return Err(io::Error::other(format!(
                "{name}: ширина постера {width} пикселей вне ожидаемого диапазона"
            ))
            .into());
        }
        let caption_bottom = poster.bottom + (34. * scale).round() as u32;
        let full = caption_bottom + 2 <= viewport.bottom;
        let caption = pixels::Region {
            area: 0,
            left: poster.left,
            top: poster.bottom + (3. * scale).round() as u32,
            right: poster.right,
            bottom: caption_bottom,
        };
        let ink = pixels::ink_count(frame, caption, 120);
        if full && (ratio - POSTER_RATIO).abs() > 0.02 {
            return Err(io::Error::other(format!(
                "{name}: постер {width}×{height} имеет соотношение {ratio:.3} вместо 0.667",
                height = poster.height(),
            ))
            .into());
        }
        if full && ink < 20 {
            return Err(io::Error::other(format!(
                "{name}: под постером нет подписи ({ink} пикселей) — карточка обрезана"
            ))
            .into());
        }
        measured.push(json!({
            "frame": name,
            "left": poster.left,
            "top": poster.top,
            "width": width,
            "visible_height": poster.height(),
            "ratio": round(ratio),
            "full": full,
            "caption_bottom": caption_bottom,
            "caption_ink": ink,
        }));
    }
    Ok(measured)
}

fn round(value: f32) -> f32 {
    (value * 1000.).round() / 1000.
}

fn card_nodes(tree: &Value) -> Vec<String> {
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| {
            let id = node["element_id"].as_str().unwrap_or_default();
            id.starts_with("NamedInteger(\"video-movie\"")
                || id.starts_with("NamedInteger(\"video-series\"")
        })
        .map(|node| {
            node["aria"]["label"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

fn play_rows(tree: Value) -> Vec<(String, String)> {
    let nodes = tree["nodes"].as_object().cloned().unwrap_or_default();
    let mut rows: Vec<(String, String)> = nodes
        .values()
        .filter_map(|node| {
            let id = node["element_id"].as_str()?;
            id.starts_with("NamedInteger(\"video-play\"").then(|| {
                (
                    id.to_owned(),
                    node["aria"]["label"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
        })
        .collect();
    rows.sort();
    rows
}
