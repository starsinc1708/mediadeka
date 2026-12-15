use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, Modifiers, WindowHandle, point, px};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{
    super::sound::{accessibility, node, node_label},
    Scene, ctrl_click, filters, focus_element, frame, pointer_click, wheel,
};

const QUERY: &str = "кассетная";
const MATCHES: usize = 40;
const COUNT: &str = "library-selection-count";

pub(super) async fn capture(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("filtered-selection");
    fs::create_dir_all(&directory)?;
    let raw = AnyWindowHandle::from(view);
    let before = paused_playback(view, cx).await?;
    view.update(cx, |view, window, cx| {
        view.reset_library_location_for_capture(cx);
        view.sample_library_for_capture(sound, window, cx);
        view.sample_group_tracks_for_capture(sound, cx);
    })?;
    let unfiltered = wait_projection(view, "", |count| count > MATCHES, cx).await?;
    let filtered = filter_matching(view, QUERY, MATCHES, cx).await?;
    expose_rows(view, cx)?;
    let visible = view.update(cx, |view, window, _| {
        view.library_visible_ranks_for_capture(window)
    })?;
    let range = &visible[..visible.len().min(3)];
    let [first, _, ..] = range else {
        return Err(
            io::Error::other(format!("Для Ctrl/Shift+Click мало строк: {visible:?}")).into(),
        );
    };
    let last = range[range.len() - 1];

    let first_point = track_point(view, *first, cx)?;
    ctrl_click(raw, first_point, cx)?;
    record(
        view,
        scene,
        &directory,
        "ctrl-click",
        &[*first],
        &before,
        cx,
    )?;
    let last_point = track_point(view, last, cx)?;
    pointer_click(
        raw,
        last_point,
        Modifiers {
            shift: true,
            ..Default::default()
        },
        cx,
    )?;
    record(view, scene, &directory, "shift-click", range, &before, cx)?;
    filters::key(raw, "escape", cx)?;
    let cleared = record(view, scene, &directory, "range-cleared", &[], &before, cx)?;
    let focus = focus_element(&cleared);
    let expected_focus = format!("Name(\"library-row-{last}\")");
    if focus.as_deref() != Some(&expected_focus) {
        return Err(io::Error::other(format!(
            "После Escape фокус {focus:?} вместо {expected_focus}."
        ))
        .into());
    }
    let visible = view.update(cx, |view, window, _| {
        view.library_visible_ranks_for_capture(window)
    })?;
    if visible.is_empty() || visible.len() >= MATCHES {
        return Err(
            io::Error::other(format!("У Ctrl+A нет строк за пределами окна: {visible:?}")).into(),
        );
    }
    let expected_rows = match scene.name {
        "1500x850" => Some(10),
        "800x400" => Some(2),
        _ => None,
    };
    if let Some(count) = expected_rows
        && !visible.iter().copied().eq(0..count)
    {
        return Err(io::Error::other(format!(
            "Геометрия кадра изменилась: видимые ранги {visible:?}, ожидается 0..{count}."
        ))
        .into());
    }
    filters::key(raw, "ctrl-a", cx)?;
    record(view, scene, &directory, "ctrl-a", &visible, &before, cx)?;
    filters::key(raw, "escape", cx)?;
    record(view, scene, &directory, "cleared", &[], &before, cx)?;

    let partial = if scene.name == "800x400" {
        let viewport = view.update(cx, |view, _, _| view.liked_viewport_for_capture())?;
        wheel(raw, viewport.center(), -18., cx)?;
        let visible = view.update(cx, |view, window, _| {
            view.library_visible_ranks_for_capture(window)
        })?;
        if visible != [0, 1, 2] {
            return Err(io::Error::other(format!(
                "Прокрутка должна частично открыть третью строку: {visible:?}."
            ))
            .into());
        }
        filters::key(raw, "ctrl-a", cx)?;
        record(
            view,
            scene,
            &directory,
            "ctrl-a-partial",
            &[0, 1, 2],
            &before,
            cx,
        )?;
        filters::key(raw, "escape", cx)?;
        record(view, scene, &directory, "partial-cleared", &[], &before, cx)?;
        Some(visible)
    } else {
        None
    };
    let after = view.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    let steps = json!({
        "query": QUERY,
        "unfiltered_tracks": unfiltered["tracks"],
        "filtered_tracks": filtered["tracks"],
        "ctrl_click_ranks": [first],
        "shift_click_ranks": range,
        "focus_before_ctrl_a": focus,
        "ctrl_a_visible_ranks": visible,
        "ctrl_a_ranks_after_partial_scroll": partial,
        "before_playback": before,
        "after_playback": after,
    });
    fs::write(
        directory.join("filtered-selection.json"),
        serde_json::to_vec_pretty(&steps)?,
    )?;
    clear_filter(view, cx)?;
    view.update(cx, |view, window, cx| {
        view.reset_library_location_for_capture(cx);
        view.sample_library_for_capture(sound, window, cx);
    })?;
    wait_projection(view, "", |count| count == 14, cx).await?;
    println!(
        "{}: Ctrl/Shift+Click, Ctrl+A по фильтру, Escape, без команд плеера",
        scene.name
    );
    Ok(())
}

pub(super) fn clear_filter(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let active = view.update(cx, |view, _, _| {
        view.liked_audit_for_capture()["query"] != ""
    })?;
    if active {
        let raw = AnyWindowHandle::from(view);
        filters::activate(raw, filters::SEARCH, cx)?;
        filters::activate(raw, "music-filter-clear", cx)?;
        filters::key(raw, "escape", cx)?;
    }
    Ok(())
}

async fn paused_playback(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<Value> {
    let state = |cx: &mut AsyncApp| {
        view.update(cx, |view, _, cx| {
            view.playback_command_state_for_capture(cx)
        })
    };
    let mut playing = state(cx)?;
    if playing["index"].is_null() {
        let rank = view
            .update(cx, |view, _, _| {
                view.library_rank_of_title_for_capture(super::LOCAL_TRACK)
            })?
            .ok_or_else(|| io::Error::other("Локальная запись для проверки паузы отсутствует."))?;
        view.update(cx, |view, _, cx| {
            view.play_library_row_for_capture(rank, cx)
        })?;
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            playing = state(cx)?;
            if playing["audio_output"] == "null"
                && playing["position"].as_f64().unwrap_or_default() > 0.2
            {
                break;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(format!(
                    "Локальная запись не начала играть с ao=null: {playing}"
                ))
                .into());
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    }
    if playing["paused"] != true {
        filters::activate(view.into(), "player-play", cx)?;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut previous = playing;
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
        let current = state(cx)?;
        if current == previous
            && current["paused"] == true
            && current["audio_output"] == "null"
            && current["index"].is_number()
            && current["position"].as_f64().unwrap_or_default() > 0.0
        {
            return Ok(current);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Плеер не остановился на паузе с ao=null: {current}"
            ))
            .into());
        }
        previous = current;
    }
}

pub(super) async fn filter_matching(
    view: WindowHandle<MainView>,
    query: &str,
    count: usize,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let raw = AnyWindowHandle::from(view);
    filters::activate(raw, filters::SEARCH, cx)?;
    filters::key(raw, "ctrl-a", cx)?;
    for character in query.chars() {
        filters::key(raw, &character.to_string(), cx)?;
    }
    let state = wait_projection(view, query, |tracks| tracks == count, cx).await?;
    filters::key(raw, "escape", cx)?;
    Ok(state)
}

async fn wait_projection(
    view: WindowHandle<MainView>,
    query: &str,
    matches: impl Fn(usize) -> bool,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let raw = AnyWindowHandle::from(view);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
        if state["pending"] == false
            && state["query"] == query
            && state["tracks"]
                .as_u64()
                .is_some_and(|count| matches(count as usize))
        {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Не готова проекция для {query:?}: {state}")).into(),
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

pub(super) fn expose_rows(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    view.update(cx, |view, _, cx| {
        view.reveal_album_rows_for_capture(true, cx)
    })?;
    AnyWindowHandle::from(view).update(cx, |_, window, cx| window.draw(cx).clear(cx))
}

pub(super) fn track_point(
    view: WindowHandle<MainView>,
    rank: usize,
    cx: &mut AsyncApp,
) -> gpui::Result<gpui::Point<gpui::Pixels>> {
    let point = view.update(cx, |view, window, _| {
        let (row, cover) = view.library_track_geometry_for_capture(rank, window)?;
        let viewport = view.liked_viewport_for_capture();
        let top = row.top().max(viewport.top());
        let bottom = row.bottom().min(viewport.bottom());
        let preferred = row.center().y - px(5.);
        let y = if preferred > top && preferred < bottom {
            preferred
        } else {
            (top + bottom) / 2.
        };
        let point = point(cover.right() + px(17.), y);
        (top < bottom && viewport.contains(&point)).then_some(point)
    })?;
    point.ok_or_else(|| io::Error::other(format!("Строка {rank} вне окна для указателя.")).into())
}

fn record(
    view: WindowHandle<MainView>,
    scene: Scene,
    directory: &Path,
    step: &str,
    expected: &[usize],
    before: &Value,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    frame(view, scene, directory, step, cx)?;
    let tree = accessibility(
        view.into(),
        &directory.join(format!("{step}-a11y.json")),
        cx,
    )?;
    let (selected, playback) = view.update(cx, |view, _, cx| {
        (
            view.library_selection_ranks_for_capture(),
            view.playback_command_state_for_capture(cx),
        )
    })?;
    let label = node_label(&tree, COUNT);
    let count = (!expected.is_empty()).then(|| format!("Выбрано: {}", expected.len()));
    let marked = expected.iter().all(|rank| {
        node(&tree, &format!("library-row-{rank}"))
            .is_some_and(|row| row["aria"]["selected"] == true)
    });
    if selected != expected || label != count.as_deref() || !marked || &playback != before {
        return Err(io::Error::other(format!(
            "{step}: строки {selected:?} вместо {expected:?}, счётчик {label:?}, отметки строк {marked}, плеер {before} → {playback}"
        )).into());
    }
    Ok(tree)
}
