use gpui::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, Role, SharedString, Stateful, Toggled,
    Window, div, prelude::*, px,
};
use guise::{Icon, IconName, Variant};

use crate::{
    music::library::{LibrarySort, Scope},
    ui::{
        MainView,
        components::{
            Activate, button,
            glass_control::Material,
            overlay::{SelectChoice, SelectLabel},
        },
        design_system::controls::{ControlDensity, ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        theme::secondary,
        workspace::{LibraryLocation, LibraryTab, SpaceKey, SpaceView},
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

struct FilterTrigger {
    id: &'static str,
    order: isize,
    label: SharedString,
    caption: SharedString,
    icon: IconName,
    compact: bool,
    expanded: bool,
    active: bool,
}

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
        if self.is_tracks_table() && self.close_track_filters(window, cx) {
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
        let location = &self.music.collections.location;
        let count = applied_filters(location).iter().flatten().count()
            + usize::from(!location.query.trim().is_empty());
        let label: SharedString = if count > 0 {
            crate::trf!("library.filters-count", count).into()
        } else {
            crate::tr!("library.filters").into()
        };
        self.filter_trigger(
            FilterTrigger {
                id: "library-filters",
                order: LIBRARY_FILTER_ORDER,
                label: label.clone(),
                caption: label,
                icon: if compact && count > 0 {
                    IconName::ListFilter
                } else {
                    IconName::SlidersHorizontal
                },
                compact,
                expanded,
                active: count > 0,
            },
            cx,
        )
    }

    pub(super) fn library_track_order_trigger(
        &self,
        compact: bool,
        expanded: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let sort = self.music.collections.location.sort;
        self.filter_trigger(
            FilterTrigger {
                id: "tracks-sort-trigger",
                order: 41,
                label: crate::trf!("library.sort-and-format-current", label = sort.label()).into(),
                caption: sort.label().into(),
                icon: IconName::ListFilter,
                compact,
                expanded,
                active: sort != LibrarySort::default(),
            },
            cx,
        )
    }

    fn filter_trigger(&self, view: FilterTrigger, cx: &Context<Self>) -> Stateful<Div> {
        let density = ControlDensity::Standard;
        let variant = ControlVariant::SelectTrigger;
        let trigger = button(view.id, view.label.clone(), view.order)
            .track_focus(
                &self
                    .music
                    .library_filters_focus
                    .clone()
                    .tab_index(view.order),
            )
            .aria_expanded(view.expanded)
            .h(px(density.height()))
            .flex_none()
            .gap(px(space::SM))
            .text_size(px(text::METADATA))
            .tooltip(guise::tooltip(view.label))
            .child(Icon::new(view.icon).pixel_size(px(space::LG)));
        let trigger = if view.compact {
            trigger.w(px(density.height())).justify_center()
        } else {
            variant
                .with_density(trigger, density)
                .child(view.caption)
                .child(
                    Icon::new(if view.expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .pixel_size(px(space::MD)),
                )
        };
        variant.paint(
            trigger,
            self.glass_controls(cx),
            ControlState {
                active: view.active,
                expanded: view.expanded,
                ..ControlState::default()
            },
        )
    }

    pub(super) fn library_download_filter(
        &self,
        compact: bool,
        order: isize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active = self.music.collections.location.downloaded;
        let label = crate::tr!("library.downloads-only");
        let variant = if compact {
            ControlVariant::GhostIcon
        } else {
            ControlVariant::TextAction
        };
        let trigger = button("library-downloaded", label, order)
            .flex_none()
            .role(Role::CheckBox)
            .aria_toggled(Toggled::from(active))
            .tooltip(guise::tooltip(label))
            .gap(px(space::XS))
            .text_size(px(text::CAPTION))
            .child(
                Icon::new(if active {
                    IconName::Check
                } else {
                    IconName::Download
                })
                .pixel_size(px(space::LG)),
            );
        let trigger = if compact {
            trigger.size(px(size::XS)).justify_center()
        } else {
            variant
                .with_density(trigger, ControlDensity::Compact)
                .child(label)
        };
        variant
            .paint(
                trigger,
                self.glass_controls(cx),
                ControlState {
                    active,
                    ..ControlState::default()
                },
            )
            .on_activate(cx.listener(|view, _, _, cx| {
                view.change_library_filters(
                    |location| location.downloaded = !location.downloaded,
                    cx,
                );
            }))
    }

    pub(super) fn clear_library_narrowing(&mut self, reset_sort: bool, cx: &mut Context<Self>) {
        self.change_library_filters(
            |location| {
                if reset_sort {
                    reset_local_filters(location);
                } else {
                    location.query.clear();
                    location.downloaded = false;
                    location.track_filters = Default::default();
                }
            },
            cx,
        );
        self.music
            .filter
            .update(cx, |field, cx| field.set_text("", cx));
    }

    pub(super) fn library_applied_filters(&self) -> Option<String> {
        let labels = applied_filters(&self.music.collections.location);
        let advanced = self.music.collections.location.track_filters.count();
        let advanced = (self.is_tracks_table() && advanced > 0)
            .then(|| crate::trf!("library.filters-count", count = advanced));
        let result = labels
            .into_iter()
            .flatten()
            .chain(advanced.as_deref())
            .collect::<Vec<_>>()
            .join(" · ");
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
                filter_row(crate::tr!("library.filters"))
                    .child(self.library_download_filter(false, 43, cx))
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
                                    view.clear_library_narrowing(true, cx);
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
        let was_downloaded = self.music.collections.location.downloaded;
        let before = tab.map(|tab| {
            (
                tab,
                SpaceKey::from_sources(&self.music.collections.location.sources),
                SpaceView::from_location(&self.music.collections.location),
            )
        });
        let before_scroll = self.music.collections.scroll();
        let library = &mut self.music.collections;
        let before_sources = library.location.sources.clone();
        library.change_filters(change);
        let sources_changed = library.location.sources != before_sources;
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
        self.rerank_active_library(cx);
        if !was_downloaded
            && self.music.collections.location.downloaded
            && tab == Some(LibraryTab::Tracks)
            && self.smart_playlist().is_none()
        {
            self.refresh_local_folder_library(cx);
        }
        self.reset_list_prefetch(cx);
        if sources_changed {
            self.retarget_search_palette(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_sidebar_library_source(
        &mut self,
        scope: Option<&Scope>,
        cx: &mut Context<Self>,
    ) {
        let selected = scope.cloned();
        if self.music.collections.location.sources.as_slice() != selected.as_slice() {
            self.change_library_filters(
                |location| {
                    location.sources = selected.iter().cloned().collect();
                    if selected != Some(Scope::Local) {
                        location.group = None;
                    }
                },
                cx,
            );
        }
    }

    pub(super) fn library_sort(&self, window: &Window, cx: &Context<Self>) -> Div {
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
                let sort = SORT_OPTIONS[index].0;
                if view.music.collections.location.sort != sort {
                    view.change_library_filters(|location| location.sort = sort, cx);
                }
            },
            self.glass_controls(cx),
            !self.reduced_motion && !self.fluid_high_contrast(cx),
            window,
            cx,
        )
    }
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
    location.track_filters = Default::default();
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

#[cfg(test)]
use crate::providers::ProviderId;

#[cfg(test)]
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
