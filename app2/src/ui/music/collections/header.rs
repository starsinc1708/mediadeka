use gpui::{
    App, Context, Div, Pixels, Role, Stateful, Window, accesskit::Live, deferred, div, prelude::*,
    px, relative,
};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::providers::ProviderId;
use crate::storage::SmartSource;
use crate::ui::{
    MainView,
    components::{
        Activate, button,
        content_state::{
            ContentActivity, ContentAvailability, ContentPresentation, NoticeTone, empty_state,
            inline_notice, refresh_indicator,
        },
        overlay, section_tab,
    },
    design_system::controls::{ControlState, ControlVariant},
    fluid_glass::tokens::{size, space, text},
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
        let short = window.viewport_size().height < px(560.);
        let controls = self.glass_controls(cx);
        let library = &self.music.collections;
        let local_group = library.location.group.as_ref();
        let tab = self
            .music_page()
            .library_tab()
            .unwrap_or(LibraryTab::Tracks);
        let tracks = tab == LibraryTab::Tracks;
        let editor = (tab == LibraryTab::Playlists)
            .then(|| self.spotify_playlist_editor(window, cx))
            .flatten();
        let (compact_editor, editor) = if short {
            (editor, None)
        } else {
            (None, editor)
        };
        let collection = tab.collection_kind();
        let list = self.shows_library_rows();
        let track_table = self.is_tracks_table();
        let selected = track_table && library.selection_len() > 0;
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
        let presentation = self.collection_presentation(count + smart_count, loading);
        let refreshing = presentation == ContentPresentation::Refreshing;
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
        let title_size = if wide && !short {
            text::PAGE_TITLE
        } else {
            text::PAGE_TITLE_COMPACT
        };
        let title_element = heading(heading_id, title)
            .text_size(px(title_size))
            .min_w_0()
            .truncate()
            .tooltip(guise::tooltip(title));
        div()
            .flex()
            .flex_col()
            .w_full()
            .pt(px(if group_hero_height.is_some() {
                0.
            } else if wide && !short {
                space::LG
            } else {
                space::SM
            }))
            .gap(px(if short { space::XS } else { space::SM }))
            .when_some(group_hero_height, |header, height| {
                header.child(div().h(height).flex_none())
            })
            .when(local_group.is_none(), |header| {
                header.child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(space::MD))
                        .child(title_element)
                        .child(
                            status("library-counts", count_label)
                                .text_size(px(text::CAPTION))
                                .flex_none(),
                        )
                        .child(div().flex_1().min_w_0())
                        .child(refresh_slot(refreshing, &library.sync, cx)),
                )
            })
            .when(show_tabs && local_group.is_none(), |header| {
                header.child(
                    div().flex().items_center().gap(px(8.)).child(
                        div()
                            .id("library-tabs")
                            .accessibility_id("library-tabs")
                            .role(Role::TabList)
                            .aria_label(crate::tr!("library.sections"))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .gap(px(space::XS))
                            .children(LibraryTab::ALL.into_iter().enumerate().map(
                                |(index, page)| {
                                    section_tab(
                                        format!("library-tab-{}", page.id()),
                                        page.label(),
                                        page == tab,
                                        20 + index as isize,
                                        controls,
                                    )
                                    .flex_none()
                                    .track_focus(self.library_tab_focus(page))
                                    .on_activate(cx.listener(move |view, _, window, cx| {
                                        view.show_library_tab(page, window, cx);
                                    }))
                                },
                            )),
                    ),
                )
            })
            .when(
                tab == LibraryTab::Albums
                    && local_group.is_none()
                    && (library.location.sources.is_empty()
                        || library
                            .location
                            .sources
                            .contains(&crate::music::library::Scope::Local)),
                |header| header.children(self.native_library_releases(cx)),
            )
            .when(track_table, |header| {
                header.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(size::LG))
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(if selected {
                            self.selection_actions(width < 760., cx).into_any_element()
                        } else {
                            self.track_table_controls(width, window, cx)
                                .into_any_element()
                        })
                        .when(selected && library.selection_playlists_open, |bar| {
                            bar.child(
                                deferred(
                                    self.selection_playlist_overlay(cx)
                                        .max_h(px(128.))
                                        .overflow_y_scroll()
                                        .occlude(),
                                )
                                .priority(1),
                            )
                        }),
                )
            })
            .children(compact_editor)
            .when(
                !track_table
                    && local_group.is_none()
                    && (tab == LibraryTab::Playlists || filter_controls),
                |header| {
                    header.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::SM))
                            .when(tab == LibraryTab::Playlists, |row| {
                                row.child(self.local_playlist_toolbar(cx))
                                    .children(self.spotify_playlist_create_button(cx))
                                    .child(self.smart_playlist_commands(cx))
                            })
                            .when(filter_controls, |row| {
                                if let Some(kind) = collection {
                                    row.child(self.collection_menu(kind, !wide, window, cx))
                                } else {
                                    row.child(self.library_filters_trigger(!wide, cx))
                                }
                            }),
                    )
                },
            )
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
                    .children(editor)
                    .child(self.smart_playlist_definitions(&library.location.query, window, cx))
            })
            .children(self.collection_status(tab, presentation, loading, cx))
            .when(presentation == ContentPresentation::Empty, |header| {
                header.child(self.library_empty(tab, short, cx))
            })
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
        let has_year_rule = self
            .smart_playlist()
            .is_some_and(|playlist| playlist.rules.release_year.is_some());
        let loading = self.music_request_pending() || library.projection_loading();
        let presentation = self.collection_presentation(count, loading);
        let source_unavailable = !loading && library.smart_source_unavailable();
        let account_bound = self
            .smart_playlist()
            .is_some_and(|playlist| matches!(playlist.rules.source, SmartSource::Account { .. }));
        let selection = (library.selection_len() > 0).then(|| {
            div()
                .relative()
                .w_full()
                .child(self.selection_actions(width < 760., cx))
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
            .children(self.collection_status(LibraryTab::Tracks, presentation, loading, cx))
            .when(
                self.smart_playlist().is_some()
                    && (source_unavailable || presentation == ContentPresentation::Empty),
                |header| {
                    header.child(empty_state(
                        "smart-playlist-empty",
                        if source_unavailable && account_bound {
                            crate::tr!("smart-playlist.source-binding-inactive")
                        } else if source_unavailable {
                            crate::tr!("smart-playlist.source-account-inactive")
                        } else {
                            crate::tr!("library.smart-empty")
                        },
                        if source_unavailable && account_bound {
                            Some(crate::tr!("smart-playlist.source-binding-unavailable"))
                        } else if source_unavailable {
                            Some(crate::tr!("smart-playlist.source-account-unavailable"))
                        } else {
                            has_year_rule.then(|| crate::tr!("smart-playlist.year-help"))
                        },
                        IconName::Music,
                        cx,
                    ))
                },
            )
            .when(count > 0, |header| {
                header
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(self.library_sort(window, cx)),
                    )
                    .child(
                        columns(self.library_table(width, true), true)
                            .border_b_1()
                            .border_color(surface_border()),
                    )
            })
    }

    fn library_empty(&self, tab: LibraryTab, short: bool, cx: &Context<Self>) -> Div {
        let id = if tab == LibraryTab::Tracks {
            "liked-empty"
        } else {
            "library-empty"
        };
        let library = &self.music.collections;
        let filtered = !library.location.query.trim().is_empty()
            || library.location.downloaded
            || (self.is_tracks_table() && library.location.track_filters.count() > 0);
        if filtered {
            let controls = self.glass_controls(cx);
            let reset = ControlVariant::TextAction
                .text_button(
                    Button::new("library-empty-reset", crate::tr!("library.reset-filters"))
                        .size(Size::Xs)
                        .tab_order(47),
                    controls,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.clear_library_narrowing(false, cx);
                }));
            return div()
                .when(!self.reduced_motion && !cx.reduce_motion(), |state| {
                    state.opacity(library.list.reflow.empty_opacity())
                })
                .child(
                    empty_state(
                        id,
                        crate::tr!("library.empty-search"),
                        Some(crate::tr!("library.empty-search-help")),
                        IconName::Search,
                        cx,
                    )
                    .when(short, |state| {
                        state.pt(px(space::SM)).pb_0().gap(px(space::XS))
                    })
                    .when(self.is_tracks_table() || !library.filters_open, |state| {
                        state.child(reset)
                    }),
                );
        }
        let local = matches!(
            self.music.collections.location.sources.as_slice(),
            [crate::music::library::Scope::Local]
        );
        let all = library.location.sources.is_empty();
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
                    if all {
                        crate::tr!("library.import-albums-help")
                    } else {
                        crate::tr!("library.empty-albums-help")
                    },
                    IconName::Disc3,
                ),
                LibraryTab::Artists => (
                    crate::tr!("library.empty-artists"),
                    if all {
                        crate::tr!("library.import-artists-help")
                    } else {
                        crate::tr!("library.empty-artists-help")
                    },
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
            empty_state(id, title, Some(explanation), icon, cx)
                .when(short, |state| {
                    state.pt(px(space::SM)).pb_0().gap(px(space::XS))
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(8.))
                        .when(tab != LibraryTab::Playlists, |actions| {
                            actions.child(
                                ControlVariant::SecondaryButton
                                    .text_button(
                                        Button::new(
                                            "library-empty-import",
                                            crate::tr!("library.open-import"),
                                        )
                                        .variant(Variant::Default)
                                        .size(Size::Sm)
                                        .tab_order(47),
                                        self.glass_controls(cx),
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.open_library_import(window, cx);
                                    })),
                            )
                        })
                        .when(all && tab != LibraryTab::Playlists, |actions| {
                            actions.child(
                                ControlVariant::SecondaryButton
                                    .text_button(
                                        Button::new(
                                            "library-find-music",
                                            crate::tr!("library.find-music"),
                                        )
                                        .variant(Variant::Default)
                                        .size(Size::Sm)
                                        .tab_order(48),
                                        self.glass_controls(cx),
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.focus_global_search(window, cx);
                                    })),
                            )
                        })
                        .when(
                            !local && (tab != LibraryTab::Playlists || !all),
                            |actions| {
                                actions.child(
                                    ControlVariant::TextAction
                                        .text_button(
                                            Button::new(
                                                "library-empty-connect",
                                                crate::tr!("library.connect"),
                                            )
                                            .variant(Variant::Light)
                                            .size(Size::Sm)
                                            .tab_order(49),
                                            self.glass_controls(cx),
                                        )
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.show_connections_settings(window, cx);
                                        })),
                                )
                            },
                        ),
                ),
        )
    }

    fn visible_library_issues(&self) -> impl Iterator<Item = (&ProviderId, &(String, bool))> {
        let library = &self.music.collections;
        let sources = &library.location.sources;
        library.errors.iter().filter(move |&(&provider, _)| {
            sources.is_empty()
                || sources
                    .iter()
                    .any(|scope| scope.provider() == Some(provider))
        })
    }

    fn collection_presentation(&self, count: usize, loading: bool) -> ContentPresentation {
        let has_issue = self.music.collections.collection_error().is_some()
            || self.visible_library_issues().next().is_some();
        let notice = has_issue.then_some(if count > 0 {
            NoticeTone::Warning
        } else {
            NoticeTone::Error
        });
        ContentPresentation::resolve(
            ContentAvailability::from(count > 0),
            ContentActivity::new(loading, notice),
        )
    }

    fn collection_status(
        &self,
        tab: LibraryTab,
        presentation: ContentPresentation,
        loading: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let library = &self.music.collections;
        let controls = self.glass_controls(cx);
        let error = library.collection_error();
        let smart = self.music_page() == Page::SmartPlaylist;
        let (reconnect, retry_sources): (Vec<_>, Vec<_>) = self
            .visible_library_issues()
            .partition(|(_, (_, revoked))| *revoked);
        let retry = error.is_some() || !retry_sources.is_empty();
        let projection_only = smart && library.error.is_none() && retry_sources.is_empty();
        let updated = library.sync.updated && !loading && !retry && reconnect.is_empty();
        let sources = |issues: &[(&ProviderId, &(String, bool))]| {
            issues
                .iter()
                .map(|(provider, _)| provider.display_name())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let status_item = match presentation {
            ContentPresentation::ColdLoading => presentation.render_status(
                "collection-loading",
                library.sync.loading_label(),
                None,
                cx,
            ),
            ContentPresentation::Refreshing if smart => presentation.render_status(
                "collection-loading",
                library.sync.refreshing_label(),
                None,
                cx,
            ),
            ContentPresentation::Blocking(_) | ContentPresentation::Retained(_) if retry => {
                let message = if retry_sources
                    .iter()
                    .any(|(_, (error, _))| error == crate::tr!("library.collection-incomplete"))
                {
                    crate::tr!("library.collection-incomplete").to_owned()
                } else if retry_sources.is_empty() {
                    crate::tr!("library.refresh-read-error").to_owned()
                } else {
                    crate::trf!(
                        "library.refresh-sources-error",
                        providers = sources(&retry_sources)
                    )
                };
                presentation.render_status("collection-error", message, None, cx)
            }
            _ => None,
        };
        if status_item.is_none() && !updated && !retry && reconnect.is_empty() {
            return None;
        }
        let reconnect_message = (!reconnect.is_empty())
            .then(|| crate::trf!("library.sign-in-again", providers = sources(&reconnect)));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(space::XS))
                .children(status_item)
                .when(updated, |group| {
                    group.child(
                        inline_notice(
                            "collection-synced",
                            crate::tr!("library.sync-done"),
                            NoticeTone::Neutral,
                            cx,
                        )
                        .a11y_synthetic_children(|builder| {
                            builder.parent_node().set_live(Live::Polite);
                        }),
                    )
                })
                .when_some(reconnect_message, |group, message| {
                    group.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::SM))
                            .child(inline_notice(
                                "collection-reconnect",
                                message,
                                NoticeTone::Warning,
                                cx,
                            ))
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
                                        view.show_connections_settings(window, cx)
                                    })),
                            ),
                    )
                })
                .when(!loading && retry, |group| {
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
                                    if projection_only {
                                        if view.music.collections.retry_library_projection() {
                                            view.rebuild_active_library(cx);
                                        } else {
                                            view.request_library_window(cx);
                                        }
                                        cx.notify();
                                    } else {
                                        view.load_music_collections(tab, cx);
                                    }
                                })),
                        ),
                    )
                }),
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

    fn selection_actions(&self, compact: bool, cx: &Context<Self>) -> Div {
        let count = self.music.collections.selection_len();
        let label = crate::trf!("library.selection-count", count = count);
        let action = |id, label: &'static str, order, glyph| {
            let item = button(id, label, order)
                .h(px(size::SM))
                .flex_none()
                .justify_center()
                .tooltip(guise::tooltip(label))
                .text_size(px(text::CAPTION));
            ControlVariant::TextAction.paint(
                if compact {
                    item.w(px(size::SM))
                        .child(Icon::new(glyph).pixel_size(px(space::LG)))
                } else {
                    item.px(px(space::SM)).child(label)
                },
                self.glass_controls(cx),
                ControlState::default(),
            )
        };
        let actions = div()
            .id("library-selection-actions")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_x_scroll()
            .gap(px(space::XS))
            .child(div().flex_1().min_w_0())
            .when((1..=256).contains(&count), |bar| {
                bar.child(
                    action(
                        "library-selection-offline",
                        crate::tr!("acq.bulk-title"),
                        45,
                        IconName::Download,
                    )
                    .on_activate(cx.listener(|view, _, window, cx| {
                        let tracks = view
                            .music
                            .collections
                            .selection_tracks()
                            .into_iter()
                            .map(|(_, track)| track)
                            .collect();
                        view.open_bulk_acquisition(
                            crate::tr!("acq.bulk-selection").into(),
                            tracks,
                            window,
                            cx,
                        );
                    })),
                )
            })
            .child(
                action(
                    "library-selection-next",
                    crate::tr!("playlist.play-next"),
                    40,
                    IconName::ListStart,
                )
                .on_activate(cx.listener(|view, _, _, cx| view.selection_add_to_queue(true, cx))),
            )
            .child(
                action(
                    "library-selection-queue",
                    crate::tr!("library.selection-queue"),
                    41,
                    IconName::ListMusic,
                )
                .on_activate(cx.listener(|view, _, _, cx| view.selection_add_to_queue(false, cx))),
            )
            .child(
                action(
                    "library-selection-playlist",
                    crate::tr!("library.selection-playlist"),
                    42,
                    IconName::Plus,
                )
                .on_activate(cx.listener(|view, _, _, cx| view.selection_playlists_toggle(cx))),
            )
            .child(
                action(
                    "library-selection-favorite",
                    crate::tr!("library.selection-favorite"),
                    43,
                    IconName::Heart,
                )
                .on_activate(cx.listener(|view, _, _, cx| view.selection_save_favorites(cx))),
            )
            .child(
                action(
                    "library-selection-clear",
                    crate::tr!("library.selection-clear"),
                    44,
                    IconName::X,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.music.collections.selection_clear();
                    cx.notify();
                })),
            );
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::XS))
            .child(
                status("library-selection-count", label)
                    .flex_none()
                    .text_size(px(text::CAPTION))
                    .a11y_synthetic_children(|builder| {
                        builder.parent_node().set_live(Live::Polite);
                    }),
            )
            .child(actions)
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
        let epoch = remote.epoch();
        if let Some((target, focus)) = remote.destination() {
            let playlist = crate::trf!(
                "library.selection-playlist-source",
                title = target.title,
                provider = target.destination()
            );
            return div()
                .id("library-selection-playlists")
                .accessibility_id("library-selection-playlists")
                .role(Role::Group)
                .aria_label(crate::tr!("library.selection-playlist-confirm"))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .px(px(4.))
                .child(
                    status(
                        "library-selection-playlist-preview",
                        crate::trf!(
                            "library.selection-playlist-preview",
                            playlist = playlist,
                            count = target.total()
                        ),
                    )
                    .w_full()
                    .text_size(px(text::CAPTION)),
                )
                .child(
                    Button::new(
                        "library-selection-playlist-cancel",
                        crate::tr!("action.cancel"),
                    )
                    .variant(Variant::Default)
                    .size(Size::Xs)
                    .tab_order(45)
                    .track_focus(&focus.clone().tab_index(45))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.selection_cancel_remote_playlist(epoch, cx);
                    })),
                )
                .child(
                    Button::new(
                        "library-selection-playlist-confirm",
                        crate::tr!("library.selection-playlist-confirm"),
                    )
                    .variant(Variant::Filled)
                    .size(Size::Xs)
                    .tab_order(46)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.selection_confirm_remote_playlist(epoch, cx);
                    })),
                );
        }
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
                        Button::new(
                            format!("library-selection-playlist-remote-{index}"),
                            crate::trf!(
                                "library.selection-playlist-source",
                                title = target.title,
                                provider = target.destination()
                            ),
                        )
                        .variant(Variant::Default)
                        .size(Size::Xs)
                        .tab_order(46)
                        .when_some(remote.choice_focus(index), |button, focus| {
                            button.track_focus(focus)
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.selection_choose_remote_playlist(epoch, index, cx);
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
