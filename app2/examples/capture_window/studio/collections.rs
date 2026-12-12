use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, WindowHandle};
use image::RgbaImage;
use mediadeka::MainView;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Value, json};

use super::{
    Scene, focus, focused, frame, key, named, nav, node, press, require,
    shader_with_artwork_palette, snapshot, wait,
};
use crate::render_image;

const SIZE: &str = "collection-card-size";
const FILTERS: &str = "library-filters";
const MENU: &str = "collection-filter-menu";
const PIN: &str = "collection-card-pin-0";
const PIN_PENDING: &str = "Сохраняем изменение закрепления…";

pub(super) async fn verify(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    nav::verify_imported_library_rows(window, scene, output, cx).await?;
    let raw = AnyWindowHandle::from(window);
    let mut report = Vec::new();
    for (collection, wide, compact) in [
        ("albums", "studio-library-albums", "library-tab-albums"),
        ("playlists", "home-playlists", "library-tab-playlists"),
    ] {
        let rail_visible = node(&snapshot(raw, cx)?, wide).is_some();
        if !rail_visible && node(&snapshot(raw, cx)?, compact).is_none() {
            press(raw, &named("studio-library"), cx)?;
        }
        press(raw, &named(if rail_visible { wide } else { compact }), cx)?;
        wait_for_grid(window, scene, cx).await?;
        let grid = frame(raw, scene, output, &format!("{collection}-grid"), cx)?;
        require(
            node(&grid, SIZE).is_none() && node(&grid, MENU).is_none(),
            "У сетки не должно быть ручной шкалы, меню изначально закрыто.",
        )?;
        if collection == "playlists" {
            require(
                node(&grid, "playlist-create").is_some()
                    && node(&grid, "playlist-connect-folder").is_none()
                    && node(&grid, "settings-connect-folder").is_none(),
                "Команда создания должна быть доступна в плейлистах, подключение папки находится в настройках.",
            )?;
        }
        let initial = cover_edge(window, cx)?;
        require(
            initial.0 == initial.1,
            "Обложка карточки должна быть квадратной.",
        )?;
        press(raw, &named(FILTERS), cx)?;
        let opened = frame(raw, scene, output, &format!("{collection}-filters"), cx)?;
        require(
            node(&opened, MENU).is_some()
                && selected(&opened, "grid")
                && checked_sort(&opened, "recent"),
            "Один выпадающий блок должен показывать выбранные сортировку и формат.",
        )?;
        key(raw, "down", cx)?;
        key(raw, "enter", cx)?;
        require(
            focused(&snapshot(raw, cx)?) == Some(named(FILTERS).as_str()),
            "Выбор сортировки должен оставить фокус на кнопке фильтров.",
        )?;
        press(raw, &named(FILTERS), cx)?;
        require(
            checked_sort(&snapshot(raw, cx)?, "title"),
            "Повторное открытие меню должно отметить сортировку по алфавиту.",
        )?;
        key(raw, "home", cx)?;
        key(raw, "enter", cx)?;
        press(raw, &named(FILTERS), cx)?;
        key(raw, "escape", cx)?;
        require(
            node(&snapshot(raw, cx)?, MENU).is_none(),
            "Escape должен закрыть выпадающий блок.",
        )?;
        for expected in [true, false] {
            press(raw, &named(FILTERS), cx)?;
            key(raw, "end", cx)?;
            key(raw, "enter", cx)?;
            require(
                node(&snapshot(raw, cx)?, "library-filter-options").is_some() == expected,
                "Команда в меню должна открывать и закрывать дополнительные фильтры.",
            )?;
        }

        let columns =
            window.update(cx, |view, _, _| view.liked_audit_for_capture())?["columns"].as_u64();
        let mut docked_columns = None;
        if scene.width == 1920. {
            require(
                columns.is_some_and(|columns| (7..=8).contains(&columns)),
                "При ширине 1920 в сетке должно быть семь или восемь колонок.",
            )?;
            press(raw, &named("player-queue"), cx)?;
            frame(raw, scene, output, &format!("{collection}-grid-docked"), cx)?;
            docked_columns =
                window.update(cx, |view, _, _| view.liked_audit_for_capture())?["columns"].as_u64();
            let docked_edge = cover_edge(window, cx)?;
            require(
                docked_columns.is_some()
                    && (docked_columns < columns
                        || docked_columns == columns && docked_edge.0 < initial.0),
                "При открытии панели сетка должна адаптироваться к доступной ширине.",
            )?;
            key(raw, "escape", cx)?;
            super::settle_panel(raw, scene, cx).await?;
            wait(
                cx,
                "сетка вернулась к исходной ширине",
                |cx| {
                    snapshot(raw, cx)?;
                    Ok(((cover_edge(window, cx)?.0 - initial.0).abs() < 0.5).then_some(()))
                },
            )
            .await?;
        }

        let sample = |ms, cx: &mut AsyncApp| {
            window.update(cx, |view, _, cx| {
                view.sample_collection_motion_for_capture(ms, cx)
            })
        };
        if collection == "playlists" && scene.width == 1920. {
            let profile = PathBuf::from(
                env::var_os("MEDIADEKA_PROFILE_DIR")
                    .ok_or_else(|| io::Error::other("Нет профиля проверки."))?,
            );
            let mut database = Connection::open(profile.join("mediadeka.sqlite3"))?;
            database.execute_batch(
                "CREATE TRIGGER capture_reject_pin BEFORE INSERT ON pinned_object
                BEGIN SELECT RAISE(ABORT, 'capture pin rejection'); END;",
            )?;
            let before = toggle_pin_during_lock(&mut database, raw, "True", cx)?;
            wait_for_pin(raw, "True", cx).await?;
            require(
                pin_count(&database)? == before,
                "После отказа SQLite состав записанных закреплений должен сохраниться.",
            )?;
            let failed = frame(raw, scene, output, "playlist-pin-rollback", cx)?;
            require(
                focused(&failed) == Some(named(PIN).as_str()),
                "Откат должен сохранить фокус команды.",
            )?;
            require(
                node(&failed, "player-message").is_some_and(|message| {
                    message["aria"]["label"] == "Не удалось изменить закреплённое."
                }),
                "Отказ SQLite должен быть виден пользователю.",
            )?;
            database.execute_batch("DROP TRIGGER capture_reject_pin;")?;
            press(raw, &named(PIN), cx)?;
            wait_for_pin(raw, "False", cx).await?;
            require(
                pin_count(&database)? == before,
                "Отмена несохранённого закрепления не должна добавлять запись.",
            )?;
            println!(
                "{} unsaved playlist pin cancelled after a real SQLite rejection",
                scene.name
            );
            for expected in ["True", "False"] {
                let withdrawing = expected == "False";
                if withdrawing {
                    focus(raw, &named(PIN), cx)?;
                    window.update(cx, |view, _, cx| {
                        view.sample_pin_departure_for_capture(Some(0), cx);
                    })?;
                }
                let before = toggle_pin_during_lock(&mut database, raw, expected, cx)?;
                wait_for_pin(raw, expected, cx).await?;
                let count = pin_count(&database)?;
                require(
                    count == before + if withdrawing { -1 } else { 1 },
                    "SQLite должна сохранить один переход закрепления.",
                )?;
                if withdrawing {
                    let mut alpha = Vec::new();
                    for ms in [0, 55, 110, 165, 220] {
                        window.update(cx, |view, _, cx| {
                            view.sample_pin_departure_for_capture(Some(ms), cx);
                        })?;
                        let tree =
                            frame(raw, scene, output, &format!("playlist-unpin-{ms:03}ms"), cx)?;
                        require(
                            focused(&tree) == Some(named(PIN).as_str()),
                            "Открепление должно сохранить фокус команды.",
                        )?;
                        alpha.push(
                            window
                                .update(cx, |view, _, _| view.pin_departure_alpha_for_capture())?,
                        );
                    }
                    window.update(cx, |view, _, cx| {
                        view.sample_pin_departure_for_capture(None, cx)
                    })?;
                    require(
                        if scene.reduced {
                            alpha.iter().all(|&value| value == 0.)
                        } else {
                            alpha[0] == 1.
                                && alpha[4] == 0.
                                && alpha.windows(2).all(|pair| pair[0] > pair[1])
                        },
                        &format!("Откреплённый плейлист должен постепенно исчезнуть: {alpha:?}."),
                    )?;
                    println!("{} playlist departure alpha: {alpha:?}", scene.name);
                }
            }
            println!(
                "{} playlist pin/unpin was visible during the SQLite lock and ignored duplicate keys",
                scene.name
            );
        }

        for mode in ["list", "compact"] {
            enter_format_row(raw, cx)?;
            key(raw, "left", cx)?;
            let before = wait(
                cx,
                "исходный кадр перед сменой формата",
                |cx| {
                    snapshot(raw, cx)?;
                    let settled = window.update(cx, |view, _, _| {
                        view.collection_reflow_settled_for_capture()
                    })?;
                    if settled {
                        cover_edge(window, cx).map(Some)
                    } else {
                        Ok(None)
                    }
                },
            )
            .await?;
            sample(Some(0), cx)?;
            key(raw, "enter", cx)?;
            let mut frames = Vec::new();
            for ms in [0, 70, 140, 210, 280] {
                sample(Some(ms), cx)?;
                frame(raw, scene, output, &format!("{collection}-{mode}-{ms}"), cx)?;
                frames.push(cover_edge(window, cx)?.0);
            }
            sample(None, cx)?;
            require(
                if scene.reduced {
                    frames.iter().all(|&edge| (edge - frames[4]).abs() < 0.5)
                } else {
                    (before.0 - frames[0]).abs() < 0.5
                        && frames.windows(2).all(|pair| pair[0] > pair[1])
                },
                &format!(
                    "Переход в {mode} должен вести ту же обложку: исходная сторона {:.2} DIP, кадры {frames:?}.",
                    before.0
                ),
            )?;
            frame(raw, scene, output, &format!("{collection}-{mode}"), cx)?;
            press(raw, &named(FILTERS), cx)?;
            let view = snapshot(raw, cx)?;
            require(
                selected(&view, mode) && node(&view, SIZE).is_none(),
                "Список и компактный вид должны иметь выбранный переключатель без шкалы карточек.",
            )?;
            key(raw, "escape", cx)?;
            wait_for_saved_view(window, mode, cx).await?;
        }

        if collection == "playlists" {
            press(raw, &named("playlist-import"), cx)?;
            let menu = frame(raw, scene, output, "playlists-import-menu", cx)?;
            require(
                [
                    "playlist-import-files",
                    "playlist-import-folder",
                    "playlist-import-m3u",
                ]
                .into_iter()
                .all(|item| {
                    node(&menu, item).is_some_and(|element| element["aria"]["role"] == "MenuItem")
                }),
                "Меню импорта должно содержать аудиофайлы, папку и M3U.",
            )?;
            key(raw, "escape", cx)?;
            let closed = snapshot(raw, cx)?;
            require(
                node(&closed, "playlist-menu").is_none()
                    && focused(&closed) == Some(named("playlist-import").as_str()),
                "Escape должен вернуть фокус кнопке импорта.",
            )?;
        }

        enter_format_row(raw, cx)?;
        key(raw, "right", cx)?;
        key(raw, "right", cx)?;
        key(raw, "enter", cx)?;
        wait_for_saved_view(window, "grid", cx).await?;
        report.push(
            json!({ "collection": collection, "cover_edge_dip": initial.0,
            "columns": columns, "docked_columns": docked_columns,
            "persisted_modes": ["grid", "list", "compact"] }),
        );
    }
    if scene.width == 1920. {
        let rail = |cx: &mut AsyncApp| {
            window.update(cx, |view, window, _| {
                view.workspace_layout_for_capture(window).0
            })
        };
        let original = rail(cx)?;
        press(raw, &named("navigation-toggle"), cx)?;
        let collapsed = frame(raw, scene, output, "navigation-collapsed", cx)?;
        require(
            rail(cx)? == 72. && node(&collapsed, "home-downloads").is_some(),
            "Свернутая навигация должна сохранить загрузки.",
        )?;
        press(raw, &named("navigation-toggle"), cx)?;
        key(raw, "right", cx)?;
        frame(raw, scene, output, "navigation-resized", cx)?;
        require(
            rail(cx)? == original + 16.,
            "Стрелка должна увеличить ширину меню.",
        )?;
        key(raw, "home", cx)?;
        require(
            rail(cx)? == original,
            "Home должна восстановить автоматическую ширину меню.",
        )?;
        press(raw, &named("home-downloads"), cx)?;
        wait(
            cx,
            "переход к очереди загрузок",
            |cx| {
                Ok(
                    (focused(&snapshot(raw, cx)?) == Some(named("acq-download-heading").as_str()))
                        .then_some(()),
                )
            },
        )
        .await?;
        frame(raw, scene, output, "navigation-downloads", cx)?;
    }
    fs::write(
        output.join("collection-views.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(())
}

async fn wait_for_saved_view(
    window: WindowHandle<MainView>,
    mode: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    wait(
        cx,
        "завершение записи вида коллекции",
        |cx| {
            window.update(cx, |view, _, _| {
                (!view.collection_views_saving_for_capture()).then_some(())
            })
        },
    )
    .await?;
    let saved = window.update(cx, |view, _, _| view.saved_collection_view_for_capture())?;
    require(
        saved.is_some_and(|(saved, _)| saved == mode),
        &format!("В профиле ожидался вид {mode}, получено {saved:?}."),
    )
}

fn pin_count(database: &Connection) -> gpui::Result<i64> {
    Ok(database.query_row("SELECT COUNT(*) FROM pinned_object", [], |row| row.get(0))?)
}

fn toggle_pin_during_lock(
    database: &mut Connection,
    raw: AnyWindowHandle,
    expected: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<i64> {
    let gate = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let count = pin_count(&gate)?;
    for _ in 0..2 {
        press(raw, &named(PIN), cx)?;
        let tree = snapshot(raw, cx)?;
        require(
            node(&tree, PIN).is_some_and(|control| {
                control["aria"]["toggled"] == expected
                    && control["aria"]["description"] == PIN_PENDING
            }),
            "Переключатель должен показать новое состояние до снятия блокировки SQLite.",
        )?;
        require(
            pin_count(&gate)? == count,
            "Нажатие меняет интерфейс до записи SQLite.",
        )?;
    }
    gate.commit()?;
    Ok(count)
}

async fn wait_for_pin(raw: AnyWindowHandle, expected: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    wait(
        cx,
        "завершение записи закрепления",
        |cx| {
            let tree = snapshot(raw, cx)?;
            Ok(node(&tree, PIN)
                .is_some_and(|control| {
                    control["aria"]["toggled"] == expected
                        && control["aria"]["description"] != PIN_PENDING
                })
                .then_some(()))
        },
    )
    .await
}

fn selected(tree: &Value, mode: &str) -> bool {
    node(tree, &format!("collection-view-{mode}"))
        .is_some_and(|control| control["aria"]["toggled"] == "True")
}

fn checked_sort(tree: &Value, sort: &str) -> bool {
    node(tree, &format!("library-sort-{sort}"))
        .is_some_and(|control| control["aria"]["selected"] == true)
}

fn enter_format_row(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<()> {
    press(raw, &named(FILTERS), cx)?;
    key(raw, "home", cx)?;
    for _ in 0..3 {
        key(raw, "down", cx)?;
    }
    Ok(())
}

async fn wait_for_grid(
    window: WindowHandle<MainView>,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    wait(
        cx,
        "сетка коллекции с отрисованной обложкой",
        |cx| {
            snapshot(raw, cx)?;
            let cover = window.update(cx, |view, window, _| {
                view.first_album_tile_cover_for_capture(window)
            })?;
            let Some(bounds) = cover else {
                return Ok(None);
            };
            if shader_with_artwork_palette()
                && !has_artwork(
                    &render_image(raw, scene, cx)?,
                    bounds,
                    scene.dpi as f32 / 96.,
                )
            {
                return Ok(None);
            }
            Ok(Some(()))
        },
    )
    .await
}

fn has_artwork(image: &RgbaImage, bounds: Bounds<Pixels>, scale: f32) -> bool {
    let physical = |position| (f32::from(position) * scale).round() as u32;
    let x = physical(bounds.left() + bounds.size.width * 0.30);
    let y = physical(bounds.top() + bounds.size.height * 0.10);
    let right = physical(bounds.right() - bounds.size.width * 0.30).min(image.width());
    let bottom = physical(bounds.top() + bounds.size.height * 0.28).min(image.height());
    let Some(first) = image.get_pixel_checked(x, y) else {
        return false;
    };
    (y..bottom).step_by(3).any(|row| {
        (x..right).step_by(3).any(|column| {
            image.get_pixel(column, row).0[..3]
                .iter()
                .zip(first.0)
                .any(|(&value, first)| value.abs_diff(first) > 9)
        })
    })
}

fn cover_edge(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<(f32, f32)> {
    window
        .update(cx, |view, window, _| {
            view.first_album_tile_cover_for_capture(window)
        })?
        .map(|bounds| (f32::from(bounds.size.width), f32::from(bounds.size.height)))
        .ok_or_else(|| io::Error::other("Не найдена обложка карточки.").into())
}
