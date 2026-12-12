use std::{ffi::OsString, fs, io, path::Path};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{
    SCENES, Scene, ensure_same_pause, ensure_same_playback, fail, focused_id, frame, key, layout,
    load_playlist, node, node_label, press, record, require_node, start_guest, tree, wait,
};

const TIMED: &str =
    "[00:00.00]Метка первой строки\n[00:03.00]Метка второй строки\n[00:07.00]Последняя метка";
const PLAIN: &str = "Обычная строка первой строфы\nОтдельный второй стих";
const LOCAL_TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
<p begin="0s">Первая строка из TTML<span ttm:role="x-roman" xml:lang="ru-Latn">Pervaya stroka</span></p>
<p begin="3s">Вторая строка из TTML<span ttm:role="x-roman" xml:lang="ru-Latn">Vtoraya stroka</span></p>
{rows}
<p begin="7s">Последняя строка из TTML</p>
</div></body></tt>"#;
const EXTRA_TTML_ROWS: usize = 44;
const LAST_TTML_LINE: usize = EXTRA_TTML_ROWS + 2;
const LOCAL_LRC: &str = concat!(
    "[00:00.00]<00:00.00>Первая <00:01.20>улучшенная <00:01.80>строка\n",
    "[00:03.00]<00:03.00>Следующая <00:03.70>строка\n",
    "[00:07.00]<00:07.00>Последняя <00:07.70>строка",
);
const EDITED_PLAIN: &str = "Новая первая строка\nОтдельный второй стих\nНовая последняя строка";

pub(super) fn run_lrc_red(args: &[OsString]) -> gpui::Result<()> {
    let [output, audio] = args else {
        return Err(io::Error::other(
            "--lyrics-stage6 --lrc-red-live <каталог отчёта> <тестовое аудио с метаданными каталога>",
        )
        .into());
    };
    let output = Path::new(output).to_owned();
    fs::create_dir_all(&output)?;
    let audio = Path::new(audio).canonicalize()?;
    let profile = tempfile::tempdir()?;
    let playlist = mediadeka::seed_playlist_capture(profile.path(), &[audio])?;
    unsafe { std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    let scene = SCENES[0];
    mediadeka::application().run(move |cx| {
        let view = match mediadeka::open_capture_window(cx, layout(scene)) {
            Ok(view) => view,
            Err(error) => {
                drop(profile);
                fail(error);
            }
        };
        cx.spawn(async move |cx| {
            let result = verify_live_lrc_red(view, scene, playlist, &output, cx).await;
            let _ = view.update(cx, |_, window, _| window.remove_window());
            let cleanup = profile.close();
            result.unwrap_or_else(|error| fail(error));
            cleanup.unwrap_or_else(|error| fail(error));
        })
        .detach();
    });
    Ok(())
}

async fn verify_live_lrc_red(
    view: WindowHandle<MainView>,
    scene: Scene,
    playlist: i64,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    start_guest(view, cx).await?;
    load_playlist(scene, view, playlist, 1, cx).await?;
    view.update(cx, |view, window, cx| {
        view.play_playlist_track_for_capture(0, cx);
        view.show_panel_for_capture("lyrics", window, cx);
    })?;
    let initial = wait(view, cx, |state| state["playing"] == true).await?;
    if initial["lrc_red_available"] != true {
        return Err(io::Error::other("В тестовой сборке не настроен контакт lrc.red.").into());
    }
    press(raw, "lyrics-source", cx)?;
    key(raw, "up", cx)?;
    key(raw, "enter", cx)?;
    let loaded = wait(view, cx, |state| {
        state["source"] == "lrc.red"
            && state["selection"] == "lrc.red"
            && state["word_timed_lines"].as_u64().unwrap_or_default() > 0
            && state["loading"] == false
    })
    .await?;
    ensure_same_playback(&initial, &loaded)?;
    verify_lrc_red_credit(&tree(raw, cx)?)?;
    press(raw, "player-play", cx)?;
    wait(view, cx, |state| state["playing"] == false).await?;
    view.update(cx, |view, _, cx| {
        view.seek_lyrics_playback_for_capture(14.4, cx)
    })?;
    let paused = wait(view, cx, |state| {
        state["source"] == "lrc.red"
            && state["line"].is_number()
            && state["playing"] == false
            && state["player_position"]
                .as_f64()
                .is_some_and(|position| (14.2..14.6).contains(&position))
    })
    .await?;
    press(raw, "lyrics-fullscreen-toggle", cx)?;
    let fullscreen = wait(view, cx, |state| state["listening_mode"] == "lyrics").await?;
    ensure_same_pause(&paused, &fullscreen)?;
    verify_lrc_red_credit(&tree(raw, cx)?)?;
    record(
        output,
        "lrc-red-live",
        &json!({
            "source": fullscreen["source"],
            "timed_lines": fullscreen["timed_lines"],
            "word_timed_lines": fullscreen["word_timed_lines"],
            "active_line": fullscreen["line"],
            "player_position": fullscreen["player_position"],
            "playing": fullscreen["playing"],
            "panel_credit": true,
            "fullscreen_credit": true,
        }),
    )
}

pub(super) fn run(output: &Path, audio: &Path, local: bool) -> gpui::Result<()> {
    let profile = tempfile::tempdir()?;
    let file = profile.path().join("Две версии текста.mp3");
    let next = profile.path().join("Следующая запись.mp3");
    fs::copy(audio, &file)?;
    fs::copy(audio, &next)?;
    fs::write(next.with_extension("lrc"), "[00:01.00]Текст другой записи")?;
    let playlist = mediadeka::seed_playlist_capture(profile.path(), &[file.clone(), next])?;
    if !local {
        MainView::seed_lyrics_versions_for_capture(profile.path(), playlist, TIMED, PLAIN)?;
    }
    // The capture process owns this profile before any workers are started.
    unsafe { std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    let output = output.to_owned();
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_capture_window(cx, layout(SCENES[0]))
            .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            for scene in SCENES {
                let view = cx
                    .update(|cx| mediadeka::open_capture_window(cx, layout(scene)))
                    .unwrap_or_else(|error| fail(error));
                capture(
                    view,
                    scene,
                    playlist,
                    &output.join(scene.name),
                    local.then_some(file.as_path()),
                    cx,
                )
                .await
                .unwrap_or_else(|error| fail(error));
                let _ = view.update(cx, |_, window, _| window.remove_window());
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

async fn capture(
    view: WindowHandle<MainView>,
    scene: Scene,
    playlist: i64,
    output: &Path,
    local: Option<&Path>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    fs::create_dir_all(output)?;
    if let Some(path) = local {
        let lrc = path.with_extension("lrc");
        if lrc.exists() {
            fs::remove_file(lrc)?;
        }
        let rows: String = (1..=EXTRA_TTML_ROWS)
            .map(|index| {
                let position = 3000 + 80 * index;
                format!("<p begin=\"{position}ms\">Строка {index} из TTML</p>")
            })
            .collect();
        fs::write(
            path.with_extension("ttml"),
            LOCAL_TTML.replace("{rows}", &rows),
        )?;
        fs::write(path.with_extension("txt"), PLAIN)?;
    }
    let raw = AnyWindowHandle::from(view);
    start_guest(view, cx).await?;
    load_playlist(scene, view, playlist, 2, cx).await?;
    view.update(cx, |view, window, cx| {
        view.play_playlist_track_for_capture(0, cx);
        view.show_panel_for_capture("lyrics", window, cx);
    })?;
    let source = if local.is_some() {
        "Локальный файл"
    } else {
        "LRCLIB"
    };
    let mut playing = wait(view, cx, |state| {
        state["source"] == source
            && state["plain_available"] == true
            && state["timed_lines"]
                == if local.is_some() {
                    LAST_TTML_LINE + 1
                } else {
                    3
                }
            && state["playing"] == true
            && state["loading"] == false
    })
    .await?;
    if let Some(path) = local {
        view.update(cx, |view, _, cx| {
            view.seek_lyrics_playback_for_capture(0.9, cx)
        })?;
        playing = wait(view, cx, |state| {
            state["line"] == 0 && state["romanized_lines"] == 2 && state["playing"] == true
        })
        .await?;
        if !playing["word"].is_null() {
            return Err(io::Error::other("Построчный TTML неожиданно получил метки слов.").into());
        }
        let romanization = frame(raw, scene, output, "before-revision", cx)?;
        if !node_label(&romanization, "lyrics-line-0").is_some_and(|label| {
            label.contains("Первая строка из TTML") && label.contains("Pervaya stroka")
        }) {
            return Err(io::Error::other("Строка TTML с романизацией недоступна целиком.").into());
        }
        record(output, "before-revision", &playing)?;
        verify_typography_follow(view, scene, output, cx).await?;
        fs::write(path.with_extension("lrc"), LOCAL_LRC)?;
        fs::write(path.with_extension("txt"), EDITED_PLAIN)?;
        view.update(cx, |view, _, cx| {
            view.seek_lyrics_playback_for_capture(1.4, cx)
        })?;
        press(raw, "lyrics-source", cx)?;
        key(raw, "down", cx)?;
        key(raw, "enter", cx)?;
        let updated = wait(view, cx, |state| {
            state["selection"] == source
                && state["plain_available"] == true
                && state["timed_lines"] == 3
                && state["word"].is_number()
                && state["playing"] == true
                && state["loading"] == false
        })
        .await?;
        ensure_same_playback(&playing, &updated)?;
        playing = updated;
    }
    frame(raw, scene, output, "synchronized", cx)?;
    record(output, "synchronized", &playing)?;

    press(raw, "player-play", cx)?;
    let paused = wait(view, cx, |state| state["playing"] == false).await?;
    press(raw, "lyrics-source", cx)?;
    let picker = frame(raw, scene, output, "version-selector", cx)?;
    require_node(&picker, "lyrics-source-plain")?;
    require_node(&picker, "lyrics-source-7")?;
    for _ in 0..if local.is_some() { 1 } else { 4 } {
        key(raw, "down", cx)?;
    }
    key(raw, "enter", cx)?;
    let plain = view.update(cx, |view, _, cx| view.lyrics_state_for_capture(cx))?;
    if plain["display_plain"] != true
        || plain["lines"] != if local.is_some() { 3 } else { 2 }
        || plain["timed_lines"] != 0
        || !plain["line"].is_null()
        || plain["loading"] != false
    {
        return Err(
            io::Error::other(format!("Не показана отдельная обычная версия: {plain}")).into(),
        );
    }
    ensure_switch_kept_playback(raw, &paused, &plain, cx)?;
    frame(raw, scene, output, "plain", cx)?;
    record(output, "plain", &plain)?;

    press(raw, "lyrics-source", cx)?;
    key(raw, "up", cx)?;
    key(raw, "enter", cx)?;
    let restored = view.update(cx, |view, _, cx| view.lyrics_state_for_capture(cx))?;
    if restored["display_plain"] != false
        || restored["timed_lines"] != 3
        || restored["line"].is_null()
        || restored["loading"] != false
    {
        return Err(
            io::Error::other(format!("Не восстановлена синхронная версия: {restored}")).into(),
        );
    }
    ensure_switch_kept_playback(raw, &paused, &restored, cx)?;
    frame(raw, scene, output, "synchronized-return", cx)?;
    record(output, "synchronized-return", &restored)?;
    if scene.width >= 1440. && local.is_none() {
        verify_track_page_lyrics(view, scene, output, &paused, cx).await?;
    }
    if local.is_some() {
        if restored["lrc_red_available"] == false {
            press(raw, "lyrics-source", cx)?;
            key(raw, "up", cx)?;
            key(raw, "up", cx)?;
            key(raw, "enter", cx)?;
            wait(view, cx, |state| {
                state["selection"] == "lrc.red" && state["loading"] == false
            })
            .await?;
            let unconfigured = frame(raw, scene, output, "lrc-red-unconfigured", cx)?;
            if node_label(&unconfigured, "lyrics-status") != Some("lrc.red пока недоступен")
            {
                return Err(io::Error::other(
                    "Отсутствует состояние ненастроенного источника lrc.red.",
                )
                .into());
            }
        }
        view.update(cx, |view, _, cx| view.show_lrc_red_credit_for_capture(cx))?;
        let credit = frame(raw, scene, output, "lrc-red-credit-panel", cx)?;
        verify_lrc_red_credit(&credit)?;
        press(raw, "lyrics-fullscreen-toggle", cx)?;
        wait(view, cx, |state| state["listening_mode"] == "lyrics").await?;
        let credit = frame(raw, scene, output, "lrc-red-credit-fullscreen", cx)?;
        verify_lrc_red_credit(&credit)?;
    }
    Ok(())
}

fn verify_lrc_red_credit(tree: &Value) -> gpui::Result<()> {
    let attribution = node(tree, "lyrics-lrc-red-credit");
    if !attribution.is_some_and(|node| {
        node["aria"]["role"] == "Link" && node["aria"]["label"] == "Текст на lrc.red"
    }) {
        return Err(io::Error::other("Не найдена доступная ссылка на источник lrc.red.").into());
    }
    Ok(())
}

async fn verify_typography_follow(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    press(raw, "player-play", cx)?;
    wait(view, cx, |state| state["playing"] == false).await?;
    view.update(cx, |view, _, cx| {
        view.seek_lyrics_playback_for_capture(7.10, cx)
    })?;
    wait(view, cx, |state| {
        state["line"] == LAST_TTML_LINE
            && state["playing"] == false
            && state["player_position"]
                .as_f64()
                .is_some_and(|position| (7.0..7.3).contains(&position))
    })
    .await?;
    draw_follow_frame(view, cx)?;
    let resting = wait(view, cx, |state| {
        state["active_row_height"].is_number()
            && state["scroll_y"]
                .as_f64()
                .is_some_and(|offset| offset < -5.0)
    })
    .await?;
    frame(raw, scene, output, "lyrics-standard-size", cx)?;
    view.update(cx, |view, _, cx| view.set_lyrics_size_for_capture(true, cx))?;
    draw_follow_frame(view, cx)?;
    let resized = wait(view, cx, |state| {
        state["line"] == LAST_TTML_LINE
            && state["active_row_height"]
                .as_f64()
                .zip(resting["active_row_height"].as_f64())
                .is_some_and(|(new, old)| new > old)
            && state["scroll_y"]
                .as_f64()
                .zip(resting["scroll_y"].as_f64())
                .is_some_and(|(new, old)| new < old - 5.0)
    })
    .await?;
    ensure_same_pause(&resting, &resized)?;
    frame(raw, scene, output, "lyrics-large-size", cx)?;
    record(output, "lyrics-large-size", &resized)?;
    view.update(cx, |view, _, cx| {
        view.set_lyrics_size_for_capture(false, cx)
    })?;
    press(raw, "player-play", cx)?;
    wait(view, cx, |state| state["playing"] == true).await?;
    Ok(())
}

fn draw_follow_frame(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    view.update(cx, |view, _, cx| {
        view.advance_lyrics_follow_for_capture(cx);
    })?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    Ok(())
}

async fn verify_track_page_lyrics(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    paused: &Value,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    press(raw, "right-panel-close", cx)?;
    press(raw, "playlist-track-title-1", cx)?;
    press(raw, "music-object-lyrics", cx)?;
    let inspected = wait(view, cx, |state| {
        state["lyrics_track"] != state["current_track"] && state["timed_lines"] == 1
    })
    .await?;
    ensure_same_pause(paused, &inspected)?;
    if inspected["follows_playback"] != false
        || inspected["seekable"] != false
        || !inspected["line"].is_null()
        || inspected["plain_available"] != false
    {
        return Err(io::Error::other(format!(
            "Панель использует позицию другого трека: {inspected}"
        ))
        .into());
    }
    frame(raw, scene, output, "inspected-track", cx)?;
    record(output, "inspected-track", &inspected)?;

    press(raw, "right-panel-close", cx)?;
    super::open_player_lyrics(raw, cx)?;
    let current = wait(view, cx, |state| {
        state["lyrics_track"] == state["current_track"]
            && state["follows_playback"] == true
            && state["timed_lines"] == 3
            && state["seekable"] == true
    })
    .await?;
    ensure_same_pause(paused, &current)?;
    frame(raw, scene, output, "return-to-player", cx)?;
    record(output, "return-to-player", &current)
}

pub(super) fn ensure_switch_kept_playback(
    raw: AnyWindowHandle,
    before: &Value,
    after: &Value,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    ensure_same_playback(before, after)?;
    if after["playing"] != false || before["player_position"] != after["player_position"] {
        return Err(io::Error::other("Смена версии нарушила паузу или позицию.").into());
    }
    if focused_id(&tree(raw, cx)?) != Some("Name(\"lyrics-source\")") {
        return Err(io::Error::other("Фокус не вернулся к селектору версий.").into());
    }
    Ok(())
}
