use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollWheelEvent,
    WindowHandle, point, px,
};
use mediadeka::MainView;
use serde_json::{Value, json};

use super::{
    super::{
        home::activate_control,
        sound::{accessibility, node},
    },
    Scene, frame, wait_library_snapshot,
};

const SORT: &str = "tracks-sort-trigger";
const FILTERS: &str = "tracks-filters-trigger";
pub(super) const SEARCH: &str = "tracks-search-trigger";
const LOCAL: &str = "liked-source-local";
const SPOTIFY: &str = "liked-source-spotify";
const YANDEX: &str = "liked-source-yandex-music";
const YOUTUBE: &str = "liked-source-youtube-music";
const DOWNLOADED: &str = "library-downloaded";
const QUERY: &str = "шаги";

pub(super) async fn check(
    view: WindowHandle<MainView>,
    scene: Scene,
    directory: &Path,
    all: Value,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let raw = AnyWindowHandle::from(view);
    let initial = accessibility(raw, &directory.join("tracks-a11y.json"), cx)?;
    require(
        node(&initial, SEARCH).is_some() && node(&initial, "music-filter").is_none(),
        "Поиск должен открываться из кнопки.",
    )?;
    require(
        node(&initial, FILTERS).is_some()
            && node(&initial, "tracks-play-all").is_some()
            && node(&initial, "tracks-filter-options").is_none(),
        "Поиск, воспроизведение и раскрытие фильтров должны быть в закреплённой панели.",
    )?;
    activate(raw, FILTERS, cx)?;
    let expanded = accessibility(raw, &directory.join("tracks-filters-open-a11y.json"), cx)?;
    require(
        node(&expanded, "tracks-filter-options").is_some()
            && node(&expanded, "liked-source-all").is_none()
            && all["sources"] == json!([])
            && [LOCAL, SPOTIFY, YANDEX, YOUTUBE].into_iter().all(|id| {
                node(&expanded, id).is_some_and(|node| node["aria"]["toggled"] == "False")
            }),
        "Начальное состояние фильтров должно показывать все треки без выбранных площадок.",
    )?;
    key(raw, "escape", cx)?;
    let collapsed = accessibility(raw, &directory.join("tracks-filters-closed-a11y.json"), cx)?;
    require(
        node(&collapsed, "tracks-filter-options").is_none() && focused(&collapsed, FILTERS),
        "Escape возвращает фокус к кнопке фильтров.",
    )?;
    require(
        node(&initial, "track-column-Альбом").is_some() == (scene.width > 1000.),
        "Альбом должен иметь отдельную колонку только в широком окне.",
    )?;
    require(
        node(&initial, "library-track-album-0").is_some(),
        "Альбом первой строки должен остаться доступным.",
    )?;

    let (row, cover) = view
        .update(cx, |view, window, _| {
            view.library_track_geometry_for_capture(0, window)
        })?
        .ok_or_else(|| io::Error::other("Нет геометрии первой строки."))?;
    let (viewport, _, extent) =
        view.update(cx, |view, _, _| view.library_scroll_bounds_for_capture())?;
    require(
        (row.right() - viewport.left()) / viewport.size.width > 0.9,
        "Строка не заполняет рабочую область.",
    )?;
    let actions_point = point(row.right() - px(20.), row.center().y);
    inputs(
        raw,
        [MouseMoveEvent {
            position: actions_point,
            ..Default::default()
        }
        .to_platform_input()],
        cx,
    )?;
    frame(view, scene, directory, "tracks-hover-actions", cx)?;
    let idle = image::open(directory.join("tracks.png"))?.to_rgb8();
    let hover = image::open(directory.join("tracks-hover-actions.png"))?.to_rgb8();
    let y = f32::from(row.center().y) as u32;
    for x in [row.left() + px(4.), row.right() - px(6.)] {
        let x = f32::from(x) as u32;
        let luminance = |pixel: &image::Rgb<u8>| {
            pixel
                .0
                .iter()
                .map(|&channel| u16::from(channel))
                .sum::<u16>()
        };
        require(
            luminance(hover.get_pixel(x, y)) > luminance(idle.get_pixel(x, y)) + 7,
            "Наведение над действиями не выделило всю ширину строки.",
        )?;
    }
    let grip = view
        .update(cx, |view, window, _| {
            view.track_column_grip_for_capture(window)
        })?
        .ok_or_else(|| io::Error::other("Нет границы колонки."))?;
    let (start, width) = grip;
    drag(raw, start, point(start.x - px(36.), start.y), cx)?;
    let changed = view
        .update(cx, |view, window, _| {
            view.track_column_grip_for_capture(window)
        })?
        .ok_or_else(|| io::Error::other("После перетаскивания нет границы колонки."))?;
    require(
        changed.1 > width + 10.,
        "Перетаскивание не изменило ширину колонки.",
    )?;

    if extent > 35. {
        for target in [
            point(cover.right() + px(25.), row.center().y),
            actions_point,
        ] {
            wheel(raw, target, -135., cx)?;
            let scrolled =
                view.update(cx, |view, _, _| view.library_scroll_bounds_for_capture().1)?;
            require(
                scrolled > 35.,
                "Колесо над строкой или кнопкой не прокрутило список.",
            )?;
            wheel(raw, target, 135., cx)?;
            let top = view.update(cx, |view, _, _| view.library_scroll_bounds_for_capture().1)?;
            require(top < 1., "Обратная прокрутка не вернула список к началу.")?;
        }
    }

    key(raw, "ctrl-f", cx)?;
    let keyboard_search = accessibility(raw, &directory.join("tracks-ctrl-f-a11y.json"), cx)?;
    require(
        focused(&keyboard_search, "music-filter"),
        "Ctrl+F не сфокусировал поиск.",
    )?;
    let outside = point(row.left() + px(18.), row.top() - px(12.));
    click(raw, outside, cx)?;
    let collapsed = accessibility(
        raw,
        &directory.join("tracks-empty-search-collapsed-a11y.json"),
        cx,
    )?;
    require(
        node(&collapsed, "music-filter").is_none() && node(&collapsed, SEARCH).is_some(),
        "Клик снаружи не свернул пустой поиск.",
    )?;
    activate(raw, SORT, cx)?;
    let sorts = accessibility(raw, &directory.join("tracks-sort-a11y.json"), cx)?;
    if !scene.reduced {
        cx.background_executor()
            .timer(Duration::from_millis(170))
            .await;
    }
    frame(view, scene, directory, "tracks-sort-open", cx)?;
    let panel = view
        .update(cx, |view, window, _| {
            view.glass_menu_bounds_for_capture("tracks-sort-menu", window)
        })?
        .ok_or_else(|| io::Error::other("Нет геометрии стеклянного меню."))?;
    let item_height = if scene.height < 500. { 32. } else { 34. };
    let hover_option = point(
        panel.right() - px(36.),
        panel.top() + px(7. + item_height * 2.5),
    );
    inputs(
        raw,
        [MouseMoveEvent {
            position: hover_option,
            ..Default::default()
        }
        .to_platform_input()],
        cx,
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(95))
        .await;
    frame(view, scene, directory, "tracks-sort-hover", cx)?;
    let sample = |filename| -> gpui::Result<u16> {
        let frame = image::open(directory.join(filename))?.to_rgb8();
        Ok(frame
            .get_pixel(
                f32::from(hover_option.x) as u32,
                f32::from(hover_option.y) as u32,
            )
            .0
            .iter()
            .map(|&channel| u16::from(channel))
            .sum())
    };
    require(
        sample("tracks-sort-hover.png")? > sample("tracks-sort-open.png")? + 8,
        "Нейтральная подсветка пункта не появилась под указателем.",
    )?;
    key(raw, "escape", cx)?;
    let closed = accessibility(raw, &directory.join("tracks-sort-closed-a11y.json"), cx)?;
    let (exiting, animate) = view.update(cx, |view, window, cx| {
        (
            view.glass_menu_bounds_for_capture("tracks-sort-menu", window)
                .is_some(),
            !scene.reduced
                && !cx.reduce_motion()
                && window.is_window_active()
                && window.is_visible(),
        )
    })?;
    require(
        node(&closed, "tracks-sort-menu").is_none() && focused(&closed, SORT) && exiting == animate,
        &format!(
            "При закрытии меню должно вернуть фокус, оставив только визуальный переход. Видимый переход {exiting}, ожидается {animate}."
        ),
    )?;
    if !scene.reduced {
        cx.background_executor()
            .timer(Duration::from_millis(170))
            .await;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let finished = view.update(cx, |view, window, _| {
            view.glass_menu_bounds_for_capture("tracks-sort-menu", window)
                .is_none()
        })?;
        require(finished, "Стеклянный слой не исчез после закрытия.")?;
    }
    activate(raw, SORT, cx)?;
    click(raw, hover_option, cx)?;
    wait_library_snapshot(view, cx).await?;
    let by_name = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        by_name["sort"] == "По названию",
        "Нажатие на пункт меню не применило сортировку.",
    )?;
    activate(raw, SORT, cx)?;
    inputs(
        raw,
        [MouseMoveEvent {
            position: hover_option,
            ..Default::default()
        }
        .to_platform_input()],
        cx,
    )?;
    frame(view, scene, directory, "tracks-sort-active-hover", cx)?;
    key(raw, "enter", cx)?;
    wait_library_snapshot(view, cx).await?;
    let keyed = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        keyed["sort"] == "По названию",
        "Клавиатурный выбор активного пункта изменил порядок.",
    )?;
    activate(raw, SORT, cx)?;
    click(raw, hover_option, cx)?;
    wait_library_snapshot(view, cx).await?;
    let clicked = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        clicked["sort"] == "По названию",
        "Нажатие на активный пункт изменило порядок.",
    )?;
    activate(raw, SORT, cx)?;
    for id in [
        "track-sort-title",
        "track-sort-recent",
        "track-sort-artist",
        "track-sort-album",
        "tracks-compact",
        "tracks-list",
    ] {
        require(
            node(&sorts, id).is_some(),
            "Отсутствует сортировка или формат.",
        )?;
    }
    key(raw, "home", cx)?;
    key(raw, "down", cx)?;
    key(raw, "down", cx)?;
    key(raw, "down", cx)?;
    key(raw, "enter", cx)?;
    wait_library_snapshot(view, cx).await?;
    let sorted = frame(view, scene, directory, "tracks-by-album", cx)?;
    require(
        sorted["sort"] == "По альбому",
        "Сортировка по альбому не применилась.",
    )?;
    activate(raw, SORT, cx)?;
    key(raw, "end", cx)?;
    key(raw, "up", cx)?;
    key(raw, "enter", cx)?;
    let compact = frame(view, scene, directory, "tracks-compact", cx)?;
    let after = view.update(cx, |view, window, _| {
        view.library_track_geometry_for_capture(0, window)
    })?;
    require(
        after.is_some_and(|(new, _)| new.size.height < row.size.height),
        "Формат «Компактный» не уменьшил строку.",
    )?;

    activate(raw, FILTERS, cx)?;
    activate(raw, SPOTIFY, cx)?;
    wait_library_snapshot(view, cx).await?;
    let spotify = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(spotify["tracks"] == 4, "Не применился фильтр Spotify.")?;
    activate(raw, YOUTUBE, cx)?;
    wait_library_snapshot(view, cx).await?;
    let combined = frame(view, scene, directory, "tracks-two-sources", cx)?;
    let selected = accessibility(raw, &directory.join("tracks-two-sources-a11y.json"), cx)?;
    require(
        combined["tracks"] == 7
            && [SPOTIFY, YOUTUBE].into_iter().all(|id| {
                node(&selected, id).is_some_and(|node| node["aria"]["toggled"] == "True")
            }),
        "Две площадки должны объединять треки без повторов и оставаться выбранными.",
    )?;
    choose_filter(view, raw, SPOTIFY, cx)?;
    wait_library_snapshot(view, cx).await?;
    let youtube = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        youtube["tracks"] == 4 && youtube["sources"] == json!(["YouTube Music"]),
        "Повторное нажатие Spotify должно оставить YouTube Music.",
    )?;
    choose_filter(view, raw, DOWNLOADED, cx)?;
    wait_library_snapshot(view, cx).await?;
    let downloads = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        downloads["tracks"] == 0 && downloads["only_downloaded"] == true,
        "Фильтр скачанных должен учитывать выбранную площадку.",
    )?;
    choose_filter(view, raw, YOUTUBE, cx)?;
    wait_library_snapshot(view, cx).await?;
    let restored_all = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        restored_all["tracks"] == 14
            && restored_all["sources"] == json!([])
            && restored_all["only_downloaded"] == false,
        &format!("Пространство «Все» потеряло своё состояние фильтра: {restored_all}"),
    )?;
    choose_filter(view, raw, YOUTUBE, cx)?;
    wait_library_snapshot(view, cx).await?;
    let restored_youtube = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        restored_youtube["tracks"] == 0
            && restored_youtube["sources"] == json!(["YouTube Music"])
            && restored_youtube["only_downloaded"] == true,
        &format!("YouTube Music потерял собственный фильтр скачанных: {restored_youtube}"),
    )?;
    choose_filter(view, raw, YOUTUBE, cx)?;
    wait_library_snapshot(view, cx).await?;
    choose_filter(view, raw, DOWNLOADED, cx)?;
    wait_library_snapshot(view, cx).await?;
    let downloads = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        downloads["tracks"] == 2
            && downloads["sources"] == json!([])
            && downloads["only_downloaded"] == true,
        &format!("Фильтр скачанных в пространстве «Все» должен показать два трека: {downloads}"),
    )?;
    choose_filter(view, raw, DOWNLOADED, cx)?;
    wait_library_snapshot(view, cx).await?;
    choose_filter(view, raw, YANDEX, cx)?;
    wait_library_snapshot(view, cx).await?;
    choose_filter(view, raw, "track-filter-live", cx)?;
    wait_library_snapshot(view, cx).await?;
    let edition = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        edition["tracks"] == 1,
        "Фильтр версии оставляет концертную запись.",
    )?;
    choose_filter(view, raw, "track-filter-live", cx)?;
    wait_library_snapshot(view, cx).await?;
    key(raw, "escape", cx)?;
    let recordings = frame(view, scene, directory, "tracks-recording-platforms", cx)?;
    let tree = accessibility(
        raw,
        &directory.join("tracks-recording-platforms-a11y.json"),
        cx,
    )?;
    let labels: Vec<_> = tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| {
            node["element_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("Name(\"library-row-"))
        })
        .filter_map(|node| node["aria"]["label"].as_str())
        .collect();
    let studio = labels
        .iter()
        .filter(|label| label.split(" · ").any(|part| part == "Огни"))
        .collect::<Vec<_>>();
    require(
        recordings["tracks"] == 2
            && studio.len() == 1
            && studio[0].contains("Spotify")
            && studio[0].contains("Яндекс Музыка")
            && labels
                .iter()
                .any(|label| label.contains("Огни (Live)") && !label.contains("Spotify")),
        "Совпадающий трек должен показать Spotify и Яндекс Музыку, концертная версия остаётся отдельной.",
    )?;
    activate(raw, FILTERS, cx)?;
    activate(raw, YANDEX, cx)?;
    wait_library_snapshot(view, cx).await?;
    activate(raw, LOCAL, cx)?;
    wait_library_snapshot(view, cx).await?;
    key(raw, "escape", cx)?;
    let local = frame(view, scene, directory, "tracks-local", cx)?;
    require(
        local["sources"] == json!(["Mediadeka"]) && local["tracks"] == 2,
        "Не выбран источник Mediadeka.",
    )?;
    activate(raw, "library-track-menu-0", cx)?;
    let actions = accessibility(raw, &directory.join("tracks-menu-a11y.json"), cx)?;
    require(
        node(&actions, "library-like-0").is_some()
            && node(&actions, "library-track-like-destinations")
                .is_some_and(|node| node["aria"]["label"] == "Куда сохранить лайк"),
        "Лайк строки остаётся на месте, а меню действий сохраняет выбор площадок.",
    )?;
    for id in [
        "track-playlist-action",
        "library-track-enqueue",
        "library-track-next",
        "track-radio-action",
    ] {
        require(node(&actions, id).is_some(), "Не найдена команда трека.")?;
    }
    require(
        active_menu_item(&actions, "track-play-action"),
        "Первый пункт меню должен запускать выбранный трек.",
    )?;
    key(raw, "down", cx)?;
    let next = accessibility(raw, &directory.join("tracks-menu-next-a11y.json"), cx)?;
    require(
        active_menu_item(&next, "library-track-next"),
        "Первое действие с очередью должно ставить трек следующим.",
    )?;
    key(raw, "down", cx)?;
    let append = accessibility(raw, &directory.join("tracks-menu-append-a11y.json"), cx)?;
    require(
        active_menu_item(&append, "library-track-enqueue")
            && node(&append, "library-track-enqueue")
                .is_some_and(|item| item["aria"]["label"] == "В конец очереди"),
        "Добавление в конец очереди должно следовать за действием «Играть следующим».",
    )?;
    focus_menu_item(raw, "track-playlist-action", cx)?;
    key(raw, "enter", cx)?;
    let targets = accessibility(raw, &directory.join("tracks-playlist-a11y.json"), cx)?;
    require(
        focused(&targets, "track-playlist-query"),
        "Фокус не перешёл в поиск плейлиста.",
    )?;
    let (parent, child) = view.update(cx, |view, window, _| {
        (
            view.glass_menu_bounds_for_capture("playlist-menu", window),
            view.glass_menu_bounds_for_capture("playlist-submenu", window),
        )
    })?;
    require(
        parent.zip(child).is_some_and(|(parent, child)| {
            child.left() >= parent.right() || child.right() <= parent.left()
        }),
        "Выбор плейлиста должен открываться сбоку от родительского меню.",
    )?;
    if !scene.reduced {
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
    }
    key(raw, "x", cx)?;
    key(raw, "down", cx)?;
    key(raw, "escape", cx)?;
    let actions = accessibility(raw, &directory.join("tracks-menu-returned-a11y.json"), cx)?;
    require(
        node(&actions, "track-playlist-action").is_some(),
        "Escape не вернул меню трека.",
    )?;
    focus_menu_item(raw, "track-radio-action", cx)?;
    key(raw, "enter", cx)?;
    let radio = accessibility(raw, &directory.join("tracks-radio-a11y.json"), cx)?;
    for label in ["Spotify", "Яндекс Музыка"] {
        require(
            radio["nodes"].as_object().is_some_and(|nodes| {
                nodes
                    .values()
                    .any(|node| node["aria"]["label"] == label && node["aria"]["disabled"] != true)
            }),
            "Не найдена площадка радио.",
        )?;
    }
    key(raw, "escape", cx)?;
    key(raw, "escape", cx)?;
    let returned = accessibility(raw, &directory.join("tracks-menu-dismissed-a11y.json"), cx)?;
    require(
        focused(&returned, "library-track-menu-0"),
        "Меню трека не вернуло фокус.",
    )?;
    check_like_submenu(view, scene, directory, cx).await?;

    activate(raw, SEARCH, cx)?;
    let opening_width = view.update(cx, |view, _, _| view.track_search_width_for_capture())?;
    let opened = accessibility(raw, &directory.join("tracks-search-open-a11y.json"), cx)?;
    require(
        focused(&opened, "music-filter"),
        "Лупа не сфокусировала поиск.",
    )?;
    if !scene.reduced {
        cx.background_executor()
            .timer(Duration::from_millis(170))
            .await;
    }
    frame(view, scene, directory, "tracks-search-open", cx)?;
    let opened_width = view.update(cx, |view, _, _| view.track_search_width_for_capture())?;
    let growth = opened_width - opening_width;
    require(
        opened_width >= 125.
            && if scene.reduced {
                growth.abs() < 1.
            } else {
                growth > 20.
            },
        "Поле поиска не соблюдает режим анимации.",
    )?;
    for character in QUERY.chars() {
        key(raw, &character.to_string(), cx)?;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut observations = Vec::new();
    let filtered = loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
        if observations.last() != Some(&state) {
            observations.push(state.clone());
        }
        let ready = state["pending"] == false && state["query"] == QUERY && state["tracks"] == 1;
        if ready || Instant::now() >= deadline {
            fs::write(
                directory.join("tracks-filtered-observations.json"),
                serde_json::to_vec_pretty(&observations)?,
            )?;
            let filtered = frame(view, scene, directory, "tracks-filtered", cx)?;
            require(
                ready && filtered["query"] == QUERY && filtered["tracks"] == 1,
                &format!("Поиск не отфильтровал список: {filtered}"),
            )?;
            break filtered;
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    };
    click(raw, outside, cx)?;
    let collapsed = accessibility(
        raw,
        &directory.join("tracks-active-search-collapsed-a11y.json"),
        cx,
    )?;
    let collapsed_state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        node(&collapsed, "music-filter").is_none()
            && node(&collapsed, SEARCH)
                .is_some_and(|node| node["aria"]["description"] == "Поиск активен")
            && collapsed_state["query"] == QUERY
            && collapsed_state["tracks"] == 1,
        "Свёрнутый поиск должен сохранять запрос и результат.",
    )?;
    activate(raw, SEARCH, cx)?;
    let reopened = accessibility(raw, &directory.join("tracks-search-reopened-a11y.json"), cx)?;
    require(
        node(&reopened, "music-filter").is_some_and(|node| node["aria"]["value"] == QUERY)
            && focused(&reopened, "music-filter"),
        "Лупа должна восстановить запрос в поле поиска.",
    )?;
    key(raw, "escape", cx)?;
    wait_library_snapshot(view, cx).await?;
    let escaped = accessibility(raw, &directory.join("tracks-search-closed-a11y.json"), cx)?;
    let escaped_state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        node(&escaped, "music-filter").is_none()
            && focused(&escaped, SEARCH)
            && escaped_state["query"] == QUERY
            && escaped_state["tracks"] == 1,
        "Escape должен свернуть поиск, вернуть фокус и сохранить результат.",
    )?;
    activate(raw, SEARCH, cx)?;
    activate(raw, "music-filter-clear", cx)?;
    wait_library_snapshot(view, cx).await?;
    let cleared = accessibility(raw, &directory.join("tracks-search-cleared-a11y.json"), cx)?;
    let cleared_state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
    require(
        focused(&cleared, "music-filter")
            && cleared_state["query"] == ""
            && cleared_state["sources"] == escaped_state["sources"],
        "Очистка должна снять запрос, сохранить площадку и оставить фокус в поиске.",
    )?;
    key(raw, "escape", cx)?;
    activate(raw, FILTERS, cx)?;
    activate(raw, LOCAL, cx)?;
    wait_library_snapshot(view, cx).await?;
    let reset = frame(view, scene, directory, "tracks-all-sources", cx)?;
    require(
        reset["tracks"] == all["tracks"] && reset["sources"] == json!([]),
        "Сброс площадки не вернул полный список.",
    )?;

    activate(raw, LOCAL, cx)?;
    key(raw, "escape", cx)?;
    let profile = std::env::var_os("MEDIADEKA_PROFILE_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Нет временного профиля проверки медиатеки."))?;
    let query = if scene.width >= 1500. {
        "широкий"
    } else {
        "узкий"
    };
    view.update(cx, |view, _, cx| view.retry_liked_for_capture(cx))?;
    wait_library_snapshot(view, cx).await?;
    MainView::reset_local_library_for_capture()
        .await
        .map_err(io::Error::other)?;
    let target_name = format!("Проверочный плейлист · {query}");
    let target_playlist = MainView::create_track_playlist_for_capture(target_name.clone(), vec![])
        .await
        .map_err(io::Error::other)?;
    let (source_name, source_query) = if scene.width >= 1500. {
        ("Исходный плейлист", "исходный")
    } else {
        ("Начальный плейлист", "начальный")
    };
    let source_playlist = MainView::create_track_playlist_for_capture(
        source_name.into(),
        vec![profile.join("local.wav")],
    )
    .await
    .map_err(io::Error::other)?;
    view.update(cx, |view, _, cx| view.retry_liked_for_capture(cx))?;
    wait_library_snapshot(view, cx).await?;
    wait_representative_playlist(view, Some(source_playlist), cx).await?;
    let local_for_write = frame(view, scene, directory, "tracks-local-for-write", cx)?;
    require(
        local_for_write["tracks"] == 1 && local_for_write["sources"] == json!(["Mediadeka"]),
        &format!(
            "Не загрузился локальный файл из временного плейлиста-источника: {local_for_write}"
        ),
    )?;
    activate(raw, "library-track-menu-0", cx)?;
    focus_menu_item(raw, "track-playlist-action", cx)?;
    key(raw, "enter", cx)?;
    for letter in query.chars() {
        key(raw, &letter.to_string(), cx)?;
    }
    let destination_id = format!("track-playlist-local-{target_playlist}");
    let target = (target_playlist, target_name.as_str());
    wait_playlist_membership(
        raw,
        target,
        query,
        false,
        &directory.join("tracks-playlist-search-a11y.json"),
        cx,
    )
    .await?;
    frame(view, scene, directory, "tracks-playlist-submenu", cx)?;
    key(raw, "enter", cx)?;
    let choice = accessibility(
        raw,
        &directory.join("tracks-playlist-add-choice-a11y.json"),
        cx,
    )?;
    require(
        active_menu_item(&choice, &destination_id),
        "Enter в поиске не выбрал проверочный плейлист.",
    )?;
    key(raw, "enter", cx)?;
    wait_representative_playlist(view, Some(target_playlist), cx).await?;
    wait_playlist_membership(
        raw,
        target,
        query,
        true,
        &directory.join("tracks-playlist-added-a11y.json"),
        cx,
    )
    .await?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let capture = directory.join("tracks-playlist-remove-choice-a11y.json");
    let mut choice = accessibility(raw, &capture, cx)?;
    if !active_menu_item(&choice, &destination_id) {
        key(raw, "down", cx)?;
        choice = accessibility(raw, &capture, cx)?;
    }
    require(
        active_menu_item(&choice, &destination_id),
        "Клавиатура не выбрала действие снятия членства.",
    )?;
    key(raw, "enter", cx)?;
    wait_representative_playlist(view, Some(source_playlist), cx).await?;
    wait_playlist_membership(
        raw,
        target,
        query,
        false,
        &directory.join("tracks-playlist-removed-a11y.json"),
        cx,
    )
    .await?;
    key(raw, "escape", cx)?;
    let parent = accessibility(raw, &directory.join("tracks-playlist-back-a11y.json"), cx)?;
    require(
        focused(&parent, "playlist-menu") && node(&parent, "track-playlist-query").is_none(),
        "Escape не вернул фокус в меню трека.",
    )?;
    key(raw, "escape", cx)?;
    let closed = accessibility(raw, &directory.join("tracks-playlist-closed-a11y.json"), cx)?;
    require(
        node(&closed, "playlist-menu").is_none() && focused(&closed, "library-track-menu-0"),
        "Escape не закрыл меню или не вернул фокус на кнопку трека.",
    )?;

    key(raw, "enter", cx)?;
    focus_menu_item(raw, "track-playlist-action", cx)?;
    key(raw, "right", cx)?;
    for letter in source_query.chars() {
        key(raw, &letter.to_string(), cx)?;
    }
    wait_playlist_membership(
        raw,
        (source_playlist, source_name),
        source_query,
        true,
        &directory.join("tracks-playlist-source-a11y.json"),
        cx,
    )
    .await?;
    key(raw, "enter", cx)?;
    let source_choice = accessibility(
        raw,
        &directory.join("tracks-playlist-source-choice-a11y.json"),
        cx,
    )?;
    require(
        active_menu_item(
            &source_choice,
            &format!("track-playlist-local-{source_playlist}"),
        ),
        "Клавиатура не выбрала исходный плейлист.",
    )?;
    key(raw, "enter", cx)?;
    wait_representative_playlist(view, None, cx).await?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let unlisted = accessibility(
        raw,
        &directory.join("tracks-playlist-unlisted-a11y.json"),
        cx,
    )?;
    require(
        node(&unlisted, "playlist-menu").is_none()
            && node(&unlisted, "track-playlist-query").is_none()
            && MainView::track_destination_count_for_capture(source_playlist)
                .await
                .map_err(io::Error::other)?
                == 0,
        "При удалении последнего вхождения меню должно закрыться.",
    )?;

    Ok(json!({
        "all": all,
        "sorted": sorted,
        "compact": compact,
        "local": local,
        "combined": combined,
        "recordings": recordings,
        "filtered": filtered,
        "reset": reset,
        "duration_column_dip_before_and_after_drag": [width, changed.1],
        "search_width_dip_opening_and_settled": [opening_width, opened_width],
        "reduced_motion": scene.reduced,
        "wheel_over_row_and_actions": extent > 35.,
        "keyboard_menus_and_search": true,
        "local_playlist_membership_counts": [0, 1, 0],
        "local_playlist_representatives": [Some(source_playlist), Some(target_playlist), Some(source_playlist), None::<i64>],
        "outside_click_collapses_search": true,
        "source_filters_in_toolbar": true,
        "hover_on_actions_highlights_full_row": true,
    }))
}

async fn wait_representative_playlist(
    view: WindowHandle<MainView>,
    expected: Option<i64>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let current = view.update(cx, |view, _, _| {
            view.library_representative_playlist_for_capture(0)
        })?;
        if current == expected {
            return Ok(());
        }
        require(
            Instant::now() < deadline,
            "Не обновился плейлист-представитель локальной записи.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

async fn wait_playlist_membership(
    raw: AnyWindowHandle,
    (id, name): (i64, &str),
    query: &str,
    present: bool,
    capture: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let choice_id = format!("track-playlist-local-{id}");
    let label = if present {
        format!("Убрать из плейлиста «{name}»")
    } else {
        format!("Добавить в плейлист «{name}»")
    };
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let tree = accessibility(raw, capture, cx)?;
        require(
            node(&tree, "track-playlist-query")
                .is_some_and(|field| field["aria"]["value"] == query),
            "Подменю плейлистов закрылось или потеряло запрос.",
        )?;
        let ready = node(&tree, &choice_id).is_some_and(|choice| {
            let aria = &choice["aria"];
            aria["role"] == "MenuItemCheckBox"
                && aria["label"] == label
                && aria["toggled"] == if present { "True" } else { "False" }
        });
        if ready
            && MainView::track_destination_count_for_capture(id)
                .await
                .map_err(io::Error::other)?
                == usize::from(present)
        {
            return Ok(());
        }
        require(
            Instant::now() < deadline,
            "Состояние пункта плейлиста и число треков в базе не подтвердили изменение.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn focus_menu_item(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let snapshot = |cx: &mut AsyncApp| -> gpui::Result<Value> {
        let json = raw.update(cx, |_, window, _| window.debug_a11y_tree_json())?;
        Ok(serde_json::from_str(json.as_deref().unwrap_or("null"))?)
    };
    let mut tree = snapshot(cx)?;
    require(
        node(&tree, id).is_some_and(|item| item["aria"]["role"] == "MenuItem"),
        &format!("В меню отсутствует пункт {id}."),
    )?;
    let item_count = tree["nodes"].as_object().map_or(0, |nodes| {
        nodes
            .values()
            .filter(|item| item["aria"]["role"] == "MenuItem")
            .count()
    });
    for _ in 0..item_count {
        if active_menu_item(&tree, id) {
            return Ok(());
        }
        key(raw, "down", cx)?;
        tree = snapshot(cx)?;
    }
    require(
        active_menu_item(&tree, id),
        &format!("Стрелка вниз не выбрала пункт меню {id}."),
    )
}

fn active_menu_item(tree: &Value, id: &str) -> bool {
    tree["active_descendant_focus"]
        .as_str()
        .is_some_and(|item| tree["nodes"][item]["element_id"] == format!("Name({id:?})"))
}

async fn check_like_submenu(
    view: WindowHandle<MainView>,
    scene: Scene,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    activate(raw, "library-track-menu-0", cx)?;
    focus_menu_item(raw, "library-track-like-destinations", cx)?;
    key(raw, "right", cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let like = accessibility(
            raw,
            &directory.join("tracks-like-destinations-a11y.json"),
            cx,
        )?;
        require(
            focused(&like, "like-destinations-submenu")
                && node(&like, "playlist-menu").is_some()
                && node(&like, "like-destinations-overlay").is_none(),
            "Команда лайка не открыла вложенное меню рядом с действиями трека.",
        )?;
        if node(&like, "like-destination-mediadeka").is_some() {
            require(
                like["nodes"].as_object().is_some_and(|nodes| {
                    nodes.values().all(|node| {
                        node["aria"]["role"] != "MenuItem" || node["aria"]["label"] != "Назад"
                    })
                }),
                "Подменю лайков содержит лишнюю команду «Назад».",
            )?;
            break;
        }
        require(
            Instant::now() < deadline,
            "Выбор площадки лайка не загрузился.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    let (parent, child) = view.update(cx, |view, window, _| {
        (
            view.glass_menu_bounds_for_capture("playlist-menu", window),
            view.glass_menu_bounds_for_capture("like-destinations-submenu", window),
        )
    })?;
    require(
        parent.zip(child).is_some_and(|(parent, child)| {
            child.left() >= parent.right() || child.right() <= parent.left()
        }),
        "Выбор площадки лайка должен открываться сбоку от родительского меню.",
    )?;
    if !scene.reduced {
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
    }
    frame(view, scene, directory, "tracks-likes-submenu", cx)?;
    key(raw, "enter", cx)?;
    wait_saved_like(raw, directory, cx).await?;
    wait_library_snapshot(view, cx).await?;
    key(raw, "left", cx)?;
    let actions = accessibility(
        raw,
        &directory.join("tracks-liked-menu-returned-a11y.json"),
        cx,
    )?;
    require(
        focused(&actions, "playlist-menu") && node(&actions, "like-destinations-submenu").is_none(),
        "Стрелка влево не вернула фокус в меню трека.",
    )?;
    key(raw, "right", cx)?;
    wait_saved_like(raw, directory, cx).await?;
    key(raw, "escape", cx)?;
    let actions = accessibility(
        raw,
        &directory.join("tracks-liked-menu-escape-a11y.json"),
        cx,
    )?;
    require(
        focused(&actions, "playlist-menu") && node(&actions, "like-destinations-submenu").is_none(),
        "Escape не закрыл подменю лайков.",
    )?;
    key(raw, "right", cx)?;
    let likes = view
        .update(cx, |view, _, _| view.track_like_menu_position_for_capture())?
        .ok_or_else(|| io::Error::other("Не измерена команда лайка в меню трека."))?;
    click(raw, likes, cx)?;
    let actions = accessibility(
        raw,
        &directory.join("tracks-liked-menu-toggle-a11y.json"),
        cx,
    )?;
    require(
        focused(&actions, "playlist-menu") && node(&actions, "like-destinations-submenu").is_none(),
        "Повторное нажатие команды лайка не закрыло его подменю.",
    )?;
    key(raw, "right", cx)?;
    click(raw, point(px(10.), px(scene.height * 0.5)), cx)?;
    let closed = accessibility(
        raw,
        &directory.join("tracks-liked-menu-outside-a11y.json"),
        cx,
    )?;
    require(
        focused(&closed, "library-track-menu-0")
            && node(&closed, "playlist-menu").is_none()
            && node(&closed, "like-destinations-submenu").is_none(),
        "Клик за пределами меню лайков не закрыл обе панели.",
    )?;
    key(raw, "enter", cx)?;
    focus_menu_item(raw, "library-track-like-destinations", cx)?;
    key(raw, "right", cx)?;
    wait_saved_like(raw, directory, cx).await?;
    key(raw, "enter", cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let state = view.update(cx, |view, _, _| view.liked_audit_for_capture())?;
        let tree = accessibility(raw, &directory.join("tracks-like-removed-a11y.json"), cx)?;
        if state["tracks"] == 2
            && node(&tree, "like-destination-mediadeka")
                .is_some_and(|item| item["aria"]["toggled"] == "False")
        {
            key(raw, "escape", cx)?;
            key(raw, "escape", cx)?;
            break;
        }
        require(
            Instant::now() < deadline,
            "Снятие лайка должно сохранить оба файла из локального плейлиста.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    Ok(())
}

async fn wait_saved_like(
    raw: AnyWindowHandle,
    directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let like = accessibility(raw, &directory.join("tracks-like-saved-a11y.json"), cx)?;
        if node(&like, "like-destination-mediadeka").is_some_and(|node| {
            node["aria"]["label"] == "Mediadeka · Сохранено" && node["aria"]["toggled"] == "True"
        }) {
            return Ok(());
        }
        require(
            Instant::now() < deadline,
            "Лайк Mediadeka не сохранился в подменю.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
}

fn require(condition: bool, message: &str) -> gpui::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message).into())
    }
}

fn focused(tree: &Value, id: &str) -> bool {
    tree["gpui_focus"]
        .as_str()
        .is_some_and(|focused| tree["nodes"][focused]["element_id"] == format!("Name({id:?})"))
}

fn choose_filter(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    view.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx);
    })?;
    activate(raw, id, cx)
}

pub(super) fn activate(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    activate_control(raw, id, cx)?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))
}

pub(super) fn key(raw: AnyWindowHandle, value: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let keystroke = Keystroke::parse(value)?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        window.draw(cx).clear(cx);
    })
}

fn wheel(
    raw: AnyWindowHandle,
    position: Point<Pixels>,
    delta: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    inputs(
        raw,
        [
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
        ],
        cx,
    )
}

fn click(raw: AnyWindowHandle, position: Point<Pixels>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let button = MouseButton::Left;
    inputs(
        raw,
        [
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            MouseDownEvent {
                position,
                button,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            MouseUpEvent {
                position,
                button,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
        ],
        cx,
    )
}

fn drag(
    raw: AnyWindowHandle,
    from: Point<Pixels>,
    to: Point<Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let button = MouseButton::Left;
    let moved = |position| {
        MouseMoveEvent {
            position,
            pressed_button: Some(button),
            ..Default::default()
        }
        .to_platform_input()
    };
    inputs(
        raw,
        [
            MouseMoveEvent {
                position: from,
                ..Default::default()
            }
            .to_platform_input(),
            MouseDownEvent {
                position: from,
                button,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            moved(point(from.x - px(8.), from.y)),
            moved(to),
            MouseUpEvent {
                position: to,
                button,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
        ],
        cx,
    )
}

fn inputs<const N: usize>(
    raw: AnyWindowHandle,
    inputs: [PlatformInput; N],
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for input in inputs {
            window.dispatch_event(input, cx);
            window.draw(cx).clear(cx);
        }
    })
}
