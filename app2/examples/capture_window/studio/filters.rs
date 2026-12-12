use std::path::Path;

use gpui::{AnyWindowHandle, AsyncApp};

use super::{Scene, focused, frame, key, named, node, node_label, press, require, snapshot};

const SORT: &str = "tracks-sort-trigger";
const MENU: &str = "tracks-sort-menu";
const SEARCH: &str = "tracks-search-trigger";

pub(super) fn verify(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    press(raw, &named(SORT), cx)?;
    let opened = frame(raw, scene, output, "tracks-sort-open", cx)?;
    require(
        node(&opened, MENU).is_some()
            && node(&opened, "track-sort-recent")
                .is_some_and(|item| item["aria"]["selected"] == true)
            && node(&opened, "tracks-list").is_some_and(|item| item["aria"]["selected"] == true),
        "Меню треков должно показать текущую сортировку и формат.",
    )?;
    key(raw, "home", cx)?;
    key(raw, "down", cx)?;
    key(raw, "enter", cx)?;
    let selected = snapshot(raw, cx)?;
    require(
        node_label(&selected, SORT) == Some("Сортировка и формат · По названию")
            && focused(&selected) == Some(named(SORT).as_str()),
        "Меню должно выбрать сортировку и вернуть фокус.",
    )?;
    press(raw, &named(SORT), cx)?;
    key(raw, "home", cx)?;
    key(raw, "enter", cx)?;
    press(raw, &named(SEARCH), cx)?;
    let search = frame(raw, scene, output, "tracks-search-open", cx)?;
    require(
        focused(&search) == Some(named("music-filter").as_str()),
        "Лупа должна раскрыть поиск и сфокусировать поле.",
    )?;
    key(raw, "escape", cx)?;
    let returned = snapshot(raw, cx)?;
    require(
        node(&returned, "music-filter").is_none()
            && focused(&returned) == Some(named(SEARCH).as_str()),
        "Escape должен закрыть поиск и вернуть фокус лупе.",
    )?;
    Ok(())
}
