//! The listening history page. Rows are read from the profile and replayed as
//! a one-entry queue; the journal is appended only when sound actually starts.

use crate::{tr, trf};

use std::ops::Range;

mod fluid;
mod jobs;
mod statistics;

use crate::{
    music::library::Scope,
    playback::{ListeningOutcome, QueueEntry, SoundDetails, SoundSource, can_resolve},
    playlist::{PlaylistKey, PlaylistTrack},
    providers::ProviderId,
    storage::{CollectionRecord, HISTORY_LIMIT, HistoryPlayback, HistoryRecord, LocalTimestamp},
    ui::{
        MainView,
        assets::provider_mark,
        components::{
            Activate, button,
            focus_rows::FocusRows,
            music::{TRACK_ROW_HEIGHT, cover, fluid_cover},
            scroll_viewport::{Density, FluidScrollViewport},
            scrollbar::{ScrollChrome, ScrollSurface, scrollbar_element, with_list_height_hints},
            track_row,
        },
        fluid_glass::{ShellGeometry, artwork::Seed, tokens},
        labels::readable_date_time,
        playlist::navigation::{artists, track_destination},
        theme::{ELEVATED, PRIMARY, SECONDARY, secondary},
        workspace::{Page, PageState, SpaceKey},
    },
};
use gpui::{
    AccessibleAction, AnyElement, Context, Div, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, Role, Stateful, Task, Window, accesskit::ActionData, div,
    list, prelude::*, px, rgb,
};

#[cfg(feature = "capture")]
use crate::storage::Store;

const HEADER_ITEMS: usize = 1;
const FLUID_COVER: f32 = 33.;

fn history_key_target(key: &str, index: usize, count: usize) -> Option<usize> {
    match key {
        "up" => index.checked_sub(1),
        "down" => index.checked_add(1).filter(|target| *target < count),
        "home" => (index > 0).then_some(0),
        "end" => count.checked_sub(1).filter(|target| *target != index),
        _ => None,
    }
}

#[cfg(test)]
mod space_filter_tests {
    use super::*;

    fn record(id: i64) -> HistoryRecord {
        HistoryRecord {
            id,
            started: id,
            key: PlaylistKey::Local(1),
            track: PlaylistTrack {
                id: id.to_string(),
                title: id.to_string(),
                artist: String::new(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: None,
                artwork: None,
                added: None,
                duration: None,
                media: None,
            },
            platform: None,
            source: SoundSource::LocalFile,
            details: SoundDetails::default(),
            playback: None,
            time: LocalTimestamp {
                year: 2026,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
            },
        }
    }

    #[test]
    fn changing_the_history_space_drops_rows_and_stale_reads() {
        let cx = gpui::TestAppContext::single();
        cx.update(|cx| {
            let mut history = HistoryUi::default();
            history.apply(vec![record(2), record(1)], Some((1, 1)), cx);
            assert!(history.loaded);
            assert_eq!(history.after_id, 2);
            assert_eq!(history.list.item_count(), HEADER_ITEMS + 2);
            let generation = history.generation;

            history.change_space(Some(Scope::Local), cx);
            assert_eq!(history.space, Some(Scope::Local));
            assert_eq!(history.space_key(), SpaceKey::from_sources(&[Scope::Local]));
            assert_ne!(history.generation, generation);
            assert!(!history.loaded);
            assert!(history.rows.is_empty());
            assert_eq!(history.after_id, 0);
            assert_eq!(history.list.item_count(), HEADER_ITEMS);
        });
    }

    #[test]
    fn history_retention_prunes_a_scope_without_losing_its_cursor_or_surviving_focus() {
        let cx = gpui::TestAppContext::single();
        cx.update(|cx| {
            let mut history = HistoryUi::default();
            let mut newer = record(3);
            newer.started = 20;
            let mut expired = record(9);
            expired.started = 10;
            history.apply(vec![newer, expired], Some((10, 9)), cx);
            let focus = history.row_focus.get(0).unwrap().clone();

            history.apply(Vec::new(), Some((17, 8)), cx);
            assert_eq!(
                history.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
                [3]
            );
            assert_eq!(history.row_focus.get(0), Some(&focus));
            assert_eq!(history.list.item_count(), HEADER_ITEMS + 1);
            assert_eq!(history.after_id, 9);

            let mut late = record(10);
            late.started = 18;
            history.apply(vec![late], Some((17, 8)), cx);
            assert_eq!(
                history.rows.iter().map(|row| row.id).collect::<Vec<_>>(),
                [3, 10]
            );
            assert_eq!(history.after_id, 10);

            history.apply(Vec::new(), None, cx);
            assert!(history.rows.is_empty());
            assert_eq!(history.list.item_count(), HEADER_ITEMS);
            assert_eq!(history.after_id, 10);
            history.change_space(Some(Scope::Local), cx);
            assert_eq!(history.after_id, 0);
        });
    }
}

#[cfg(all(test, feature = "capture"))]
mod focus_tests {
    use gpui::AppContext;

    use super::*;

    fn record(id: i64) -> HistoryRecord {
        HistoryRecord {
            id,
            started: id,
            key: PlaylistKey::Local(1),
            track: PlaylistTrack {
                id: id.to_string(),
                title: id.to_string(),
                artist: String::new(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: None,
                artwork: None,
                added: None,
                duration: None,
                media: None,
            },
            platform: None,
            source: SoundSource::LocalFile,
            details: SoundDetails::default(),
            playback: None,
            time: LocalTimestamp {
                year: 2026,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
            },
        }
    }

    #[gpui::test]
    fn history_focus_survives_insertion_and_keeps_scroll_anchor(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut history = HistoryUi::default();
            history.apply(vec![record(2), record(1)], Some((1, 1)), cx);
            let focus = history.row_focus.get(1).unwrap().clone();
            let title = history.rows[1].title_focus.clone();
            assert!(title.is_some());
            history.list.scroll_to(ListOffset {
                item_ix: 2,
                offset_in_item: px(4.),
            });
            history.apply(vec![record(3)], Some((1, 1)), cx);
            assert_eq!(history.row_focus.get(2), Some(&focus));
            assert_eq!(history.rows[2].title_focus, title);
            assert_eq!(history.list.item_count(), 4);
            assert_eq!(history.list.logical_scroll_top().item_ix, 3);
            assert_eq!(history.list.logical_scroll_top().offset_in_item, px(4.));
        });
    }

    #[gpui::test]
    fn history_tab_crosses_both_viewport_edges(cx: &mut gpui::TestAppContext) {
        const CHILD: &str = "MEDIADEKA_HISTORY_TAB_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::history::focus_tests::history_tab_crosses_both_viewport_edges",
                ])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let window = cx.open_window(gpui::size(px(800.), px(400.)), |window, cx| {
            crate::ui::theme::install(cx);
            cx.bind_keys([
                gpui::KeyBinding::new("tab", crate::ui::Tab, None),
                gpui::KeyBinding::new("shift-tab", crate::ui::ShiftTab, None),
            ]);
            MainView::new(
                window,
                cx,
                false,
                Some(true),
                crate::appearance::Appearance::default(),
            )
        });
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                view.show_combined_home_for_capture(cx);
                view.workspace
                    .routes
                    .push(crate::ui::workspace::Route::History);
                view.history
                    .apply((1..=90).rev().map(record).collect(), Some((1, 1)), cx);
                cx.notify();
            })
            .unwrap();
        check_history_tab(window, cx);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires Windows native GPUI"]
    fn native_history_tab_crosses_both_viewport_edges() {
        use crate::playback::{ListeningEvent, ListeningStart, QueueEntry};

        const CHILD: &str = "MEDIADEKA_NATIVE_HISTORY_TAB_CHILD";
        const PLAYBACK_ID: &str = "native-history-outcome";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::history::focus_tests::native_history_tab_crosses_both_viewport_edges",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let store = Store::open_default().unwrap();
        for row in (1..90).map(record) {
            store
                .record_history(&row.key, &row.track, row.source)
                .unwrap();
        }
        let last = record(90);
        store
            .record_sounds(&[ListeningStart {
                id: PLAYBACK_ID.into(),
                started_at: chrono::Utc::now(),
                repeated: false,
                entry: QueueEntry {
                    playlist: last.key,
                    playlist_revision: None,
                    recommendations: Vec::new(),
                    index: 0,
                    track: last.track,
                },
                source: last.source,
                details: last.details,
            }])
            .unwrap();
        let removed = store.listening_history().unwrap()[0].id;
        let passed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let result = passed.clone();
        crate::ui::application().run(move |cx| {
            cx.spawn(async move |cx| {
                let window = cx
                    .update(|cx| {
                        crate::ui::open_capture_window(
                            cx,
                            crate::ui::CaptureLayout {
                                width: 800.,
                                height: 400.,
                                reduced_motion: true,
                            },
                        )
                    })
                    .unwrap();
                window
                    .update(cx, |view, window, cx| {
                        view.show_combined_home_for_capture(cx);
                        view.open_history_for_capture(window, cx);
                    })
                    .unwrap();
                wait_for_native_history(window, cx).await;
                check_history_tab(window, cx);
                window
                    .update(cx, |view, window, cx| {
                        assert_eq!(view.history.rows[0].id, removed);
                        assert!(matches!(
                            view.history.rows[0].playback.as_ref(),
                            Some(play) if play.outcome == ListeningOutcome::Partial
                        ));
                        view.show_music_page(Page::Albums, window, cx);
                        assert!(view.music_page() == Page::Albums);
                        view.record_listening(
                            vec![ListeningEvent::Finished {
                                id: PLAYBACK_ID.into(),
                                outcome: ListeningOutcome::Skipped,
                            }]
                            .into(),
                            cx,
                        );
                    })
                    .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
                loop {
                    let returned = window
                        .update(cx, |view, window, cx| {
                            if view.history.is_writing() {
                                return false;
                            }
                            assert!(view.music_page() == Page::Albums);
                            assert!(matches!(
                                view.history.rows[0].playback.as_ref(),
                                Some(play) if play.outcome == ListeningOutcome::Partial
                            ));
                            view.step_workspace_route(false, window, cx);
                            true
                        })
                        .unwrap();
                    if returned {
                        break;
                    }
                    assert!(std::time::Instant::now() < deadline);
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(30))
                        .await;
                }
                wait_for_native_history(window, cx).await;
                window
                    .update(cx, |view, window, cx| {
                        assert_eq!(view.history.rows[0].id, removed);
                        assert!(matches!(
                            view.history.rows[0].playback.as_ref(),
                            Some(play) if play.outcome == ListeningOutcome::Skipped
                        ));
                        view.history.reveal_tab_target(0);
                        let focus = view.history.row_focus.get(0).unwrap();
                        window.focus(focus, cx);
                        cx.notify();
                    })
                    .unwrap();
                let raw = gpui::AnyWindowHandle::from(window);
                raw.update(cx, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    window.dispatch_keystroke(gpui::Keystroke::parse("delete").unwrap(), cx);
                })
                .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
                loop {
                    let updated = window
                        .update(cx, |view, window, _| {
                            view.history.rows.len() == 89
                                && view.history.rows.iter().all(|row| row.id != removed)
                                && view.history.row_focus.get(0).unwrap().is_focused(window)
                        })
                        .unwrap();
                    if updated {
                        break;
                    }
                    assert!(std::time::Instant::now() < deadline);
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(30))
                        .await;
                }
                result.store(true, std::sync::atomic::Ordering::Release);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(passed.load(std::sync::atomic::Ordering::Acquire));
        let rows = std::thread::spawn(move || store.listening_history())
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(rows.len(), 89);
        assert!(rows.iter().all(|row| row.id != removed));
    }

    #[cfg(windows)]
    async fn wait_for_native_history(
        window: gpui::WindowHandle<MainView>,
        cx: &mut gpui::AsyncApp,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETOBJECT};

        const UIA_ROOT: isize = -25;
        let raw = gpui::AnyWindowHandle::from(window);
        let hwnd = raw
            .update(cx, |_, window, _| {
                let handle = window.window_handle().unwrap();
                let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                    panic!("expected a Win32 history window");
                };
                handle.hwnd.get()
            })
            .unwrap();
        unsafe { SendMessageW(hwnd as _, WM_GETOBJECT, 0, UIA_ROOT) };

        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let (size, tree) = raw
                .update(cx, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    (
                        window.viewport_size(),
                        window.debug_a11y_tree_json().unwrap_or_default(),
                    )
                })
                .unwrap();
            let (on_history, loaded, loading, row_count, viewport, visible_ids, error) = window
                .update(cx, |view, _, _| {
                    let history = &view.history;
                    (
                        view.music_page() == Page::History,
                        history.loaded,
                        history.loading || history.task.is_some(),
                        history.rows.len(),
                        history.list.viewport_bounds(),
                        history
                            .rows
                            .iter()
                            .enumerate()
                            .filter(|(index, _)| history.row_is_visible(*index))
                            .map(|(_, row)| row.id)
                            .collect::<Vec<_>>(),
                        history.error.clone(),
                    )
                })
                .unwrap();
            let list_node = tree.contains("history-list");
            let row_node = visible_ids
                .iter()
                .any(|id| tree.contains(&format!("history-item-{id}")));
            let ready = on_history
                && loaded
                && !loading
                && row_count == 90
                && size.width > px(0.)
                && size.height > px(0.)
                && size.height < px(500.)
                && list_node
                && row_node;
            let evidence = || {
                format!(
                    "route_history={on_history} loaded={loaded} loading={loading} rows={row_count} window={size:?} list={viewport:?} visible_ids={visible_ids:?} a11y_list={list_node} a11y_row={row_node} error={error:?}"
                )
            };
            if ready {
                println!("Native history ready: {}", evidence());
                break;
            }
            assert!(
                error.is_none() && Instant::now() < deadline,
                "Native history not ready: {}",
                evidence()
            );
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }
    }

    fn check_history_tab(window: gpui::WindowHandle<MainView>, cx: &mut impl AppContext) {
        let raw = gpui::AnyWindowHandle::from(window);
        let draw = |cx: &mut _| {
            raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        let key = |cx: &mut _, stroke| {
            raw.update(cx, |_, window, cx| {
                let key = gpui::Keystroke::parse(stroke).unwrap();
                window.dispatch_keystroke(key, cx);
            })
            .unwrap();
        };
        let anchor = ListOffset {
            item_ix: HEADER_ITEMS,
            offset_in_item: px(4.),
        };
        window
            .update(cx, |view, _, cx| {
                view.history.list.scroll_to(anchor);
                cx.notify();
            })
            .unwrap();
        draw(cx);
        let (row, cover, title) = window
            .update(cx, |view, window, cx| {
                let index = (0..view.history.rows.len())
                    .find(|index| view.history.row_is_visible(*index))
                    .expect("history has a visible row");
                assert_eq!(index, 0);
                let position = view.history.position();
                assert_eq!(position.item_ix, anchor.item_ix);
                assert_eq!(position.offset_in_item, anchor.offset_in_item);
                let mut stops = view.history.stops(index);
                let row = stops.next().unwrap().clone();
                let cover = stops.next().unwrap().clone();
                let title = stops.next().unwrap().clone();
                assert!(stops.next().is_none());
                window.focus(&row, cx);
                (row, cover, title)
            })
            .unwrap();
        for (stroke, target) in [
            ("tab", &cover),
            ("tab", &title),
            ("shift-tab", &cover),
            ("shift-tab", &row),
        ] {
            draw(cx);
            key(cx, stroke);
            draw(cx);
            window
                .update(cx, |view, window, cx| {
                    assert!(view.music_page() == Page::History);
                    assert!(
                        target.is_focused(window),
                        "{stroke}: expected {target:?}, got {:?}; row {row:?}",
                        window.focused(cx)
                    );
                    assert!(row.contains_focused(window, cx));
                    let position = view.history.position();
                    assert_eq!(position.item_ix, anchor.item_ix, "{stroke}");
                    assert_eq!(position.offset_in_item, anchor.offset_in_item, "{stroke}");
                })
                .unwrap();
        }

        window
            .update(cx, |view, _, cx| {
                view.history.list.scroll_to(ListOffset {
                    item_ix: HEADER_ITEMS + 24,
                    offset_in_item: px(0.),
                });
                cx.notify();
            })
            .unwrap();
        draw(cx);
        window
            .update(cx, |view, window, _| {
                assert!(row.is_focused(window));
                assert!(!view.history.row_is_visible(0));
            })
            .unwrap();
        key(cx, "tab");
        draw(cx);
        window
            .update(cx, |view, window, cx| {
                assert!(cover.is_focused(window));
                assert!(row.contains_focused(window, cx));
                assert!(view.history.row_is_visible(0));
            })
            .unwrap();

        let day_index = 24;
        let item = HEADER_ITEMS + day_index;
        let (day_row, day_cover) = window
            .update(cx, |view, window, cx| {
                let history = &mut view.history;
                let previous_day = history.rows[day_index - 1].time.day;
                history.rows[day_index].time.day = if previous_day == 1 { 2 } else { 1 };
                history.list.scroll_to(ListOffset {
                    item_ix: item,
                    offset_in_item: px(0.),
                });
                let mut stops = history.stops(day_index);
                let row = stops.next().unwrap();
                window.focus(row, cx);
                cx.notify();
                (row.clone(), stops.next().unwrap().clone())
            })
            .unwrap();
        draw(cx);
        window
            .update(cx, |view, _, cx| {
                let list = &view.history.list;
                let bounds = list.bounds_for_item(item).unwrap();
                let viewport = list.viewport_bounds();
                list.scroll_by(bounds.top() - viewport.bottom() + px(4.));
                cx.notify();
            })
            .unwrap();
        draw(cx);
        let clipped_anchor = window
            .update(cx, |view, window, _| {
                let list = &view.history.list;
                let bounds = list.bounds_for_item(item).unwrap();
                let edge = list.viewport_bounds().bottom();
                assert!(day_row.is_focused(window));
                assert!(
                    bounds.top() < edge,
                    "the day heading must intersect the list"
                );
                assert!(
                    bounds.bottom() - px(TRACK_ROW_HEIGHT + 1.) >= edge,
                    "the interactive row must be below the list"
                );
                list.logical_scroll_top()
            })
            .unwrap();
        key(cx, "tab");
        draw(cx);
        window
            .update(cx, |view, window, cx| {
                let list = &view.history.list;
                let bounds = list.bounds_for_item(item).unwrap();
                let position = list.logical_scroll_top();
                assert!(day_cover.is_focused(window));
                assert!(day_row.contains_focused(window, cx));
                assert!(
                    position.item_ix != clipped_anchor.item_ix
                        || position.offset_in_item != clipped_anchor.offset_in_item,
                    "Tab must scroll from the clipped heading to the interactive row"
                );
                assert!(bounds.bottom() <= list.viewport_bounds().bottom());
            })
            .unwrap();

        for reverse in [false, true] {
            window
                .update(cx, |view, _, cx| {
                    view.history.list.scroll_to(ListOffset {
                        item_ix: 25,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
                .unwrap();
            draw(cx);
            let target = window
                .update(cx, |view, window, cx| {
                    assert!(view.music_page() == Page::History);
                    let history = &view.history;
                    assert!(history.list.viewport_bounds().size.height > px(0.));
                    let mut visible =
                        (0..history.rows.len()).filter(|index| history.row_is_visible(*index));
                    let (index, adjacent) = if reverse {
                        let index = visible.next().unwrap();
                        (index, index - 1)
                    } else {
                        let index = visible.next_back().unwrap();
                        (index, index + 1)
                    };
                    assert!(!history.row_is_visible(adjacent));
                    let (current, target) = if reverse {
                        (
                            history.stops(index).next().unwrap(),
                            history.stops(adjacent).last().unwrap(),
                        )
                    } else {
                        (
                            history.stops(index).last().unwrap(),
                            history.stops(adjacent).next().unwrap(),
                        )
                    };
                    assert_ne!(history.stops(index).next(), history.stops(index).last());
                    window.focus(current, cx);
                    target.clone()
                })
                .unwrap();
            draw(cx);
            key(cx, if reverse { "shift-tab" } else { "tab" });
            draw(cx);
            window
                .update(cx, |view, window, cx| {
                    assert_eq!(window.focused(cx), Some(target.clone()));
                    assert!((0..view.history.rows.len()).any(|index| {
                        view.history.row_is_visible(index)
                            && view.history.stops(index).any(|stop| stop == &target)
                            && view
                                .history
                                .row_focus
                                .get(index)
                                .unwrap()
                                .contains_focused(window, cx)
                    }));
                })
                .unwrap();
        }

        for reverse in [false, true] {
            window
                .update(cx, |view, window, cx| {
                    let history = &view.history;
                    let index = if reverse { 0 } else { history.rows.len() - 1 };
                    history.list.scroll_to_reveal_item(HEADER_ITEMS + index);
                    let mut stops = history.stops(index);
                    let edge = if reverse {
                        stops.next()
                    } else {
                        stops.next_back()
                    }
                    .unwrap();
                    window.focus(edge, cx);
                    cx.notify();
                })
                .unwrap();
            draw(cx);
            key(cx, if reverse { "shift-tab" } else { "tab" });
            draw(cx);
            window
                .update(cx, |view, window, cx| {
                    let current = window.focused(cx).unwrap();
                    assert!(
                        !(0..view.history.rows.len())
                            .any(|index| view.history.stops(index).any(|stop| stop == &current))
                    );
                })
                .unwrap();
        }
    }

    #[test]
    fn history_keys_stop_at_edges_and_reach_virtual_rows() {
        assert_eq!(history_key_target("up", 0, 1000), None);
        assert_eq!(history_key_target("down", 0, 1000), Some(1));
        assert_eq!(history_key_target("end", 1, 1000), Some(999));
        assert_eq!(history_key_target("home", 999, 1000), Some(0));
        assert_eq!(history_key_target("down", 999, 1000), None);
        assert_eq!(history_key_target("tab", 0, 1000), None);
    }
}

pub(super) struct HistoryRow {
    id: i64,
    started: i64,
    pub(super) key: PlaylistKey,
    pub(super) track: PlaylistTrack,
    platform: Option<ProviderId>,
    source: SoundSource,
    details: SoundDetails,
    playback: Option<HistoryPlayback>,
    time: LocalTimestamp,
    artwork_focus: Option<FocusHandle>,
    title_focus: Option<FocusHandle>,
    artist_focus: Vec<FocusHandle>,
}

impl HistoryRow {
    fn from_record(record: HistoryRecord, cx: &gpui::App) -> Self {
        let linked = track_destination(&record.key, &record.track).is_some();
        let artwork_focus =
            (linked || can_resolve(&record.key, &record.track)).then(|| cx.focus_handle());
        let title_focus = linked.then(|| cx.focus_handle());
        let artist_focus = if record.track.artist.trim().is_empty() {
            Vec::new()
        } else {
            artists(&record.key, &record.track)
                .map(|_| cx.focus_handle())
                .collect()
        };
        Self {
            artwork_focus,
            title_focus,
            artist_focus,
            id: record.id,
            started: record.started,
            key: record.key,
            track: record.track,
            platform: record.platform,
            source: record.source,
            details: record.details,
            playback: record.playback,
            time: record.time,
        }
    }

    fn date(&self) -> String {
        readable_date_time(
            self.time.year,
            self.time.month,
            self.time.day,
            self.time.hour,
            self.time.minute,
        )
    }

    fn source_label(&self) -> String {
        let mut label = self.source.label().to_owned();
        if let Some(quality) = &self.details.quality {
            label.push_str(&format!(" · {}", quality.label()));
        }
        label
    }

    fn accessible_name(&self) -> String {
        let platform = self.platform.map(ProviderId::display_name).unwrap_or("");
        let outcome = self.outcome_label();
        [self.track.title.as_str(), &self.track.artist, platform]
            .into_iter()
            .filter(|part| !part.is_empty())
            .chain([self.source_label().as_str(), self.date().as_str()])
            .chain(outcome.as_deref())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn outcome_label(&self) -> Option<String> {
        let playback = self.playback.as_ref()?;
        let outcome = match playback.outcome {
            ListeningOutcome::Partial => tr!("history.outcome-partial"),
            ListeningOutcome::Completed => tr!("history.outcome-completed"),
            ListeningOutcome::Skipped => tr!("history.outcome-skipped"),
        };
        Some(if playback.repeated {
            trf!("history.outcome-repeated", outcome)
        } else {
            outcome.to_owned()
        })
    }
}

pub(super) struct HistoryUi {
    list: ListState,
    row_focus: FocusRows<i64>,
    rows: Vec<HistoryRow>,
    loading: bool,
    error: Option<String>,
    task: Option<Task<()>>,
    loaded: bool,
    after_id: i64,
    outcome_revision: u64,
    loaded_outcome_revision: u64,
    /// A restored position waits here until the rows have data.
    pending: Option<ListOffset>,
    space: Option<Scope>,
    space_focus: Option<FocusHandle>,
    generation: u64,
    read: u64,
    pub(super) collections: Vec<CollectionRecord>,
    journal: jobs::Journal,
    statistics: statistics::StatisticsUi,
}

impl HistoryUi {
    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        Self {
            space_focus: Some(
                cx.focus_handle()
                    .tab_index(fluid::SPACE_FILTER_ORDER)
                    .tab_stop(true),
            ),
            statistics: statistics::StatisticsUi::new(cx),
            ..Self::default()
        }
    }

    pub(super) fn is_writing(&self) -> bool {
        self.journal.is_writing()
    }
}

impl Default for HistoryUi {
    fn default() -> Self {
        Self {
            list: ListState::new(HEADER_ITEMS, ListAlignment::Top, px(220.)),
            row_focus: FocusRows::default(),
            rows: Vec::new(),
            loading: false,
            error: None,
            task: None,
            loaded: false,
            after_id: 0,
            outcome_revision: 0,
            loaded_outcome_revision: 0,
            pending: None,
            space: None,
            space_focus: None,
            generation: 0,
            read: 0,
            collections: Vec::new(),
            journal: jobs::Journal::default(),
            statistics: statistics::StatisticsUi::default(),
        }
    }
}

impl HistoryUi {
    pub(super) fn rows(&self) -> &[HistoryRow] {
        &self.rows
    }

    pub(super) fn needs_load(&self) -> bool {
        !self.loaded && !self.loading
    }

    pub(super) fn space(&self) -> Option<&Scope> {
        self.space.as_ref()
    }

    pub(super) fn space_key(&self) -> SpaceKey {
        let sources: Vec<Scope> = self.space.iter().cloned().collect();
        SpaceKey::from_sources(&sources)
    }

    pub(super) fn change_space(&mut self, space: Option<Scope>, cx: &gpui::App) {
        if self.space == space {
            return;
        }
        self.space = space;
        self.generation = self.generation.wrapping_add(1);
        self.loaded = false;
        self.after_id = 0;
        self.rows.clear();
        self.pending = None;
        self.error = None;
        self.sync_focus(cx);
        self.list.scroll_to(ListOffset::default());
    }

    pub(super) fn position(&self) -> ListOffset {
        self.list.logical_scroll_top()
    }

    pub(super) fn apply(
        &mut self,
        records: Vec<HistoryRecord>,
        oldest_retained: Option<(i64, i64)>,
        cx: &gpui::App,
    ) {
        if let Some(latest) = records.iter().map(|record| record.id).max() {
            self.after_id = self.after_id.max(latest);
        }
        if self.loaded {
            if let Some(oldest) = oldest_retained {
                self.rows.truncate(
                    self.rows
                        .partition_point(|row| (row.started, row.id) >= oldest),
                );
            } else {
                self.rows.clear();
            }
            for record in records.into_iter().rev() {
                let position = self.rows.binary_search_by(|row| {
                    (record.started, record.id).cmp(&(row.started, row.id))
                });
                match position {
                    Ok(position) => self.rows[position].playback = record.playback,
                    Err(position) if position < HISTORY_LIMIT => {
                        self.rows
                            .insert(position, HistoryRow::from_record(record, cx));
                    }
                    Err(_) => {}
                }
            }
            if self.rows.len() > HISTORY_LIMIT {
                self.rows.truncate(HISTORY_LIMIT);
            }
            self.error = None;
            self.sync_focus(cx);
            return;
        }
        self.loaded = true;
        self.rows = records
            .into_iter()
            .map(|record| HistoryRow::from_record(record, cx))
            .collect();
        self.error = None;
        self.sync_focus(cx);
    }

    fn sync_focus(&mut self, cx: &gpui::App) {
        self.row_focus.sync(
            &self.list,
            self.rows.iter().map(|row| row.id).collect(),
            HEADER_ITEMS,
            0,
            px(TRACK_ROW_HEIGHT),
            cx,
        );
    }

    fn remove_row(&mut self, id: i64, cx: &gpui::App) {
        self.read = self.read.wrapping_add(1);
        self.task = None;
        self.rows.retain(|row| row.id != id);
        self.sync_focus(cx);
    }

    fn stops(&self, index: usize) -> impl DoubleEndedIterator<Item = &FocusHandle> {
        let row = &self.rows[index];
        self.row_focus
            .get(index)
            .into_iter()
            .chain(row.artwork_focus.iter())
            .chain(row.title_focus.iter())
            .chain(&row.artist_focus)
    }

    #[cfg(all(test, feature = "capture"))]
    fn row_is_visible(&self, index: usize) -> bool {
        let viewport = self.list.viewport_bounds();
        viewport.size.width > px(0.)
            && viewport.size.height > px(0.)
            && self
                .list
                .bounds_for_item(HEADER_ITEMS + index)
                .is_some_and(|bounds| {
                    bounds.top() < viewport.bottom() && bounds.bottom() > viewport.top()
                })
    }

    fn reveal_tab_target(&self, index: usize) {
        let item = HEADER_ITEMS + index;
        let viewport = self.list.viewport_bounds();
        let controls_visible = viewport.size.height > px(0.)
            && self.list.bounds_for_item(item).is_some_and(|bounds| {
                let row_bottom = bounds.bottom() - px(1.);
                let row_top = row_bottom - px(TRACK_ROW_HEIGHT);
                row_top >= viewport.top() && row_bottom <= viewport.bottom()
            });
        if !controls_visible {
            self.list.scroll_to_reveal_item(item);
        }
    }

    fn tab_target(&self, current: &FocusHandle, reverse: bool) -> Option<(usize, FocusHandle)> {
        for index in 0..self.rows.len() {
            let neighbor = if reverse {
                let mut stops = self.stops(index).rev();
                stops.find(|stop| *stop == current).map(|_| stops.next())
            } else {
                let mut stops = self.stops(index);
                stops.find(|stop| *stop == current).map(|_| stops.next())
            };
            let Some(neighbor) = neighbor else { continue };
            if let Some(target) = neighbor {
                return Some((index, target.clone()));
            }
            let adjacent = if reverse {
                index.checked_sub(1)?
            } else {
                (index + 1 < self.rows.len()).then_some(index + 1)?
            };
            let mut stops = self.stops(adjacent);
            return (if reverse {
                stops.next_back()
            } else {
                stops.next()
            })
            .map(|target| (adjacent, target.clone()));
        }
        None
    }

    fn settle(&mut self) {
        if let Some(offset) = self.pending.take() {
            self.list.scroll_to(offset);
        }
    }
}

impl MainView {
    pub(in crate::ui) fn remove_history_entry(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.history.rows.iter().position(|row| row.id == id) else {
            return;
        };
        let neighbor = if index + 1 < self.history.rows.len() {
            Some(index + 1)
        } else {
            index.checked_sub(1)
        };
        if let Some(neighbor) = neighbor
            && let Some(focus) = self.history.row_focus.get(neighbor)
        {
            window.focus(focus, cx);
            self.history.reveal_tab_target(neighbor);
        } else {
            self.focus_history_space_filter(window, cx);
        }
        self.remove_listening_start(id, cx);
    }

    pub(in crate::ui) fn open_history_route(&mut self, cx: &mut Context<Self>) {
        let offset = match self.workspace.routes.state() {
            PageState::History(offset) => Some(*offset),
            _ => None,
        };
        if !self.history_space_is_current() {
            self.history.change_space(None, cx);
        }
        self.history.loading = false;
        self.history.error = None;
        self.history.statistics.clear_detail();
        self.history.statistics.reset_source_picker();
        self.history.pending =
            offset.filter(|offset| offset.item_ix > 0 || offset.offset_in_item > px(0.));
        self.load_history(cx);
        self.refresh_listening_stats(cx);
    }

    fn history_space_is_current(&self) -> bool {
        match self.history.space.as_ref() {
            None | Some(Scope::Local) => true,
            Some(Scope::Provider { provider, profile }) => {
                self.state.home_view().is_some_and(|(home, _)| {
                    home.accounts.iter().any(|account| {
                        account.provider == *provider && account.profile.id == *profile
                    })
                })
            }
        }
    }

    pub(in crate::ui) fn history_source_available(&self, key: &PlaylistKey) -> bool {
        let Some((provider, Some(profile))) = key.connected_source() else {
            return true;
        };
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts
                .iter()
                .any(|account| account.provider == provider && account.profile.id == profile)
        })
    }

    pub(in crate::ui) fn focus_history_space_filter(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(focus) = &self.history.space_focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn change_history_space(
        &mut self,
        space: Option<Scope>,
        cx: &mut Context<Self>,
    ) {
        if self.history.space == space {
            return;
        }
        self.history.change_space(space, cx);
        self.retarget_search_palette(cx);
        self.load_history(cx);
        if self.history.statistics.is_open() {
            statistics::reset_scroll(self);
            self.refresh_listening_stats(cx);
        }
        cx.notify();
    }

    pub(super) fn history_position(&self) -> ListOffset {
        self.history.position()
    }

    pub(super) fn history_loading(&self) -> bool {
        self.history.loading
    }

    pub(in crate::ui) fn history_view(
        &self,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.history_sections(margin, cx))
            .child(if self.history.statistics.is_open() {
                self.listening_stats_view(margin, window, cx)
                    .into_any_element()
            } else {
                self.history_journal_view(margin, window, cx)
                    .into_any_element()
            })
    }

    fn history_journal_view(
        &self,
        margin: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let state = &self.history.list;
        let view = cx.weak_entity();
        let surface = ScrollSurface::VirtualList(state.clone());
        let chrome = ScrollChrome::new(window);
        let shell = ShellGeometry::for_workspace(window, self.docked_panel_width(window));
        let bottom_padding = shell.scroll_content_padding();
        let current = {
            let player = self.player.read(cx);
            self.history
                .rows()
                .iter()
                .find(|row| player.recording_status(&row.key, &row.track).is_some())
                .map(|row| row.id)
        };
        with_list_height_hints(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(FluidScrollViewport::new(
                    list(state.clone(), move |index, window, cx| {
                        view.update(cx, |view, cx| {
                            view.history_item(index, margin, current, window, cx)
                        })
                        .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full()
                    .pb(px(bottom_padding)),
                    surface.clone(),
                    true,
                    Density::Rows(px(TRACK_ROW_HEIGHT)),
                ))
                .child(self.prefetch_after_list_layout(
                    state.clone(),
                    HEADER_ITEMS,
                    self.history.rows.len(),
                    gpui::Pixels::ZERO,
                    Self::prefetch_history_window,
                    cx,
                ))
                .child(self.history_scrollbar(&surface, chrome, cx))
                .child(self.scrollbar_guide(surface, chrome, cx)),
            state,
            px(TRACK_ROW_HEIGHT),
        )
        .id("history-list")
        .accessibility_id("history-list")
        .role(Role::List)
        .aria_label(tr!("history.entries"))
    }

    fn prefetch_history_window(
        &mut self,
        rows: Range<usize>,
        backwards: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let mut rows = self
            .history
            .rows
            .get(rows)
            .unwrap_or_default()
            .iter()
            .collect::<Vec<_>>();
        if backwards {
            rows.reverse();
        }
        let covers = rows
            .iter()
            .filter_map(|row| row.track.artwork.clone())
            .collect();
        let targets = rows
            .into_iter()
            .filter_map(|row| track_destination(&row.key, &row.track))
            .collect::<Vec<_>>();
        self.prefetch_list_window(
            covers,
            targets,
            scale,
            crate::ui::components::artwork::ArtworkPrefetch::Row,
            cx,
        );
    }

    fn history_scrollbar(
        &self,
        surface: &ScrollSurface,
        chrome: ScrollChrome,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let set = cx.weak_entity();
        scrollbar_element("history-scrollbar", tr!("history.scroll"), surface, chrome)
            .tab_index(48)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let surface = ScrollSurface::VirtualList(view.history.list.clone());
                let Some(target) =
                    surface.offset_for_key(&event.keystroke.key, px(TRACK_ROW_HEIGHT))
                else {
                    return;
                };
                if surface.set_offset(target) {
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .on_a11y_action(AccessibleAction::SetValue, move |data, _, cx| {
                if let Some(ActionData::NumericValue(value)) = data
                    && value.is_finite()
                {
                    let _ = set.update(cx, |view, cx| {
                        let surface = ScrollSurface::VirtualList(view.history.list.clone());
                        if surface.set_offset(px(*value as f32)) {
                            cx.notify();
                        }
                    });
                }
            })
    }

    fn history_item(
        &self,
        index: usize,
        margin: f32,
        current: Option<i64>,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let layout = self.workspace_geometry(window);
        let width = layout.content_width(window.viewport_size().width.into())
            - self.docked_panel_width(window);
        let compact = layout.compact() || window.viewport_size().height < px(500.);
        self.fluid_history_item(index, margin, compact, width, current, cx)
    }

    pub(super) fn tab_history(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.music_page() != Page::History || self.history.statistics.is_open() {
            return false;
        }
        let Some((index, target)) = window
            .focused(cx)
            .and_then(|current| self.history.tab_target(&current, reverse))
        else {
            return false;
        };
        self.history.reveal_tab_target(index);
        window.focus(&target, cx);
        cx.notify();
        true
    }

    fn history_row(
        &self,
        index: usize,
        glass: Option<fluid::RowStyle>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use crate::ui::{
            components::entity_link,
            music::detail::hero_motion::{cover_span, shared_artwork},
            playlist::popup::{MenuKind, track_context_menu},
        };
        let row = &self.history.rows[index];
        let outcome = row.outcome_label();
        let history_id = row.id;
        let cover_plays =
            self.history_source_available(&row.key) && can_resolve(&row.key, &row.track);
        let name = row.accessible_name();
        let name = if cover_plays {
            trf!("history.play-again", track = name)
        } else {
            name
        };
        let track = row.track.clone();
        let key = row.key.clone();
        let platform = row.platform;
        let high_contrast = self.fluid_high_contrast(cx);
        let row_style = track_row::Style::new(cx, high_contrast);
        let accessible_id = format!("history-item-{}", row.id);
        let title_id = format!("history-track-{}", row.id);
        let artist_id = format!("history-artist-{}", row.id);
        let artwork_id = format!("history-artwork-{}", row.id);
        let order = 100 + index as isize;
        let transition_span = glass.map(|_| cover_span(("history-track", row.id)));
        let artwork = if let Some(span) = transition_span {
            let artwork = fluid_cover(
                track.artwork.as_deref(),
                Seed::track(&track),
                FLUID_COVER,
                4.,
            )
            .when(glass.is_some_and(|glass| glass.current), |artwork| {
                artwork.child(row_style.cover_marker(&self.player_snapshot.status))
            })
            .when(cover_plays, |artwork| {
                let key = key.clone();
                let track = track.clone();
                artwork.child(
                    row_style
                        .cover_play_button(
                            format!("history-cover-play-{}", row.id),
                            trf!("history.play-again", track = track.title),
                            order,
                            FLUID_COVER,
                        )
                        .when_some(row.artwork_focus.as_ref(), |button, focus| {
                            button.track_focus(&focus.clone().tab_index(order).tab_stop(true))
                        })
                        .on_activate(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.play_history_entry(key.clone(), track.clone(), cx);
                        })),
                )
            });
            shared_artwork(artwork, span, self.music_hero_motion())
        } else {
            cover(track.artwork.as_deref(), 30., 4., false).into_any_element()
        };
        let target = track_destination(&key, &track);
        let visibility = self.prefetch_visibility_probe(target.iter().cloned());
        let artwork = if let Some(target) = target.clone().filter(|_| !cover_plays) {
            entity_link::artwork_with_focus(
                artwork,
                &artwork_id,
                &track.title,
                target,
                transition_span,
                (order, row.artwork_focus.as_ref()),
                cx,
            )
        } else {
            artwork
        };
        let element_id = if glass.is_some() {
            ElementId::from(accessible_id.clone())
        } else {
            ElementId::from(("history-item", row.id as usize))
        };
        let control = button(element_id, name, order)
            .accessibility_id(accessible_id)
            .relative()
            .w_full()
            .h(px(TRACK_ROW_HEIGHT))
            .gap(px(10.))
            .px(px(9.))
            .rounded(px(6.))
            .when_some(self.history.row_focus.get(index), |control, focus| {
                control.track_focus(&focus.clone().tab_index(order))
            });
        let control = if let Some(glass) = glass {
            row_style
                .surface(row_style.interaction(control), glass.current)
                .when(cover_plays, |row| row.group(track_row::HOVER_GROUP))
                .when(glass.current, |row| {
                    row.aria_description(track_row::current_description(
                        &self.player_snapshot.status,
                    ))
                })
        } else {
            control
                .role(Role::ListItem)
                .hover(|row| row.bg(rgb(ELEVATED)))
        };
        let secondary = if glass.is_some() {
            fluid::ink_secondary(high_contrast)
        } else {
            secondary()
        };
        let control = control
            .children(visibility)
            .child(artwork)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child({
                        let title = div()
                            .truncate()
                            .text_color(glass.map_or_else(
                                || rgb(PRIMARY).into(),
                                |glass| row_style.title(glass.current),
                            ))
                            .when(glass.is_some(), |title| {
                                title
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(tokens::text::BODY))
                            });
                        if let Some((target, focus)) = target.zip(row.title_focus.as_ref()) {
                            entity_link::focused_text(
                                title,
                                &title_id,
                                &track.title,
                                target,
                                order,
                                focus,
                                cx,
                            )
                        } else {
                            entity_link::text(title, &title_id, &track.title, None, order, cx)
                        }
                    })
                    .when(!track.artist.trim().is_empty(), |text| {
                        let mut focus = row.artist_focus.iter();
                        text.child(entity_link::artist_list(
                            div().text_size(px(12.)).text_color(secondary),
                            &artist_id,
                            order,
                            artists(&key, &track),
                            |node, id, name, target, order| {
                                let focus = focus.next().expect("history artist focus");
                                entity_link::focused_text(node, id, name, target, order, focus, cx)
                            },
                        ))
                    }),
            )
            .children(platform.map(|provider| provider_mark(provider, 19.)))
            .when(glass.is_none_or(|glass| glass.show_source), |row_control| {
                row_control.child(
                    div()
                        .flex_none()
                        .when(glass.is_some(), |source| {
                            source.w(px(160.)).truncate().text_right()
                        })
                        .text_size(px(12.))
                        .text_color(if glass.is_some() {
                            secondary
                        } else {
                            rgb(SECONDARY).into()
                        })
                        .child(row.source_label()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .when(glass.is_some(), |date| {
                        date.w(px(if outcome.is_some() { 106. } else { 50. }))
                            .text_right()
                    })
                    .text_size(px(12.))
                    .text_color(if glass.is_some() {
                        secondary
                    } else {
                        rgb(SECONDARY).into()
                    })
                    .child(if glass.is_some() {
                        format!("{:02}:{:02}", row.time.hour, row.time.minute)
                    } else {
                        row.date()
                    })
                    .children(outcome.map(|outcome| div().truncate().child(outcome))),
            )
            .child(self.like_control(
                ("history-like", history_id as usize),
                order,
                &key,
                &track,
                cx,
            ))
            .on_activate(cx.listener(move |view, _, _, cx| {
                view.play_history_entry(key.clone(), track.clone(), cx)
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified()
                    || !view
                        .history
                        .row_focus
                        .get(index)
                        .is_some_and(|focus| focus.is_focused(window))
                {
                    return;
                }
                if event.keystroke.key == "delete" {
                    view.remove_history_entry(history_id, window, cx);
                    cx.stop_propagation();
                    return;
                }
                let Some(target) =
                    history_key_target(&event.keystroke.key, index, view.history.rows.len())
                else {
                    return;
                };
                if let Some(focus) = view.history.row_focus.get(target).cloned() {
                    window.focus(&focus, cx);
                    view.history
                        .list
                        .scroll_to_reveal_item(HEADER_ITEMS + target);
                    cx.stop_propagation();
                }
            }));
        let list = self.history.list.clone();
        track_context_menu(
            control,
            MenuKind::History(row.id),
            cx.entity().downgrade(),
            move || list.bounds_for_item(HEADER_ITEMS + index),
        )
    }

    pub(in crate::ui) fn history_track_entry(&self, id: i64) -> Option<QueueEntry> {
        let row = self.history.rows.iter().find(|row| row.id == id)?;
        Some(QueueEntry {
            playlist: row.key.clone(),
            playlist_revision: None,
            recommendations: Vec::new(),
            index: 0,
            track: row.track.clone(),
        })
    }

    pub(super) fn play_history_entry(
        &mut self,
        key: PlaylistKey,
        track: PlaylistTrack,
        cx: &mut Context<Self>,
    ) {
        if !self.history_source_available(&key) {
            if let Some(provider) = key.provider() {
                let notice = trf!(
                    "playback.source-profile-not-connected",
                    provider = provider.display_name()
                );
                self.player
                    .update(cx, |bar, cx| bar.show_notice(notice, cx));
            }
            return;
        }
        let entry = QueueEntry {
            playlist: key,
            playlist_revision: None,
            recommendations: Vec::new(),
            index: 0,
            track,
        };
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.play(vec![entry], 0))
        });
    }

    #[cfg(feature = "capture")]
    pub fn open_history_for_capture(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        self.navigate(crate::ui::workspace::Route::History, window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn history_ready_for_capture(&self) -> bool {
        !self.history.loading
    }

    #[cfg(feature = "capture")]
    pub fn history_cover_bounds_for_capture(
        &self,
        id: i64,
        window: &Window,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        use crate::ui::music::detail::hero_motion::cover_span;

        window.rendered_span(cover_span(("history-track", id)))
    }

    #[cfg(feature = "capture")]
    pub fn history_rows_for_capture(&self) -> Vec<(String, String, String, String)> {
        self.history
            .rows
            .iter()
            .map(|row| {
                (
                    row.track.title.clone(),
                    row.track.artist.clone(),
                    row.platform
                        .map(|provider| provider.display_name().to_owned())
                        .unwrap_or_default(),
                    row.source_label(),
                )
            })
            .collect()
    }
}

#[cfg(feature = "capture")]
impl MainView {
    /// Seed the listening history of the isolated capture profile.
    pub fn seed_history_for_capture(&mut self, local_playlist: i64) -> gpui::Result<()> {
        use crate::playlist::Media;

        let store = Store::open_default()?;
        store.use_guest(|| Some(()))?;
        let local_media = store
            .local_playlist(local_playlist)?
            .and_then(|playlist| playlist.tracks.into_iter().next())
            .and_then(|track| track.media)
            .ok_or_else(|| {
                std::io::Error::other("Не найден локальный файл для проверки истории.")
            })?;
        for (index, title) in ["Первый", "Второй", "Третий"].into_iter().enumerate()
        {
            let track = PlaylistTrack {
                id: format!("local-{index}"),
                title: title.to_owned(),
                artist: "Mediadeka".to_owned(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: Some("Сценарий панели".to_owned()),
                artwork: None,
                added: Some("2026-11-24".to_owned()),
                duration: None,
                media: Some(local_media.clone()),
            };
            store.record_history(
                &PlaylistKey::Local(local_playlist),
                &track,
                SoundSource::LocalFile,
            )?;
        }
        let track = PlaylistTrack {
            id: "spotify-track".into(),
            title: "Поток".into(),
            artist: "Площадка".into(),
            artists: vec!["Площадка".into()],
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(200),
            media: Some(Media::Provider {
                provider: ProviderId::Spotify,
                id: "spotify-track".into(),
            }),
        };
        store.record_history(
            &PlaylistKey::Source {
                provider: ProviderId::Spotify,
                profile: Some("capture".into()),
                id: "playlist".into(),
            },
            &track,
            SoundSource::Stream(ProviderId::Spotify),
        )?;
        Ok(())
    }
}
