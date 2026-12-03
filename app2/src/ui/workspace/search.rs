//! The global catalog field in the workspace toolbar.

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Subscription, Window,
};
use guise::{TextInput, TextInputEvent};

use crate::{
    music::{ObjectKind, SearchInput},
    ui::components::search_input,
};

use super::MainView;
use super::routes::Route;

const HISTORY_LIMIT: usize = 12;
const SUGGESTION_LIMIT: usize = 4;

pub(in crate::ui) struct SearchBar {
    field: Entity<TextInput>,
    previous_focus: Option<FocusHandle>,
    pub(super) suggestions_focus: FocusHandle,
    history: Vec<String>,
    pub(super) highlighted: Option<usize>,
    hide_suggestions: bool,
    torrserver_input: bool,
    _submit_subscription: Subscription,
}

impl SearchBar {
    pub(super) fn new(window: &Window, cx: &mut Context<MainView>) -> Self {
        let field = cx.new(|cx| {
            search_input::editor("home-search", crate::tr!("search.all-music"), 10, cx)
                .accessible_name(crate::tr!("search.music"))
                .short_placeholder(crate::tr!("navigation.search"))
        });
        let submit_subscription =
            cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
                TextInputEvent::Submit(_) => view.submit_toolbar_search(window, cx),
                TextInputEvent::Change(_) if view.workspace.search.torrserver_input => {}
                TextInputEvent::Change(_) if !view.workspace.search.history.is_empty() => {
                    let search = &mut view.workspace.search;
                    search.highlighted = None;
                    search.hide_suggestions = false;
                    cx.notify();
                }
                TextInputEvent::Change(_) => {}
            });
        Self {
            field,
            previous_focus: None,
            suggestions_focus: cx.focus_handle(),
            history: Vec::new(),
            highlighted: None,
            hide_suggestions: false,
            torrserver_input: false,
            _submit_subscription: submit_subscription,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.field.update(cx, |field, cx| {
            let placeholder = if self.torrserver_input {
                crate::tr!("search.torrserver-stream")
            } else {
                crate::tr!("search.all-music")
            };
            field.set_labels(
                placeholder,
                crate::tr!("search.music"),
                crate::tr!("navigation.search"),
                cx,
            );
        });
    }

    pub(super) fn field(&self) -> Entity<TextInput> {
        self.field.clone()
    }

    pub(in crate::ui) fn text(&self, cx: &App) -> String {
        self.field.read(cx).text()
    }

    /// Show the query of the current `Search` route. Other routes keep the
    /// field empty, so typed text never changes the route by itself.
    pub(super) fn show_route(&mut self, route: &Route, cx: &mut Context<MainView>) {
        self.torrserver_input = false;
        let query = match route {
            Route::Search { query, .. } => query.as_str(),
            _ => "",
        };
        self.highlighted = None;
        self.hide_suggestions = !query.is_empty();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(crate::tr!("search.all-music"), cx);
            if field.text() != query {
                field.set_text(query, cx);
            }
        });
    }

    pub(in crate::ui) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.read(cx).is_focused(window)
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<MainView>) {
        // A repeated Ctrl+K keeps the focus that the first one interrupted.
        if !self.is_focused(window, cx) {
            self.previous_focus = window.focused(cx);
        }
        self.hide_suggestions = false;
        self.field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    pub(super) fn focus_global(&mut self, window: &mut Window, cx: &mut Context<MainView>) {
        if self.torrserver_input {
            self.torrserver_input = false;
            self.field.update(cx, |field, cx| {
                field.set_text("", cx);
                field.set_placeholder(crate::tr!("search.all-music"), cx);
            });
        }
        self.focus(window, cx);
    }

    /// Esc in the field returns the route query and the focus that Ctrl+K
    /// interrupted, or the window root when there was no previous focus.
    pub(in crate::ui) fn dismiss(
        &mut self,
        route_query: &str,
        root: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) {
        self.torrserver_input = false;
        self.highlighted = None;
        self.hide_suggestions = true;
        self.field.update(cx, |field, cx| {
            field.set_text(route_query, cx);
            field.set_placeholder(crate::tr!("search.all-music"), cx);
        });
        match self.previous_focus.take() {
            Some(previous) => window.focus(&previous, cx),
            None => window.focus(root, cx),
        }
        cx.notify();
    }

    pub(super) fn suggestions<'a>(&'a self, window: &Window, cx: &App) -> Vec<&'a str> {
        if self.torrserver_input
            || !(self.is_focused(window, cx) || self.suggestions_focus.contains_focused(window, cx))
        {
            return Vec::new();
        }
        let text = self.text(cx);
        if self.hide_suggestions && !text.trim().is_empty() {
            return Vec::new();
        }
        let prefix = text.trim().to_lowercase();
        self.history
            .iter()
            .filter(|query| {
                let query = query.to_lowercase();
                query != prefix && query.starts_with(&prefix)
            })
            .take(SUGGESTION_LIMIT)
            .map(String::as_str)
            .collect()
    }

    fn record_query(&mut self, cx: &App) {
        let text = self.text(cx);
        if let Some(SearchInput::Text { query, .. }) = SearchInput::new(ObjectKind::Track, &text) {
            let normalized = query.to_lowercase();
            self.history
                .retain(|previous| previous.to_lowercase() != normalized);
            self.history.insert(0, query);
            self.history.truncate(HISTORY_LIMIT);
        }
        self.highlighted = None;
        self.hide_suggestions = true;
    }
}

impl MainView {
    pub(super) fn begin_torrserver_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.soloist.is_open() || self.is_settings_login() || self.state.home_view().is_none() {
            return;
        }
        self.workspace.search.focus(window, cx);
        self.workspace.search.torrserver_input = true;
        self.workspace.search.hide_suggestions = true;
        self.workspace.search.field.update(cx, |field, cx| {
            field.set_placeholder(crate::tr!("search.torrserver-stream"), cx);
            field.set_text("http://127.0.0.1:8090/stream?link=&index=1&play", cx);
        });
        cx.notify();
    }

    pub(super) fn submit_toolbar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.search.torrserver_input {
            let value = self.workspace.search.text(cx);
            if let Some(stream) = crate::playback::video::source::TorrServerStream::parse(&value) {
                self.dismiss_global_search(window, cx);
                self.open_torrserver_video(stream, window, cx);
            } else {
                crate::ui::video::open_error(
                    window,
                    cx,
                    crate::tr!("search.torrserver-instruction"),
                );
            }
            return;
        }
        self.workspace.search.record_query(cx);
        self.submit_global_search(window, cx);
        cx.notify();
    }

    pub(super) fn choose_search_suggestion(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.search.field.update(cx, |field, cx| {
            field.set_text(query, cx);
            field.focus(window, cx);
        });
        self.submit_toolbar_search(window, cx);
    }

    pub(super) fn on_search_suggestion_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let search = &mut self.workspace.search;
        let suggestions = search.suggestions(window, cx);
        let count = suggestions.len();
        if count == 0 {
            return;
        }
        let current = search.highlighted.filter(|index| *index < count);
        match event.keystroke.key.as_str() {
            "down" => search.highlighted = Some(current.map_or(0, |index| (index + 1) % count)),
            "up" => {
                search.highlighted =
                    Some(current.map_or(count - 1, |index| (index + count - 1) % count))
            }
            "enter" => {
                let Some(index) = current else {
                    return;
                };
                let query = suggestions[index].to_owned();
                self.choose_search_suggestion(&query, window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::{
        appearance::Appearance,
        state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
        ui::FocusGlobalSearch,
    };
    use gpui::TestAppContext;

    #[test]
    fn toolbar_enter_and_global_search_shortcut_use_the_correct_mode() {
        const CHILD: &str = "MEDIADEKA_TORRSERVER_TOOLBAR_TEST";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["ui::workspace::search::tests::toolbar_enter_and_global_search_shortcut_use_the_correct_mode", "--exact", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output().unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            cx.bind_keys([gpui::KeyBinding::new("ctrl-k", FocusGlobalSearch, None)]);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut context, |view, _, cx| {
                let startup = view.state.begin(Intent::Startup);
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        content: HomeContent::Loading,
                        accounts: Vec::new(),
                        switch_issue: None,
                    })
                ));
                cx.notify();
            })
            .unwrap();
        context.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &context);
        let button = visual
            .debug_bounds("open-torrserver-video")
            .unwrap()
            .center();
        visual.simulate_click(button, gpui::Modifiers::default());
        window
            .update(&mut context, |view, window, cx| {
                assert!(view.workspace.search.torrserver_input);
                assert!(view.workspace.search.suggestions(window, cx).is_empty());
            })
            .unwrap();
        visual.simulate_keystrokes("ctrl-k");
        window
            .update(&mut context, |view, _, cx| {
                assert!(!view.workspace.search.torrserver_input);
                assert_eq!(view.workspace.search.text(cx), "");
                view.workspace
                    .search
                    .field
                    .update(cx, |field, cx| field.set_text("ordinary search", cx));
            })
            .unwrap();
        visual.simulate_keystrokes("enter");
        window.update(&mut context, |view, _, _| {
            assert!(matches!(view.workspace.routes.current(), Route::Search { query, .. } if query == "ordinary search"));
            assert!(!view.local_video.opening_or_open());
        }).unwrap();
        visual.simulate_click(button, gpui::Modifiers::default());
        window.update(&mut context, |view, _, cx| {
            assert!(view.workspace.search.torrserver_input);
            view.workspace.search.field.update(cx, |field, cx| field.set_text("http://127.0.0.1:1/stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play", cx));
        }).unwrap();
        visual.simulate_keystrokes("enter");
        window
            .update(&mut context, |view, _, _| {
                assert!(view.local_video.opening_or_open());
            })
            .unwrap();
    }
}
