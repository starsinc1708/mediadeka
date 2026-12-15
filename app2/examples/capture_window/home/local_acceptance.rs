use std::{fs, io, path::Path};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, WindowHandle};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{
    Scene, activate_control, draw, focus_control,
    mix::{activate_element, frame, wait_until},
    move_menu_cursor,
};
use crate::{
    login_ux::key,
    sound::{activate_accessibility, node, node_label},
};

const TOGGLE: &str = "home-personalization-toggle";
const SPACE: &str = "home-space-select";
const MODE: &str = "home-mode-select";
const WAVE: &str = "home-general-wave";
const MIX: &str = "home-build-mix";
const STATUS: &str = "home-mix-status";
const TRACK_MENU: &str = r#"NamedInteger("playlist-row-menu", 0)"#;
const TRACK_LIKE: &str = r#"NamedInteger("playlist-like", 0)"#;
const WAVE_EXHAUSTED: &str = "Для локальной волны пока нет новых треков.";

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
        view.start_local_guest_for_capture(window, cx)
    })?;
    draw(raw, scene, None, cx)?;
    activate_control(raw, "home-playlists", cx)?;
    let playlist = format!("local-playlist-{id}");
    wait_until(
        raw,
        cx,
        "Индекс локального плейлиста",
        |tree, _| node(tree, &playlist).is_some().then_some(()),
    )
    .await?;
    activate_control(raw, &playlist, cx)?;
    wait_until(
        raw,
        cx,
        "Меню локального трека",
        |tree, _| {
            tree["nodes"]
                .as_object()?
                .values()
                .any(|entry| entry["element_id"] == TRACK_MENU)
                .then_some(())
        },
    )
    .await?;
    activate_element(raw, TRACK_MENU, cx)?;
    let menu = frame(raw, scene, output, "local-track-menu", cx)?;
    if !node(&menu, "playlist-menu").is_some_and(|entry| entry["aria"]["role"] == "Menu")
        || node(&menu, "library-track-like-destinations").is_none()
        || node(&menu, "track-radio-action").is_some()
        || node(&menu, "track-similar-action").is_some()
    {
        return Err(io::Error::other(
            "У записи без исполнителя доступны лайки без радио и похожих треков.",
        )
        .into());
    }
    key(raw, "escape", cx)?;
    check_direct_local_like(raw, scene, output, cx).await?;
    activate_control(raw, "home-page", cx)?;
    wait_until(
        raw,
        cx,
        "Обзор локальной медиатеки",
        |tree, _| (node_label(tree, MODE) == Some("Режим главной · Обзор")).then_some(()),
    )
    .await?;
    activate_control(raw, SPACE, cx)?;
    draw(raw, scene, None, cx)?;
    move_menu_cursor(raw, "down", 1, cx)?;
    wait_until(
        raw,
        cx,
        "Локальное пространство",
        |tree, _| {
            (node_label(tree, SPACE) == Some("Источники музыки · На компьютере")).then_some(())
        },
    )
    .await?;
    activate_control(raw, MODE, cx)?;
    draw(raw, scene, None, cx)?;
    move_menu_cursor(raw, "down", 1, cx)?;
    wait_until(
        raw,
        cx,
        "Рассчитанные локальные подборки",
        |tree, _| personal_shelves(tree).then_some(()),
    )
    .await?;
    frame(raw, scene, output, "local-enabled", cx)?;

    let before = view.update(cx, |view, _, cx| {
        view.home_listening_playback_for_capture(cx)
    })?;
    activate_control(raw, TOGGLE, cx)?;
    wait_until(
        raw,
        cx,
        "Отключение персонализации",
        |tree, _| {
            (toggle_ready(tree, "False")
                && node(tree, "home-recent-mix-preview-track-0").is_some()
                && [
                    "home-daily-mix",
                    "home-repeat-mix",
                    "home-forgotten-mix",
                    WAVE,
                ]
                .iter()
                .all(|id| node(tree, id).is_none()))
            .then_some(())
        },
    )
    .await?;
    let disabled = view.update(cx, |view, _, cx| {
        view.home_listening_playback_for_capture(cx)
    })?;
    if before["length"] != 0 || disabled != before {
        return Err(io::Error::other("Переключатель изменил тестовую очередь.").into());
    }
    let profile = std::env::var_os("MEDIADEKA_PROFILE_DIR")
        .ok_or_else(|| io::Error::other("Нет тестового профиля."))?;
    let preference: Value = serde_json::from_slice(&fs::read(
        Path::new(&profile).join("home-personalization.json"),
    )?)?;
    if preference["enabled"] != false {
        return Err(io::Error::other("Отключение персонализации не сохранено.").into());
    }
    frame(raw, scene, output, "local-disabled", cx)?;

    activate_control(raw, "home-history", cx)?;
    wait_until(raw, cx, "Локальный журнал", |tree, _| {
        node(tree, "history-stats-tab").is_some().then_some(())
    })
    .await?;
    activate_control(raw, "history-stats-tab", cx)?;
    let statistics = wait_until(
        raw,
        cx,
        "15 секунд за два прослушивания",
        |tree, _| {
            (node_label(tree, "history-stats-period-change")
                == Some("К предыдущему периоду: +15 с · +2 прослушивания")
                && node_label(tree, "history-stats-tracks-1")
                    == Some("1. Локальная запись, 2 прослушивания, 15 с")
                && node(tree, "history-stats-tracks-2").is_none()
                && node_label(tree, "history-stats-coverage")
                    .is_some_and(|label| label.starts_with("Время измеряется с ")))
            .then_some(())
        },
    )
    .await;
    frame(raw, scene, output, "local-measured-statistics", cx)?;
    statistics?;

    activate_control(raw, "home-page", cx)?;
    wait_until(
        raw,
        cx,
        "Возврат к отключённой персонализации",
        |tree, _| toggle_ready(tree, "False").then_some(()),
    )
    .await?;
    activate_control(raw, TOGGLE, cx)?;
    let ready = wait_until(
        raw,
        cx,
        "Локальная волна доступна",
        |tree, _| {
            (toggle_ready(tree, "True")
                && personal_shelves(tree)
                && node_label(tree, WAVE) == Some("Локальная волна"))
            .then_some(())
        },
    )
    .await;
    if let Err(error) = ready {
        frame(raw, scene, output, "local-wave-unavailable", cx)?;
        return Err(error);
    }
    activate_control(raw, WAVE, cx)?;
    let position = wait_until(
        raw,
        cx,
        "Воспроизведение локальной волны",
        |tree, _| {
            let position = node(tree, "player-progress")?["aria"]["numeric_value"].as_f64()?;
            let title = node_label(tree, "player-track")?;
            (node(tree, "right-panel-close").is_some()
                && (title == "Локальная запись" || title.starts_with("Архивная запись"))
                && position > 0.1)
                .then_some(position)
        },
    )
    .await;
    frame(raw, scene, output, "local-wave-playing", cx)?;
    let position = position?;
    let wave = view.update(cx, |view, _, cx| {
        view.home_listening_playback_for_capture(cx)
    })?;
    let sound = view
        .update(cx, |view, _, cx| view.sound_state_for_capture(cx))?
        .ok_or_else(|| io::Error::other("Нет данных об аудиовыходе."))?;
    if sound["audio_output"] != "null" {
        return Err(io::Error::other("Ожидался изолированный аудиовыход null.").into());
    }
    let wave_queue = view.update(cx, |view, _, cx| view.home_mix_queue_for_capture(cx))?;
    if wave["playing"] != true
        || wave["length"] != 2
        || !wave_queue.is_some_and(|snapshot| {
            snapshot["queue"].as_array().is_some_and(|entries| {
                entries.len() == 2
                    && entries.iter().all(|entry| {
                        entry["recording"].is_null()
                            && entry["origins"].as_array().is_some_and(Vec::is_empty)
                    })
                    && entries
                        .iter()
                        .any(|entry| entry["title"] == "Локальная запись")
                    && entries.iter().any(|entry| {
                        entry["title"]
                            .as_str()
                            .is_some_and(|title| title.starts_with("Архивная запись"))
                    })
            })
        })
    {
        return Err(io::Error::other("Локальная волна не играет обе тестовые записи.").into());
    }
    activate_control(raw, "right-panel-close", cx)?;
    wait_until(
        raw,
        cx,
        "Возврат к главной после закрытия очереди",
        |tree, _| {
            (node(tree, "right-panel-close").is_none() && node(tree, "player-lyrics").is_some())
                .then_some(())
        },
    )
    .await?;
    activate_control(raw, "player-lyrics", cx)?;
    wait_until(
        raw,
        cx,
        "Текст песни из нижнего плеера",
        |tree, _| {
            (node(tree, "playback-lyrics").is_some()
                && node_label(tree, "lyrics-line-0")
                    .is_some_and(|label| label.contains("Тихий вечер за окном")))
            .then_some(())
        },
    )
    .await?;
    let lyrics = frame(raw, scene, output, "local-player-lyrics", cx)?;
    key(raw, "escape", cx)?;
    let closed = frame(raw, scene, output, "local-player-lyrics-closed", cx)?;
    let focus_returned = closed["gpui_focus"]
        .as_str()
        .is_some_and(|id| closed["nodes"][id]["element_id"] == "Name(\"player-lyrics\")");
    let after_lyrics = view.update(cx, |view, _, cx| {
        view.home_listening_playback_for_capture(cx)
    })?;
    if node(&closed, "playback-lyrics").is_some()
        || !focus_returned
        || node_label(&lyrics, "player-track") != node_label(&closed, "player-track")
        || after_lyrics != wave
    {
        return Err(io::Error::other("Текст песни изменил очередь или не вернул фокус.").into());
    }
    let exhausted = wait_until(raw, cx, WAVE_EXHAUSTED, |tree, _| {
        (node_label(tree, STATUS) == Some(WAVE_EXHAUSTED)).then_some(())
    })
    .await;
    let notice_frame = frame(raw, scene, output, "local-wave-exhausted", cx)?;
    exhausted?;
    let notice = check_wave_notice(
        view,
        &notice_frame,
        &output.join("local-wave-exhausted-geometry.json"),
        [MIX, WAVE],
        "player-lyrics",
        cx,
    )?;
    let overview_notice = if scene.width == 800. && scene.dpi == 96 {
        Some(capture_overview_notice(view, raw, scene, output, cx).await?)
    } else {
        None
    };
    let gpu = raw.update(cx, |_, window, _| {
        window.gpu_specs().map(|gpu| format!("{gpu:?}"))
    })?;
    fs::write(
        output.join("local-acceptance.json"),
        serde_json::to_vec_pretty(&json!({
            "gpu": gpu,
            "viewport_dip": [scene.width, scene.height],
            "dpi": scene.dpi,
            "audio_output": sound["audio_output"],
            "disabled_persisted": preference,
            "queue_before": before,
            "queue_when_disabled": disabled,
            "measured_ms": 15000,
            "measured_plays": 2,
            "track_radio_available": false,
            "wave_queue": wave,
            "wave_position_seconds": position,
            "lyrics_returned_focus": focus_returned,
            "queue_after_lyrics": after_lyrics,
            "wave_exhausted_status": WAVE_EXHAUSTED,
            "wave_notice": notice,
            "overview_wave_notice": overview_notice,
        }))?,
    )?;
    Ok(())
}

async fn capture_overview_notice(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    activate_control(raw, SPACE, cx)?;
    draw(raw, scene, None, cx)?;
    move_menu_cursor(raw, "up", 1, cx)?;
    wait_until(
        raw,
        cx,
        "Редакционный обзор с локальной волной",
        |tree, _| {
            (node_label(tree, SPACE) == Some("Источники музыки · Вся музыка")
                && node_label(tree, MODE) == Some("Режим главной · Обзор")
                && node(tree, "home-editorial-wave").is_some()
                && node(tree, WAVE).is_some())
            .then_some(())
        },
    )
    .await?;
    activate_control(raw, WAVE, cx)?;
    wait_until(
        raw,
        cx,
        "Очередь локальной волны из Обзора",
        |tree, _| node(tree, "right-panel-close").is_some().then_some(()),
    )
    .await?;
    activate_control(raw, "right-panel-close", cx)?;
    wait_until(
        raw,
        cx,
        "Возврат к волне в Обзоре",
        |tree, _| {
            (node(tree, "right-panel-close").is_none() && node(tree, WAVE).is_some()).then_some(())
        },
    )
    .await?;
    focus_control(raw, WAVE, cx)?;
    let exhausted = wait_until(
        raw,
        cx,
        "Исчерпание локальной волны в Обзоре",
        |tree, _| (node_label(tree, STATUS) == Some(WAVE_EXHAUSTED)).then_some(()),
    )
    .await;
    let tree = frame(raw, scene, output, "local-overview-wave-exhausted", cx)?;
    exhausted?;
    check_wave_notice(
        view,
        &tree,
        &output.join("local-overview-wave-exhausted-geometry.json"),
        [WAVE, "home-open-for-you"],
        WAVE,
        cx,
    )
}

fn check_wave_notice(
    view: WindowHandle<MainView>,
    tree: &Value,
    report_path: &Path,
    expected_controls: [&str; 2],
    expected_focus: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let (geometry, scroll) = view.update(cx, |view, window, _| {
        (
            view.home_mix_status_geometry_for_capture(window),
            view.home_scroll_offset_for_capture(),
        )
    })?;
    let fully_visible = geometry.is_some_and(|(text, clip)| {
        text.size.width > gpui::px(0.)
            && text.size.height > gpui::px(0.)
            && text.left() >= clip.left()
            && text.top() >= clip.top()
            && text.right() <= clip.right()
            && text.bottom() <= clip.bottom()
    });
    let rect = |bounds: Bounds<Pixels>| {
        [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()].map(f32::from)
    };
    let count = tree["nodes"].as_object().map_or(0, |nodes| {
        nodes
            .values()
            .filter(|item| item["aria"]["label"] == WAVE_EXHAUSTED)
            .count()
    });
    let is_status = node(tree, STATUS).is_some_and(|node| node["aria"]["role"] == "Status");
    let focus = tree["gpui_focus"]
        .as_str()
        .and_then(|id| tree["nodes"][id]["element_id"].as_str());
    let controls = expected_controls.map(|id| {
        node(tree, id).is_some_and(|node| {
            node["aria"]["role"] == "Button"
                && node["aria"]["on_action"]
                    .as_array()
                    .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
        })
    });
    let expected_focus = format!("Name({expected_focus:?})");
    let report = json!({
        "text_bounds_dip": geometry.map(|(text, _)| rect(text)),
        "first_viewport_dip": geometry.map(|(_, clip)| rect(clip)),
        "fully_visible": fully_visible,
        "scroll_dip": scroll,
        "status_count": count,
        "status_role": is_status,
        "focus": focus,
        "action_ids": expected_controls,
        "actions_available": controls,
    });
    fs::write(report_path, serde_json::to_vec_pretty(&report)?)?;
    if !fully_visible
        || scroll.abs() >= 0.5
        || count != 1
        || !is_status
        || focus != Some(expected_focus.as_str())
        || controls != [true, true]
    {
        return Err(io::Error::other(format!(
            "Сообщение волны не прошло проверку первого экрана: {report}"
        ))
        .into());
    }
    Ok(report)
}

async fn check_direct_local_like(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let wait_action = |tree: &Value, label: &str| {
        let control = tree["nodes"]
            .as_object()?
            .values()
            .find(|item| item["element_id"] == TRACK_LIKE)?;
        (control["aria"]["label"] == label && node(tree, "like-destinations-menu").is_none())
            .then_some(())
    };
    wait_until(
        raw,
        cx,
        "локальное назначение лайка",
        |tree, _| wait_action(tree, "Добавить в избранное"),
    )
    .await?;
    activate_element(raw, TRACK_LIKE, cx)?;
    wait_until(
        raw,
        cx,
        "локальный лайк сохранён",
        |tree, _| wait_action(tree, "Убрать из избранного"),
    )
    .await?;
    frame(raw, scene, output, "local-track-direct-like", cx)?;
    activate_element(raw, TRACK_LIKE, cx)?;
    wait_until(
        raw,
        cx,
        "локальный лайк снят",
        |tree, _| wait_action(tree, "Добавить в избранное"),
    )
    .await?;
    frame(raw, scene, output, "local-track-direct-unlike", cx)?;
    Ok(())
}

fn personal_shelves(tree: &Value) -> bool {
    ["daily", "recent", "repeat", "forgotten"]
        .iter()
        .all(|slot| node(tree, &format!("home-{slot}-mix-preview-track-0")).is_some())
}

fn toggle_ready(tree: &Value, value: &str) -> bool {
    node(tree, TOGGLE).is_some_and(|control| {
        let aria = &control["aria"];
        aria["role"] == "Switch"
            && aria["toggled"] == value
            && aria["disabled"] != true
            && aria["on_action"]
                .as_array()
                .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
    })
}
