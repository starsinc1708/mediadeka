#[path = "liked/filters.rs"]
mod filters;
#[path = "liked/jump.rs"]
mod jump;
#[path = "liked/mass.rs"]
mod mass;
#[path = "liked/selection.rs"]
mod selection;

use std::{
    env,
    ffi::OsString,
    fs, io,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollWheelEvent,
    WindowHandle, point, px,
};
use mediadeka::{CaptureLayout, MainView};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use super::{
    Scene, draw, fail, native_dpi_change,
    sound::{accessibility, activate_accessibility, node},
    stand::Stand,
};

const SPOTIFY_SCOPE: &str = "spotify:capture-spotify";
const LOCAL_TRACK: &str = "Тихий вечер";
const JUMP: &str = "library-jump-current";
const JUMP_LABEL: &str = "К текущему треку";

const SCENES: [Scene; 2] = [
    Scene {
        name: "minimum-100",
        width: 800.,
        height: 400.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "minimum-150",
        width: 800.,
        height: 400.,
        dpi: 144,
        reduced: true,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionCheck {
    Retry,
    Preview,
}

pub(super) fn run_stage_four(mut arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let usage = || {
        io::Error::other(
            "--library-stage4 <каталог кадров> [[профиль Spotify] [wide] | selection-retry | selection-preview]",
        )
    };
    let output = arguments.next().map(PathBuf::from).ok_or_else(usage)?;
    let profile_or_size = arguments.next();
    let selection_check = match profile_or_size.as_deref().and_then(|value| value.to_str()) {
        Some("selection-retry") => Some(SelectionCheck::Retry),
        Some("selection-preview") => Some(SelectionCheck::Preview),
        _ => None,
    };
    let (spotify_profile, wide) = if selection_check.is_some() {
        (None, false)
    } else if profile_or_size
        .as_deref()
        .is_some_and(|value| value == "wide")
    {
        (None, true)
    } else {
        let wide = match arguments.next().as_deref() {
            Some(value) if value == "wide" => true,
            Some(_) => return Err(usage().into()),
            None => false,
        };
        (profile_or_size.map(PathBuf::from), wide)
    };
    if spotify_profile
        .as_ref()
        .is_some_and(|path| !path.join("mediadeka.sqlite3").is_file())
    {
        return Err(io::Error::other("Профиль Spotify для кадров не найден.").into());
    }
    if arguments.next().is_some() {
        return Err(io::Error::other("Лишний аргумент проверки медиатеки.").into());
    }
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let sound = profile.path().join("local.wav");
    let stale_playlist = profile.path().join("stale-playlist.wav");
    let stale_liked = profile.path().join("stale-liked.wav");
    write_library_silence(&sound)?;
    super::shell::write_silence(&stale_playlist)?;
    super::shell::write_silence(&stale_liked)?;
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        env::set_var("NO_PROXY", "127.0.0.1,localhost");
        env::set_var("MEDIADEKA_LOCALIZATION_CAPTURE", "1");
    }
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(cx, layout(SCENES[0]))
            .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            let scenes = [
                Scene {
                    name: if wide { "1920x1080" } else { "1500x850" },
                    width: if wide { 1920. } else { 1500. },
                    height: if wide { 1080. } else { 850. },
                    reduced: false,
                    ..SCENES[0]
                },
                Scene {
                    name: "800x400",
                    ..SCENES[0]
                },
            ];
            let preview_scenes = [scenes[0], scenes[1], SCENES[1]];
            let preview_only = selection_check == Some(SelectionCheck::Preview);
            let scenes: &[Scene] = if preview_only {
                &preview_scenes
            } else {
                &scenes
            };
            for (index, &scene) in scenes.iter().enumerate() {
                let stand = Stand::start(&[super::stand::ALPHA, super::stand::BETA]);
                stand.release(usize::MAX);
                if let Err(error) = capture_library(
                    scene,
                    &output,
                    &sound,
                    spotify_profile.as_deref(),
                    &stand,
                    selection_check,
                    cx,
                )
                .await
                {
                    fail(error);
                }
                if !preview_only && index + 1 < scenes.len() {
                    let seeded = MainView::seed_stale_local_state_for_capture(
                        stale_playlist.clone(),
                        stale_liked.clone(),
                    )
                    .await;
                    if let Err(error) = seeded {
                        fail(error);
                    }
                }
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

fn write_library_silence(path: &Path) -> io::Result<()> {
    super::shell::write_silence(path)?;
    let data_len = 8_000u32 * 2 * 90;
    let mut wav = fs::OpenOptions::new().write(true).open(path)?;
    wav.seek(SeekFrom::Start(4))?;
    wav.write_all(&(36 + data_len).to_le_bytes())?;
    wav.seek(SeekFrom::Start(40))?;
    wav.write_all(&data_len.to_le_bytes())?;
    wav.set_len(u64::from(44 + data_len))
}

async fn capture_library(
    scene: Scene,
    output: &Path,
    sound: &Path,
    spotify_profile: Option<&Path>,
    stand: &Stand,
    selection_check: Option<SelectionCheck>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join(scene.name);
    fs::create_dir_all(&directory)?;
    MainView::reset_local_library_for_capture()
        .await
        .map_err(io::Error::other)?;
    let files = ["Первые шаги.wav", "Тихий вечер.wav"].map(|name| sound.with_file_name(name));
    for file in &files {
        fs::copy(sound, file)?;
    }
    MainView::create_track_playlist_for_capture("Кассета".into(), files.into())
        .await
        .map_err(io::Error::other)?;
    let view = cx.update(|cx| mediadeka::open_capture_window(cx, layout(scene)))?;
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    activate_accessibility(raw, cx)?;
    view.update(cx, |view, window, cx| {
        view.start_home_skeleton_for_capture(window, cx);
        view.sample_library_for_capture(sound, window, cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
        if state["pending"] == false && state["tracks"] == 14 {
            break;
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Не открылись проверочные треки: {state}")).into(),
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    if selection_check == Some(SelectionCheck::Preview) {
        let result = mass::capture_remote_preview(view, scene, &directory, sound, stand, cx).await;
        view.update(cx, |_, window, _| window.remove_window())?;
        return result;
    }
    if selection_check == Some(SelectionCheck::Retry) {
        let selection_result = selection::capture(view, scene, &directory, sound, cx).await;
        if selection_result.is_err() {
            filters::key(raw, "escape", cx)?;
            selection::clear_filter(view, cx)?;
        }
        let write_result =
            mass::capture_remote_partial(view, scene, &directory, sound, stand, cx).await;
        view.update(cx, |_, window, _| window.remove_window())?;
        if let (Err(selection), Err(write)) = (&selection_result, &write_result) {
            return Err(
                io::Error::other(format!("Выделение: {selection}. Плейлист: {write}.")).into(),
            );
        }
        return selection_result.and(write_result);
    }
    raw.update(cx, |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: point(px(8.), px(8.)),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })?;
    let all = frame(view, scene, &directory, "tracks", cx)?;
    if all["tracks"] != 14
        || all["downloaded"] != 2
        || all["counts"][SPOTIFY_SCOPE] != 4
        || all["counts"]["yandex-music:capture-yandex-music"] != 2
        || all["counts"]["youtube-music:capture-youtube-music"] != 4
        || all["counts"]["jellyfin:capture-jellyfin"] != 4
        || all["counts"]["local"] != 2
    {
        return Err(io::Error::other(format!("Счётчики не согласованы: {all}")).into());
    }
    capture_selection(view, scene, &directory, cx).await?;
    capture_current_track(view, scene, &directory, cx).await?;
    selection::capture(view, scene, &directory, sound, cx).await?;
    view.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx);
    })?;
    let evidence = filters::check(view, scene, &directory, all, cx).await?;
    fs::write(
        directory.join("semantics.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!(
        "{}: unified tracks, 5 source counts, wheel, resizable columns, keyboard menus, search and playlist writes",
        scene.name
    );
    if let Some(profile) = spotify_profile {
        capture_spotify_albums(view, scene, &directory, profile, cx).await?;
    }
    if scene.width >= 1000. {
        jump::capture_smart(view, scene, &directory, sound, cx).await?;
        jump::capture_hero(view, scene, &directory, sound, cx).await?;
        mass::capture_local_playlist(view, scene, &directory, sound, stand, cx).await?;
    }
    mass::capture_remote_partial(view, scene, &directory, sound, stand, cx).await?;
    view.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn capture_selection(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("selection");
    fs::create_dir_all(&directory)?;
    let raw = AnyWindowHandle::from(view);
    let before = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
    let geometry = |view: &MainView, _window: &mut gpui::Window| {
        let viewport = view.liked_viewport_for_capture();
        [
            f32::from(viewport.top()),
            f32::from(viewport.size.height),
            f32::from(viewport.left()),
        ]
    };
    let idle = view.update(cx, |view, window, _| geometry(view, window))?;
    let rows = view.update(cx, |view, window, _| {
        [0, 2]
            .into_iter()
            .map(|index| {
                view.library_track_geometry_for_capture(index, window)
                    .map(|(row, cover)| point(cover.right() + px(17.), row.center().y - px(5.)))
            })
            .collect::<Option<Vec<_>>>()
    })?;
    if scene.width >= 1000. {
        let rows = rows.ok_or_else(|| io::Error::other("Не найдены строки треков для выбора."))?;
        for position in rows {
            ctrl_click(raw, position, cx)?;
            raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        }
    } else {
        view.update(cx, |view, _, cx| {
            view.select_library_rows_for_capture(&[0, 2], cx);
        })?;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    let selected = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
    let selected_geometry = view.update(cx, |view, window, _| geometry(view, window))?;
    frame(view, scene, &directory, "selected", cx)?;
    if selected.0 != 2 || selected.1 != before.1 || selected.2 != before.2 {
        return Err(io::Error::other(format!(
            "Выбор строк изменил воспроизведение: {before:?} -> {selected:?}"
        ))
        .into());
    }
    if selected_geometry != idle {
        return Err(io::Error::other(format!(
            "Панель выбора сдвинула таблицу: {idle:?} -> {selected_geometry:?}"
        ))
        .into());
    }
    view.update(cx, |view, _, cx| {
        view.toggle_selection_playlists_for_capture(cx);
    })?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let panel_geometry = view.update(cx, |view, window, _| geometry(view, window))?;
    frame(view, scene, &directory, "playlists", cx)?;
    if panel_geometry != idle {
        return Err(io::Error::other(format!(
            "Панель плейлистов сдвинула таблицу: {idle:?} -> {panel_geometry:?}"
        ))
        .into());
    }
    view.update(cx, |view, _, cx| {
        view.toggle_selection_playlists_for_capture(cx);
    })?;
    let escape = Keystroke::parse("escape")?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(escape.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: escape }.to_platform_input(), cx);
    })?;
    frame(view, scene, &directory, "cleared", cx)?;
    let cleared = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
    if cleared.0 != 0 {
        return Err(io::Error::other(format!("Escape не снял выбор: {cleared:?}")).into());
    }
    fs::write(
        directory.join("selection.json"),
        serde_json::to_vec_pretty(&json!({
            "before": {"selected": before.0, "index": before.1, "position": before.2},
            "selected": {"selected": selected.0, "index": selected.1, "position": selected.2},
            "cleared": {"selected": cleared.0, "index": cleared.1, "position": cleared.2},
        }))?,
    )?;
    println!(
        "{}: две выбранные строки, панель действий, Escape снял выбор",
        scene.name
    );
    Ok(())
}

async fn capture_current_track(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("current-track");
    fs::create_dir_all(&directory)?;
    let raw = AnyWindowHandle::from(view);
    view.update(cx, |view, _, cx| view.sort_library_by_title_for_capture(cx))?;
    wait_library_snapshot(view, cx).await?;
    let rank = view
        .update(cx, |view, _, _| {
            view.library_rank_of_title_for_capture(LOCAL_TRACK)
        })?
        .ok_or_else(|| io::Error::other("В проекции нет локальной строки для перехода."))?;
    let viewport = view.update(cx, |view, _, _| view.liked_viewport_for_capture())?;
    let mut target = None;
    for _ in 0..12 {
        wheel(raw, viewport.center(), -420., cx)?;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        target = view.update(cx, |view, window, _| {
            view.library_track_geometry_for_capture(rank, window)
        })?;
        if target.is_some() {
            break;
        }
    }
    let (row, cover) =
        target.ok_or_else(|| io::Error::other("Строка для воспроизведения не попала в окно."))?;
    pointer_click(
        raw,
        point(cover.right() + px(17.), row.center().y - px(5.)),
        Modifiers::default(),
        cx,
    )?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let (_, index, position) =
            view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
        if index.is_some() && position > 0.2 {
            break;
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Строка не запустила воспроизведение: {index:?}, {position}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    view.update(cx, |view, _, cx| {
        view.reveal_album_rows_for_capture(false, cx)
    })?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: point(px(8.), px(8.)),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
    })?;
    let before = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    let tree = accessibility(raw, &directory.join("current-track-before-a11y.json"), cx)?;
    let button = node(&tree, JUMP).map(|node| node["aria"].clone());
    if button.as_ref().and_then(|aria| aria["label"].as_str()) != Some(JUMP_LABEL)
        || button.as_ref().map(|aria| &aria["role"]) != Some(&json!("Button"))
    {
        return Err(io::Error::other(format!(
            "Кнопка «К текущему треку» недоступна в дереве: {button:?}"
        ))
        .into());
    }
    view.update(cx, |view, window, cx| {
        view.press_library_jump_for_capture(window, cx)
    })?;
    frame(view, scene, &directory, "current-track-jump", cx)?;
    let after = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    let focused = focus_element(&accessibility(
        raw,
        &directory.join("current-track-a11y.json"),
        cx,
    )?);
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    frame(view, scene, &directory, "current-track-jump-settled", cx)?;
    let settled = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    if before["index"] != after["index"] || after["index"] != settled["index"] {
        return Err(io::Error::other(format!(
            "Переход сменил индекс воспроизведения: {before} -> {after}"
        ))
        .into());
    }
    let moved = |state: &Value| state["position"].as_f64().unwrap_or_default();
    if (moved(&after) - moved(&before)).abs() > 0.2 {
        return Err(io::Error::other(format!(
            "Переход сдвинул позицию воспроизведения: {before} -> {after}"
        ))
        .into());
    }
    if after["row_visible"] != true {
        return Err(io::Error::other(format!(
            "Текущая запись не попала в отображаемое окно: {after}"
        ))
        .into());
    }
    if before["row_visible"] == false && before["first_item"] == after["first_item"] {
        return Err(io::Error::other(format!(
            "Ведущая строка списка не изменилась: {before} -> {after}"
        ))
        .into());
    }
    let row_id = format!("library-row-{rank}");
    let expected = format!("Name({row_id:?})");
    if focused.as_deref() != Some(expected.as_str()) {
        return Err(
            io::Error::other(format!("Фокус остался на {focused:?} вместо {expected}.")).into(),
        );
    }
    let (row, _) = view
        .update(cx, |view, window, _| {
            view.library_track_geometry_for_capture(rank, window)
        })?
        .ok_or_else(|| io::Error::other("Текущая строка исчезла после перехода."))?;
    let flash = row_luminance(&directory.join("current-track-jump.png"), row)?;
    let base = row_luminance(&directory.join("current-track-jump-settled.png"), row)?;
    if scene.reduced {
        if (flash - base).abs() > 1. {
            return Err(io::Error::other(format!(
                "Reduced motion должен сразу поставить подсветку: {flash} против {base}"
            ))
            .into());
        }
    } else if flash < base + 3. {
        return Err(io::Error::other(format!(
            "Подсветка строки не появилась: {flash} против {base}"
        ))
        .into());
    }
    fs::write(
        directory.join("current-track.json"),
        serde_json::to_vec_pretty(&json!({
            "rank": rank,
            "button": button,
            "before": before,
            "after": after,
            "settled": settled,
            "focus": focused,
            "flash_luminance": flash,
            "settled_luminance": base,
        }))?,
    )?;
    println!(
        "{}: текущая запись {} на строке {rank}, прокрутка и подсветка подтверждены",
        scene.name, LOCAL_TRACK
    );
    view.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx);
        view.reveal_album_rows_for_capture(false, cx);
        view.sort_library_by_date_for_capture(cx);
    })?;
    wait_library_snapshot(view, cx).await?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    Ok(())
}

fn focus_element(tree: &Value) -> Option<String> {
    let focused = tree["gpui_focus"].as_str()?;
    tree["nodes"][focused]["element_id"]
        .as_str()
        .map(str::to_owned)
}

fn row_luminance(path: &Path, row: gpui::Bounds<Pixels>) -> gpui::Result<f32> {
    let frame = image::open(path)?.to_rgb8();
    let y = f32::from(row.center().y) as u32;
    let right = f32::from(row.right()) as u32;
    let mut total = 0f32;
    let mut count = 0f32;
    for x in (right.saturating_sub(150))..right.saturating_sub(30) {
        let pixel = frame.get_pixel(x, y);
        total += pixel
            .0
            .iter()
            .map(|&channel| f32::from(channel))
            .sum::<f32>();
        count += 1.;
    }
    Ok(total / count.max(1.))
}

fn wheel(
    raw: AnyWindowHandle,
    position: Point<Pixels>,
    delta: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for event in [
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                ..Default::default()
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
        }
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

fn ctrl_click(
    raw: AnyWindowHandle,
    position: Point<Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    pointer_click(
        raw,
        position,
        Modifiers {
            control: true,
            ..Default::default()
        },
        cx,
    )
}

fn pointer_click(
    raw: AnyWindowHandle,
    position: Point<Pixels>,
    modifiers: Modifiers,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for event in [
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
        }
    })?;
    Ok(())
}

async fn capture_spotify_albums(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    view.update(cx, |view, window, cx| {
        view.show_cached_spotify_albums_for_capture(profile, window, cx)
    })?
    .map_err(io::Error::other)?;
    draw(view.into(), scene, None, cx)?;
    wait_library_snapshot(view, cx).await?;
    let tiles = frame(view, scene, output, "spotify-albums-tiles", cx)?;
    if tiles["album_view"] != "tiles"
        || tiles["columns"].as_u64().unwrap_or_default() < 2
        || tiles["counts"][SPOTIFY_SCOPE].as_u64().unwrap_or_default() == 0
    {
        return Err(io::Error::other("Сетка альбомов Spotify не заполнена.").into());
    }
    let compact = scene.width < 1000.;
    if compact {
        view.update(cx, |view, _, cx| {
            view.reveal_album_rows_for_capture(true, cx)
        })?;
        let scrolled = frame(view, scene, output, "spotify-albums-tiles-scrolled", cx)?;
        if scrolled["first_item"] != 1 {
            return Err(io::Error::other("Не удалось прокрутить к плиткам альбомов.").into());
        }
    }
    view.update(cx, |view, _, cx| view.toggle_album_view_for_capture(cx))?;
    if compact {
        let scrolled = frame(view, scene, output, "spotify-albums-list-scrolled", cx)?;
        if scrolled["first_item"] != 1 {
            return Err(io::Error::other("Таблица не сохранила позицию альбома.").into());
        }
        view.update(cx, |view, _, cx| {
            view.reveal_album_rows_for_capture(false, cx)
        })?;
    }
    let list = frame(view, scene, output, "spotify-albums-list", cx)?;
    if list["album_view"] != "list" || list["columns"] != 1 || list["counts"] != tiles["counts"] {
        return Err(io::Error::other("При переключении вида изменился набор альбомов.").into());
    }
    fs::write(
        output.join("spotify-albums-semantics.json"),
        serde_json::to_vec_pretty(&json!({ "tiles": tiles, "list": list }))?,
    )?;
    Ok(())
}

pub(super) fn run(mut arguments: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let output = arguments.next().map(PathBuf::from).ok_or_else(usage)?;
    let source = arguments
        .next()
        .map(PathBuf::from)
        .ok_or_else(usage)?
        .join("mediadeka.sqlite3");
    if arguments.next().is_some() || !source.is_file() {
        return Err(usage().into());
    }
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let database = profile.path().join("mediadeka.sqlite3");
    let snapshot = Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    snapshot.execute("VACUUM INTO ?1", [database.to_string_lossy().as_ref()])?;
    drop(snapshot);
    // This capture process owns the isolated profile and routes real requests to a closed local proxy.
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
        env::set_var("NO_PROXY", "127.0.0.1,localhost");
    }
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

fn usage() -> io::Error {
    io::Error::other("--liked-audit <каталог кадров> <профиль с сохранёнными снимками коллекций>")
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
    let view = cx.update(|cx| mediadeka::open_capture_window(cx, layout(scene)))?;
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    view.update(cx, |view, window, cx| {
        view.start_home_for_capture(true, window, cx)
    })?;

    let deadline = Instant::now() + Duration::from_secs(90);
    let timer = cx.background_executor().clone();
    while view
        .update(cx, |view, _, _| view.home_status_for_capture())?
        .is_none()
    {
        if Instant::now() >= deadline {
            return Err(io::Error::other("Не открылся сохранённый профиль.").into());
        }
        timer.timer(Duration::from_millis(80)).await;
    }
    view.update(cx, |view, window, cx| {
        view.show_music_collection_for_capture(false, window, cx)
    })?;
    let loading = frame(view, scene, &directory, "loading", cx)?;
    if loading["pending"] != true {
        return Err(
            io::Error::other(format!("Загрузка не отражена в состоянии: {loading}")).into(),
        );
    }
    while view.update(cx, |view, _, _| view.liked_audit_for_capture())?["pending"] == true {
        if Instant::now() >= deadline {
            return Err(io::Error::other("Коллекции не завершили загрузку.").into());
        }
        timer.timer(Duration::from_millis(80)).await;
    }
    let errors = frame(view, scene, &directory, "errors-top", cx)?;
    if errors["tracks"].as_u64().unwrap_or_default() < 2
        || errors["sources_with_errors"].as_array().map_or(0, Vec::len) < 2
    {
        return Err(io::Error::other(format!(
            "Нужны реальные снимки и минимум две ошибки источников: {errors}"
        ))
        .into());
    }

    view.update(cx, |view, _, cx| view.retry_liked_for_capture(cx))?;
    let retry = frame(view, scene, &directory, "errors-retrying", cx)?;
    if retry["pending"] != true || retry["sources_with_errors"] != errors["sources_with_errors"] {
        return Err(io::Error::other(format!(
            "Не получено состояние ошибок во время повтора: {retry}"
        ))
        .into());
    }
    let position = view.update(cx, |view, _, _| view.liked_viewport_for_capture().center())?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_event(
            ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-430.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })?;
    let scrolled = frame(view, scene, &directory, "errors-scrolled-tracks", cx)?;
    if scrolled["first_item"].as_u64().unwrap_or_default() == 0 {
        return Err(
            io::Error::other(format!("Единая область не дошла до треков: {scrolled}")).into(),
        );
    }
    let evidence =
        json!({ "loading": loading, "errors": errors, "retry": retry, "scrolled": scrolled });
    fs::write(
        directory.join("semantics.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{} {evidence}", scene.name);
    view.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

pub(super) async fn wait_library_snapshot(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while view.update(cx, |view, _, _| view.liked_audit_for_capture())?["pending"] == true {
        if Instant::now() >= deadline {
            return Err(io::Error::other("Не удалось загрузить окно медиатеки.").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    Ok(())
}

fn frame(
    view: WindowHandle<MainView>,
    scene: Scene,
    directory: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    draw(
        AnyWindowHandle::from(view),
        scene,
        Some(&directory.join(format!("{name}.png"))),
        cx,
    )?;
    view.update(cx, |view, _, _| view.liked_audit_for_capture())
}
