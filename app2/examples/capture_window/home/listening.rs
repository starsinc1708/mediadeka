use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, InputEvent as _, KeyUpEvent, Keystroke, WindowHandle};
use mediadeka::MainView;

use super::{
    Scene, activate_control, draw,
    mix::{accessibility_tree, wait_until},
    move_menu_cursor,
};
use crate::sound::{accessibility, activate_accessibility, node, node_label};

const QUEUE_TRIGGER: &str = "home-for-you-queue";
const MODE: &str = "home-mode-select";
const SPACE: &str = "home-space-select";

pub(super) async fn capture(
    id: i64,
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    activate_accessibility(raw, cx)?;
    view.update(cx, |view, window, cx| {
        view.open_home_listening_fixture(id, window, cx)
    })?;
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(15);
    while view.update(cx, |view, _, _| view.playlist_status_for_capture())? != Some(Ok(2)) {
        if Instant::now() > deadline {
            return Err(io::Error::other("Не открылся локальный плейлист из двух дорожек.").into());
        }
        timer.timer(Duration::from_millis(40)).await;
    }
    view.update(cx, |view, _, cx| {
        view.play_playlist_track_for_capture(0, cx)
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, position, playing, _, _, count) =
            view.update(cx, |view, _, cx| view.home_listening_fixture_state(id, cx))?;
        if playing && position > 0.2 && count == 2 {
            break;
        }
        if Instant::now() > deadline {
            return Err(
                io::Error::other("Состояние реального воспроизведения не подтвердилось.").into(),
            );
        }
        timer.timer(Duration::from_millis(40)).await;
    }
    view.update(cx, |view, _, cx| view.seek_home_listening_fixture(cx))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if view.update(cx, |view, _, cx| {
            view.home_listening_fixture_state(id, cx).1
        })? > 2.0
        {
            break;
        }
        if Instant::now() > deadline {
            return Err(io::Error::other("Плеер не подтвердил перемотку тестовой записи.").into());
        }
        timer.timer(Duration::from_millis(40)).await;
    }
    view.update(cx, |view, window, cx| {
        view.pause_home_listening_fixture(cx);
        view.return_home_from_listening_fixture(window, cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let (saved, prior_recent) = loop {
        let (saved, position, playing, fraction, recent, _) =
            view.update(cx, |view, _, cx| view.home_listening_fixture_state(id, cx))?;
        if let Some(saved) = saved
            && !playing
            && saved >= 1_300
            && (saved as f64 / 1_000. - position).abs() < 0.3
            && fraction > 0.15
            && recent > 0
        {
            break (saved, recent);
        }
        if Instant::now() > deadline {
            return Err(io::Error::other("Прогресс паузы не появился в истории главной.").into());
        }
        timer.timer(Duration::from_millis(40)).await;
    };
    draw(
        raw,
        scene,
        Some(&output.join(format!("home-{}-listening.png", scene.name))),
        cx,
    )?;
    accessibility(
        raw,
        &output.join(format!("home-{}-listening-a11y.json", scene.name)),
        cx,
    )?;
    view.update(cx, |view, _, cx| view.pause_home_listening_fixture(cx))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if view.update(cx, |view, _, cx| {
            view.home_listening_fixture_state(id, cx).2
        })? {
            break;
        }
        if Instant::now() > deadline {
            return Err(io::Error::other("Плеер не снялся с паузы.").into());
        }
        timer.timer(Duration::from_millis(40)).await;
    }
    let compact = scene.width == 800.;
    let prior = view.update(cx, |view, _, cx| {
        view.home_listening_playback_for_capture(cx)
    })?;
    activate_control(raw, "home-continue-0", cx)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let offset = loop {
        let (_, position, playing, _, _, count) =
            view.update(cx, |view, _, cx| view.home_listening_fixture_state(id, cx))?;
        let resumed = view.update(cx, |view, _, cx| {
            view.home_listening_playback_for_capture(cx)
        })?;
        if playing
            && resumed["revision"] != prior["revision"]
            && resumed["current_index"] == 0
            && (saved as f64 / 1_000. - position).abs() < 0.5
            && count == 2
        {
            break position;
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Главная не восстановила позицию и очередь: сохранено {saved} мс, позиция {position:.3} с, плеер {resumed}."
            ))
            .into());
        }
        timer.timer(Duration::from_millis(40)).await;
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let (fraction, recent) = loop {
        let (_, _, _, fraction, recent, _) =
            view.update(cx, |view, _, cx| view.home_listening_fixture_state(id, cx))?;
        if recent > prior_recent && fraction > 0.15 {
            break (fraction, recent);
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Журнал не показал восстановленное прослушивание: было {prior_recent}, стало {recent}, прогресс {fraction:.3}."
            ))
            .into());
        }
        timer.timer(Duration::from_millis(40)).await;
    };
    let gpu = raw.update(cx, |_, window, _| {
        window.gpu_specs().map(|gpu| format!("{gpu:?}"))
    })?;
    fs::write(
        output.join(format!("home-{}-listening.json", scene.name)),
        serde_json::to_vec_pretty(&serde_json::json!({
            "saved_ms": saved, "resumed_seconds": offset, "progress_fraction": fraction,
            "recent_history_records": recent, "queue_length": 2, "gpu": gpu,
        }))?,
    )?;
    if compact {
        capture_local_for_you(view, raw, scene, output, cx).await?;
        let origin = view.update(cx, |view, _, _| view.home_for_you_origin_for_capture())?;
        view.update(cx, |view, _, cx| {
            view.set_home_scroll_offset_for_capture((origin - 6.).max(0.), cx)
        })?;
        draw(
            raw,
            scene,
            Some(&output.join(format!("home-{}-for-you.png", scene.name))),
            cx,
        )?;
        let tree = accessibility(
            raw,
            &output.join(format!("home-{}-for-you.json", scene.name)),
            cx,
        )?;
        if node(&tree, "home-for-you").is_none_or(|group| group["aria"]["role"] != "Group")
            || node(&tree, QUEUE_TRIGGER).is_none_or(|button| {
                button["aria"]["label"] != "Очередь · 2" || button["aria"]["expanded"] != false
            })
        {
            return Err(
                io::Error::other("Состояние кнопки «Очередь» на главной недоступно.").into(),
            );
        }
        activate_control(raw, QUEUE_TRIGGER, cx)?;
        if !view.update(cx, |view, _, _| view.home_fixture_queue_open())? {
            return Err(
                io::Error::other("Кнопка «Очередь» в блоке «Для вас» не открыла панель.").into(),
            );
        }
        draw(
            raw,
            scene,
            Some(&output.join(format!("home-{}-for-you-queue.png", scene.name))),
            cx,
        )?;
        accessibility(
            raw,
            &output.join(format!("home-{}-for-you-queue.json", scene.name)),
            cx,
        )?;
        activate_control(raw, "right-panel-tab-queue", cx)?;
        for (tab, marker) in [
            ("right-panel-track", "track"),
            ("right-panel-lyrics", "lyrics"),
        ] {
            let right = Keystroke::parse("right")?;
            raw.update(cx, |_, window, cx| {
                window.dispatch_keystroke(right.clone(), cx);
                window.dispatch_event(KeyUpEvent { keystroke: right }.to_platform_input(), cx);
                window.draw(cx).clear(cx);
            })?;
            draw(
                raw,
                scene,
                Some(&output.join(format!("home-{}-panel-{marker}.png", scene.name))),
                cx,
            )?;
            if node(&accessibility_tree(raw, cx)?, tab).is_none() {
                return Err(
                    io::Error::other(format!("Правая панель не открыла раздел {tab}.")).into(),
                );
            }
        }
        let escape = Keystroke::parse("escape")?;
        raw.update(cx, |_, window, cx| {
            window.dispatch_keystroke(escape.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke: escape }.to_platform_input(), cx);
            window.draw(cx).clear(cx);
        })?;
        let returned = accessibility_tree(raw, cx)?;
        fs::write(
            output.join(format!("home-{}-queue-return.json", scene.name)),
            serde_json::to_vec_pretty(&returned)?,
        )?;
        let focus = returned["gpui_focus"]
            .as_str()
            .and_then(|id| returned["nodes"][id]["element_id"].as_str());
        if node(&returned, "right-panel").is_some() || focus != Some("Name(\"home-for-you-queue\")")
        {
            return Err(io::Error::other(format!(
                "Escape не вернул фокус кнопке очереди на главной: {focus:?}."
            ))
            .into());
        }
    }
    Ok(())
}

async fn capture_local_for_you(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let player = |cx: &mut AsyncApp| {
        view.update(cx, |view, _, cx| {
            view.home_listening_playback_for_capture(cx)
        })
    };
    let before = player(cx)?;
    draw(raw, scene, None, cx)?;
    activate_control(raw, SPACE, cx)?;
    draw(raw, scene, None, cx)?;
    move_menu_cursor(raw, "down", 1, cx)?;
    wait_until(
        raw,
        cx,
        "Локальный обзор с тестовой музыкой",
        |tree, _| {
            (node_label(tree, SPACE) == Some("Пространство · На компьютере")
                && node_label(tree, MODE) == Some("Режим главной · Обзор"))
            .then_some(())
        },
    )
    .await?;
    let overview = scope_frame(raw, scene, output, "local-overview", cx)?;
    if node_label(&overview, "home-title") != Some("Главная")
        || node(&overview, "home-for-you").is_some()
        || node(&overview, "refresh").is_some()
    {
        return Err(io::Error::other("Локальный обзор смешан с персональной лентой.").into());
    }
    activate_control(raw, MODE, cx)?;
    let menu = scope_frame(raw, scene, output, "local-modes", cx)?;
    if !local_for_you_offered(&menu) {
        return Err(io::Error::other(
            "Локальная музыка должна разрешать «Для вас», но не «Главную площадки».",
        )
        .into());
    }
    move_menu_cursor(raw, "down", 1, cx)?;
    let selected = scope_frame(raw, scene, output, "local-for-you", cx)?;
    let after = player(cx)?;
    if before["playing"] != true
        || before["length"] != 2
        || before["current_index"] != 0
        || before != after
    {
        return Err(io::Error::other("Смена режима прервала тестовое воспроизведение.").into());
    }
    let feeds = view.update(cx, |view, _, _| view.combined_home_semantics_for_capture())?;
    if node_label(&selected, SPACE) != Some("Пространство · На компьютере")
        || node_label(&selected, MODE) != Some("Режим главной · Для вас")
        || node_label(&selected, "home-title") != Some("Для вас")
        || selected["gpui_focus"]
            .as_str()
            .is_none_or(|id| selected["nodes"][id]["element_id"] != "Name(\"home-mode-select\")")
        || node(&selected, "home-personalization-toggle")
            .is_none_or(|control| control["aria"]["role"] != "Switch")
        || node(&selected, "home-mode-menu").is_some()
    {
        return Err(io::Error::other("Не открыт локальный «Для вас» с фокусом на режиме.").into());
    }
    if node(&selected, "home-yandex-wave").is_some()
        || node(&selected, "home-for-you-collections-title").is_some()
        || node(&selected, "refresh").is_some()
        || feeds["visible"]
            .as_array()
            .is_none_or(|sources| !sources.is_empty())
    {
        return Err(
            io::Error::other("В локальном режиме «Для вас» появилась чужая витрина.").into(),
        );
    }
    wait_until(
        raw,
        cx,
        "Локальные снимки из измеренной истории",
        |tree, _| {
            let daily = node(tree, "home-daily-mix-preview-track-0");
            let recent = node(tree, "home-recent-mix-preview-track-0");
            let repeat = node_label(tree, "home-repeat-mix-preview-track-0");
            let forgotten = node_label(tree, "home-forgotten-mix-preview-track-0");
            (daily.is_some_and(|item| item["aria"]["role"] == "ListItem")
                && recent.is_some_and(|item| {
                    item["aria"]["role"] == "ListItem"
                        && item["aria"]["label"]
                            .as_str()
                            .is_some_and(|label| label.contains("Добавлено"))
                })
                && repeat.is_some_and(|label| {
                    label.contains("2 прослушивания") && label.contains("не менее чем наполовину")
                })
                && forgotten.is_some_and(|label| {
                    label.contains("Архивная запись")
                        && label.contains("Нравится · последнее измеренное прослушивание:")
                })
                && node(tree, "home-forgotten-mix-preview-track-1").is_none())
            .then_some(())
        },
    )
    .await?;
    let extent = view.update(cx, |view, _, _| view.home_scroll_extent_for_capture())?;
    view.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(extent * 0.75, cx)
    })?;
    scope_frame(raw, scene, output, "local-snapshots", cx)?;
    fs::write(
        output.join(format!("home-{}-local-mode-playback.json", scene.name)),
        serde_json::to_vec_pretty(&serde_json::json!({
            "before": before, "after": after, "feeds": feeds,
        }))?,
    )?;
    Ok(())
}

fn local_for_you_offered(tree: &serde_json::Value) -> bool {
    let menu_item_has_click = |id| {
        node(tree, id).is_some_and(|item| {
            item["aria"]["role"] == "MenuItem"
                && item["aria"]["on_action"]
                    .as_array()
                    .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
        })
    };
    node(tree, "home-mode-menu").is_some_and(|menu| menu["aria"]["role"] == "Menu")
        && node(tree, "home-mode-overview").is_some_and(|item| item["aria"]["selected"] == true)
        && menu_item_has_click("home-mode-for-you")
        && node(tree, "home-mode-service").is_some_and(|item| {
            item["aria"]["role"] == "MenuItem"
                && item["aria"]["description"] == "Главная площадки недоступна"
                && !menu_item_has_click("home-mode-service")
        })
}

#[cfg(test)]
#[test]
fn local_mode_menu_exposes_for_you_but_not_service_activation() {
    let mut tree = serde_json::json!({"nodes": {
        "a": {"element_id": "Name(\"home-mode-menu\")", "aria": {"role": "Menu"}},
        "b": {"element_id": "Name(\"home-mode-overview\")", "aria": {"selected": true}},
        "c": {"element_id": "Name(\"home-mode-service\")", "aria": {
            "role": "MenuItem", "description": "Главная площадки недоступна"
        }},
        "d": {"element_id": "Name(\"home-mode-for-you\")", "aria": {
            "role": "MenuItem", "on_action": ["Click"]
        }}
    }});
    assert!(local_for_you_offered(&tree));
    tree["nodes"]["c"]["aria"]["on_action"] = serde_json::json!(["Click"]);
    assert!(!local_for_you_offered(&tree));
    tree["nodes"]["c"]["aria"]["on_action"] = serde_json::Value::Null;
    tree["nodes"]["d"]["aria"]["on_action"] = serde_json::Value::Null;
    assert!(!local_for_you_offered(&tree));
}

fn scope_frame(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<serde_json::Value> {
    let path = output.join(format!("home-{}-{name}", scene.name));
    draw(raw, scene, Some(&path.with_extension("png")), cx)?;
    accessibility(raw, &path.with_extension("json"), cx)
}
