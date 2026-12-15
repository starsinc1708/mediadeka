use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, Modifiers, WindowHandle, px};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::super::{Scene, draw, sound::accessibility, sound::node};
use super::{
    JUMP, JUMP_LABEL, focus_element, frame, pointer_click, row_luminance, wait_library_snapshot,
    wheel,
};

pub(super) const SMART_TRACK: &str = "Кассетная запись 35";

pub(super) async fn capture_smart(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("smart-jump");
    fs::create_dir_all(&directory)?;
    let id = MainView::create_local_smart_playlist_for_capture()
        .await
        .map_err(io_error)?;
    view.update(cx, |view, window, cx| {
        view.open_smart_playlist_for_capture(id, window, cx)
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ready = view.update(cx, |view, _, _| view.smart_playlist_ready_for_capture())?;
        let pending =
            view.update(cx, |view, _, _| view.liked_audit_for_capture())?["pending"] == true;
        if ready && !pending {
            break;
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Умный плейлист не открылся.").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    view.update(cx, |view, _, cx| {
        view.sample_group_tracks_for_capture(sound, cx)
    })?;
    wait_library_snapshot(view, cx).await?;
    capture_jump(
        view,
        scene,
        &directory,
        (SMART_TRACK, "file-s35"),
        "smart",
        "умном плейлисте",
        true,
        cx,
    )
    .await
}

pub(super) async fn capture_hero(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("hero-jump");
    fs::create_dir_all(&directory)?;
    view.update(cx, |view, window, cx| {
        view.open_albums_page_for_capture(window, cx)
    })?;
    wait_library_snapshot(view, cx).await?;
    view.update(cx, |view, _, cx| view.toggle_album_view_for_capture(cx))?;
    AnyWindowHandle::from(view).update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    view.update(cx, |view, _, cx| {
        view.sample_group_tracks_for_capture(sound, cx);
        view.open_local_group_for_capture(cx)
    })??;
    wait_library_snapshot(view, cx).await?;
    capture_jump(
        view,
        scene,
        &directory,
        (SMART_TRACK, "file-s35"),
        "hero",
        "hero локального альбома",
        false,
        cx,
    )
    .await?;
    let directory = output.join("artist-jump");
    fs::create_dir_all(&directory)?;
    view.update(cx, |view, window, cx| {
        view.open_artists_page_for_capture(window, cx)
    })?;
    wait_library_snapshot(view, cx).await?;
    view.update(cx, |view, _, cx| {
        view.sample_group_tracks_for_capture(sound, cx);
        view.open_local_group_for_capture(cx)
    })??;
    wait_library_snapshot(view, cx).await?;
    capture_jump(
        view,
        scene,
        &directory,
        ("Кассетная запись 32", "file-s32"),
        "artist",
        "карточке локального исполнителя",
        true,
        cx,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn capture_jump(
    view: WindowHandle<MainView>,
    scene: Scene,
    directory: &Path,
    (title, expected_id): (&str, &str),
    prefix: &str,
    where_: &str,
    start: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    view.update(cx, |view, _, cx| view.scroll_library_home_for_capture(cx))?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    view.update(cx, |view, _, cx| view.sort_library_by_title_for_capture(cx))?;
    wait_library_snapshot(view, cx).await?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let rank = view
        .update(cx, |view, _, _| {
            view.library_rank_of_title_for_capture(title)
        })?
        .ok_or_else(|| io_error(format!("{prefix}: нет строки «{title}»")))?;
    if start {
        let viewport = view.update(cx, |view, _, _| view.liked_viewport_for_capture())?;
        let mut geometry = None;
        for _ in 0..40 {
            geometry = view.update(cx, |view, window, _| {
                view.library_track_geometry_for_capture(rank, window)
            })?;
            if geometry.is_some() {
                break;
            }
            wheel(raw, viewport.center(), -420., cx)?;
            raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        }
        let (row, cover) = match geometry {
            Some(geometry) => geometry,
            None => {
                let audit = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
                return Err(io_error(format!(
                    "{prefix}: строка не попала в окно: rank {rank}, {audit}"
                ))
                .into());
            }
        };
        pointer_click(
            raw,
            gpui::point(cover.right() + px(17.), row.center().y - px(5.)),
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
                return fault(format!("{prefix}: строка не запустила воспроизведение"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    } else {
        view.update(cx, |view, _, cx| {
            view.play_library_row_for_capture(rank, cx)
        })?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
            let (_, index, position) =
                view.update(cx, |view, _, cx| view.library_selection_for_capture(cx))?;
            if index.is_some() && position > 0.2 {
                break;
            }
            if Instant::now() >= deadline {
                return fault(format!("{prefix}: строка не запустила воспроизведение"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    }
    frame(view, scene, directory, &format!("{prefix}-playing"), cx)?;
    view.update(cx, |view, _, cx| view.scroll_library_home_for_capture(cx))?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.background_executor()
        .timer(Duration::from_millis(120))
        .await;
    let before = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    frame(view, scene, directory, &format!("{prefix}-scrolled"), cx)?;
    if before["row_visible"] == true {
        return fault(format!("{prefix}: строка уже видна до перехода: {before}"));
    }
    let tree = accessibility(
        raw,
        &directory.join(format!("{prefix}-before-a11y.json")),
        cx,
    )?;
    let button = node(&tree, JUMP).map(|node| node["aria"].clone());
    if button.as_ref().and_then(|aria| aria["label"].as_str()) != Some(JUMP_LABEL)
        || button.as_ref().map(|aria| &aria["role"]) != Some(&json!("Button"))
    {
        return fault(format!(
            "{prefix}: кнопка «К текущему треку» недоступна: {button:?}"
        ));
    }
    view.update(cx, |view, window, cx| {
        view.press_library_jump_for_capture(window, cx)
    })?;
    frame(view, scene, directory, &format!("{prefix}-jump"), cx)?;
    let after = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    let focused = focus_element(&accessibility(
        raw,
        &directory.join(format!("{prefix}-a11y.json")),
        cx,
    )?);
    cx.background_executor()
        .timer(Duration::from_millis(320))
        .await;
    frame(
        view,
        scene,
        directory,
        &format!("{prefix}-jump-settled"),
        cx,
    )?;
    let settled = view.update(cx, |view, window, cx| {
        view.library_jump_state_for_capture(rank, window, cx)
    })?;
    if [&before, &after, &settled]
        .iter()
        .any(|state| state["track_id"] != expected_id)
    {
        return fault(format!(
            "{prefix}: ожидалась запись {expected_id}: {before} -> {after} -> {settled}"
        ));
    }
    if before["index"] != after["index"] || after["index"] != settled["index"] {
        return fault(format!(
            "{prefix}: переход сменил индекс: {before} -> {after}"
        ));
    }
    let moved = |state: &Value| state["position"].as_f64().unwrap_or_default();
    if (moved(&after) - moved(&before)).abs() > 0.6 {
        return fault(format!(
            "{prefix}: переход сдвинул позицию: {before} -> {after}"
        ));
    }
    if after["row_visible"] != true || settled["row_visible"] != true {
        return fault(format!(
            "{prefix}: строка не попала в окно: {after} -> {settled}"
        ));
    }
    if before["first_item"] == after["first_item"] {
        return fault(format!(
            "{prefix}: ведущая строка не изменилась: {before} -> {after}"
        ));
    }
    let expected = format!("Name(\"library-row-{rank}\")");
    if focused.as_deref() != Some(expected.as_str()) {
        return fault(format!("{prefix}: фокус на {focused:?} вместо {expected}"));
    }
    let (row, _) = view
        .update(cx, |view, window, _| {
            view.library_track_geometry_for_capture(rank, window)
        })?
        .ok_or_else(|| io_error(format!("{prefix}: строка исчезла после перехода")))?;
    let flash = row_luminance(&directory.join(format!("{prefix}-jump.png")), row)?;
    let base = row_luminance(&directory.join(format!("{prefix}-jump-settled.png")), row)?;
    if flash < base + 3. {
        return fault(format!(
            "{prefix}: подсветка не появилась: {flash} против {base}"
        ));
    }
    fs::write(
        directory.join(format!("{prefix}-jump.json")),
        serde_json::to_vec_pretty(&json!({
            "track": title,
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
    println!("{prefix}: «К текущему треку» в {where_} прокрутил к строке {rank}");
    view.update(cx, |view, _, cx| view.sort_library_by_date_for_capture(cx))?;
    wait_library_snapshot(view, cx).await?;
    draw(raw, scene, None, cx)?;
    Ok(())
}

fn io_error(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

fn fault(message: impl Into<String>) -> gpui::Result<()> {
    Err(io_error(message).into())
}
