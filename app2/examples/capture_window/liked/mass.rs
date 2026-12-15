use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::super::{
    Scene, draw,
    sound::{accessibility, node},
    stand::{ALPHA, BETA, Stand},
    studio::{focused, named},
};
use super::{ctrl_click, filters, frame, selection, wait_library_snapshot};

const LOCAL_PLAYLIST: &str = "Стендовая копия";
const STAND_TRACKS: [&str; 2] = [ALPHA, BETA];
const STAND_TITLES: [&str; 2] = ["Стендовая запись 00", "Стендовая запись 01"];
const REVERSE_CLICK_ORDER: [&str; 2] = [STAND_TITLES[1], STAND_TITLES[0]];
const DESTINATIONS: &str = "library-selection-playlist";
const JELLYFIN_PLAYLIST: &str = "library-selection-playlist-remote-0";
const CANCEL: &str = "library-selection-playlist-cancel";
const CONFIRM: &str = "library-selection-playlist-confirm";
const PREVIEW: &str = "library-selection-playlist-preview";

pub(super) async fn capture_local_playlist(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("mass-playlist");
    fs::create_dir_all(&directory)?;
    let id = MainView::create_track_playlist_for_capture(LOCAL_PLAYLIST.into(), Vec::new())
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, window, cx| {
        view.reset_library_location_for_capture(cx);
        view.sample_library_for_capture(sound, window, cx)
    })?;
    view.update(cx, |view, _, cx| {
        view.sample_selected_tracks_for_capture(sound, cx)
    })?
    .map_err(io::Error::other)?;
    wait_library_snapshot(view, cx).await?;
    view.update(cx, |view, _, cx| view.scroll_library_home_for_capture(cx))?;
    draw(AnyWindowHandle::from(view), scene, None, cx)?;
    let before_requests = stand.requests().len();
    select_tracks(view, scene, &["Первые шаги", "Тихий вечер"], cx).await?;
    view.update(cx, |view, _, cx| {
        view.selection_playlists_open_for_capture(cx)
    })?;
    frame(view, scene, &directory, "panel", cx)?;
    let count = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx).0)?;
    if count != 2 {
        return Err(io::Error::other(format!("Выбрано {count} строк вместо двух.")).into());
    }
    view.update(cx, |view, _, cx| {
        view.selection_add_to_local_playlist_for_capture(id, cx)
    })?;
    let first = await_completed_selection(view, cx, "Добавлено в плейлист: 2 из 2").await?;
    let added = MainView::track_destination_count_for_capture(id)
        .await
        .map_err(io::Error::other)?;
    frame(view, scene, &directory, "added", cx)?;
    if added != 2 {
        return Err(
            io::Error::other(format!("Первый массовый набор записал {added} записи.")).into(),
        );
    }
    select_tracks(view, scene, &["Первые шаги", "Тихий вечер"], cx).await?;
    view.update(cx, |view, _, cx| {
        view.selection_playlists_open_for_capture(cx)
    })?;
    view.update(cx, |view, _, cx| {
        view.selection_add_to_local_playlist_for_capture(id, cx)
    })?;
    let second = await_completed_selection(view, cx, "Добавлено в плейлист: 2 из 2").await?;
    let repeated = MainView::track_destination_count_for_capture(id)
        .await
        .map_err(io::Error::other)?;
    frame(view, scene, &directory, "repeated", cx)?;
    if repeated != 2 {
        return Err(
            io::Error::other(format!("Повторное нажатие добавило записи: {repeated}.")).into(),
        );
    }
    let extra = stand.requests().len() - before_requests;
    if extra != 0 {
        return Err(io::Error::other(format!(
            "Повторное добавление в ручной плейлист отправило {extra} запросов."
        ))
        .into());
    }
    fs::write(
        directory.join("mass-playlist.json"),
        serde_json::to_vec_pretty(&json!({
            "selected": count,
            "first_notice": first,
            "first_count": added,
            "repeat_notice": second,
            "repeat_count": repeated,
            "extra_requests": extra,
        }))?,
    )?;
    println!("ручной плейлист: 2 из 2, повтор без дублей и без запросов");
    Ok(())
}

async fn prepare_remote_selection(
    view: WindowHandle<MainView>,
    scene: Scene,
    sound: &Path,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<String> {
    view.update(cx, |view, window, cx| {
        view.reset_library_location_for_capture(cx);
        view.sample_library_for_capture(sound, window, cx)
    })?;
    wait_library_snapshot(view, cx).await?;
    view.update(cx, |view, _, cx| view.scroll_library_home_for_capture(cx))?;
    draw(AnyWindowHandle::from(view), scene, None, cx)?;
    let profile = MainView::connect_jellyfin_stand_for_capture(stand.server(), ALPHA.into())
        .await
        .map_err(io::Error::other)?;
    view.update(cx, |view, _, cx| {
        view.show_capture_accounts_for_capture(
            vec![(mediadeka::providers::ProviderId::Jellyfin, profile.clone())],
            cx,
        )
    })?;
    view.update(cx, |view, _, cx| {
        view.sample_jellyfin_for_capture(&profile, &STAND_TRACKS, cx);
        view.sort_library_by_title_for_capture(cx);
    })?;
    selection::filter_matching(view, "стендовая", STAND_TITLES.len(), cx).await?;
    selection::expose_rows(view, cx)?;
    let ranks = view.update(cx, |view, _, _| {
        STAND_TITLES.map(|title| view.library_rank_of_title_for_capture(title))
    })?;
    if ranks != [Some(0), Some(1)] {
        return Err(io::Error::other(format!(
            "Ожидался порядок строк Jellyfin по названию: {ranks:?}."
        ))
        .into());
    }
    Ok(profile)
}

pub(super) async fn capture_remote_preview(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let profile = prepare_remote_selection(view, scene, sound, stand, cx).await?;
    let directory = output.join("mass-preview");
    fs::create_dir_all(&directory)?;
    let raw = raw(view);
    select_tracks(view, scene, &STAND_TITLES, cx).await?;
    let before = view.update(cx, |view, _, cx| {
        view.playback_command_state_for_capture(cx)
    })?;
    let playlist = stand.playlist();
    open_targets(view, cx, 1).await?;
    activate_selection_control(view, JELLYFIN_PLAYLIST, cx)?;
    let capture = |phase: &str, cx: &mut AsyncApp| -> gpui::Result<Value> {
        frame(view, scene, &directory, phase, cx)?;
        accessibility(raw, &directory.join(format!("{phase}-a11y.json")), cx)
    };
    let preview = capture("preview-open", cx)?;
    if focused(&preview) != Some(named(CANCEL).as_str())
        || !node(&preview, PREVIEW).is_some_and(|node| {
            node["aria"]["label"]
                .as_str()
                .is_some_and(|label| label.ends_with("К добавлению: 2."))
        })
    {
        return Err(io::Error::other(format!(
            "Enter должен показать назначение двух записей и перенести фокус на «Отмена». Фокус: {:?}.",
            focused(&preview)
        ))
        .into());
    }
    filters::key(raw, "tab", cx)?;
    let confirmation = capture("preview-confirm-focused", cx)?;
    if focused(&confirmation) != Some(named(CONFIRM).as_str()) {
        return Err(io::Error::other("Tab не дошёл до подтверждения предпросмотра.").into());
    }
    filters::key(raw, "shift-tab", cx)?;
    let cancel = capture("preview-cancel-focused", cx)?;
    if focused(&cancel) != Some(named(CANCEL).as_str()) {
        return Err(io::Error::other("Shift+Tab не вернул фокус кнопке отмены.").into());
    }
    filters::key(raw, "enter", cx)?;
    let returned = capture("preview-canceled", cx)?;
    let unchanged = view.update(cx, |view, _, cx| {
        view.library_selection_for_capture(cx).0 == STAND_TITLES.len()
            && view.playback_command_state_for_capture(cx) == before
    })?;
    let no_write = stand.appends().is_empty() && stand.playlist() == playlist;
    if node(&returned, PREVIEW).is_some()
        || focused(&returned) != Some(named(JELLYFIN_PLAYLIST).as_str())
        || !no_write
        || !unchanged
    {
        return Err(io::Error::other(format!(
            "Отмена должна вернуть фокус назначению и сохранить выбор, очередь и плейлист. Фокус: {:?}, выбор и плеер: {unchanged}, записи отсутствуют: {no_write}.",
            focused(&returned)
        ))
        .into());
    }
    fs::write(
        directory.join("preview.json"),
        serde_json::to_vec_pretty(&json!({
            "scene": scene.name,
            "dpi": scene.dpi,
            "playlist_appends": stand.appends(),
            "playback": before,
            "selected": STAND_TITLES.len(),
            "opened_focus": focused(&preview),
            "confirm_focus": focused(&confirmation),
            "returned_focus": focused(&returned),
        }))?,
    )?;
    MainView::disconnect_jellyfin_stand_for_capture(profile)
        .await
        .map_err(io::Error::other)?;
    Ok(())
}

pub(super) async fn capture_remote_partial(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    sound: &Path,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("mass-remote");
    fs::create_dir_all(&directory)?;
    let profile = prepare_remote_selection(view, scene, sound, stand, cx).await?;
    capture_remote_favorites(view, scene, output, stand, cx).await?;
    wait_library_snapshot(view, cx).await?;
    stand.fail_append_for(STAND_TRACKS[1]);
    select_tracks(view, scene, &REVERSE_CLICK_ORDER, cx).await?;
    let selected = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx).0)?;
    if selected != STAND_TITLES.len() {
        return Err(io::Error::other(format!(
            "После обновления для записи в плейлист выбрано {selected} строк вместо двух."
        ))
        .into());
    }
    let targets = open_targets(view, cx, 1).await?;
    frame(view, scene, &directory, "panel", cx)?;
    activate_selection_control(view, JELLYFIN_PLAYLIST, cx)?;
    frame(view, scene, &directory, "confirmation", cx)?;
    accessibility(raw(view), &directory.join("confirmation-a11y.json"), cx)?;
    activate_selection_control(view, CANCEL, cx)?;
    view.update(cx, |view, _, cx| {
        view.selection_confirm_remote_playlist_for_capture(cx);
    })?;
    if !stand.appends().is_empty() {
        return Err(
            io::Error::other("Предпросмотр или отмена отправили запись в плейлист.").into(),
        );
    }
    confirm_remote_playlist(view, cx)?;
    let notice = await_notice_prefix(view, cx, "Добавлено в плейлист: 1 из 2").await?;
    frame(view, scene, &directory, "partial", cx)?;
    let tree = accessibility(raw(view), &directory.join("partial-a11y.json"), cx)?;
    let status = node(&tree, "player-message")
        .and_then(|node| node["aria"]["label"].as_str())
        .unwrap_or_default()
        .to_owned();
    let appends = stand.appends();
    if !appends
        .iter()
        .map(|(_, track)| track.as_str())
        .eq(STAND_TRACKS)
    {
        return Err(io::Error::other(format!(
            "Стенд получил {appends:?}, ожидается порядок строк {STAND_TRACKS:?}."
        ))
        .into());
    }
    if status != notice {
        return Err(io::Error::other(format!(
            "Статус плеера {status:?} не совпал с сообщением {notice:?}."
        ))
        .into());
    }
    if stand.playlist() != vec![STAND_TRACKS[0].to_owned()] {
        return Err(io::Error::other(format!(
            "Стенд сохранил {:?} вместо одной подтверждённой записи.",
            stand.playlist()
        ))
        .into());
    }
    stand.clear_append_failure();
    select_tracks(view, scene, &REVERSE_CLICK_ORDER, cx).await?;
    open_targets(view, cx, 1).await?;
    confirm_remote_playlist(view, cx)?;
    let repeat = await_completed_selection(view, cx, "Добавлено в плейлист: 2 из 2").await?;
    let repeat_appends = stand.appends();
    if repeat_appends.len() != 3
        || !repeat_appends.starts_with(&appends)
        || repeat_appends[2].1 != STAND_TRACKS[1]
    {
        return Err(io::Error::other(format!(
            "Повтор отправил {repeat_appends:?} вместо одного недостающего поверх {appends:?}."
        ))
        .into());
    }
    let playlist = stand.playlist();
    if !playlist.iter().map(String::as_str).eq(STAND_TRACKS) {
        return Err(io::Error::other(format!(
            "Повтор сохранил {playlist:?} вместо записей в порядке строк {STAND_TRACKS:?}."
        ))
        .into());
    }
    frame(view, scene, &directory, "repeated", cx)?;
    accessibility(raw(view), &directory.join("repeated-a11y.json"), cx)?;
    select_tracks(view, scene, &REVERSE_CLICK_ORDER, cx).await?;
    open_targets(view, cx, 1).await?;
    confirm_remote_playlist(view, cx)?;
    let idempotent = await_completed_selection(view, cx, "Добавлено в плейлист: 2 из 2").await?;
    if stand.appends() != repeat_appends || stand.playlist() != playlist {
        return Err(io::Error::other(format!(
            "Полный повтор изменил плейлист: запросов {}, записей {}.",
            stand.appends().len(),
            stand.playlist().len()
        ))
        .into());
    }
    fs::write(
        directory.join("mass-remote.json"),
        serde_json::to_vec_pretty(&json!({
            "choices": targets,
            "row_order": STAND_TITLES,
            "click_order": REVERSE_CLICK_ORDER,
            "notice": notice,
            "status_label": status,
            "appends": appends,
            "repeat_notice": repeat,
            "repeat_appends": repeat_appends,
            "idempotent_notice": idempotent,
            "playlist": playlist,
        }))?,
    )?;
    MainView::disconnect_jellyfin_stand_for_capture(profile)
        .await
        .map_err(io::Error::other)?;
    println!(
        "{}: площадочный плейлист, частичный успех 1 из 2, повтор без дублей",
        scene.name
    );
    Ok(())
}

pub(super) async fn capture_remote_favorites(
    view: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    stand: &Stand,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = output.join("mass-favorites");
    fs::create_dir_all(&directory)?;
    stand.fail_favorite_for(STAND_TRACKS[1]);
    draw(AnyWindowHandle::from(view), scene, None, cx)?;
    select_tracks(view, scene, &STAND_TITLES, cx).await?;
    let selected = view.update(cx, |view, _, cx| view.library_selection_for_capture(cx).0)?;
    if selected != STAND_TITLES.len() {
        return Err(io::Error::other(format!(
            "Для массовых лайков выбрано {selected} строк вместо двух."
        ))
        .into());
    }
    let before = stand.favorites().len();
    view.update(cx, |view, _, cx| {
        view.selection_save_favorites_for_capture(cx)
    })?;
    let notice = await_notice_prefix(view, cx, "Сохранено в избранное:").await?;
    if !notice.contains("1 из 2") {
        return Err(io::Error::other(format!(
            "Массовые лайки сообщили {notice:?} вместо частичного успеха."
        ))
        .into());
    }
    frame(view, scene, &directory, "partial", cx)?;
    let favorites = stand.favorites();
    let made = &favorites[before..];
    let ids: std::collections::BTreeSet<_> = made.iter().map(|(_, id)| id.as_str()).collect();
    if !ids.contains(STAND_TRACKS[0]) || !ids.contains(STAND_TRACKS[1]) {
        return Err(io::Error::other(format!(
            "Массовые лайки обратились к {ids:?} вместо двух записей."
        ))
        .into());
    }
    fs::write(
        directory.join("mass-favorites.json"),
        serde_json::to_vec_pretty(&json!({
            "notice": notice,
            "favorites": made,
        }))?,
    )?;
    println!("массовые лайки: 1 из 2, отказ площадки учтён");
    Ok(())
}

async fn open_targets(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    expected: usize,
) -> gpui::Result<usize> {
    activate_selection_control(view, DESTINATIONS, cx)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let choices = view.update(cx, |view, _, _| view.remote_playlist_choices_for_capture())?;
        if let Some(targets) = choices {
            if targets != expected {
                return Err(io::Error::other(format!(
                    "Ожидался {expected} площадочный плейлист, получено {targets}."
                ))
                .into());
            }
            return Ok(targets);
        }
        if Instant::now() >= deadline {
            let error = view.update(cx, |view, _, _| view.remote_playlist_error_for_capture())?;
            return Err(io::Error::other(format!(
                "Панель площадочных плейлистов не загрузилась: {error:?}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn confirm_remote_playlist(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    activate_selection_control(view, JELLYFIN_PLAYLIST, cx)?;
    activate_selection_control(view, CONFIRM, cx)
}

fn activate_selection_control(
    view: WindowHandle<MainView>,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    view.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx);
    })?;
    filters::activate(raw(view), id, cx)
}

async fn select_tracks(
    view: WindowHandle<MainView>,
    scene: Scene,
    titles: &[&str],
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    let mut positions = Vec::new();
    for title in titles {
        let rank = view
            .update(cx, |view, _, _| {
                view.library_rank_of_title_for_capture(title)
            })?
            .ok_or_else(|| io::Error::other(format!("Нет строки «{title}» для выбора.")))?;
        positions.push(selection::track_point(view, rank, cx)?);
    }
    for position in positions {
        ctrl_click(raw, position, cx)?;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    draw(raw, scene, None, cx)?;
    Ok(())
}

async fn await_notice_prefix(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    prefix: &str,
) -> gpui::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut last = None;
    loop {
        let notice = view.update(cx, |view, _, cx| view.notice_for_capture(cx))?;
        if let Some(notice) = notice {
            if notice.starts_with(prefix) {
                return Ok(notice);
            }
            last = Some(notice);
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Не дождались сообщения «{prefix}»: {last:?}.")).into(),
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

async fn await_completed_selection(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    expected: &str,
) -> gpui::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (notice, selected) = view.update(cx, |view, _, cx| {
            (
                view.notice_for_capture(cx),
                view.library_selection_for_capture(cx).0,
            )
        })?;
        if selected == 0 && notice.as_deref() == Some(expected) {
            return Ok(expected.to_owned());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "Не дождались завершения выделения и сообщения «{expected}»: выбрано {selected}, {notice:?}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn raw(view: WindowHandle<MainView>) -> AnyWindowHandle {
    AnyWindowHandle::from(view)
}
