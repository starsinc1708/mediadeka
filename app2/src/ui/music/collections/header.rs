use gpui::{
    App, Context, Div, FontWeight, Pixels, Role, Stateful, Window, accesskit::Live, deferred, div,
    prelude::*, px, relative,
};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::ui::{
    MainView,
    assets::provider_mark,
    components::{
        Activate, button,
        content_state::{empty_state, error_state, loading_state, refresh_indicator},
        overlay, paint_section_tab, section_tab,
    },
    design_system::controls::{ControlState, ControlVariant},
    fluid_glass::tokens::text,
    labels::{counted, track_count},
    music::{heading, search_box, status},
    theme::{secondary, surface_border},
    workspace::{LibraryTab, Page},
};

use super::{
    list::{COLUMN_HEADER_HEIGHT, columns, date_label},
    sync,
};

impl MainView {
    pub(super) fn library_header(
        &self,
        width: f32,
        wide: bool,
        show_tabs: bool,
        group_hero_height: Option<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        if self.music_page() == Page::SmartPlaylist {
            return self.smart_library_header(width, window, cx);
        }
        let controls = self.glass_controls(cx);
        let library = &self.music.collections;
        let local_group = library.location.group.as_ref();
        let tab = self
            .music_page()
            .library_tab()
            .unwrap_or(LibraryTab::Tracks);
        let tracks = tab == LibraryTab::Tracks;
        let collection = tab.collection_kind();
        let list = self.shows_library_rows();
        let filter_controls = collection.is_some() || library.shows_filter_controls();
        let show_filter_row = library.filters_open
            || !library.location.query.is_empty()
            || library.location.group.is_some()
            || self.library_applied_filters().is_some();
        let count = library.row_len();
        let smart_count = if tab == LibraryTab::Playlists {
            self.smart_playlist_count(&library.location.query)
        } else {
            0
        };
        let loading = self.music_request_pending() || library.projection_loading();
        let refreshing = count > 0 && loading;
        let count_label = match tab {
            LibraryTab::Tracks => track_count(count),
            LibraryTab::Albums => counted(count, "count.album"),
            LibraryTab::Artists => counted(count, "count.artist"),
            LibraryTab::Playlists => counted(count + smart_count, "count.playlist"),
        };
        let summary = || {
            crate::trf!(
                "library.summary",
                sources = counted(library.results.visible_providers, "count.source"),
                downloaded =
                    crate::localization::active().integer(library.results.downloaded as u64),
                added = date_label(library.results.first_added),
            )
        };
        let heading_id = if tracks {
            "music-liked-title"
        } else {
            "library-title"
        };
        let title = if !show_tabs && !tracks {
            tab.label()
        } else {
            crate::tr!("navigation.library")
        };
        let title_size = if wide {
            text::PAGE_TITLE
        } else {
            text::PAGE_TITLE_COMPACT
        };
        let title_element = heading(heading_id, title).text_size(px(title_size));
        let title_element = if width >= 700. {
            title_element
        } else {
            title_element.aria_label(format!("{title} · {count_label}"))
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .pt(px(if group_hero_height.is_some() {
                0.
            } else if wide {
                28.
            } else {
                7.
            }))
            .gap(px(if wide { 8. } else { 7. }))
            .when_some(group_hero_height, |header, height| {
                // Keep the virtual first item's height stable as the visible
                // hero shortens above the scrolling layer.
                header.child(div().h(height).flex_none())
            })
            .when(local_group.is_none(), |header| {
                header.child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .when(tab == LibraryTab::Playlists, |row| row.flex_wrap())
                        .when(self.is_tracks_table() && width < 625., |row| {
                            row.flex_col().items_start()
                        })
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .h(px(title_size * 1.25))
                                .flex_wrap()
                                .items_center()
                                .gap(px(12.))
                                .when(
                                    self.is_tracks_table() && library.selection_len() > 0,
                                    |group| group.child(self.selection_actions(cx)),
                                )
                                .when(
                                    !(self.is_tracks_table() && library.selection_len() > 0),
                                    |group| {
                                        group
                                            .child(title_element)
                                            .when(width >= 700., |group| {
                                                group.child(
                                                    status("library-counts", count_label)
                                                        .text_size(px(text::CAPTION)),
                                                )
                                            })
                                            .when(self.is_tracks_table() && count > 0, |group| {
                                                group.child(self.track_library_play_actions(cx))
                                            })
                                    },
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(8.))
                                .child(self.library_space_switcher(window, cx))
                                .when(tab == LibraryTab::Playlists, |actions| {
                                    actions
                                        .child(self.local_playlist_toolbar(cx))
                                        .child(self.smart_playlist_commands(cx))
                                })
                                .when(
                                    self.is_tracks_table()
                                        && (library.selection_len() == 0 || width >= 900.),
                                    |actions| {
                                        actions.child(self.track_table_controls(width, window, cx))
                                    },
                                )
                                .when(filter_controls && !self.is_tracks_table(), |actions| {
                                    if let Some(kind) = collection {
                                        actions.child(self.collection_menu(kind, !wide, window, cx))
                                    } else {
                                        actions.child(self.library_filters_trigger(!wide, cx))
                                    }
                                }),
                        )
                        .child(refresh_slot(refreshing, &library.sync, cx))
                        .when(
                            self.is_tracks_table()
                                && library.selection_len() > 0
                                && library.selection_playlists_open,
                            |row| row.child(self.selection_playlist_overlay(cx)),
                        ),
                )
            })
            .when(show_tabs && local_group.is_none(), |header| {
                header.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            paint_section_tab(
                                button("library-tab-overview", crate::tr!("catalog.overview"), 19)
                                    .relative()
                                    .h(px(31.))
                                    .px(px(8.))
                                    .rounded(px(4.)),
                                controls,
                                false,
                            )
                            .h(px(32.))
                            .text_size(px(text::BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .child(crate::tr!("catalog.overview"))
                            .on_activate(cx.listener(
                                |view, _, window, cx| {
                                    view.show_music_page(Page::Home, window, cx);
                                },
                            )),
                        )
                        .child(
                            div()
                                .id("library-tabs")
                                .accessibility_id("library-tabs")
                                .role(Role::TabList)
                                .aria_label(crate::tr!("library.sections"))
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .border_b_1()
                                .border_color(surface_border())
                                .children(LibraryTab::ALL.into_iter().enumerate().map(
                                    |(index, page)| {
                                        section_tab(
                                            format!("library-tab-{}", page.id()),
                                            page.label(),
                                            page == tab,
                                            20 + index as isize,
                                            controls,
                                        )
                                        .track_focus(self.library_tab_focus(page))
                                        .on_activate(
                                            cx.listener(move |view, _, window, cx| {
                                                view.show_library_tab(page, window, cx);
                                            }),
                                        )
                                    },
                                )),
                        ),
                )
            })
            .when(
                !self.is_tracks_table() && filter_controls && show_filter_row,
                |header| {
                    header.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.))
                            .when(
                                library.filters_open || !library.location.query.is_empty(),
                                |row| {
                                    row.child(
                                        div()
                                            .w(px(if wide { 330. } else { 236. }))
                                            .max_w_full()
                                            .child(search_box(
                                                self.music.filter.clone(),
                                                controls,
                                                !wide,
                                            )),
                                    )
                                },
                            )
                            .when(local_group.is_some(), |row| {
                                row.child(self.library_filters_trigger(!wide, cx))
                            })
                            .children(self.library_applied_filters().map(|labels| {
                                status("library-applied-filters", labels)
                                    .min_w_0()
                                    .text_size(px(12.))
                            }))
                            .when_some(library.location.group.as_ref(), |row, _group| {
                                row.child(
                                    Button::new(
                                        "library-group",
                                        crate::tr!("library.all-local-tracks").to_owned(),
                                    )
                                    .size(Size::Xs)
                                    .tab_order(46)
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.change_library_filters(
                                                |location| location.group = None,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            })
                            .when(local_group.is_some(), |row| {
                                row.child(refresh_slot(refreshing, &library.sync, cx))
                            }),
                    )
                },
            )
            .when(
                !self.is_tracks_table() && library.filters_open && filter_controls,
                |header| header.child(self.library_filters_panel(summary(), window, cx)),
            )
            .children(
                collection
                    .and_then(|_| self.collection_display_error())
                    .map(|error| status("collection-layout-error", error.to_owned())),
            )
            .when(tab == LibraryTab::Playlists, |header| {
                header
                    .children(self.local_playlist_feedback(cx))
                    .child(self.smart_playlist_definitions(&library.location.query, window, cx))
            })
            .children(self.collection_status(tab, cx))
            .when(
                !loading && count + smart_count == 0 && library.collection_error().is_none(),
                |header| header.child(self.library_empty(tab, cx)),
            )
            .when(count > 0 && list, |header| {
                if group_hero_height.is_some() {
                    header.child(div().h(px(COLUMN_HEADER_HEIGHT)).flex_none())
                } else if self.is_tracks_table() {
                    header.child(self.track_table_header(width, cx))
                } else {
                    header.child(
                        columns(self.library_table(width, tracks), tracks)
                            .border_b_1()
                            .border_color(surface_border()),
                    )
                }
            })
    }

    fn smart_library_header(&self, width: f32, window: &Window, cx: &Context<Self>) -> Div {
        let library = &self.music.collections;
        let count = library.row_len();
        let loading = self.music_request_pending() || library.projection_loading();
        let selection = (library.selection_len() > 0).then(|| {
            div()
                .relative()
                .w_full()
                .child(self.selection_actions(cx))
                .when(library.selection_playlists_open, |actions| {
                    actions.child(
                        deferred(
                            self.selection_playlist_overlay(cx)
                                .max_h(px(128.))
                                .overflow_y_scroll()
                                .occlude(),
                        )
                        .priority(1),
                    )
                })
        });
        div()
            .flex()
            .flex_col()
            .pt(px(12.))
            .gap(px(8.))
            .child(self.smart_playlist_detail(track_count(count), selection, window, cx))
            .children(self.library_jump_control(29, cx))
            .children(self.collection_status(LibraryTab::Tracks, cx))
            .when(
                self.smart_playlist().is_some()
                    && count == 0
                    && !loading
                    && library.collection_error().is_none(),
                |header| {
                    header.child(empty_state(
                        "smart-playlist-empty",
                        crate::tr!("library.smart-empty"),
                        None,
                        IconName::Music,
                        cx,
                    ))
                },
            )
            .when(count > 0, |header| {
                header.child(
                    columns(self.library_table(width, true), true)
                        .border_b_1()
                        .border_color(surface_border()),
                )
            })
    }

    fn library_empty(&self, tab: LibraryTab, cx: &Context<Self>) -> Div {
        let id = if tab == LibraryTab::Tracks {
            "liked-empty"
        } else {
            "library-empty"
        };
        if self.music.collections.narrows_results() {
            return div()
                .when(!self.reduced_motion && !cx.reduce_motion(), |state| {
                    state.opacity(self.music.collections.list.reflow.empty_opacity())
                })
                .child(empty_state(
                    id,
                    crate::tr!("library.empty-search"),
                    Some(crate::tr!("library.empty-search-help")),
                    IconName::Search,
                    cx,
                ));
        }
        let local = matches!(
            self.music.collections.location.sources.as_slice(),
            [crate::music::library::Scope::Local]
        );
        let (title, explanation, icon) = if local {
            (
                crate::tr!("space.empty.local"),
                crate::tr!("space.local-help"),
                IconName::Folder,
            )
        } else {
            match tab {
                LibraryTab::Tracks => (
                    crate::tr!("library.empty-tracks"),
                    crate::tr!("library.empty-tracks-help"),
                    IconName::Music,
                ),
                LibraryTab::Albums => (
                    crate::tr!("library.empty-albums"),
                    crate::tr!("library.empty-albums-help"),
                    IconName::Disc3,
                ),
                LibraryTab::Artists => (
                    crate::tr!("library.empty-artists"),
                    crate::tr!("library.empty-artists-help"),
                    IconName::Users,
                ),
                LibraryTab::Playlists => (
                    crate::tr!("library.empty-playlists"),
                    crate::tr!("library.empty-playlists-help"),
                    IconName::ListMusic,
                ),
            }
        };
        div().child(
            empty_state(id, title, Some(explanation), icon, cx).child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    .when(tab != LibraryTab::Playlists, |actions| {
                        actions.child(
                            ControlVariant::TextAction
                                .text_button(
                                    Button::new(
                                        "library-empty-import",
                                        crate::tr!("library.open-import"),
                                    )
                                    .variant(Variant::Light)
                                    .size(Size::Sm)
                                    .tab_order(47),
                                    self.glass_controls(cx),
                                )
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.show_music_page(Page::Playlists, window, cx);
                                })),
                        )
                    })
                    .child(
                        ControlVariant::SecondaryButton
                            .text_button(
                                Button::new("library-empty-connect", crate::tr!("library.connect"))
                                    .variant(Variant::Default)
                                    .size(Size::Sm)
                                    .tab_order(49),
                                self.glass_controls(cx),
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.show_music_page(Page::Settings, window, cx);
                            })),
                    ),
            ),
        )
    }

    fn collection_status(&self, tab: LibraryTab, cx: &Context<Self>) -> Option<Div> {
        let library = &self.music.collections;
        let controls = self.glass_controls(cx);
        let loading = self.music.request.is_some() || library.projection_loading();
        let cold_loading = loading && library.row_len() == 0;
        let error = library.collection_error();
        let updated = library.sync.updated && !loading;
        let errors = || {
            let sources = &library.location.sources;
            library.errors.iter().filter(move |&(&provider, _)| {
                sources.is_empty()
                    || sources
                        .iter()
                        .any(|scope| scope.provider() == Some(provider))
            })
        };
        if !cold_loading && error.is_none() && !updated && errors().next().is_none() {
            return None;
        }
        let reconnect = errors()
            .filter_map(|(&provider, (_, revoked))| revoked.then_some(provider.display_name()))
            .collect::<Vec<_>>();
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(5.))
                .when(cold_loading, |group| {
                    group.child(loading_state(
                        "collection-loading",
                        library.sync.loading_label(),
                        cx,
                    ))
                })
                .when(updated, |group| {
                    group.child(
                        status("collection-synced", crate::tr!("library.sync-done"))
                            .text_size(px(12.))
                            .a11y_synthetic_children(|builder| {
                                builder.parent_node().set_live(Live::Polite);
                            }),
                    )
                })
                .when_some(error, |group, error| {
                    if library.row_len() == 0 {
                        group.child(error_state("collection-error", error.clone(), None, cx))
                    } else {
                        group.child(status("collection-error", error.clone()).text_size(px(12.)))
                    }
                })
                .when(!reconnect.is_empty(), |group| {
                    group.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                status(
                                    "collection-reconnect",
                                    crate::trf!(
                                        "library.sign-in-again",
                                        providers = reconnect.join(", ")
                                    ),
                                )
                                .text_size(px(12.)),
                            )
                            .child(
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(
                                            "collection-settings",
                                            crate::tr!("navigation.connections"),
                                        )
                                        .variant(Variant::Subtle)
                                        .tab_order(48)
                                        .size(Size::Xs),
                                        controls,
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.show_music_page(Page::Settings, window, cx)
                                    })),
                            ),
                    )
                })
                .children(errors().filter(|(_, (_, revoked))| !revoked).map(
                    |(&provider, (error, _))| {
                        let name = provider.display_name();
                        let message = if error.starts_with(name) {
                            error.clone()
                        } else {
                            format!("{name} · {error}")
                        };
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.))
                            .text_color(secondary())
                            .child(provider_mark(provider, 14.))
                            .child(message)
                    },
                ))
                .when(
                    !loading && (error.is_some() || errors().any(|(_, (_, revoked))| !revoked)),
                    |group| {
                        group.child(
                            div().flex().child(
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(
                                            "collection-retry",
                                            crate::tr!("library.retry-refresh"),
                                        )
                                        .variant(Variant::Default)
                                        .tab_order(47)
                                        .size(Size::Xs),
                                        controls,
                                    )
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.load_music_collections(tab, cx)
                                    })),
                            ),
                        )
                    },
                ),
        )
    }

    pub(super) fn library_jump_control(
        &self,
        order: isize,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let key = self.library_current_key(cx)?;
        self.music.collections.current_rank(&key)?;
        let label = crate::tr!("library.jump-to-current");
        Some(
            ControlVariant::GhostIcon
                .paint(
                    button("library-jump-current", label, order)
                        .size(px(32.))
                        .justify_center()
                        .tooltip(guise::tooltip(label))
                        .child(Icon::new(IconName::LocateFixed).pixel_size(px(17.))),
                    self.glass_controls(cx),
                    ControlState::default(),
                )
                .on_activate(cx.listener(|view, _, window, cx| {
                    view.library_jump_to_current(window, cx);
                })),
        )
    }

    fn selection_actions(&self, cx: &Context<Self>) -> Div {
        let count = self.music.collections.selection_len();
        let label = crate::trf!("library.selection-count", count = count);
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(
                status("library-selection-count", label)
                    .text_size(px(text::CAPTION))
                    .a11y_synthetic_children(|builder| {
                        builder.parent_node().set_live(Live::Polite);
                    }),
            )
            .child(
                Button::new(
                    "library-selection-queue",
                    crate::tr!("library.selection-queue"),
                )
                .variant(Variant::Default)
                .size(Size::Xs)
                .tab_order(41)
                .on_click(cx.listener(|view, _, _, cx| view.selection_add_to_queue(cx))),
            )
            .child(
                Button::new(
                    "library-selection-playlist",
                    crate::tr!("library.selection-playlist"),
                )
                .variant(Variant::Default)
                .size(Size::Xs)
                .tab_order(42)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.selection_playlists_toggle(cx);
                })),
            )
            .child(
                Button::new(
                    "library-selection-favorite",
                    crate::tr!("library.selection-favorite"),
                )
                .variant(Variant::Default)
                .size(Size::Xs)
                .tab_order(43)
                .on_click(cx.listener(|view, _, _, cx| view.selection_save_favorites(cx))),
            )
            .child(
                Button::new(
                    "library-selection-clear",
                    crate::tr!("library.selection-clear"),
                )
                .variant(Variant::Subtle)
                .size(Size::Xs)
                .tab_order(44)
                .on_click(cx.listener(|view, _, _, cx| view.selection_clear(cx))),
            )
    }

    fn selection_playlist_overlay(&self, cx: &Context<Self>) -> Stateful<Div> {
        overlay::menu_surface(self.selection_playlist_panel(cx), self.glass_controls(cx))
            .absolute()
            .top(relative(1.))
            .left_0()
            .right_0()
            .border_1()
            .p(px(8.))
            .shadow_lg()
    }

    fn selection_playlist_panel(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let playlists = &self.playlist.local;
        let remote = &self.music.collections.selection_remote;
        let remote_choices = remote
            .choices
            .as_ref()
            .and_then(|choices| choices.as_ref().ok());
        let remote_error = remote
            .choices
            .as_ref()
            .and_then(|choices| choices.as_ref().err());
        let unavailable = remote_choices
            .filter(|choices| !choices.unavailable.is_empty())
            .map(|choices| {
                let providers = choices.unavailable.join(", ");
                crate::trf!("playlist.membership.unavailable", providers = providers)
            });
        let remote_empty = matches!(remote_choices, Some(choices) if choices.targets.is_empty());
        div()
            .id("library-selection-playlists")
            .accessibility_id("library-selection-playlists")
            .role(Role::Menu)
            .aria_label(crate::tr!("library.selection-playlists"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .when(
                playlists.is_empty() && remote_empty && !remote.loading,
                |panel| {
                    panel.child(
                        status(
                            "library-selection-playlists-empty",
                            crate::tr!("library.selection-playlists-empty"),
                        )
                        .text_size(px(text::CAPTION)),
                    )
                },
            )
            .when(remote.loading, |panel| {
                panel.child(
                    status(
                        "library-selection-playlists-loading",
                        crate::tr!("playlist.membership.loading-providers"),
                    )
                    .text_size(px(text::CAPTION)),
                )
            })
            .when_some(remote_error, |panel, error| {
                panel.child(
                    status("library-selection-playlists-error", error.clone())
                        .text_size(px(text::CAPTION)),
                )
            })
            .when_some(unavailable, |panel, label| {
                panel.child(
                    status("library-selection-playlists-unavailable", label)
                        .text_size(px(text::CAPTION)),
                )
            })
            .children(playlists.iter().map(|playlist| {
                let id = playlist.id;
                Button::new(
                    format!("library-selection-playlist-{id}"),
                    playlist.name.clone(),
                )
                .variant(Variant::Default)
                .size(Size::Xs)
                .tab_order(45)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.selection_add_to_playlist(id, cx);
                }))
            }))
            .children(
                remote_choices
                    .into_iter()
                    .flat_map(|choices| choices.targets.iter())
                    .enumerate()
                    .map(|(index, target)| {
                        let target = target.clone();
                        Button::new(
                            format!("library-selection-playlist-remote-{index}"),
                            crate::trf!(
                                "library.selection-playlist-source",
                                title = target.title,
                                provider = target.platform()
                            ),
                        )
                        .variant(Variant::Default)
                        .size(Size::Xs)
                        .tab_order(46)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.selection_add_to_remote_playlist(target.clone(), cx);
                        }))
                    }),
            )
    }
}

fn refresh_slot(refreshing: bool, sync: &sync::Sync, cx: &App) -> Div {
    let caption = sync.caption();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .when(!refreshing, |slot| slot.size(px(24.)))
        .when(refreshing, |slot| {
            slot.child(
                refresh_indicator("collection-loading", sync.refreshing_label(), cx)
                    .a11y_synthetic_children(|builder| {
                        builder.parent_node().set_live(Live::Polite);
                    }),
            )
            .children(caption.map(|count| {
                div()
                    .text_size(px(11.))
                    .text_color(secondary())
                    .child(count)
            }))
        })
}
