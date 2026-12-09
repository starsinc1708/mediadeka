use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, IntoElement, Role, SharedString,
    Stateful, Toggled, Window, div, prelude::*, px,
};
use guise::{Icon, IconName, Variant};

use crate::{
    music::library::{LibrarySort, Scope},
    providers::ProviderId,
    ui::{
        MainView,
        components::{
            Activate, button,
            glass_control::{Material, Tone},
            overlay::{SelectChoice, SelectLabel},
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        theme::secondary,
        workspace::{LibraryLocation, SpaceKey, SpaceView},
    },
};

use super::LIBRARY_FILTER_ORDER;

pub(super) const SORT_OPTIONS: [(LibrarySort, &str, &str); 3] = [
    (
        LibrarySort::Recent,
        "library-sort-recent",
        "library.sort-recent",
    ),
    (
        LibrarySort::Title,
        "library-sort-title",
        "library.title-column",
    ),
    (
        LibrarySort::Artist,
        "library-sort-artist",
        "library.artist-column",
    ),
];

impl MainView {
    pub(in crate::ui) fn dismiss_library_filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dismiss_collection_menu(window, cx)
            || self.music.library_source_select.close(window, cx)
            || self.music.library_sort_select.close(window, cx)
        {
            cx.notify();
            return true;
        }
        let library = &mut self.music.collections;
        if !library.filters_open {
            return false;
        }
        library.filters_open = false;
        library.reveal();
        if self.is_tracks_table() {
            self.close_track_search(window, cx);
        } else {
            window.focus(&self.music.library_filters_focus, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn library_filters_trigger(
        &self,
        compact: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let expanded = self.music.collections.filters_open;
        self.library_filter_button(compact, expanded, cx).on_toggle(
            expanded,
            cx.listener(|view, _, window, cx| {
                if !view.dismiss_library_filters(window, cx) {
                    view.music.collections.filters_open = true;
                    cx.notify();
                }
            }),
        )
    }

    pub(super) fn library_filter_button(
        &self,
        compact: bool,
        expanded: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let controls = self.glass_controls(cx);
        let icon_only = compact;
        let location = &self.music.collections.location;
        let count = applied_filters(location).iter().flatten().count()
            + usize::from(!location.query.is_empty());
        let label = if count > 0 {
            crate::trf!("library.filters-count", count)
        } else {
            crate::tr!("library.filters").into()
        };
        let trigger = button("library-filters", label.clone(), LIBRARY_FILTER_ORDER)
            .track_focus(&self.music.library_filters_focus)
            .h(px(size::SM))
            .flex_none()
            .px(px(space::SM))
            .gap(px(space::SM))
            .rounded(px(6.))
            .text_size(px(text::METADATA))
            .child(
                Icon::new(if icon_only && count > 0 {
                    IconName::ListFilter
                } else {
                    IconName::SlidersHorizontal
                })
                .pixel_size(px(16.)),
            )
            .when(icon_only, |trigger| {
                trigger
                    .w(px(size::SM))
                    .justify_center()
                    .px_0()
                    .tooltip(guise::tooltip(label.clone()))
            })
            .when(!icon_only, |trigger| {
                trigger.child(label).child(
                    Icon::new(if expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .pixel_size(px(12.)),
                )
            });
        ControlVariant::SelectTrigger.paint(
            trigger,
            controls,
            ControlState {
                active: count > 0 || expanded,
                expanded,
                ..Default::default()
            },
        )
    }

    pub(super) fn library_applied_filters(&self) -> Option<String> {
        let labels = applied_filters(&self.music.collections.location);
        let result = labels.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        (!result.is_empty()).then_some(result)
    }

    pub(super) fn library_filters_panel(
        &self,
        summary: String,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let library = &self.music.collections;
        let collection = self
            .music_page()
            .library_tab()
            .and_then(|tab| tab.collection_kind());
        let controls = self.glass_controls(cx);
        let panel = div()
            .id("library-filter-options")
            .accessibility_id("library-filter-options")
            .role(Role::Group)
            .aria_label(crate::tr!("library.filter-panel"))
            .w_full()
            .max_w(px(880.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .rounded(px(7.))
            .border_1();
        let panel = controls.group(panel);
        panel
            .when(collection.is_none(), |panel| {
                panel.child(
                    filter_row(crate::tr!("library.sort")).child(self.library_sort(window, cx)),
                )
            })
            .child(
                filter_row(crate::tr!("library.layout-list"))
                    .child(filter_choice(
                        "library-downloaded",
                        crate::tr!("library.downloads-only"),
                        43,
                        library.location.downloaded,
                        controls,
                        cx.listener(|view, _, _, cx| {
                            view.change_library_filters(
                                |location| location.downloaded = !location.downloaded,
                                cx,
                            );
                        }),
                    ))
                    .when(
                        !library.location.query.is_empty()
                            || self.library_applied_filters().is_some(),
                        |row| {
                            row.child(filter_action(
                                "library-reset-filters",
                                crate::tr!("library.reset-filters"),
                                45,
                                Variant::Subtle,
                                controls,
                                cx.listener(|view, _, window, cx| {
                                    view.change_library_filters(reset_local_filters, cx);
                                    view.music
                                        .filter
                                        .update(cx, |field, cx| field.set_text("", cx));
                                    window.focus(&view.music.library_filters_focus, cx);
                                }),
                            ))
                        },
                    ),
            )
            .child(super::super::status("library-details", summary).text_size(px(12.)))
    }

    pub(super) fn change_library_filters(
        &mut self,
        change: impl FnOnce(&mut LibraryLocation),
        cx: &mut Context<Self>,
    ) {
        self.change_library_view(change, None, cx);
    }

    pub(super) fn change_library_view(
        &mut self,
        change: impl FnOnce(&mut LibraryLocation),
        explicit_view: Option<SpaceView>,
        cx: &mut Context<Self>,
    ) {
        let tab = self.music_page().library_tab();
        let was_ready = self.music.collections.space_ready;
        let before = tab.map(|tab| {
            (
                tab,
                SpaceKey::from_sources(&self.music.collections.location.sources),
                SpaceView::from_location(&self.music.collections.location),
            )
        });
        let before_scroll = self.music.collections.scroll();
        let library = &mut self.music.collections;
        library.change_filters(change);
        let key_changed = before
            .as_ref()
            .is_some_and(|(_, key, _)| key != &SpaceKey::from_sources(&library.location.sources));
        self.music.collections.space_generation =
            self.music.collections.space_generation.wrapping_add(1);
        if key_changed {
            if let Some((_, key, _)) = before.as_ref() {
                self.remember_space_scroll(key.clone(), before_scroll);
            }
            if was_ready && let Some((tab, key, view)) = before {
                self.persist_space_view(key, tab, view);
            }
            let library = &mut self.music.collections;
            library.location.scroll = Default::default();
            library.space_ready = false;
            let key = SpaceKey::from_sources(&library.location.sources);
            self.persist_space_selection(key.clone());
            self.restore_space_scroll(&key);
            self.persist_workspace_route(cx);
        }
        if let Some(view) = explicit_view {
            self.music.collections.space_restore = None;
            self.set_space_view(view, cx);
            self.music.collections.space_ready = true;
        } else if key_changed && let Some(tab) = tab {
            self.request_space_view_restore(tab, cx);
        } else {
            self.music.collections.space_ready = true;
        }
        self.rebuild_active_library(cx);
        self.reset_list_prefetch(cx);
        cx.notify();
    }

    pub(in crate::ui) fn open_library_space_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let accounts = self
            .state
            .home_view()
            .map(|(home, _)| &home.accounts)
            .cloned()
            .unwrap_or_default();
        let sources = &self.music.collections.location.sources;
        let selected = (sources.len() == 1).then(|| sources[0].clone());
        let initial = match selected {
            None => 0,
            Some(Scope::Local) => 1,
            Some(Scope::Provider { provider, profile }) => {
                2 + accounts
                    .iter()
                    .position(|account| {
                        account.provider == provider && account.profile.id == profile
                    })
                    .unwrap_or_default()
            }
        };
        self.music
            .library_source_select
            .open_from(initial, None, window, cx);
    }

    pub(in crate::ui) fn library_space_switcher(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let library = &self.music.collections;
        let selected = (library.location.sources.len() == 1).then(|| &library.location.sources[0]);
        let accounts = self
            .state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts)
            .collect::<Vec<_>>();
        let mut spaces: Vec<(Option<Scope>, String, String)> = vec![
            (
                None,
                crate::tr!("action.all").to_owned(),
                "library-space-all".to_owned(),
            ),
            (
                Some(Scope::Local),
                crate::tr!("library.on-computer").to_owned(),
                "library-space-local".to_owned(),
            ),
        ];
        let mut provider_totals: std::collections::BTreeMap<ProviderId, usize> =
            std::collections::BTreeMap::new();
        for account in &accounts {
            *provider_totals.entry(account.provider).or_default() += 1;
        }
        for account in &accounts {
            let provider = account.provider;
            let label = format!("{} · {}", provider.display_name(), account.profile.name);
            let id = if provider_totals.get(&provider).copied().unwrap_or_default() > 1 {
                format!("library-space-{}-{}", provider.as_str(), account.profile.id)
            } else {
                format!("library-space-{}", provider.as_str())
            };
            spaces.push((
                Some(Scope::Provider {
                    provider,
                    profile: account.profile.id.clone(),
                }),
                label,
                id,
            ));
        }
        let value = if library.location.sources.len() > 1 {
            crate::trf!("space.multiple", count = library.location.sources.len())
        } else {
            selected
                .and_then(|scope| {
                    spaces
                        .iter()
                        .find(|(candidate, _, _)| candidate.as_ref() == Some(scope))
                        .map(|(_, label, _)| label.clone())
                })
                .unwrap_or_else(|| crate::tr!("action.all").to_owned())
        };
        let choices = spaces
            .iter()
            .map(|(scope, label, id)| {
                let count = space_count(scope.as_ref(), &library.results);
                SelectChoice::new(
                    id.clone(),
                    format!("{label} · {count}"),
                    scope.as_slice() == library.location.sources.as_slice(),
                )
            })
            .collect();
        let scopes = spaces
            .into_iter()
            .map(|(scope, _, _)| scope)
            .collect::<Vec<_>>();
        let display = format!("{} · {value}", crate::tr!("space.label"));
        self.music
            .library_source_select
            .view(
                SelectLabel {
                    trigger: "library-source-select",
                    menu: "liked-sources",
                    label: crate::tr!("space.label"),
                    value: value.into(),
                    display: Some(display.into()),
                    enabled: true,
                },
                choices,
                |view| &mut view.music.library_source_select,
                move |view, index, _, cx| {
                    let scope = &scopes[index];
                    if view.music.collections.location.sources.as_slice() != scope.as_slice() {
                        view.change_library_filters(
                            |location| {
                                location.sources = scope.iter().cloned().collect();
                                if scope != &Some(Scope::Local) {
                                    location.group = None;
                                }
                            },
                            cx,
                        );
                    }
                },
                self.glass_controls(cx),
                !self.reduced_motion && !self.fluid_high_contrast(cx),
                window,
                cx,
            )
            .into_any_element()
    }

    fn library_sort(&self, window: &Window, cx: &Context<Self>) -> Div {
        let selected = self.music.collections.location.sort;
        self.music.library_sort_select.view(
            SelectLabel {
                trigger: "library-sort-select",
                menu: "library-sort-options",
                label: crate::tr!("library.sort"),
                value: selected.label().into(),
                display: None,
                enabled: true,
            },
            SORT_OPTIONS
                .into_iter()
                .map(|(sort, id, key)| {
                    SelectChoice::new(id, crate::localization::text(key), selected == sort)
                })
                .collect(),
            |view| &mut view.music.library_sort_select,
            |view, index, _, cx| {
                view.change_library_filters(|location| location.sort = SORT_OPTIONS[index].0, cx)
            },
            self.glass_controls(cx),
            !self.reduced_motion && !self.fluid_high_contrast(cx),
            window,
            cx,
        )
    }
}

fn filter_choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    order: isize,
    selected: bool,
    controls: Material,
    change: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = label.into();
    let button = button(id, label.clone(), order)
        .role(Role::CheckBox)
        .aria_toggled(Toggled::from(selected))
        .h(px(24.))
        .px(px(10.))
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM);
    controls
        .paint(
            button,
            if selected {
                Tone::Selected
            } else {
                Tone::Quiet
            },
        )
        .children(selected.then_some("✓"))
        .child(label)
        .on_activate(change)
        .into_any_element()
}

fn filter_action(
    id: &'static str,
    label: &'static str,
    order: isize,
    variant: Variant,
    controls: Material,
    activate: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> AnyElement {
    let button = button(id, label, order)
        .h(px(30.))
        .px(px(14.))
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD);
    let action = if variant == Variant::Subtle {
        ControlVariant::TextAction
    } else {
        ControlVariant::SecondaryButton
    };
    action
        .paint(button, controls, ControlState::default())
        .child(label)
        .on_activate(activate)
        .into_any_element()
}

fn filter_row(label: &'static str) -> Div {
    div().flex().items_start().gap(px(7.)).child(
        div()
            .w(px(80.))
            .flex_none()
            .pt(px(4.))
            .text_size(px(12.))
            .text_color(secondary())
            .child(label),
    )
}

fn reset_local_filters(location: &mut LibraryLocation) {
    location.query.clear();
    location.downloaded = false;
    location.sort = LibrarySort::default();
}

fn applied_filters(location: &LibraryLocation) -> [Option<&str>; 2] {
    [
        location
            .downloaded
            .then_some(crate::tr!("library.downloads")),
        (location.sort != LibrarySort::default()).then_some(location.sort.label()),
    ]
}

fn space_count(scope: Option<&Scope>, results: &crate::music::library::LibraryResults) -> usize {
    match scope {
        None => results.unfiltered,
        Some(scope) => results.scope_counts.get(scope).copied().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resetting_list_filters_preserves_music_space_and_open_collection() {
        use crate::music::library::LibraryGroup;

        let sources = vec![
            Scope::Local,
            Scope::Provider {
                provider: ProviderId::Spotify,
                profile: "main".into(),
            },
        ];
        let group = LibraryGroup::Artist("Artist".into());
        let mut location = LibraryLocation {
            sources: sources.clone(),
            group: Some(group.clone()),
            query: "query".into(),
            downloaded: true,
            sort: LibrarySort::Artist,
            ..Default::default()
        };
        reset_local_filters(&mut location);
        assert_eq!(location.sources, sources);
        assert_eq!(location.group, Some(group));
        assert!(location.query.is_empty());
        assert_eq!(applied_filters(&location), [None, None]);
    }

    #[test]
    fn the_all_space_uses_the_total_not_the_local_count() {
        let mut results = crate::music::library::LibraryResults {
            unfiltered: 40,
            ..Default::default()
        };
        results.scope_counts.insert(Scope::Local, 7);
        results.scope_counts.insert(
            Scope::Provider {
                provider: ProviderId::Spotify,
                profile: "main".into(),
            },
            33,
        );
        assert_eq!(space_count(None, &results), 40);
        assert_eq!(space_count(Some(&Scope::Local), &results), 7);
        assert_eq!(
            space_count(
                Some(&Scope::Provider {
                    provider: ProviderId::Spotify,
                    profile: "main".into(),
                }),
                &results
            ),
            33
        );
        assert_eq!(
            space_count(
                Some(&Scope::Provider {
                    provider: ProviderId::Spotify,
                    profile: "other".into(),
                }),
                &results
            ),
            0
        );
    }
}
