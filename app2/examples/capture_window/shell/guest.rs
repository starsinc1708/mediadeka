use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;
use serde_json::Value;

use super::{Scene, delay, draw, search_key};
use crate::{
    home::activate_control,
    silent_player::ensure_hidden,
    sound::{accessibility, activate_accessibility, node, node_label},
};

pub(super) async fn capture_routes(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let capture = Capture {
        window,
        raw,
        scene,
        output,
    };
    ensure_hidden(raw, cx)?;
    activate_accessibility(raw, cx)?;

    window.update(cx, |view, window, cx| {
        view.start_local_guest_for_capture(window, cx);
    })?;
    capture.activate("home-page", cx)?;
    require(
        home_selected(&capture.snapshot(cx)?),
        "Не удалось открыть «Главную» из готовой гостевой оболочки.",
    )?;
    window.update(cx, |view, window, cx| {
        view.start_home_skeleton_for_capture(window, cx);
    })?;
    capture.frame("home-loading", cx, |tree| {
        home_selected(tree)
            && status(tree, "home-skeleton", "Загружаем подборку")
            && absent(
                tree,
                &["home-empty-tracks", "home-empty-notice", "home-item-0"],
            )
    })?;

    window.update(cx, |view, window, cx| {
        view.start_local_guest_for_capture(window, cx);
    })?;
    capture.frame("home-empty", cx, |tree| {
        home_selected(tree)
            && button(tree, "home-open-library", "Открыть медиатеку")
            && absent(
                tree,
                &[
                    "home-skeleton",
                    "home-empty-tracks",
                    "home-empty-notice",
                    "home-item-0",
                ],
            )
    })?;

    window.update(cx, |view, window, cx| {
        view.show_local_guest_feed_for_capture(window, cx);
    })?;
    capture.activate("home-space-select", cx)?;
    let sources = accessibility(raw, &output.join("guest-source-menu-a11y.json"), cx)?;
    require(
        node_label(&sources, "home-space-guest").is_some_and(|label| label == "YouTube Music")
            && sources["nodes"].as_object().is_some_and(|nodes| {
                nodes.values().all(|node| {
                    !node["element_id"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("Name(\"home-space-account-")
                })
            }),
        "Меню площадок должно показывать гостевой источник без подключённых аккаунтов.",
    )?;
    let escape = gpui::Keystroke::parse("escape")?;
    raw.update(cx, |_, window, cx| window.dispatch_keystroke(escape, cx))?;
    let closed = capture.snapshot(cx)?;
    require(
        node(&closed, "home-space-menu").is_none(),
        "Меню пространства не закрылось после Esc.",
    )?;
    if scene.width == 800. {
        window.update(cx, |view, _, cx| {
            let origin = view.home_shelf_origin_for_capture();
            view.set_home_scroll_offset_for_capture((origin - 12.).max(0.), cx);
        })?;
    }
    capture.frame("guest-ready", cx, |tree| {
        home_selected(tree)
            && node(tree, "feed-section-0").is_some_and(|heading| {
                heading["aria"]["role"] == "Heading"
                    && heading["aria"]["label"] == "Знакомство с музыкой"
            })
            && node_label(tree, "home-item-0") == Some("Тихие улицы")
            && node_label(tree, "home-item-1") == Some("Отражения в окнах")
            && absent(
                tree,
                &["home-skeleton", "home-empty-tracks", "home-empty-notice"],
            )
    })?;

    window.update(cx, |view, window, cx| {
        view.set_home_scroll_offset_for_capture(0., cx);
        view.show_local_guest_issue_for_capture(window, cx);
    })?;
    capture.frame("guest-error", cx, |tree| {
        home_selected(tree)
            && status(
                tree,
                "home-empty-notice",
                "Сервис не смог загрузить подборку.",
            )
            && button(tree, "home-retry", "Повторить")
            && absent(tree, &["home-skeleton", "home-empty-tracks", "home-item-0"])
    })?;

    capture.capture_collections(cx).await
}

pub(super) async fn capture_search_error(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let capture = Capture {
        window,
        raw,
        scene,
        output,
    };
    for key in ["q", "z", "z", "q", "enter"] {
        search_key(raw, key, cx)?;
    }
    let complete = |tree: &Value| {
        node(tree, "music-search-error-0").is_some_and(|error| {
            error["aria"]["role"] == "Alert"
                && error["aria"]["label"]
                    .as_str()
                    .is_some_and(|label| label == "Не удалось завершить поиск. Попробуйте ещё раз.")
        }) && node(tree, "home-search").is_some_and(|field| field["aria"]["value"] == "qzzq")
            && absent(
                tree,
                &[
                    "music-search-loading",
                    "music-search-empty",
                    "music-search-prompt",
                ],
            )
    };
    capture
        .wait("завершённая ошибка поиска", cx, complete)
        .await?;
    capture.frame("search-error", cx, complete)
}

struct Capture<'a> {
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &'a Path,
}

impl Capture<'_> {
    async fn capture_collections(&self, cx: &mut AsyncApp) -> gpui::Result<()> {
        self.activate("studio-library", cx)?;
        self.wait("пустая медиатека", cx, |tree| {
            status(tree, "liked-empty", "Нет сохранённых треков")
        })
        .await?;
        for (file, title, rail, tab) in [
            (
                "albums-empty",
                "Нет сохранённых альбомов",
                "studio-library-albums",
                "library-tab-albums",
            ),
            (
                "artists-empty",
                "Нет сохранённых исполнителей",
                "studio-library-artists",
                "library-tab-artists",
            ),
        ] {
            let use_rail = node(&self.snapshot(cx)?, rail).is_some();
            self.activate(if use_rail { rail } else { tab }, cx)?;
            let empty = |tree: &Value| {
                collection_empty(tree, title)
                    && button(tree, "library-empty-import", "Добавить музыку")
                    && button(tree, "library-empty-connect", "Подключить площадку")
                    && node(tree, "music-filter").is_none()
                    && (node(tree, "library-filters").is_some()
                        == matches!(tab, "library-tab-albums" | "library-tab-artists"))
                    && if use_rail {
                        node(tree, rail).is_some_and(|link| link["aria"]["toggled"] == "True")
                    } else {
                        node(tree, tab).is_some_and(|tab| tab["aria"]["selected"] == true)
                    }
            };
            self.wait(file, cx, empty).await?;
            self.frame(file, cx, empty)?;
        }

        self.activate("home-playlists", cx)?;
        let playlists = |tree: &Value| {
            collection_empty(tree, "Нет плейлистов")
                && button(tree, "playlist-create", "Создать плейлист")
                && button(tree, "playlist-import", "Импорт")
                && node(tree, "library-empty-import").is_none()
                && node(tree, "library-empty-connect").is_none()
        };
        self.wait("пустые плейлисты", cx, playlists).await?;
        self.frame("playlists-empty", cx, playlists)?;
        self.activate("workspace-back", cx)?;
        self.wait("возврат к артистам", cx, |tree| {
            collection_empty(tree, "Нет сохранённых исполнителей")
                && node(tree, "playlist-create").is_none()
        })
        .await?;
        accessibility(self.raw, &self.output.join("artists-back-a11y.json"), cx)?;
        crate::studio::focus(self.raw, r#"Name("library-empty-import")"#, cx)?;
        search_key(self.raw, "enter", cx)?;
        let import = |tree: &Value| {
            button(tree, "playlist-import", "Импорт")
                && node_label(tree, "playlist-menu") == Some("Импорт")
                && crate::studio::focused(tree) == Some(r#"Name("playlist-menu")"#)
                && active_import(tree, "Аудиофайлы")
                && node_label(tree, "playlist-import-m3u") == Some("Плейлист M3U")
                && node(tree, "settings-login-modal").is_none()
        };
        self.wait("импорт без подключения", cx, import).await?;
        self.frame("guest-import", cx, import)?;
        search_key(self.raw, "down", cx)?;
        self.frame("guest-import-folder", cx, |tree| {
            active_import(tree, "Папка")
        })?;
        search_key(self.raw, "escape", cx)?;
        self.wait("закрытие импорта", cx, |tree| {
            playlists(tree)
                && node(tree, "playlist-menu").is_none()
                && crate::studio::focused(tree) == Some(r#"Name("playlist-import")"#)
        })
        .await?;
        Ok(())
    }

    fn activate(&self, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
        self.snapshot(cx)?;
        activate_control(self.raw, id, cx)?;
        self.snapshot(cx)?;
        Ok(())
    }

    fn snapshot(&self, cx: &mut AsyncApp) -> gpui::Result<Value> {
        let data = self
            .raw
            .update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json()
            })?
            .ok_or_else(|| io::Error::other("GPUI не построил дерево доступности."))?;
        Ok(serde_json::from_str(&data)?)
    }

    async fn wait(
        &self,
        expected: &str,
        cx: &mut AsyncApp,
        ready: impl Fn(&Value) -> bool,
    ) -> gpui::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !ready(&self.snapshot(cx)?) {
            if Instant::now() >= deadline {
                accessibility(self.raw, &self.output.join("failure-a11y.json"), cx)?;
                return Err(io::Error::other(format!(
                    "{}: не дождались «{expected}».",
                    self.scene.name
                ))
                .into());
            }
            delay(cx, 25).await;
        }
        Ok(())
    }

    fn frame(
        &self,
        name: &str,
        cx: &mut AsyncApp,
        check: impl Fn(&Value) -> bool,
    ) -> gpui::Result<()> {
        ensure_hidden(self.raw, cx)?;
        draw(
            self.raw,
            self.scene,
            Some(&self.output.join(format!("{name}.png"))),
            cx,
        )?;
        let tree = accessibility(self.raw, &self.output.join(format!("{name}-a11y.json")), cx)?;
        require(
            check(&tree),
            &format!("{}: нарушения семантики в кадре {name}.", self.scene.name),
        )?;
        let (selected, index, transport, position) = self
            .window
            .update(cx, |view, _, cx| view.playlist_state_for_capture(cx))?;
        require(
            selected.is_none() && index.is_none() && transport == "idle" && position == 0.,
            "Тихий захват активировал транспорт.",
        )
    }
}

fn home_selected(tree: &Value) -> bool {
    node(tree, "home-page").is_some_and(|link| link["aria"]["toggled"] == "True")
}

fn active_import(tree: &Value, label: &str) -> bool {
    tree["active_descendant_focus"]
        .as_str()
        .is_some_and(|id| tree["nodes"][id]["aria"]["label"] == label)
}

fn collection_empty(tree: &Value, title: &str) -> bool {
    status(tree, "library-empty", title)
        && absent(tree, &["collection-loading", "collection-error"])
}

fn status(tree: &Value, id: &str, label: &str) -> bool {
    node(tree, id)
        .is_some_and(|node| node["aria"]["role"] == "Status" && node["aria"]["label"] == label)
}

fn button(tree: &Value, id: &str, label: &str) -> bool {
    node(tree, id).is_some_and(|node| {
        node["aria"]["role"] == "Button"
            && node["aria"]["label"] == label
            && node["aria"]["on_action"]
                .as_array()
                .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
    })
}

fn absent(tree: &Value, ids: &[&str]) -> bool {
    ids.iter().all(|id| node(tree, id).is_none())
}

fn require(condition: bool, message: &str) -> gpui::Result<()> {
    if !condition {
        return Err(io::Error::other(message).into());
    }
    Ok(())
}
