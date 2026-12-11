use super::*;
use crate::{appearance::Appearance, video::VideoId};
use gpui::{AnyWindowHandle, Entity, FocusHandle, Render, TestAppContext};

struct ListFixture {
    view: Entity<MainView>,
    outside: FocusHandle,
    history: bool,
}

impl Render for ListFixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.view.update(cx, |view, cx| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().id("outside").track_focus(&self.outside))
                .child(
                    div()
                        .id("list-test-scroll")
                        .h(px(120.))
                        .w_full()
                        .overflow_y_scroll()
                        .track_scroll(&view.video_library.scroll)
                        .child(if self.history {
                            view.video_history_block(cx)
                        } else {
                            view.video_continue_block(cx)
                        }),
                )
        })
    }
}

fn history_row(id: i64) -> VideoHistoryRow {
    VideoHistoryRow {
        id,
        video: String::new(),
        title: TitleId::stable(&["same movie"]),
        title_name: "Same movie".into(),
        episode: None,
        episode_name: None,
        season: None,
        number: None,
        poster_uri: None,
        started_at_ms: id as u64,
        position_ms: 60_000,
        duration_ms: 240_000,
        completed: false,
    }
}

fn continue_row(number: u16) -> ContinueRow {
    let title = TitleId::stable(&["same series"]);
    ContinueRow {
        video: VideoId::stable(&[&number.to_string()]),
        episode: Some(crate::video::EpisodeId::for_episode(&title, 1, number)),
        title,
        title_name: "Same series".into(),
        episode_name: None,
        season: Some(1),
        number: Some(number),
        poster_uri: None,
        position_ms: 60_000,
        duration_ms: 240_000,
        updated_at_ms: number.into(),
    }
}

#[test]
fn video_list_focus_follows_event_or_episode_through_refresh_and_scroll() {
    for history in [true, false] {
        let mut cx = TestAppContext::single();
        let outside = cx.update(|cx| cx.focus_handle().tab_index(1).tab_stop(true));
        let fixture = cx.open_window(gpui::size(px(800.), px(400.)), |window, cx| {
            crate::ui::theme::install(cx);
            let view = cx.new(|cx| {
                let mut view = MainView::new(window, cx, false, Some(true), Appearance::default());
                view.video_library.history = (1..=12).map(history_row).collect();
                view.video_library.continue_watching = (1..=12).map(continue_row).collect();
                view
            });
            ListFixture {
                view,
                history,
                outside: outside.clone(),
            }
        });
        let raw = AnyWindowHandle::from(fixture);
        let draw = |cx: &mut TestAppContext| {
            raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };
        draw(&mut cx);
        raw.update(&mut cx, |_, window, cx| window.focus(&outside, cx))
            .unwrap();
        for _ in 0..8 {
            raw.update(&mut cx, |_, window, cx| window.focus_next(cx))
                .unwrap();
            draw(&mut cx);
        }
        let original = fixture
            .update(&mut cx, |fixture, window, cx| {
                let scroll = &fixture.view.read(cx).video_library.scroll;
                assert!(scroll.offset().y < px(0.));
                let original = window.focused(cx).unwrap();
                assert_ne!(original, outside);
                fixture.view.update(cx, |view, _| {
                    view.video_library.history.insert(0, history_row(100));
                    view.video_library.continue_watching[7].video =
                        VideoId::stable(&["other copy"]);
                    view.video_library
                        .continue_watching
                        .insert(0, continue_row(100));
                });
                cx.notify();
                original
            })
            .unwrap();
        draw(&mut cx);
        raw.update(&mut cx, |_, window, cx| {
            assert!(original.is_focused(window));
            window.focus(&outside, cx);
        })
        .unwrap();
        draw(&mut cx);
        for n in 1..=9 {
            raw.update(&mut cx, |_, window, cx| {
                window.focus_next(cx);
                assert_eq!(original.is_focused(window), n == 9);
            })
            .unwrap();
            draw(&mut cx);
        }
        for _ in 0..8 {
            raw.update(&mut cx, |_, window, cx| window.focus_prev(cx))
                .unwrap();
            draw(&mut cx);
        }
        fixture
            .update(&mut cx, |fixture, _, cx| {
                let library = &fixture.view.read(cx).video_library;
                assert!(library.scroll.offset().y > -px(100.));
                assert!(library.title.is_none());
            })
            .unwrap();
    }
}
