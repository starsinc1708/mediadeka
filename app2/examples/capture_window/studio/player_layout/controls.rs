use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, WindowHandle, point, px};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::super::super::render_image;
use super::super::{
    QUEUE_BUTTON, QUEUE_LIST, Scene,
    control_feedback::{events, mouse_down, mouse_move, mouse_up},
    focus, focused, frame, key, named, node, node_label, press, require, settle_panel, snapshot,
    sound, wait,
};

const PLAY: &str = "player-play";
const SEEK: &str = "player-progress";
const QUALITY: &str = "player-sound-details";
const QUALITY_PANEL: &str = "player-sound-popover";
const SEEK_FRACTION: f32 = 0.72;
type MeasuredLayout = (
    Bounds<Pixels>,
    [Bounds<Pixels>; 3],
    Bounds<Pixels>,
    Option<f64>,
);

pub(in super::super) async fn verify(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    let wide_rail = scene.name == "1200x800-wide-rail";
    if wide_rail {
        focus(raw, &named("navigation-toggle"), cx)?;
        for _ in 0..10 {
            key(raw, "right", cx)?;
        }
    }
    let idle = frame(raw, scene, output, "player-idle", cx)?;
    let (idle_body, idle_zones, _, _) = layout(window, cx)?;
    let idle_artwork = super::artwork_extent(window, cx)?;
    let [inset, rail, height, ..] = window.update(cx, |view, window, _| {
        view.fluid_glass_geometry_for_capture(window)
    })?;
    if wide_rail {
        require(
            rail >= 319. && f32::from(idle_zones[0].size.width) >= idle_artwork[2] + 108.,
            &format!(
                "При широкой навигации метаданные должны сохранить место для подписи. Рейл {rail}, левая зона {:?}, обложка {idle_artwork:?}.",
                rect(idle_zones[0]),
            ),
        )?;
    }
    let expected_body = [
        inset + rail,
        scene.height - inset - height,
        scene.width - inset,
        scene.height - inset,
    ];
    let (track, title) = idle["nodes"]
        .as_object()
        .and_then(|nodes| {
            nodes.values().find_map(|row| {
                let id = row["element_id"].as_str()?;
                let (title, _) = row["aria"]["label"]
                    .as_str()?
                    .strip_prefix("Слушать · ")?
                    .split_once(" · ")?;
                id.starts_with("Name(\"library-row-").then_some((id, title))
            })
        })
        .ok_or_else(|| io::Error::other("В медиатеке нет видимой строки локального WAV."))?;
    press(raw, track, cx)?;
    sound(window, title, cx).await?;
    press(raw, &named(PLAY), cx)?;
    wait(cx, "libmpv поставил WAV на паузу", |cx| {
        Ok((node_label(&snapshot(raw, cx)?, PLAY) == Some("Воспроизвести")).then_some(()))
    })
    .await?;
    let playing = frame(raw, scene, output, "player-paused", cx)?;
    let duration = node(&playing, SEEK)
        .and_then(|node| node["aria"]["max_numeric_value"].as_f64())
        .filter(|duration| *duration > 0.)
        .ok_or_else(|| io::Error::other("Длительность WAV отсутствует в ползунке."))?;
    let (active_body, active_zones, seek, _) = layout(window, cx)?;
    let cover = super::artwork_extent(window, cx)?;
    let [cover_left, cover_top, cover_width, cover_height] = cover;
    press(raw, &named(QUEUE_BUTTON), cx)?;
    settle_panel(raw, scene, cx).await?;
    let queue = frame(raw, scene, output, "player-queue-open", cx)?;
    let (queue_body, queue_zones, _, _) = layout(window, cx)?;
    require(
        rect(active_body)
            .into_iter()
            .zip(expected_body)
            .all(|(actual, expected)| (actual - expected).abs() <= 0.5)
            && idle_body == active_body
            && queue_body == active_body
            && active_zones[0].left() >= active_body.left()
            && active_zones[2].right() <= active_body.right()
            && cover_width > 0.
            && (cover_width - cover_height).abs() <= 0.5
            && px(cover_left) >= active_body.left()
            && px(cover_top) >= active_body.top()
            && px(cover_left + cover_width) <= active_zones[0].right()
            && px(cover_top + cover_height) <= active_body.bottom(),
        &format!(
            "Плеер должен начинаться после меню (границы {:?}, ожидались {expected_body:?}), квадратная обложка {cover:?} должна помещаться в его левой зоне.",
            rect(active_body),
        ),
    )?;
    require(
        node(&queue, QUEUE_LIST).is_some()
            && [idle_zones, active_zones, queue_zones]
                .iter()
                .all(|zones| in_order(*zones) && zones[1] == active_zones[1])
            && (wide_rail
                || (f32::from(active_zones[1].center().x) - scene.width * 0.5).abs() <= 1.),
        "Три зоны плеера должны сохранять центр при появлении метаданных и открытии очереди.",
    )?;
    key(raw, "escape", cx)?;

    press(raw, &named(QUALITY), cx)?;
    settle_panel(raw, scene, cx).await?;
    let quality = frame(raw, scene, output, "player-sound-popover", cx)?;
    require(
        node_label(&quality, QUALITY_PANEL) == Some("Качество звука")
            && focused(&quality) == Some(named(QUALITY_PANEL).as_str()),
        "Кнопка качества должна открыть доступный popover и перенести фокус.",
    )?;
    let field = |id| node(&quality, id).and_then(|node| node["aria"]["value"].as_str());
    require(
        field("player-sound-collection") == Some("Локальная коллекция")
            && field("player-sound-audio-source") == Some("Локальный файл")
            && field("player-sound-actual-quality")
                .is_some_and(|quality| quality.starts_with("PCM"))
            && field("player-sound-engine") == Some("libmpv"),
        "Панель качества должна разделять исходную коллекцию, фактический источник, измеренный формат и движок.",
    )?;
    key(raw, "escape", cx)?;
    let restored = snapshot(raw, cx)?;
    require(
        node(&restored, QUALITY_PANEL).is_none()
            && focused(&restored) == Some(named(QUALITY).as_str()),
        "Escape должен закрыть popover и вернуть фокус кнопке качества.",
    )?;
    press(raw, &named(QUALITY), cx)?;
    settle_panel(raw, scene, cx).await?;
    press(raw, &named("player-choose-audio-source"), cx)?;
    wait(cx, "открыт список источников", |cx| {
        let view = snapshot(raw, cx)?;
        Ok(node_label(&view, "player-audio-source-0")
            .is_some_and(|label| label.starts_with("Локальный файл"))
            .then_some(()))
    })
    .await?;
    frame(raw, scene, output, "player-audio-source-picker", cx)?;
    let before_source_change = seek_value(&snapshot(raw, cx)?).unwrap_or_default();
    press(raw, &named("player-audio-source-0"), cx)?;
    wait(
        cx,
        "источник открыт на прежней позиции и на паузе",
        |cx| {
            let sound = window.update(cx, |view, _, cx| view.sound_state_for_capture(cx))?;
            let is_selected = sound.is_some_and(|sound| {
                sound["source"] == "Локальный файл"
                    && sound["playback_mode"] == "internal"
                    && sound["time_to_sound_ms"].is_null()
                    && sound["position"]
                        .as_f64()
                        .is_some_and(|position| (position - before_source_change).abs() < 0.25)
            });
            let view = snapshot(raw, cx)?;
            Ok((is_selected && node_label(&view, PLAY) == Some("Воспроизвести")).then_some(()))
        },
    )
    .await?;
    press(raw, &named(QUEUE_BUTTON), cx)?;
    focus(raw, &named("right-panel-tab-queue"), cx)?;
    key(raw, "right", cx)?;
    settle_panel(raw, scene, cx).await?;
    let inspector = frame(raw, scene, output, "player-track-inspector", cx)?;
    require(
        node(&inspector, "track-panel-sound-details").is_some()
            && node_label(&inspector, "player-track") == Some(title),
        "Инспектор должен показать ту же запись и её подтверждённый источник.",
    )?;
    key(raw, "escape", cx)?;
    require(
        focused(&snapshot(raw, cx)?) == Some(named(QUEUE_BUTTON).as_str()),
        "Фокус должен вернуться кнопке панели плеера.",
    )?;

    let cursor = point(
        seek.left() + seek.size.width * SEEK_FRACTION,
        seek.center().y,
    );
    let expected = f64::from(SEEK_FRACTION) * duration;
    let before_seek = window.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    let before_hover = seek_value(&snapshot(raw, cx)?)
        .ok_or_else(|| io::Error::other("У ползунка отсутствует текущая позиция."))?;
    events(raw, [mouse_move(cursor, false)], cx)?;
    let hover = frame(raw, scene, output, "player-seek-preview", cx)?;
    let preview = layout(window, cx)?.3;
    require(
        seek.size.height >= px(22.)
            && preview.is_some_and(|seconds| (seconds - expected).abs() < 0.75)
            && seek_value(&hover) == Some(before_hover),
        "Наведение должно показать цель перемотки, сохранив текущую позицию.",
    )?;
    events(raw, [mouse_down(cursor)], cx)?;
    let held = frame(raw, scene, output, "player-seek-pressed", cx)?;
    let held_state = window.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    let outside = point(cursor.x, seek.top() - px(25.));
    events(raw, [mouse_move(outside, true), mouse_up(outside)], cx)?;
    let canceled = frame(raw, scene, output, "player-seek-release-outside", cx)?;
    let canceled_state = window.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    require(
        seek_value(&held) == Some(before_hover)
            && seek_value(&canceled) == Some(before_hover)
            && held_state == before_seek
            && canceled_state == before_seek
            && layout(window, cx)?.3.is_none(),
        "Нажатие и отпускание за пределами ползунка не должны послать Seek или оставить предпросмотр.",
    )?;
    events(raw, [mouse_move(cursor, false)], cx)?;
    events(raw, [mouse_down(cursor), mouse_up(cursor)], cx)?;
    let clicked = wait(cx, "перемотка мышью", |cx| {
        Ok(seek_value(&snapshot(raw, cx)?).filter(|position| (position - expected).abs() < 0.75))
    })
    .await?;
    let clicked_state = window.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    events(
        raw,
        [mouse_move(point(px(scene.width * 0.5), px(80.)), false)],
        cx,
    )?;
    focus(raw, &named(SEEK), cx)?;
    key(raw, "left", cx)?;
    let keyboard = wait(cx, "перемотка стрелкой", |cx| {
        Ok(seek_value(&snapshot(raw, cx)?)
            .filter(|position| (*position - (clicked - 5.)).abs() < 0.5))
    })
    .await?;
    let keyboard_tree = frame(raw, scene, output, "player-seek-keyboard", cx)?;
    let keyboard_state = window.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    let commands = |state: &Value| state["commands"].as_u64();
    require(
        layout(window, cx)?.3.is_none()
            && focused(&keyboard_tree) == Some(named(SEEK).as_str())
            && matches!(
                (commands(&before_seek), commands(&clicked_state), commands(&keyboard_state)),
                (Some(initial), Some(mouse), Some(keyboard))
                    if mouse == initial.wrapping_add(1) && keyboard == mouse.wrapping_add(1)
            )
            && keyboard_state["track"] == before_seek["track"]
            && keyboard_state["queue_revision"] == before_seek["queue_revision"]
            && keyboard_state["paused"] == true,
        "Клик и стрелка должны отправить по одному Seek, сохранить фокус и оставить трек на паузе.",
    )?;

    // Keep the shader phase fixed across timing samples.
    window.update(cx, |view, _, cx| {
        view.sample_fluid_glass_for_capture(Duration::from_millis(1200), cx);
    })?;
    let timing = timing(window, scene, cx)?;
    fs::write(
        output.join("player-layout.json"),
        serde_json::to_vec_pretty(&json!({
            "client_dip": [scene.width, scene.height],
            "dpi": scene.dpi,
            "workspace_body_dip": rect(active_body),
            "expected_workspace_body_dip": expected_body,
            "rail_width_dip": rail,
            "idle_artwork": idle_artwork,
            "artwork_origin_size_dip": cover,
            "zones": {
                "idle": idle_zones.map(rect),
                "with_track": active_zones.map(rect),
                "with_queue": queue_zones.map(rect),
            },
            "seek": {
                "bounds_dip": rect(seek),
                "preview": preview,
                "initial": before_seek,
                "held": held_state,
                "released_outside": canceled_state,
                "mouse": clicked,
                "after_click": clicked_state,
                "keyboard": keyboard,
                "after_keyboard": keyboard_state,
            },
            "quality_focus_restored": true,
            "inspector_focus_restored": true,
            "timing": timing,
        }))?,
    )?;
    println!(
        "{}: player draw submit median {:.2} ms, full draw + readback median {:.2} ms",
        scene.name,
        timing["draw_submit_median_ms"].as_f64().unwrap_or_default(),
        timing["capture_median_ms"].as_f64().unwrap_or_default(),
    );
    Ok(())
}

/// Separates the scene/submit half from the readback half. The capture value
/// is the full native frame cost that acceptance reports elsewhere.
fn timing(window: WindowHandle<MainView>, scene: Scene, cx: &mut AsyncApp) -> gpui::Result<Value> {
    let raw = AnyWindowHandle::from(window);
    let mut draw = Vec::with_capacity(12);
    let mut capture = Vec::with_capacity(12);
    for _ in 0..12 {
        let started = Instant::now();
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        draw.push(started.elapsed().as_secs_f64() * 1000.);
        let started = Instant::now();
        let _ = render_image(raw, scene, cx)?;
        capture.push(started.elapsed().as_secs_f64() * 1000.);
    }
    draw.sort_by(f64::total_cmp);
    capture.sort_by(f64::total_cmp);
    let median = |samples: &[f64]| (samples[5] + samples[6]) * 0.5;
    Ok(json!({
        "samples": 12,
        "timing": "window.draw submit vs window.draw + D3D11 render_to_image readback",
        "draw_submit_median_ms": median(&draw),
        "capture_median_ms": median(&capture),
    }))
}

fn layout(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<MeasuredLayout> {
    window.update(cx, |view, _, cx| view.player_layout_for_capture(cx))
}

fn rect(bounds: Bounds<Pixels>) -> [f32; 4] {
    [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()].map(f32::from)
}

fn in_order([track, transport, tools]: [Bounds<Pixels>; 3]) -> bool {
    track.size.width > px(0.)
        && tools.size.width > px(0.)
        && track.right() <= transport.left()
        && transport.right() <= tools.left()
}

fn seek_value(tree: &serde_json::Value) -> Option<f64> {
    node(tree, SEEK)?["aria"]["numeric_value"].as_f64()
}
