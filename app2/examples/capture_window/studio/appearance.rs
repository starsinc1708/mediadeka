//! Native acceptance of the in-app palette choice.
//!
//! The palette is selected through the keyboard in the settings page. It is
//! then reopened in a separate process that reads the same profile, proving
//! the saved choice survives a restart.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, MouseButton, WindowHandle, point, px};
use mediadeka::{CaptureLayout, GlassPalette, MainView};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::super::{home::click, sound::accessibility};
use super::control_feedback::{events, mouse_down, mouse_move, mouse_up};
use super::{
    super::{Scene, draw, fail, render_image},
    focus, focused, frame, key, named, node, node_label, press, require, snapshot, wait,
};

const ARTWORK: &str = "https://i.scdn.co/image/fluid-scroll-album";

pub(super) async fn verify(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    window.update(cx, |view, _, cx| {
        view.enable_settings_diagnostics_for_capture(cx)
    })?;
    if env::var_os("MEDIADEKA_APPEARANCE_MENUS_ONLY").is_some() {
        return verify_menus_only(window, scene, output, cx).await;
    }
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, window, cx| {
        view.submit_music_url_for_capture(super::details::ALBUM_URL, window, cx)
    })?;
    wait(cx, super::details::ALBUM_TITLE, |cx| {
        let tree = snapshot(raw, cx)?;
        let decoded = window.update(cx, |view, _, cx| {
            view.artist_artwork_decoded_for_capture(
                "https://i.scdn.co/image/fluid-scroll-album",
                cx,
            )
        })?;
        Ok((decoded
            && node_label(&tree, "music-object-title") == Some(super::details::ALBUM_TITLE))
        .then_some(()))
    })
    .await?;
    // Put the decoded cover on the player so Auto has live artwork to read.
    window.update(cx, |view, _, cx| {
        view.set_fluid_glass_cover_for_capture(ARTWORK, cx)
    })?;
    // Let the artwork light and the page pattern settle before comparing palettes.
    window.update(cx, |view, _, cx| {
        view.sample_fluid_glass_for_capture(Duration::from_secs(10), cx)
    })?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("album-{}.png", scene.name))),
        cx,
    )?;
    let artwork_palette = window.update(cx, |view, _, cx| {
        view.fluid_glass_target_colors_for_capture(cx)
    })?;

    window.update(cx, |view, window, cx| {
        view.show_settings_for_capture(window, cx)
    })?;
    wait(cx, "настройки", |cx| {
        Ok(window
            .update(cx, |view, _, _| view.is_settings_for_capture())?
            .then_some(()))
    })
    .await?;
    super::super::settings::open_section(raw, "settings-appearance-shortcut", cx)?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("settings-appearance-{}.png", scene.name))),
        cx,
    )?;
    let tree = accessibility(
        raw,
        &output.join(format!("settings-appearance-{}.json", scene.name)),
        cx,
    )?;
    require_node(&tree, "settings-appearance")?;
    for palette in GlassPalette::ALL {
        require_node(&tree, &format!("appearance-palette-{}", palette.as_str()))?;
    }
    require(
        node(&tree, "appearance-shell-fluid").is_none()
            && node(&tree, "appearance-shell-classic").is_none()
            && node(&tree, "appearance-restart-notice").is_none(),
        "В настройках не должно остаться выбора оболочки и перезапуска.",
    )?;
    verify_track_display(raw, scene, output, profile, cx).await?;

    // Keyboard selection must retarget the live material.
    let before = theme(window, cx)?;
    require(
        before == Some("auto"),
        "Начальная палитра должна быть авто.",
    )?;
    for palette in GlassPalette::ALL
        .into_iter()
        .filter(|p| *p != GlassPalette::Auto)
    {
        let name = palette.as_str();
        focus(raw, &named(&format!("appearance-palette-{name}")), cx)?;
        key(raw, "enter", cx)?;
        draw(
            raw,
            scene,
            Some(&output.join(format!("{name}-{}.png", scene.name))),
            cx,
        )?;
        require(
            theme(window, cx)? == Some(name),
            &format!("Клавиатура не применила палитру {name} сразу."),
        )?;
        window.update(cx, |view, _, cx| {
            view.set_home_scroll_offset_for_capture(100_000., cx)
        })?;
        draw(
            raw,
            scene,
            Some(&output.join(format!("gallery-{name}.png"))),
            cx,
        )?;
        window.update(cx, |view, _, cx| {
            view.set_home_scroll_offset_for_capture(0., cx)
        })?;
        super::super::settings::open_section(raw, "settings-appearance-shortcut", cx)?;
    }
    focus(raw, &named("appearance-palette-auto"), cx)?;
    key(raw, "enter", cx)?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("auto-{}.png", scene.name))),
        cx,
    )?;
    require(theme(window, cx)? == Some("auto"), "Авто не вернулось.")?;
    require(
        window.update(cx, |view, _, cx| {
            view.fluid_glass_target_colors_for_capture(cx)
        })? == artwork_palette,
        "Авто не восстановило палитру текущей обложки без перехода.",
    )?;

    // Choose a fixed palette, then reopen the profile to prove it persists.
    focus(raw, &named("appearance-palette-ultraviolet"), cx)?;
    key(raw, "enter", cx)?;
    require(
        theme(window, cx)? == Some("ultraviolet"),
        "Палитра Ultraviolet не применилась.",
    )?;
    wait_for_saved(profile, "ultraviolet", cx).await?;
    let fluid = reopen_saved(output, profile, "ultraviolet", cx).await?;
    require(
        fluid["active_fluid_glass"] == true && fluid["theme"] == "ultraviolet",
        "Перезапуск не восстановил сохранённую палитру Fluid Glass.",
    )?;

    focus(raw, &named("appearance-palette-auto"), cx)?;
    key(raw, "enter", cx)?;

    // Animated Component Gallery: all glyphs, explicit states and a real
    // Play->Pause morph captured at three points of its spring.
    window.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(100_000., cx)
    })?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("icon-gallery-{}.png", scene.name))),
        cx,
    )?;
    let gallery_tree = accessibility(
        raw,
        &output.join(format!("icon-gallery-{}.json", scene.name)),
        cx,
    )?;
    for id in [
        "appearance-icon-gallery",
        "appearance-icon-play",
        "appearance-icon-shuffle",
        "appearance-icon-like",
        "appearance-icon-copy",
        "appearance-icon-disabled-like",
        "appearance-icon-loading-copy",
    ] {
        require_node(&gallery_tree, id)?;
    }
    press(raw, &named("appearance-icon-play"), cx)?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("icon-play-0ms-{}.png", scene.name))),
        cx,
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(70))
        .await;
    draw(
        raw,
        scene,
        Some(&output.join(format!("icon-play-70ms-{}.png", scene.name))),
        cx,
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(220))
        .await;
    draw(
        raw,
        scene,
        Some(&output.join(format!("icon-play-290ms-{}.png", scene.name))),
        cx,
    )?;
    verify_menus(window, scene, output, false, cx).await?;
    fs::write(
        output.join(format!("appearance-{}.json", scene.name)),
        serde_json::to_vec_pretty(&json!({
            "scene": scene.name,
            "keyboard_palettes": GlassPalette::ALL.map(GlassPalette::as_str),
            "editorial_menus": true,
            "saved_palette": "auto",
            "reopened_fluid": fluid,
        }))?,
    )?;
    println!(
        "{}: палитры с клавиатуры и перезапуск сохранённой палитры проверены",
        scene.name
    );
    Ok(())
}

async fn verify_track_display(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    const DENSITY: &str = "appearance-density-comfortable";
    const COLUMN: &str = "appearance-column-album";
    press(raw, &named(DENSITY), cx)?;
    press(raw, &named(COLUMN), cx)?;
    let tree = frame(raw, scene, output, "track-display", cx)?;
    let saved = wait_for_track_display(profile, "comfortable", cx).await?;
    require(
        node(&tree, DENSITY).is_some_and(|choice| choice["aria"]["selected"] == true)
            && node(&tree, COLUMN).is_some_and(|choice| choice["aria"]["toggled"] == "False")
            && saved.1 != 0,
        "Клавиатура должна применять и сохранять плотность и видимость колонок.",
    )?;
    fs::write(
        output.join("track-display.json"),
        serde_json::to_vec_pretty(&saved)?,
    )?;
    press(raw, &named("appearance-density-standard"), cx)?;
    press(raw, &named(COLUMN), cx)?;
    Ok(())
}

async fn verify_menus_only(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, window, cx| {
        view.show_settings_for_capture(window, cx)
    })?;
    wait(cx, "настройки", |cx| {
        Ok(window
            .update(cx, |view, _, _| view.is_settings_for_capture())?
            .then_some(()))
    })
    .await?;
    super::super::settings::open_section(raw, "settings-appearance-shortcut", cx)?;
    draw(raw, scene, None, cx)?;
    window.update(cx, |view, _, cx| {
        let gallery = view.editorial_menu_anchor_for_capture().center();
        let viewport = view.home_scroll_bounds_for_capture();
        let current = -view.home_scroll_offset_for_capture();
        let adjustment = f32::from(gallery.y - viewport.center().y);
        view.set_home_scroll_offset_for_capture((current + adjustment).max(0.), cx);
    })?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("icon-gallery-{}.png", scene.name))),
        cx,
    )?;
    verify_menus(window, scene, output, true, cx).await?;
    let idle_player = verify_idle_player(window, scene, output, cx)?;
    fs::write(
        output.join(format!("appearance-menus-{}.json", scene.name)),
        serde_json::to_vec_pretty(&json!({
            "scene": scene.name,
            "menus_only": true,
            "editorial_menus": true,
            "gallery_ghost_hover": true,
            "idle_player": idle_player,
        }))?,
    )?;
    println!("{}: меню галереи проверены", scene.name);
    Ok(())
}

fn verify_idle_player(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    const REPEAT: &str = "player-repeat";
    const QUEUE: &str = "player-queue";
    let raw = AnyWindowHandle::from(window);
    let queue = named(QUEUE);
    let repeat = named(REPEAT);
    let idle = |cx: &mut AsyncApp| {
        window.update(cx, |view, _, cx| {
            let (_, _, current, seekable, panel, _) = view.player_state_for_capture(cx);
            current.is_none()
                && !seekable
                && panel.is_none()
                && view.sound_state_for_capture(cx).is_none()
        })
    };
    events(raw, [mouse_move(point(px(8.), px(8.)), false)], cx)?;
    focus(raw, &queue, cx)?;
    let before = frame(raw, scene, output, "idle-player-queue-focus", cx)?;
    let bounds = window.update(cx, |view, _, cx| view.player_repeat_bounds_for_capture(cx))?;
    let before_repeat =
        &node(&before, REPEAT).ok_or_else(|| io::Error::other("Нет кнопки повтора."))?["aria"];
    require(
        idle(cx)?
            && bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && focused(&before) == Some(queue.as_str())
            && before_repeat["description"] == "Недоступно"
            && before_repeat["toggled"] == "False"
            && before_repeat["on_action"].is_null(),
        "Плеер без очереди должен удерживать клавиатурный фокус на очереди и отключать повтор.",
    )?;

    let target = bounds.center();
    events(
        raw,
        [
            mouse_move(target, false),
            mouse_down(target),
            mouse_up(target),
        ],
        cx,
    )?;
    let after_click = frame(raw, scene, output, "idle-player-repeat-click", cx)?;
    require(
        node(&after_click, REPEAT).is_some_and(|node| &node["aria"] == before_repeat)
            && focused(&after_click) != Some(repeat.as_str())
            && idle(cx)?,
        "Клик по отключённой кнопке повтора не должен менять повтор или фокусировать кнопку.",
    )?;

    focus(raw, &queue, cx)?;
    let mut visited = std::collections::HashSet::new();
    for _ in 0..512 {
        key(raw, "tab", cx)?;
        let tree = snapshot(raw, cx)?;
        let element = focused(&tree);
        if element == Some(queue.as_str()) && !visited.is_empty() {
            return Ok(json!({
                "repeat_target_dip": [f32::from(target.x), f32::from(target.y)],
                "disabled_repeat_ignores_click_and_tab": true,
                "queue_keyboard_focus": true,
                "tab_stops_completed_before_return": visited.len(),
            }));
        }
        require(
            element != Some(repeat.as_str())
                && element != Some(queue.as_str())
                && tree["gpui_focus"]
                    .as_str()
                    .is_some_and(|id| visited.insert(id.to_owned())),
            "Клавиша Tab должна пропустить отключённый повтор и вернуться к кнопке очереди.",
        )?;
    }
    Err(io::Error::other("Обход Tab не вернулся к кнопке очереди.").into())
}

async fn verify_menus(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    probe_ghost_hover: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    const TRIGGER: &str = "editorial-menu-trigger";
    const MENU: &str = "editorial-menu";
    const TOOLTIP: &str = "guise-tooltip";
    const SELECT: &str = "editorial-select";
    const OPTIONS: &str = "editorial-select-options";
    let raw = AnyWindowHandle::from(window);
    let (anchor, viewport) = window.update(cx, |view, _, _| {
        (
            view.editorial_menu_anchor_for_capture(),
            view.home_scroll_bounds_for_capture(),
        )
    })?;
    require(
        anchor.size.width > px(0.)
            && anchor.size.height > px(0.)
            && viewport.contains(&anchor.center()),
        "Кнопка действий галереи должна быть в видимой области.",
    )?;
    let rest = if probe_ghost_hover {
        events(raw, [mouse_move(point(px(8.), px(8.)), false)], cx)?;
        let image = render_image(raw, scene, cx)?;
        image.save(output.join("gallery-ghost-rest.png"))?;
        Some(image)
    } else {
        None
    };
    events(raw, [mouse_move(anchor.center(), false)], cx)?;
    if let Some(rest) = rest {
        let hover = render_image(raw, scene, cx)?;
        hover.save(output.join("gallery-ghost-hover.png"))?;
        let hovered_anchor =
            window.update(cx, |view, _, _| view.editorial_menu_anchor_for_capture())?;
        let scale = scene.dpi as f32 / 96.;
        let x = (f32::from(anchor.left() + px(6.)) * scale).round() as u32;
        let y = (f32::from(anchor.top() + px(6.)) * scale).round() as u32;
        let side = (4. * scale).round() as u32;
        require(
            hovered_anchor == anchor
                && x + side <= hover.width()
                && y + side <= hover.height()
                && image::imageops::crop_imm(&rest, x, y, side, side).to_image()
                    != image::imageops::crop_imm(&hover, x, y, side, side).to_image(),
            "Наведение должно менять подложку кнопки действий галереи.",
        )?;
    }
    wait(
        cx,
        "подсказка действий галереи",
        |cx| {
            Ok(node_label(&snapshot(raw, cx)?, TOOLTIP)
                .is_some_and(|label| label == "Действия")
                .then_some(()))
        },
    )
    .await?;
    frame(raw, scene, output, "editorial-tooltip", cx)?;

    press(raw, &named(TRIGGER), cx)?;
    let opened = frame(raw, scene, output, "editorial-menu-open", cx)?;
    require(
        node(&opened, MENU).is_some() && node(&opened, TOOLTIP).is_none(),
        "Подсказка должна закрыться при открытии меню.",
    )?;
    if !scene.reduced {
        // The trigger moves when the settings page scrolls into place. Read
        // the live bounds after the opening frame, not the stale pre-scroll
        // copy used to aim the pointer.
        let anchor = window.update(cx, |view, _, _| view.editorial_menu_anchor_for_capture())?;
        let scale = scene.dpi as f32 / 96.;
        let x = ((f32::from(anchor.left()) + 20.) * scale).round() as u32;
        let y = ((f32::from(anchor.bottom()) + 13.) * scale).round() as u32;
        let mut samples = Vec::new();
        for (millis, name) in [
            (0, "editorial-menu-start"),
            (55, "editorial-menu-55ms"),
            (160, "editorial-menu"),
        ] {
            window.update(cx, |view, _, cx| {
                view.sample_editorial_menu_for_capture(Some(Duration::from_millis(millis)), cx)
            })?;
            let image = render_image(raw, scene, cx)?;
            image.save(output.join(format!("{name}.png")))?;
            samples.push(image::imageops::crop_imm(&image, x, y, 70, 21).to_image());
        }
        window.update(cx, |view, _, cx| {
            view.sample_editorial_menu_for_capture(None, cx)
        })?;
        require(
            samples.windows(2).all(|pair| pair[0] != pair[1]),
            "Кадр раскрытия на 55 мс должен отличаться от начального и конечного.",
        )?;
    } else {
        frame(raw, scene, output, "editorial-menu", cx)?;
    }
    key(raw, "escape", cx)?;
    let closed = snapshot(raw, cx)?;
    require(
        node(&closed, MENU).is_none() && focused(&closed) == Some(named(TRIGGER).as_str()),
        "Escape должен закрыть меню галереи и вернуть фокус.",
    )?;

    press(raw, &named(TRIGGER), cx)?;
    snapshot(raw, cx)?;
    click(raw, MouseButton::Left, point(px(8.), px(8.)), cx)?;
    let outside = snapshot(raw, cx)?;
    require(
        node(&outside, MENU).is_none() && focused(&outside) == Some(named(TRIGGER).as_str()),
        "Щелчок вне меню должен закрыть его и вернуть фокус.",
    )?;

    press(raw, &named(SELECT), cx)?;
    let selected = frame(raw, scene, output, "editorial-select", cx)?;
    require(
        node(&selected, OPTIONS).is_some()
            && node(&selected, "editorial-select-auto")
                .is_some_and(|row| row["aria"]["selected"] == true)
            && active_row(&selected) == Some("Автоматически"),
        "В списке галереи должен быть отмечен текущий вариант.",
    )?;
    let unavailable = node(&selected, "editorial-select-unavailable")
        .ok_or_else(|| io::Error::other("В галерее нет недоступной строки."))?;
    require(
        unavailable["aria"]["role"] == "MenuItem"
            && unavailable["aria"]["label"] == "Копировать ссылку · Ссылка недоступна"
            && unavailable["aria"]["description"] == "Ссылка недоступна"
            && unavailable["aria"]["on_action"]
                .as_array()
                .is_none_or(|actions| !actions.iter().any(|action| action == "Click")),
        &format!("Недоступная строка должна сообщать причину и не иметь Click: {unavailable}"),
    )?;
    for (key_name, expected) in [
        ("down", "Локальный файл"),
        ("down", "Каталог"),
        ("down", "Автоматически"),
        ("up", "Каталог"),
    ] {
        key(raw, key_name, cx)?;
        require(
            active_row(&snapshot(raw, cx)?) == Some(expected),
            &format!("Курсор не пропустил недоступную строку: ожидался {expected}."),
        )?;
    }
    let row = window
        .update(cx, |view, _, _| {
            view.editorial_select_row_bounds_for_capture(3)
        })?
        .ok_or_else(|| io::Error::other("Галерея не измерила недоступную строку."))?;
    click(raw, MouseButton::Left, row.center(), cx)?;
    let pointed = snapshot(raw, cx)?;
    require(
        node(&pointed, OPTIONS).is_some()
            && active_row(&pointed) == Some("Каталог")
            && node_label(&pointed, SELECT) == Some("Источник текста · Автоматически"),
        &format!(
            "Щелчок по недоступной строке не должен менять значение или закрывать меню: menu={}, active={:?}, trigger={:?}, row={:?}.",
            node(&pointed, OPTIONS).is_some(),
            active_row(&pointed),
            node_label(&pointed, SELECT),
            row,
        ),
    )?;
    key(raw, "up", cx)?;
    require(
        active_row(&snapshot(raw, cx)?) == Some("Локальный файл"),
        "Курсор не вернулся к предыдущей доступной строке.",
    )?;
    key(raw, "enter", cx)?;
    let changed = snapshot(raw, cx)?;
    require(
        node(&changed, OPTIONS).is_none()
            && node_label(&changed, SELECT) == Some("Источник текста · Локальный файл")
            && focused(&changed) == Some(named(SELECT).as_str()),
        "Выбор с клавиатуры должен изменить значение и восстановить фокус.",
    )
}

fn active_row(tree: &Value) -> Option<&str> {
    let id = tree["active_descendant_focus"].as_str()?;
    tree["nodes"][id]["aria"]["label"].as_str()
}

fn require_node(tree: &Value, id: &str) -> gpui::Result<()> {
    require(
        node(tree, id).is_some(),
        &format!("В дереве настроек нет {id}."),
    )
}

fn theme(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<Option<&'static str>> {
    window.update(cx, |view, _, cx| view.fluid_glass_theme_for_capture(cx))
}

fn saved(profile: &Path) -> Option<String> {
    let connection = Connection::open(profile.join("mediadeka.sqlite3")).ok()?;
    connection
        .query_row(
            "SELECT glass_palette FROM appearance WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .ok()
}

fn saved_track_display(profile: &Path) -> Option<(String, u8)> {
    Connection::open(profile.join("mediadeka.sqlite3"))
        .ok()?
        .query_row(
            "SELECT density, hidden_columns FROM track_density WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()
}

async fn wait_for_track_display(
    profile: &Path,
    density: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<(String, u8)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(saved) = saved_track_display(profile)
            && saved.0 == density
            && saved.1 != 0
        {
            return Ok(saved);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Профиль не сохранил раскладку строк: ожидалось {density} с изменёнными колонками."
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(40))
            .await;
    }
}

async fn wait_for_saved(profile: &Path, palette: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if saved(profile).is_some_and(|value| value == palette) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("Профиль не сохранил палитру {palette}.")).into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(40))
            .await;
    }
}

async fn reopen_saved(
    output: &Path,
    profile: &Path,
    palette: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let executable = env::current_exe()?;
    let directory = output.join(format!("reopen-{palette}"));
    fs::create_dir_all(&directory)?;
    let mut command = Command::new(executable);
    command
        .arg("--appearance-reopen")
        .arg(profile)
        .arg(&directory)
        .arg(palette);
    for name in [
        "MEDIADEKA_GLASS_THEME",
        "MEDIADEKA_GLASS_EFFECTS",
        "MEDIADEKA_GLASS_QUALITY",
        "MEDIADEKA_PROFILE_DIR",
    ] {
        command.env_remove(name);
    }
    let result = command.output()?;
    fs::write(directory.join("stdout.txt"), &result.stdout)?;
    fs::write(directory.join("stderr.txt"), &result.stderr)?;
    require(
        result.status.success(),
        &format!(
            "Перезапуск с палитрой {palette} завершился с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        ),
    )?;
    let report: Value = serde_json::from_slice(&fs::read(directory.join("reopen.json"))?)?;
    require(
        report["saved_palette"] == palette
            && report["active_fluid_glass"] == true
            && report["theme"] == palette,
        "Перезапущенный процесс не восстановил сохранённое оформление.",
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(10))
        .await;
    Ok(report)
}

/// A normal launch of the capture executable on the same profile. The window
/// is hidden; the report is the restart evidence.
pub(crate) fn reopen(args: impl Iterator<Item = std::ffi::OsString>) -> gpui::Result<()> {
    let mut args = args;
    let usage = || io::Error::other("--appearance-reopen <профиль> <каталог> <палитра>");
    let profile = args.next().map(PathBuf::from).ok_or_else(usage)?;
    let output = args.next().map(PathBuf::from).ok_or_else(usage)?;
    let palette = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(usage)?;
    if args.next().is_some() {
        return Err(usage().into());
    }
    fs::create_dir_all(&output)?;
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", &profile) };
    mediadeka::application().run(move |cx| {
        let window = mediadeka::open_capture_window(
            cx,
            CaptureLayout {
                width: 1100.,
                height: 700.,
                reduced_motion: true,
            },
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let result = (|| -> gpui::Result<Value> {
                let saved_palette =
                    window.update(cx, |view, _, _| view.saved_appearance_for_capture())?;
                let active_fluid_glass = true;
                let theme =
                    window.update(cx, |view, _, cx| view.fluid_glass_theme_for_capture(cx))?;
                let visual = window.update(cx, |view, _, _| view.visual_for_capture())?;
                let scene = Scene {
                    name: "reopened",
                    width: 1100.,
                    height: 700.,
                    dpi: 96,
                    reduced: true,
                };
                draw(
                    AnyWindowHandle::from(window),
                    scene,
                    Some(&output.join("reopened.png")),
                    cx,
                )?;
                let report = json!({
                    "saved_palette": saved_palette,
                    "active_fluid_glass": active_fluid_glass,
                    "theme": theme,
                    "visual": {
                        "pattern": visual.pattern.as_str(),
                        "intensity": visual.intensity,
                        "speed": visual.speed,
                        "effects": visual.effects.bits(),
                        "quality": visual.quality.as_str(),
                        "surface": { "opacity": visual.surface.opacity, "blur": visual.surface.blur, "neutral": visual.surface.neutral },
                    },
                    "expected_palette": palette,
                });
                fs::write(
                    output.join("reopen.json"),
                    serde_json::to_vec_pretty(&report)?,
                )?;
                require(
                    saved_palette == palette
                        && active_fluid_glass
                        && theme == Some(palette.as_str()),
                    &format!("Новый процесс не совпал с сохранённым оформлением: {report}"),
                )?;
                Ok(report)
            })();
            let _ = window.update(cx, |_, window, _| window.remove_window());
            match result {
                Ok(report) => {
                    println!("Перезапуск восстановил оформление: {report}");
                    cx.update(|cx| cx.quit());
                }
                Err(error) => fail(format!("{error:#}")),
            }
        })
        .detach();
    });
    Ok(())
}
