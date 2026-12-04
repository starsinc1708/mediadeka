use gpui::{
    App, Context, Div, FocusHandle, KeyDownEvent, Role, Toggled, Window, div, prelude::*, px,
};
use guise::IconName;

use crate::{
    storage::{CollectionDisplayChange, CollectionKind, CollectionView},
    ui::{
        Escape, MainView, ShiftTab, Tab,
        components::{
            Activate, button,
            overlay::{self, MenuLayout, TriggerBounds},
        },
        design_system::controls::{ControlState, ControlVariant},
        theme::secondary,
    },
};

use super::{LIBRARY_FILTER_ORDER, filters::SORT_OPTIONS};

const VIEWS: [(CollectionView, &str, IconName); 3] = [
    (
        CollectionView::Compact,
        "library.layout-compact",
        IconName::AlignJustify,
    ),
    (CollectionView::List, "library.layout-list", IconName::List),
    (
        CollectionView::Grid,
        "library.layout-grid",
        IconName::LayoutGrid,
    ),
];
const FILTERS: usize = SORT_OPTIONS.len() + VIEWS.len();

pub(in crate::ui::music) struct CollectionMenu {
    pub(super) bounds: TriggerBounds,
    pub(super) focus: FocusHandle,
    pub(super) cursor: Option<usize>,
}

impl CollectionMenu {
    pub(in crate::ui::music) fn new(cx: &App) -> Self {
        Self {
            bounds: TriggerBounds::default(),
            focus: cx.focus_handle(),
            cursor: None,
        }
    }

    pub(in crate::ui::music) fn reset(&mut self) {
        self.cursor = None;
    }
}

impl MainView {
    pub(super) fn dismiss_collection_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.music.collection_menu.cursor.take().is_none() {
            return false;
        }
        window.focus(&self.music.library_filters_focus, cx);
        cx.notify();
        true
    }

    pub(super) fn collection_menu(
        &self,
        kind: CollectionKind,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let menu = &self.music.collection_menu;
        let sort = self.music.collections.location.sort;
        let display = self.music.collection_views.get(kind).view;
        let more_filters = if self.music.collections.filters_open {
            crate::tr!("library.hide-search-filters")
        } else {
            crate::tr!("library.search-and-filters")
        };
        let current_view = SORT_OPTIONS.len()
            + VIEWS
                .iter()
                .position(|&(view, _, _)| view == display)
                .unwrap_or_default();
        let opened = menu.cursor.is_some();
        let trigger = self.library_filter_button(compact, opened, cx).on_toggle(
            opened,
            cx.listener(|view, _, window, cx| {
                if !view.dismiss_collection_menu(window, cx) {
                    let sort = view.music.collections.location.sort;
                    let menu = &mut view.music.collection_menu;
                    menu.cursor = SORT_OPTIONS
                        .iter()
                        .position(|&(option, _, _)| option == sort);
                    window.focus(&menu.focus, cx);
                    cx.notify();
                }
            }),
        );
        menu.bounds
            .capture(trigger)
            .when_some(menu.cursor, |trigger, cursor| {
                let material = self.glass_controls(cx);
                let layout = MenuLayout::new(window, 250.);
                let rule = overlay::menu_colors(material).1;
                let heading = |label: &'static str| {
                    div()
                        .id(label)
                        .role(Role::Heading)
                        .aria_label(label)
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(layout.item_height))
                        .px(px(8.))
                        .text_size(px(12.))
                        .text_color(secondary())
                        .child(label)
                };
                let panel = layout
                    .frame(
                        "collection-filter-menu",
                        crate::tr!("library.collection-filters"),
                        material,
                    )
                    .track_focus(&menu.focus)
                    .on_action(cx.listener(|view, _: &Escape, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                        cx.stop_propagation();
                    }))
                    .on_action(cx.listener(|view, _: &Tab, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                    }))
                    .on_action(cx.listener(|view, _: &ShiftTab, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let menu = &mut view.music.collection_menu;
                        let Some(cursor) = menu.cursor else { return };
                        menu.cursor = Some(match event.keystroke.key.as_str() {
                            "up" if cursor == FILTERS => current_view,
                            "up" if cursor >= SORT_OPTIONS.len() => SORT_OPTIONS.len() - 1,
                            "up" => cursor.checked_sub(1).unwrap_or(FILTERS),
                            "down" if cursor == FILTERS => 0,
                            "down" if cursor >= SORT_OPTIONS.len() => FILTERS,
                            "down" if cursor + 1 == SORT_OPTIONS.len() => current_view,
                            "down" => cursor + 1,
                            "left" if cursor > SORT_OPTIONS.len() && cursor < FILTERS => cursor - 1,
                            "right" if (SORT_OPTIONS.len()..FILTERS - 1).contains(&cursor) => {
                                cursor + 1
                            }
                            "home" => 0,
                            "end" => FILTERS,
                            "enter" | "space" if menu.focus.is_focused(window) => {
                                view.choose_collection_option(kind, cursor, window, cx);
                                cx.stop_propagation();
                                return;
                            }
                            _ => return,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(heading(crate::tr!("library.sort")))
                    .children(SORT_OPTIONS.into_iter().enumerate().map(
                        |(index, (option, id, label))| {
                            let label = match index {
                                0 => crate::tr!("library.sort-date"),
                                1 => crate::tr!("library.sort-alphabetical"),
                                _ if matches!(kind, CollectionKind::Playlists) => {
                                    crate::tr!("library.author")
                                }
                                _ => crate::localization::text(label),
                            };
                            let checked = option == sort;
                            let row = overlay::active_descendant(
                                button(id, label, LIBRARY_FILTER_ORDER + 1 + index as isize)
                                    .role(Role::MenuItem)
                                    .tab_stop(false)
                                    .aria_selected(checked),
                                cursor == index,
                                &menu.focus,
                                window,
                            );
                            overlay::menu_value(
                                overlay::menu_item(row, layout, material, cursor == index),
                                label.into(),
                                checked,
                            )
                            .on_activate(cx.listener(
                                move |view, _, window, cx| {
                                    view.choose_collection_option(kind, index, window, cx);
                                },
                            ))
                        },
                    ))
                    .child(layout.rule(rule))
                    .child(heading(crate::tr!("library.layout")))
                    .child(
                        div()
                            .id("collection-view-modes")
                            .accessibility_id("collection-view-modes")
                            .role(Role::RadioGroup)
                            .aria_label(crate::tr!("library.layout"))
                            .flex()
                            .flex_none()
                            .gap(px(4.))
                            .h(px(layout.item_height))
                            .children(VIEWS.into_iter().enumerate().map(
                                |(offset, (mode, key, icon))| {
                                    let label = crate::localization::text(key);
                                    let index = SORT_OPTIONS.len() + offset;
                                    let checked = display == mode;
                                    ControlVariant::SecondaryButton
                                        .paint(
                                            overlay::active_descendant(
                                                button(
                                                    format!("collection-view-{}", mode.as_str()),
                                                    label,
                                                    LIBRARY_FILTER_ORDER + 1 + index as isize,
                                                )
                                                .tab_stop(false)
                                                .role(Role::RadioButton)
                                                .aria_selected(checked)
                                                .aria_toggled(Toggled::from(checked)),
                                                cursor == index,
                                                &menu.focus,
                                                window,
                                            )
                                            .border_1()
                                            .flex_1()
                                            .justify_center()
                                            .h_full()
                                            .tooltip(guise::tooltip(label))
                                            .child(overlay::menu_icon(icon)),
                                            material,
                                            ControlState {
                                                active: checked,
                                                focused: cursor == index,
                                                ..Default::default()
                                            },
                                        )
                                        .on_activate(cx.listener(move |view, _, window, cx| {
                                            view.choose_collection_option(kind, index, window, cx);
                                        }))
                                },
                            )),
                    )
                    .child(layout.rule(rule))
                    .child(
                        overlay::menu_item(
                            overlay::active_descendant(
                                button(
                                    "collection-more-filters",
                                    more_filters,
                                    LIBRARY_FILTER_ORDER + 1 + FILTERS as isize,
                                )
                                .tab_stop(false)
                                .role(Role::MenuItem),
                                cursor == FILTERS,
                                &menu.focus,
                                window,
                            ),
                            layout,
                            material,
                            cursor == FILTERS,
                        )
                        .child(more_filters)
                        .on_activate(cx.listener(
                            move |view, _, window, cx| {
                                view.choose_collection_option(kind, FILTERS, window, cx);
                            },
                        )),
                    );
                trigger.child(layout.place(
                    menu.bounds.get(),
                    true,
                    (SORT_OPTIONS.len() + 4, 2),
                    panel,
                    !self.reduced_motion && !material.contrast(),
                    cx.listener(|view, _, window, cx| {
                        view.dismiss_collection_menu(window, cx);
                        cx.stop_propagation();
                    }),
                ))
            })
    }

    fn choose_collection_option(
        &mut self,
        kind: CollectionKind,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_collection_menu(window, cx);
        if let Some(&(sort, _, _)) = SORT_OPTIONS.get(index) {
            if self.music.collections.location.sort != sort {
                self.change_library_filters(|location| location.sort = sort, cx);
            }
        } else if let Some(&(mode, _, _)) = VIEWS.get(index - SORT_OPTIONS.len()) {
            self.update_collection_display(kind, CollectionDisplayChange::View(mode), cx);
        } else if self.music.collections.filters_open {
            self.dismiss_library_filters(window, cx);
        } else {
            self.music.collections.filters_open = true;
            self.music.collections.reveal();
            self.music
                .filter
                .update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
        }
    }
}
