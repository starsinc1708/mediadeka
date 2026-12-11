use gpui::{AnyElement, App, Context, IntoElement, Window, px};
use guise::{Icon, IconName};

use crate::{
    music::library::Scope,
    providers::ProviderId,
    state::HomeView,
    ui::{
        MainView,
        assets::provider_mark,
        components::overlay::{SelectChoice, SelectLabel},
        workspace::{Page, SpaceKey},
    },
};

#[derive(Clone, Eq, PartialEq)]
enum Choice {
    All,
    Source(Scope),
    Guest(ProviderId),
    Manage,
}

impl MainView {
    fn can_interact_with_space_switcher(&self) -> bool {
        !self.is_settings_login() && !self.disconnecting() && !self.soloist.is_open()
    }

    fn sidebar_choice(&self, cx: &App) -> Choice {
        let page = self.music_page();
        if page.library_tab().is_some() {
            let sources = self.library_location(cx).sources;
            return match sources.as_slice() {
                [source] => Choice::Source(source.clone()),
                _ => Choice::All,
            };
        }
        if page == Page::History {
            return self
                .history
                .space()
                .cloned()
                .map_or(Choice::All, Choice::Source);
        }
        let (source, guest) = self.sidebar_home_source();
        match (source, guest) {
            (Some(source), _) => Choice::Source(source),
            (None, Some(provider)) if page == Page::Home => Choice::Guest(provider),
            _ => Choice::All,
        }
    }

    pub(in crate::ui::workspace) fn sidebar_navigation_source(&self, cx: &App) -> Option<Scope> {
        match self.sidebar_choice(cx) {
            Choice::Source(scope) => Some(scope),
            _ => None,
        }
    }

    fn sidebar_spaces(
        &self,
        home: &HomeView,
    ) -> Vec<(Choice, String, String, Option<&'static str>)> {
        let on_home = self.music_page() == Page::Home;
        let mut rows = vec![
            (
                Choice::All,
                if on_home {
                    "home-space-all"
                } else {
                    "library-space-all"
                }
                .into(),
                crate::tr!("space.all-sources").to_owned(),
                None,
            ),
            (
                Choice::Source(Scope::Local),
                if on_home {
                    "home-space-local"
                } else {
                    "library-space-local"
                }
                .into(),
                crate::tr!("library.on-computer").to_owned(),
                None,
            ),
        ];
        for account in &home.accounts {
            let provider = account.provider;
            let profile = &account.profile.id;
            let name = account.profile.name.trim();
            let mut profiles = 0;
            let mut namesakes = 0;
            let mut ordinal = 1u64;
            for other in home
                .accounts
                .iter()
                .filter(|other| other.provider == provider)
            {
                profiles += 1;
                if other.profile.name.trim() == name {
                    namesakes += 1;
                    ordinal += u64::from(other.profile.id.as_str() < profile.as_str());
                }
            }
            let prefix = if on_home {
                "home-space-account"
            } else {
                "library-space"
            };
            let id = if profiles > 1 {
                format!("{prefix}-{}-{profile}", provider.as_str())
            } else {
                format!("{prefix}-{}", provider.as_str())
            };
            let label = if name.is_empty() {
                provider.display_name().to_owned()
            } else {
                format!("{} · {name}", provider.display_name())
            };
            let label = if namesakes > 1 {
                format!(
                    "{label} ({})",
                    crate::localization::active().integer(ordinal)
                )
            } else {
                label
            };
            rows.push((
                Choice::Source(Scope::Provider {
                    provider,
                    profile: profile.clone(),
                }),
                id,
                label,
                self.sidebar_source_notice(home, provider, Some(profile)),
            ));
        }
        if on_home && let Some(provider) = self.sidebar_guest_source(home) {
            rows.push((
                Choice::Guest(provider),
                "home-space-guest".into(),
                format!(
                    "{} · {}",
                    provider.display_name(),
                    crate::tr!("home.guest-feed")
                ),
                self.sidebar_source_notice(home, provider, None),
            ));
        }
        rows.push((
            Choice::Manage,
            "space-manage-connections".into(),
            crate::tr!("navigation.connections").to_owned(),
            None,
        ));
        rows
    }

    pub(super) fn sidebar_space_switcher(
        &self,
        home: Option<&HomeView>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let home = home?;
        let rows = self.sidebar_spaces(home);
        let selected = self.sidebar_choice(cx);
        let sources = self
            .music_page()
            .library_tab()
            .map(|_| self.library_location(cx).sources);
        let multiple = sources.as_ref().is_some_and(|sources| sources.len() > 1);
        let home_page = self.music_page() == Page::Home;
        let value = if let Some(sources) = sources.filter(|sources| sources.len() > 1) {
            crate::trf!("space.multiple", count = sources.len())
        } else {
            rows.iter()
                .find(|(choice, _, _, _)| choice == &selected)
                .map_or_else(
                    || crate::tr!("status.unavailable").to_owned(),
                    |row| row.2.clone(),
                )
        };
        let choices = rows
            .iter()
            .map(|(choice, id, label, notice)| {
                let title =
                    notice.map_or_else(|| label.clone(), |notice| format!("{label} ({notice})"));
                let icon = match choice {
                    Choice::All => Icon::new(IconName::Layers)
                        .pixel_size(px(16.))
                        .into_any_element(),
                    Choice::Source(Scope::Local) => Icon::new(IconName::FolderOpen)
                        .pixel_size(px(16.))
                        .into_any_element(),
                    Choice::Source(Scope::Provider { provider, .. }) | Choice::Guest(provider) => {
                        provider_mark(*provider, 16.).into_any_element()
                    }
                    Choice::Manage => Icon::new(IconName::Link2)
                        .pixel_size(px(16.))
                        .into_any_element(),
                };
                let mut item =
                    SelectChoice::new(id.clone(), title, !multiple && choice == &selected)
                        .with_icon(icon);
                item.separator_before = *choice == Choice::Manage;
                item.description = notice.map(Into::into);
                item
            })
            .collect();
        let commands = rows.into_iter().map(|row| row.0).collect::<Vec<_>>();
        let display = value.clone();
        let enabled = self.can_interact_with_space_switcher();
        Some(
            self.music
                .library_source_select
                .view(
                    SelectLabel {
                        trigger: if home_page {
                            "home-space-select"
                        } else {
                            "library-source-select"
                        },
                        menu: if home_page {
                            "home-space-menu"
                        } else {
                            "liked-sources"
                        },
                        label: crate::tr!("space.label"),
                        value: value.into(),
                        display: Some(display.into()),
                        enabled,
                    },
                    choices,
                    |view| &mut view.music.library_source_select,
                    move |view, index, window, cx| {
                        if let Some(choice) = commands.get(index) {
                            view.apply_sidebar_space(choice.clone(), window, cx);
                        }
                    },
                    self.glass_controls(cx),
                    !self.reduced_motion && !self.fluid_high_contrast(cx),
                    window,
                    cx,
                )
                .into_any_element(),
        )
    }

    pub(in crate::ui) fn open_space_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_interact_with_space_switcher()
            || self.workspace.routes.video_section()
            || self.listening.mode().is_some()
        {
            return;
        }
        let Some((home, _)) = self.state.home_view() else {
            return;
        };
        let selected = self.sidebar_choice(cx);
        let initial = self
            .sidebar_spaces(home)
            .iter()
            .position(|row| row.0 == selected)
            .unwrap_or(0);
        let select = &mut self.music.library_source_select;
        select.close(window, cx);
        let origin = window.focused(cx);
        select.open_from(initial, origin, window, cx);
        cx.notify();
    }

    fn apply_sidebar_space(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_interact_with_space_switcher() {
            return;
        }
        match choice {
            Choice::Manage => {
                self.show_connections_settings(window, cx);
                return;
            }
            Choice::Guest(provider) => {
                if self.music_page() != Page::Home
                    || !self
                        .state
                        .home_view()
                        .is_some_and(|(home, _)| self.sidebar_guest_source(home) == Some(provider))
                {
                    return;
                }
                self.set_sidebar_home_source(None, Some(provider), cx);
                self.retarget_catalog_search(None, cx);
                self.retarget_search_palette(cx);
            }
            Choice::All | Choice::Source(_) => {
                let scope = match choice {
                    Choice::Source(scope) => Some(scope),
                    _ => None,
                };
                let key = SpaceKey::from_sources(scope.as_slice());
                if !self.space_key_connected(&key) {
                    return;
                }
                self.set_sidebar_home_source(scope.as_ref(), None, cx);
                self.retarget_catalog_search(scope.as_ref(), cx);
                if self.music_page().library_tab().is_some() {
                    self.set_sidebar_library_source(scope.as_ref(), cx);
                } else if self.music_page() == Page::History {
                    self.change_history_space(scope.clone(), cx);
                } else {
                    self.retarget_search_palette(cx);
                }
                self.persist_space_selection(key);
            }
        }
        self.music.library_source_select.focus_trigger(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        appearance::Appearance,
        providers::Profile,
        state::{ActiveSession, HomeContent, Intent, Screen},
        storage::AccountSummary,
        ui::workspace::{LibraryTab, Route},
    };

    #[test]
    fn history_sidebar_hands_off_its_own_scope_instead_of_home_scope() {
        let mut cx = gpui::TestAppContext::single();
        let window = cx.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                let startup = view.state.begin(Intent::Startup);
                let providers = [
                    ProviderId::YouTubeMusic,
                    ProviderId::SoundCloud,
                    ProviderId::Jellyfin,
                    ProviderId::OpenSubsonic,
                ];
                let accounts = providers
                    .into_iter()
                    .map(|provider| AccountSummary {
                        provider,
                        profile: Profile {
                            id: "shared-id".into(),
                            name: provider.display_name().into(),
                        },
                    })
                    .collect();
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        accounts,
                        content: HomeContent::Loading,
                        switch_issue: None,
                    })
                ));
                view.workspace.routes.push(Route::History);
                let home = Scope::Provider {
                    provider: ProviderId::Jellyfin,
                    profile: "home-only".into(),
                };
                view.set_sidebar_home_source(Some(&home), None, cx);

                for scope in
                    [None, Some(Scope::Local)]
                        .into_iter()
                        .chain(providers.into_iter().map(|provider| {
                            Some(Scope::Provider {
                                provider,
                                profile: "shared-id".into(),
                            })
                        }))
                {
                    view.history.change_space(scope.clone(), cx);
                    assert_eq!(view.sidebar_navigation_source(cx), scope);
                }
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                assert_ne!(view.sidebar_navigation_source(cx), Some(home.clone()));
                view.workspace.routes.push(Route::Home);
                assert_eq!(view.sidebar_navigation_source(cx), Some(home));
            })
            .unwrap();
    }
}
