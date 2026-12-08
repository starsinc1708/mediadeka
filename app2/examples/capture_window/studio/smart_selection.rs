use std::{fs, io, path::Path};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{Scene, focus, focused, frame, key, named, node, press, require, snapshot, wait};

const ROWS: [&str; 2] = ["library-row-0", "library-row-1"];
const SELECTION: &str = "library-selection-count";
const TRIGGER: &str = "library-selection-playlist";
const MENU: &str = "library-selection-playlists";

pub(super) async fn verify(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    let id = MainView::create_local_smart_playlist_for_capture()
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, window, cx| {
        view.open_smart_playlist_for_capture(id, window, cx);
    })?;
    wait(
        cx,
        "две видимые строки умного плейлиста",
        |cx| {
            let tree = snapshot(raw, cx)?;
            let ready = view.update(cx, |view, window, _| {
                view.smart_playlist_ready_for_capture()
                    && [0, 1].into_iter().all(|rank| {
                        view.library_track_geometry_for_capture(rank, window)
                            .is_some_and(|(row, _)| {
                                view.liked_viewport_for_capture().contains(&row.center())
                            })
                    })
            })?;
            Ok((ready && ROWS.into_iter().all(|id| node(&tree, id).is_some())).then_some(()))
        },
    )
    .await?;

    let idle = frame(raw, scene, output, "smart-selection-idle", cx)?;
    let before = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
    let original = geometry(view, cx)?;
    require(
        before.0 == 0
            && nodes(&idle, SELECTION) == 0
            && node(&idle, "smart-playlist-edit").is_some(),
        "Ожидались обычные действия умного плейлиста без панели выбора.",
    )?;

    for row in ROWS {
        focus(raw, &named(row), cx)?;
        key(raw, "space", cx)?;
    }
    let selected = frame(raw, scene, output, "smart-selection-selected", cx)?;
    check_selected(&selected)?;
    let active = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
    require(
        active == (2, before.1, before.2),
        "Клавиша Space должна выбрать две строки без запуска воспроизведения.",
    )?;
    unchanged(view, &original, "Выбор строк", cx)?;

    press(raw, &named(TRIGGER), cx)?;
    let destination = wait(
        cx,
        "локальное назначение в меню плейлистов",
        |cx| {
            let tree = snapshot(raw, cx)?;
            Ok(local_destination(&tree).map(str::to_owned))
        },
    )
    .await?;
    focus(raw, &destination, cx)?;
    let opened = frame(raw, scene, output, "smart-selection-playlists", cx)?;
    check_selected(&opened)?;
    require(
        nodes(&opened, MENU) == 1
            && local_destination(&opened) == Some(destination.as_str())
            && focused(&opened) == Some(destination.as_str()),
        "Команда «В плейлист» должна открыть одно меню с доступным для фокуса назначением.",
    )?;
    unchanged(view, &original, "Открытие меню", cx)?;

    press(raw, &named(TRIGGER), cx)?;
    let closed = snapshot(raw, cx)?;
    check_selected(&closed)?;
    require(
        nodes(&closed, MENU) == 0,
        "Повторная активация не закрыла меню.",
    )?;
    unchanged(view, &original, "Закрытие меню", cx)?;

    key(raw, "escape", cx)?;
    let cleared = frame(raw, scene, output, "smart-selection-cleared", cx)?;
    require(
        nodes(&cleared, SELECTION) == 0
            && nodes(&cleared, MENU) == 0
            && node(&cleared, "smart-playlist-edit").is_some()
            && ROWS
                .into_iter()
                .all(|id| node(&cleared, id).is_some_and(|row| row["aria"]["selected"] == false)),
        "Escape должен снять выбор и вернуть обычные действия плейлиста.",
    )?;
    unchanged(view, &original, "Снятие выбора", cx)?;
    fs::write(
        output.join("smart-selection.json"),
        serde_json::to_vec_pretty(&json!({
            "scene": scene.name,
            "selected_rows": ROWS,
            "focusable_destination": destination,
            "geometry_dip_in_all_states": original,
        }))?,
    )?;
    Ok(())
}

fn local_destination(tree: &Value) -> Option<&str> {
    let menu = node(tree, MENU).filter(|menu| menu["aria"]["role"] == "Menu")?;
    menu["children"].as_array()?.iter().find_map(|child| {
        let target = &tree["nodes"][child.as_str()?];
        let element = target["element_id"].as_str()?;
        let playlist = element
            .strip_prefix("Name(\"library-selection-playlist-")?
            .strip_suffix("\")")?;
        (playlist.parse::<i64>().is_ok() && target["aria"]["role"] == "Button").then_some(element)
    })
}

fn check_selected(tree: &Value) -> gpui::Result<()> {
    require(
        nodes(tree, SELECTION) == 1
            && nodes(tree, TRIGGER) == 1
            && node(tree, "smart-playlist-edit").is_none()
            && ROWS
                .into_iter()
                .all(|id| node(tree, id).is_some_and(|row| row["aria"]["selected"] == true)),
        "Ожидалась одна панель выбора и две отмеченные строки.",
    )
}

fn nodes(tree: &Value, id: &str) -> usize {
    let id = named(id);
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| node["element_id"] == id)
        .count()
}

fn geometry(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<[f32; 3]> {
    view.update(cx, |view, window, _| {
        view.smart_column_top_for_capture()
            .zip(view.library_track_geometry_for_capture(0, window))
            .map(|(columns, (row, _))| {
                let viewport = view.liked_viewport_for_capture();
                [columns.into(), row.top().into(), viewport.top().into()]
            })
    })?
    .ok_or_else(|| io::Error::other("Не измерена шапка или первая строка умного плейлиста.").into())
}

fn unchanged(
    view: WindowHandle<MainView>,
    original: &[f32; 3],
    action: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let current = geometry(view, cx)?;
    require(
        current == *original,
        &format!(
            "{action}: столбцы, первая строка или viewport сдвинулись: {original:?} -> {current:?}."
        ),
    )
}
