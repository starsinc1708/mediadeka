use std::sync::{Arc, atomic::AtomicBool};

use gpui::{
    AnyWindowHandle, App, ClipboardItem, Context, Div, ElementId, Entity, FocusHandle,
    KeyDownEvent, Role, ScrollHandle, SharedString, Stateful, Subscription, Window, div,
    prelude::*, px,
};
use guise::{IconName, TextInput};

use crate::{
    appearance::{TrackColumn, TrackDensity},
    music::{
        library::playlist_destinations,
        likes::{LikeIdentity, Subject},
    },
    playback::QueueEntry,
    playlist::library::LocalChange,
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
};

use crate::ui::{
    Escape, ShiftTab, Tab,
    components::overlay::{self, MenuLayout, TriggerBounds},
    design_system::controls::{ControlState, ControlVariant},
    likes::TrackLikeChoice,
    theme::playlist,
    workspace::LibraryTab,
};

use super::{
    MainView,
    actions::{Edit, ImportPaths, QueueAction},
    navigation::{self, Destination, track_links},
};
use crate::ui::components::{Activate, button};

const WIDTH: f32 = 235.;
const LINKS_WIDTH: f32 = 278.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum MenuKind {
    Playlist,
    Track(usize),
    LibraryTrack(usize),
    ObjectTrack(usize),
    ObjectLinks { can_search: bool },
    ObjectHero { playable: bool },
    NowPlaying,
    Import,
    Columns { album: bool, date: bool },
}

pub(super) struct Menu {
    kind: MenuKind,
    window: AnyWindowHandle,
    bounds: TriggerBounds,
    restore: Option<FocusHandle>,
    selected: usize,
    radio: Option<QueueEntry>,
    recording: Option<QueueEntry>,
    submenu: Option<TrackSubmenu>,
    parent_selection: usize,
    scroll: ScrollHandle,
    submenu_scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupLevel {
    Root,
    Parent { opens_left: bool },
    Side,
    Inline,
}

enum TrackSubmenu {
    Radio,
    Likes {
        recordings: Vec<LikeIdentity>,
    },
    Playlists {
        search: Entity<TextInput>,
        _observe: Subscription,
        result: Option<Result<playlist_destinations::Choices, String>>,
        _request: Option<super::Request>,
    },
}

#[derive(Clone)]
enum Command {
    Queue(QueueAction, Option<usize>),
    TrackRadio,
    LibraryRadioMenu,
    LibraryRadio(ProviderId),
    LibraryPlaylists,
    AddToPlaylist(playlist_destinations::Target),
    LibraryQueue {
        next: bool,
    },
    Back,
    Unavailable,
    Details(usize),
    Navigate(Destination),
    LibraryLikeDestinations,
    LikeChoice {
        choice: TrackLikeChoice,
        enabled: bool,
    },
    OpenSource(String),
    Density(TrackDensity),
    Album,
    Date,
    CopyLink(String),
    CopyMusicLink {
        platform: String,
        url: String,
    },
    ToggleMusicPlatformSearch,
    ObjectAppend,
    ObjectRadio,
    PinObject(crate::ui::workspace::pins::PinRequest),
    Refresh,
    RemoveLocalTrack(usize),
    AddFiles(i64),
    Import(ImportPaths),
    Edit(Edit),
}

struct Item {
    title: SharedString,
    glyph: IconName,
    command: Command,
    separator: bool,
}

impl Command {
    fn opens_submenu(&self) -> bool {
        matches!(
            self,
            Self::LibraryPlaylists | Self::LibraryRadioMenu | Self::LibraryLikeDestinations
        )
    }

    fn enabled(&self) -> bool {
        !matches!(
            self,
            Self::Unavailable | Self::LikeChoice { enabled: false, .. }
        )
    }
}

impl Item {
    fn new(title: impl Into<SharedString>, glyph: IconName, command: Command) -> Self {
        Self {
            title: title.into(),
            glyph,
            command,
            separator: false,
        }
    }

    fn separated(mut self, separate: bool) -> Self {
        self.separator = separate;
        self
    }
}

fn menu_metrics(items: &[Item], searching: bool) -> (usize, usize) {
    (
        items.len() + usize::from(searching) * 2,
        items.iter().filter(|item| item.separator).count(),
    )
}

impl MainView {
    pub(in crate::ui) fn playlist_menu_trigger(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        glyph: IconName,
        order: isize,
        kind: MenuKind,
        cx: &Context<MainView>,
    ) -> Div {
        let id = id.into();
        // Keep the same measured bounds alive while this menu is open, so the
        // panel follows its trigger through scrolling and window resizes.
        let bounds = self
            .playlist
            .menu
            .as_ref()
            .filter(|menu| menu.kind == kind)
            .map(|menu| menu.bounds.clone())
            .unwrap_or_default();
        let anchor = bounds.clone();
        let expanded = self
            .playlist
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == kind);
        let recording = if let MenuKind::LibraryTrack(index) = kind {
            self.library_recording(index)
        } else {
            None
        };
        let snapshot = self.library_action_token();
        let activate = cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            if let MenuKind::LibraryTrack(index) = kind
                && (!view.accepts_library_action(snapshot.as_ref())
                    || !recording.as_ref().is_some_and(|rendered| {
                        view.library_recording(index).is_some_and(|current| {
                            current.playlist == rendered.playlist
                                && current.track.id == rendered.track.id
                        })
                    }))
            {
                return;
            }
            if view
                .playlist
                .menu
                .as_ref()
                .is_some_and(|menu| menu.kind == kind)
            {
                view.dismiss_playlist_overlay(window, cx);
            } else {
                view.show_playlist_menu(kind, anchor.clone(), window, cx);
            }
        });
        let material = self.glass_controls(cx);
        let title = title.into();
        let trigger = if kind == MenuKind::Import {
            overlay::select_trigger(
                "playlist-import",
                title.clone(),
                title,
                order,
                expanded,
                material,
                cx,
            )
        } else {
            let size = if matches!(
                kind,
                MenuKind::Track(_) | MenuKind::ObjectTrack(_) | MenuKind::LibraryTrack(_)
            ) {
                playlist::metrics::CONTROL_SMALL
            } else {
                playlist::metrics::CONTROL
            };
            let trigger = button(id, title.clone(), order)
                .size(px(size))
                .flex_none()
                .justify_center()
                .child(overlay::menu_icon(glyph));
            ControlVariant::GhostIcon
                .paint(
                    trigger,
                    material,
                    ControlState {
                        expanded,
                        ..ControlState::default()
                    },
                )
                .when(!expanded, |trigger| trigger.tooltip(guise::tooltip(title)))
        };
        let trigger = if kind == MenuKind::Import && self.playlist.local_busy {
            trigger
                .tab_stop(false)
                .cursor_default()
                .opacity(0.55)
                .aria_description("Импорт выполняется")
        } else {
            trigger.on_toggle(expanded, activate)
        };
        bounds.capture(trigger)
    }

    pub(in crate::ui) fn show_playlist_menu(
        &mut self,
        kind: MenuKind,
        bounds: TriggerBounds,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_settings_login() || self.disconnecting() {
            return;
        }
        let radio = match kind {
            MenuKind::Track(index) => self
                .playlist
                .open
                .as_ref()
                .and_then(|open| open.queue_entry(index)),
            MenuKind::ObjectTrack(index) => self.object_radio_entry(index),
            _ => None,
        }
        .filter(|entry| entry.is_playable() && self.can_start_track_radio(entry));
        let recording = match kind {
            MenuKind::NowPlaying => self.player.read(cx).current_entry().cloned(),
            MenuKind::LibraryTrack(index) => self.library_recording(index),
            _ => None,
        };
        if matches!(kind, MenuKind::NowPlaying | MenuKind::LibraryTrack(_)) && recording.is_none() {
            return;
        }
        self.dismiss_lyrics_picker(window, cx);
        self.close_track_like_destinations();
        let restore = window.focused(cx);
        let ui = &mut self.playlist;
        let selected = 0;
        ui.menu = Some(Menu {
            kind,
            window: window.window_handle(),
            bounds,
            restore,
            selected,
            radio,
            recording,
            submenu: None,
            parent_selection: 0,
            scroll: ScrollHandle::new(),
            submenu_scroll: ScrollHandle::new(),
        });
        window.focus(&ui.menu_focus, cx);
        cx.notify();
    }

    pub(in crate::ui) fn dismiss_playlist_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ui = &mut self.playlist;
        if let Some(menu) = ui.menu.take() {
            self.close_track_like_destinations();
            if let Some(restore) = menu.restore {
                window.focus(&restore, cx);
            }
            cx.notify();
            true
        } else {
            self.dismiss_local_editor(window, cx)
        }
    }

    pub(in crate::ui) fn playlist_menu_open(&self) -> bool {
        self.playlist.menu.is_some()
    }

    pub(in crate::ui) fn dismiss_library_track_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self
            .playlist
            .menu
            .take_if(|menu| matches!(menu.kind, MenuKind::LibraryTrack(_)))
        else {
            return;
        };
        self.close_track_like_destinations();
        let owner = menu.window;
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if view.playlist.menu.is_none() && view.playlist.menu_focus.is_focused(window) {
                        window.focus(view.library_tab_focus(LibraryTab::Tracks), cx);
                    }
                });
            });
        });
    }

    pub(in crate::ui) fn refresh_library_track_menu(&mut self, cx: &mut Context<Self>) {
        let Some(Menu {
            kind: MenuKind::LibraryTrack(rank),
            recording: Some(recording),
            ..
        }) = self.playlist.menu.as_ref()
        else {
            return;
        };
        let matches_submenu = match self
            .playlist
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
        {
            Some(TrackSubmenu::Likes { recordings }) => {
                self.library_recordings(*rank).iter().any(|entry| {
                    LikeIdentity::from_track(&entry.playlist, &entry.track)
                        .is_some_and(|identity| recordings.contains(&identity))
                })
            }
            _ => false,
        };
        let updated = self.library_recording(*rank).filter(|row| {
            matches_submenu
                || row.playlist == recording.playlist && row.track.id == recording.track.id
        });
        if let Some(updated) = updated {
            if let Some(menu) = self.playlist.menu.as_mut() {
                menu.recording = Some(updated);
            }
        } else {
            self.dismiss_library_track_menu(cx);
        }
    }

    pub(in crate::ui) fn now_playing_menu_open(&self) -> bool {
        self.playlist
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == MenuKind::NowPlaying)
    }

    pub(in crate::ui) fn playlist_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let menu = self.playlist.menu.as_ref()?;
        let width = if matches!(
            menu.kind,
            MenuKind::ObjectLinks { .. } | MenuKind::LibraryTrack(_)
        ) {
            LINKS_WIDTH
        } else {
            WIDTH
        };
        let align_end = matches!(
            menu.kind,
            MenuKind::Track(_)
                | MenuKind::LibraryTrack(_)
                | MenuKind::ObjectTrack(_)
                | MenuKind::ObjectLinks { .. }
                | MenuKind::ObjectHero { .. }
                | MenuKind::NowPlaying
        );
        let anchor = menu.bounds.get();
        let layout = MenuLayout::new(window, width);
        let items = self.root_menu_items(menu);
        let bounds = layout.geometry(anchor, align_end, menu_metrics(&items, false));
        let (bounds, panel, child) = if let Some(submenu) = &menu.submenu {
            let searching = matches!(submenu, TrackSubmenu::Playlists { .. });
            let likes = matches!(submenu, TrackSubmenu::Likes { .. });
            let choices = self.track_submenu_items(submenu, cx);
            let child_layout = MenuLayout::new(window, LINKS_WIDTH);
            let (rows, rules) = menu_metrics(&choices, searching);
            let metrics = (
                rows + usize::from(likes && self.track_like_status().is_some()),
                rules,
            );
            let parent_index = menu.parent_selection.min(items.len().saturating_sub(1));
            let preceding_rules = items
                .iter()
                .take(parent_index + 1)
                .filter(|item| item.separator)
                .count();
            let row_top =
                layout.row_top(bounds, parent_index, preceding_rules) + menu.scroll.offset().y;
            if let Some(child_bounds) = child_layout.beside(bounds, row_top, metrics) {
                let panel = self.playlist_menu_panel(
                    menu,
                    items,
                    layout,
                    PopupLevel::Parent {
                        opens_left: child_bounds.right() <= bounds.left(),
                    },
                    window,
                    cx,
                );
                let child = self
                    .playlist_menu_panel(menu, choices, child_layout, PopupLevel::Side, window, cx)
                    .when(likes, |child| {
                        child.max_h(window.viewport_size().height - child_bounds.top() - px(4.))
                    });
                (bounds, panel, Some((child_bounds, child)))
            } else {
                let bounds = child_layout.geometry(anchor, align_end, metrics);
                let panel = self
                    .playlist_menu_panel(
                        menu,
                        choices,
                        child_layout,
                        PopupLevel::Inline,
                        window,
                        cx,
                    )
                    .when(likes, |panel| {
                        panel.max_h(window.viewport_size().height - bounds.top() - px(4.))
                    });
                (bounds, panel, None)
            }
        } else {
            let panel = self.playlist_menu_panel(menu, items, layout, PopupLevel::Root, window, cx);
            (bounds, panel, None)
        };
        Some(div().child(layout.overlay(
            anchor,
            bounds,
            panel,
            child,
            !self.reduced_motion && !self.fluid_high_contrast(cx),
            cx.listener(|view, _, window, cx| {
                view.dismiss_playlist_overlay(window, cx);
                cx.stop_propagation();
            }),
        )))
    }

    fn playlist_menu_panel(
        &self,
        menu: &Menu,
        items: Vec<Item>,
        layout: MenuLayout,
        level: PopupLevel,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let material = self.glass_controls(cx);
        let active = !matches!(level, PopupLevel::Parent { .. });
        let child = matches!(level, PopupLevel::Side | PopupLevel::Inline);
        let likes = child && matches!(menu.submenu, Some(TrackSubmenu::Likes { .. }));
        let like_status = likes.then(|| self.track_like_status()).flatten();
        let focused = active && self.playlist.menu_focus.is_focused(window);
        let count = items.len();
        let cursor = if active {
            menu.selected
        } else {
            menu.parent_selection
        }
        .min(count.saturating_sub(1));
        let actions = if matches!(menu.kind, MenuKind::LibraryTrack(_)) {
            self.library_action_token()
        } else {
            None
        };
        let keyboard_actions = actions.clone();
        layout
            .frame(
                if likes {
                    "like-destinations-submenu"
                } else if level == PopupLevel::Side {
                    "playlist-submenu"
                } else {
                    "playlist-menu"
                },
                match (&menu.submenu, child, menu.kind) {
                    (Some(TrackSubmenu::Playlists { .. }), true, _) => "Добавить в плейлист",
                    (Some(TrackSubmenu::Radio), true, _) => "Радио по треку",
                    (Some(TrackSubmenu::Likes { .. }), true, _) => "Куда сохранить лайк",
                    (_, _, MenuKind::Import) => "Импорт",
                    _ => "Действия",
                },
                material,
            )
            .when(active, |panel| panel.track_focus(&self.playlist.menu_focus))
            .track_scroll(if child {
                &menu.submenu_scroll
            } else {
                &menu.scroll
            })
            .when_some(
                match (&menu.submenu, child) {
                    (Some(TrackSubmenu::Playlists { search, .. }), true) => Some(search),
                    _ => None,
                },
                |panel, search| {
                    panel.child(crate::ui::components::search_input::SearchInput::new(
                        "track-playlist-search",
                        search.clone(),
                        material,
                        crate::ui::components::search_input::Scope::Local,
                        0,
                        true,
                    ))
                },
            )
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                view.back_from_track_menu(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|view, _: &Tab, window, cx| {
                view.dismiss_playlist_overlay(window, cx);
            }))
            .on_action(cx.listener(|view, _: &ShiftTab, window, cx| {
                view.dismiss_playlist_overlay(window, cx);
            }))
            .capture_key_down(cx.listener(move |view, event, window, cx| {
                if view.accepts_library_action(keyboard_actions.as_ref()) {
                    view.playlist_menu_key(event, window, cx);
                }
            }))
            .when(items.is_empty() && like_status.is_none(), |panel| {
                panel.child(
                    div()
                        .h(px(layout.item_height))
                        .pl(px(8.))
                        .text_size(px(13.))
                        .child("Нет доступных действий"),
                )
            })
            .children(items.into_iter().enumerate().map(|(index, item)| {
                if let Command::LikeChoice { choice, .. } = item.command {
                    return self.track_like_row(choice, layout, index == cursor && focused, cx);
                }
                let actions = actions.clone();
                let id: ElementId = match (menu.kind, &item.command) {
                    (_, Command::TrackRadio | Command::LibraryRadioMenu) => {
                        "track-radio-action".into()
                    }
                    (_, Command::LibraryRadio(provider)) => {
                        format!("track-radio-{}", provider.as_str()).into()
                    }
                    (_, Command::LibraryPlaylists) => "track-playlist-action".into(),
                    (_, Command::LibraryQueue { next: false }) => "library-track-enqueue".into(),
                    (_, Command::LibraryQueue { next: true }) => "library-track-next".into(),
                    (_, Command::LibraryLikeDestinations) => {
                        "library-track-like-destinations".into()
                    }
                    (_, Command::Import(ImportPaths::Files)) => "playlist-import-files".into(),
                    (_, Command::Import(ImportPaths::Folder)) => "playlist-import-folder".into(),
                    (_, Command::Import(ImportPaths::M3u)) => "playlist-import-m3u".into(),
                    (_, Command::Density(density)) => {
                        format!("playlist-density-{}", density.as_str()).into()
                    }
                    (MenuKind::LibraryTrack(row), Command::Navigate(_)) => {
                        format!("library-open-track-{row}").into()
                    }
                    _ => ("playlist-menu-action", index).into(),
                };
                let pointed = index == cursor;
                let submenu = item.command.opens_submenu();
                let enabled = item.command.enabled();
                let checked = match item.command {
                    Command::Density(density) => Some(self.track_density == density),
                    _ => None,
                };
                let row = button(id, item.title.clone(), 400 + index as isize)
                    .tab_stop(false)
                    .role(Role::MenuItem)
                    .when(submenu, |row| row.aria_expanded(!active && pointed))
                    .when(pointed && focused, |row| row.aria_active_descendant())
                    .when_some(checked, |row, checked| row.aria_selected(checked))
                    .when(!enabled, |row| row.opacity(0.55).cursor_default());
                let row =
                    overlay::menu_item(row, layout, material, pointed && (focused || !active));
                let row = row.when(checked.is_none(), |row| match &item.command {
                    Command::LibraryRadio(provider) => {
                        row.child(crate::ui::assets::provider_mark(*provider, 16.))
                    }
                    _ => row.child(overlay::menu_icon(item.glyph)),
                });
                let rule = overlay::menu_colors(material).1;
                div()
                    .when(item.separator, |group| group.child(layout.rule(rule)))
                    .child(
                        overlay::menu_value(row, item.title, checked == Some(true))
                            .when(submenu, |row| {
                                let glyph = if pointed
                                    && matches!(level, PopupLevel::Parent { opens_left: true })
                                {
                                    IconName::ChevronLeft
                                } else {
                                    IconName::ChevronRight
                                };
                                row.child(overlay::menu_icon(glyph))
                            })
                            .when(enabled, |row| {
                                row.on_activate(cx.listener(move |view, _, window, cx| {
                                    if view.accepts_library_action(actions.as_ref()) {
                                        view.execute_menu(item.command.clone(), window, cx);
                                    }
                                }))
                            }),
                    )
                    .into_any_element()
            }))
            .children(like_status)
    }

    fn playlist_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.playlist.menu.as_ref() else {
            return;
        };
        let items = self.menu_items(menu, cx);
        let key = event.keystroke.key.as_str();
        let searching = matches!(menu.submenu, Some(TrackSubmenu::Playlists { .. }));
        let submenu_open = menu.submenu.is_some();
        if key == "escape"
            || (key == "left" && submenu_open && self.playlist.menu_focus.is_focused(window))
        {
            self.back_from_track_menu(window, cx);
        } else if (matches!(key, "enter" | "space" | "right")
            && self.playlist.menu_focus.is_focused(window))
            || (searching && key == "enter")
        {
            let selected = if !self.playlist.menu_focus.is_focused(window) {
                items
                    .iter()
                    .position(|item| matches!(item.command, Command::AddToPlaylist(_)))
            } else {
                Some(menu.selected.min(items.len().saturating_sub(1)))
            };
            if let Some(item) = selected.and_then(|selected| items.get(selected))
                && (key != "right" || item.command.opens_submenu())
            {
                self.execute_menu(item.command.clone(), window, cx);
            }
        } else if matches!(key, "up" | "down") {
            self.cycle_playlist_menu(key == "up", window, cx);
        } else if key == "tab" {
            // GPUI owns focus traversal; close the panel instead of leaving it
            // behind when Tab moves focus out.
            self.dismiss_playlist_overlay(window, cx);
            return;
        } else {
            return;
        }
        cx.stop_propagation();
    }

    pub(in crate::ui) fn cycle_playlist_menu(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.playlist.menu.as_ref() else {
            return false;
        };
        let items = self.menu_items(menu, cx);
        let count = items.len();
        if let Some(menu) = self.playlist.menu.as_mut().filter(|_| count > 0) {
            let step = if reverse { count - 1 } else { 1 };
            if let Some(index) = (1..=count)
                .map(|offset| (menu.selected.min(count - 1) + offset * step) % count)
                .find(|&index| items[index].command.enabled())
            {
                menu.selected = index;
                let search =
                    usize::from(matches!(menu.submenu, Some(TrackSubmenu::Playlists { .. })));
                if menu.submenu.is_some() {
                    menu.submenu_scroll.scroll_to_item(index + search);
                } else {
                    menu.scroll.scroll_to_item(index);
                }
            }
            window.focus(&self.playlist.menu_focus, cx);
            cx.notify();
        }
        true
    }

    fn menu_items(&self, menu: &Menu, cx: &App) -> Vec<Item> {
        if let Some(submenu) = &menu.submenu {
            return self.track_submenu_items(submenu, cx);
        }
        self.root_menu_items(menu)
    }

    fn root_menu_items(&self, menu: &Menu) -> Vec<Item> {
        let kind = menu.kind;
        let radio = menu
            .radio
            .as_ref()
            .map(|_| Item::new("Радио по треку", IconName::Radio, Command::TrackRadio));
        let ui = &self.playlist;
        match (kind, &ui.open) {
            (MenuKind::LibraryTrack(_), _) => menu
                .recording
                .iter()
                .flat_map(|entry| {
                    let destination = navigation::track_destination(&entry.playlist, &entry.track)
                        .map(|destination| {
                            Item::new(
                                "Открыть страницу трека",
                                IconName::AudioLines,
                                Command::Navigate(destination),
                            )
                        });
                    let like = Subject::new(&entry.playlist, &entry.track).map(|_| {
                        Item::new(
                            "Куда сохранить лайк",
                            IconName::Heart,
                            Command::LibraryLikeDestinations,
                        )
                    });
                    let mut items = Vec::new();
                    if self.is_tracks_table()
                        && let MenuKind::LibraryTrack(index) = kind
                    {
                        items.push(Item::new(
                            "Добавить в плейлист",
                            IconName::ListMusic,
                            Command::LibraryPlaylists,
                        ));
                        if self
                            .library_queue_recording(index)
                            .is_some_and(|entry| entry.is_playable())
                        {
                            items.push(Item::new(
                                "Добавить в очередь",
                                IconName::ListPlus,
                                Command::LibraryQueue { next: false },
                            ));
                            items.push(Item::new(
                                "Играть следующим",
                                IconName::ListStart,
                                Command::LibraryQueue { next: true },
                            ));
                        }
                        items.push(Item::new(
                            "Радио по треку",
                            IconName::Radio,
                            Command::LibraryRadioMenu,
                        ));
                    }
                    items.into_iter().chain(destination).chain(like)
                })
                .collect(),
            (MenuKind::NowPlaying, _) => menu
                .recording
                .iter()
                .flat_map(|entry| {
                    let items = track_links(&entry.playlist, &entry.track).map(|link| {
                        Item::new(link.label, link.glyph, Command::Navigate(link.destination))
                    });
                    let context = navigation::collection(&entry.playlist).map(|target| {
                        Item::new(
                            "Контекст воспроизведения",
                            IconName::ListMusic,
                            Command::Navigate(target),
                        )
                    });
                    let source = navigation::track_target(&entry.playlist, &entry.track)
                        .and_then(|target| target.object.url())
                        .map(|url| {
                            Item::new(
                                "Открыть на площадке",
                                IconName::ExternalLink,
                                Command::OpenSource(url),
                            )
                        });
                    items.chain(context).chain(source)
                })
                .collect(),
            (MenuKind::Import, _) => [
                ("Аудиофайлы", IconName::FileAudio, ImportPaths::Files),
                ("Папка", IconName::FolderOpen, ImportPaths::Folder),
                ("Плейлист M3U", IconName::ListMusic, ImportPaths::M3u),
            ]
            .into_iter()
            .map(|(label, icon, kind)| Item::new(label, icon, Command::Import(kind)))
            .collect(),
            (MenuKind::ObjectLinks { can_search }, _) => self
                .music_link_copy_entries()
                .map(|(title, link)| {
                    Item::new(
                        title,
                        IconName::Copy,
                        Command::CopyMusicLink {
                            platform: link.platform.clone(),
                            url: link.url.clone(),
                        },
                    )
                })
                .chain(can_search.then(|| {
                    Item::new(
                        self.music_platform_search_label(),
                        IconName::Search,
                        Command::ToggleMusicPlatformSearch,
                    )
                    .separated(true)
                }))
                .collect(),
            (MenuKind::ObjectHero { playable }, _) => {
                let pin = self
                    .object_action_target()
                    .and_then(|target| crate::ui::workspace::pins::pin_of_object(&target));
                playable
                    .then(|| {
                        Item::new(
                            "Добавить в очередь",
                            IconName::ListEnd,
                            Command::ObjectAppend,
                        )
                    })
                    .into_iter()
                    .chain(self.object_radio_available().then(|| {
                        Item::new(
                            "Радио по исполнителю",
                            IconName::Radio,
                            Command::ObjectRadio,
                        )
                    }))
                    .chain(pin.map(|pin| {
                        let pinned = self.is_pinned(&pin.id);
                        Item::new(
                            if pinned {
                                "Открепить"
                            } else {
                                "Закрепить"
                            },
                            if pinned {
                                IconName::PinOff
                            } else {
                                IconName::Pin
                            },
                            Command::PinObject(pin),
                        )
                    }))
                    .chain(self.catalog_permalink().map(|url| {
                        Item::new(
                            "Скопировать ссылку Mediadeka",
                            IconName::Copy,
                            Command::CopyMusicLink {
                                platform: "mediadeka".into(),
                                url,
                            },
                        )
                    }))
                    .chain(
                        self.music_link_copy_entries()
                            .filter(|_| {
                                self.displayed_music_target().is_some_and(|target| {
                                    self.workspace.routes.current().music_target() == Some(target)
                                })
                            })
                            .map(|(title, link)| {
                                Item::new(
                                    title,
                                    IconName::Copy,
                                    Command::CopyMusicLink {
                                        platform: link.platform.clone(),
                                        url: link.url.clone(),
                                    },
                                )
                            }),
                    )
                    .collect()
            }
            (MenuKind::ObjectTrack(index), _) => {
                let mut items: Vec<_> = radio.into_iter().collect();
                if let Some(entry) = self.object_radio_entry(index) {
                    items.extend(track_links(&entry.playlist, &entry.track).map(|link| {
                        Item::new(link.label, link.glyph, Command::Navigate(link.destination))
                    }));
                }
                items
            }
            (_, None) => radio.into_iter().collect(),
            (MenuKind::Columns { album, date }, Some(_)) => {
                let (show_album, added) = (
                    self.track_column_visibility.shows(TrackColumn::Album),
                    self.track_column_visibility.shows(TrackColumn::Date),
                );
                let mut items = Vec::new();
                if album {
                    items.push(Item::new(
                        if show_album {
                            "Скрыть альбом"
                        } else {
                            "Показать альбом"
                        },
                        IconName::LayoutGrid,
                        Command::Album,
                    ));
                }
                if date {
                    items.push(Item::new(
                        if added {
                            "Скрыть дату"
                        } else {
                            "Показать дату"
                        },
                        IconName::LayoutGrid,
                        Command::Date,
                    ));
                }
                let separate = !items.is_empty();
                items.extend(
                    TrackDensity::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(index, density)| {
                            Item::new(density.label(), IconName::List, Command::Density(density))
                                .separated(index == 0 && separate)
                        }),
                );
                items
            }
            (MenuKind::Playlist | MenuKind::Track(_), Some(open)) => {
                let playlist = open.playlist();
                let row = if let MenuKind::Track(index) = kind {
                    Some(index)
                } else {
                    None
                };
                let playable = playlist.is_some_and(|playlist| {
                    if let Some(index) = row {
                        playlist
                            .tracks
                            .get(index)
                            .is_some_and(|track| open.can_play_track(track))
                    } else {
                        open.visible_audio
                    }
                });
                let mut items = Vec::new();
                if playable {
                    if row.is_some() {
                        items.push(Item::new(
                            "Слушать",
                            IconName::Play,
                            Command::Queue(QueueAction::Play, row),
                        ));
                    }
                    items.push(Item::new(
                        "Играть следующим",
                        IconName::ListStart,
                        Command::Queue(QueueAction::Next, row),
                    ));
                    items.push(Item::new(
                        "В конец очереди",
                        IconName::ListEnd,
                        Command::Queue(QueueAction::End, row),
                    ));
                }
                items.extend(radio);
                if let Some(track) = row.and_then(|index| playlist?.tracks.get(index)) {
                    if let Some(index) = row {
                        items.push(
                            Item::new("Сведения", IconName::Info, Command::Details(index))
                                .separated(!items.is_empty()),
                        );
                    }
                    for (index, link) in track_links(&open.target.key, track).enumerate() {
                        let separate = index == 0 && !items.is_empty();
                        items.push(
                            Item::new(link.label, link.glyph, Command::Navigate(link.destination))
                                .separated(separate),
                        );
                    }
                    if let Some(index) = row
                        && matches!(open.target.key, PlaylistKey::Local(_))
                        && matches!(track.media, Some(Media::File(_)))
                        && !open.follows_folder()
                        && !ui.local_busy
                    {
                        items.push(
                            Item::new(
                                "Убрать из плейлиста",
                                IconName::Trash,
                                Command::RemoveLocalTrack(index),
                            )
                            .separated(true),
                        );
                    }
                } else if row.is_none() {
                    if let Some(destination) = navigation::owner(open) {
                        items.push(
                            Item::new(
                                "Профиль автора",
                                IconName::UserRound,
                                Command::Navigate(destination),
                            )
                            .separated(!items.is_empty()),
                        );
                    }
                    if matches!(open.target.key, PlaylistKey::Source { .. })
                        && playlist.is_some()
                        && open.request.is_none()
                    {
                        items.push(
                            Item::new("Обновить", IconName::Repeat, Command::Refresh)
                                .separated(!items.is_empty()),
                        );
                    }
                    if let PlaylistKey::Local(id) = open.target.key
                        && playlist.is_some()
                    {
                        let mut separate = !items.is_empty();
                        if !ui.local_busy && !open.is_empty_local() && !open.follows_folder() {
                            items.push(
                                Item::new("Добавить файлы", IconName::Plus, Command::AddFiles(id))
                                    .separated(separate),
                            );
                            separate = false;
                        }
                        items.push(
                            Item::new(
                                "Переименовать плейлист",
                                IconName::Pencil,
                                Command::Edit(Edit::Rename(id)),
                            )
                            .separated(separate),
                        );
                        items.push(Item::new(
                            if open.follows_folder() {
                                "Отключить папку"
                            } else {
                                "Удалить плейлист"
                            },
                            IconName::Trash,
                            Command::Edit(Edit::Delete(id)),
                        ));
                    }
                    if let Some(link) = playlist
                        .and_then(|playlist| playlist.link.as_ref())
                        .or(open.target.link.as_ref())
                    {
                        let separate = !items.is_empty();
                        items.push(
                            Item::new(
                                "Копировать ссылку",
                                IconName::Link,
                                Command::CopyLink(link.clone()),
                            )
                            .separated(separate),
                        );
                    }
                }
                items
            }
        }
    }

    fn execute_menu(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Unavailable => return,
            Command::Back => return self.close_track_submenu(window, cx),
            Command::LibraryPlaylists => return self.open_track_playlists(window, cx),
            Command::LibraryLikeDestinations => return self.open_track_likes(window, cx),
            Command::LikeChoice { choice, enabled } => {
                if enabled {
                    self.activate_like_choice(choice, window, cx);
                }
                return;
            }
            Command::LibraryRadioMenu => {
                self.close_track_like_destinations();
                let parent = self
                    .playlist
                    .menu
                    .as_ref()
                    .and_then(|menu| {
                        self.root_menu_items(menu)
                            .iter()
                            .position(|item| matches!(item.command, Command::LibraryRadioMenu))
                    })
                    .unwrap_or_default();
                if let Some(menu) = &mut self.playlist.menu {
                    menu.parent_selection = parent;
                    menu.submenu = Some(TrackSubmenu::Radio);
                    menu.selected = 0;
                    menu.submenu_scroll = ScrollHandle::new();
                    window.focus(&self.playlist.menu_focus, cx);
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let library_queue_entry = self.playlist.menu.as_ref().and_then(|menu| {
            let MenuKind::LibraryTrack(rank) = menu.kind else {
                return None;
            };
            self.library_queue_recording(rank)
                .filter(|entry| entry.is_playable())
        });
        let radio = self
            .playlist
            .menu
            .as_mut()
            .and_then(|menu| menu.radio.take());
        self.dismiss_playlist_overlay(window, cx);
        match command {
            Command::Queue(action, row) => self.playlist_queue(action, row, cx),
            Command::LibraryQueue { next } => {
                if let Some(entry) = library_queue_entry {
                    self.ensure_playlist_favorites(&entry.playlist, cx);
                    self.player.update(cx, |bar, cx| {
                        bar.command(cx, |playback| {
                            if next {
                                playback.insert_next(vec![entry]);
                            } else {
                                playback.append(vec![entry]);
                            }
                        });
                        bar.show_notice(
                            if next {
                                "Будет играть следующим"
                            } else {
                                "Добавлено в очередь"
                            }
                            .into(),
                            cx,
                        );
                    });
                }
            }
            Command::LibraryRadio(provider) => {
                if let Some(entry) = library_queue_entry {
                    self.start_library_track_radio(entry, provider, window, cx);
                }
            }
            Command::AddToPlaylist(target) => self.write_track_playlist(target, cx),
            Command::Unavailable
            | Command::Back
            | Command::LibraryPlaylists
            | Command::LibraryLikeDestinations
            | Command::LikeChoice { .. }
            | Command::LibraryRadioMenu => {}
            Command::TrackRadio => {
                if let Some(entry) = radio {
                    self.start_track_radio(entry, window, cx);
                }
            }
            Command::Details(index) => self.show_playlist_details(index, window, cx),
            Command::Navigate(destination) => self.follow_playlist_link(destination, window, cx),
            Command::OpenSource(url) => cx.open_url(&url),
            Command::CopyLink(link) => cx.write_to_clipboard(ClipboardItem::new_string(link)),
            Command::CopyMusicLink { platform, url } => self.copy_music_link(platform, url, cx),
            Command::ToggleMusicPlatformSearch => self.toggle_music_platform_search(cx),
            Command::ObjectAppend => self.enqueue_open_object(cx),
            Command::ObjectRadio => self.start_open_object_radio(window, cx),
            Command::PinObject(pin) => self.toggle_pin(pin, cx),
            Command::Refresh => self.refresh_playlist(cx),
            Command::RemoveLocalTrack(index) => self.remove_local_playlist_track(index, cx),
            Command::AddFiles(id) => self.add_files_to_playlist(id, cx),
            Command::Import(kind) => self.choose_playlist_paths(kind, cx),
            Command::Edit(edit) => self.edit_local_playlist(edit, window, cx),
            Command::Density(density) => self.choose_track_density(density, cx),
            Command::Album | Command::Date => {
                let column = if matches!(command, Command::Album) {
                    TrackColumn::Album
                } else {
                    TrackColumn::Date
                };
                self.toggle_track_column(column, cx);
            }
        }
        cx.notify();
    }
}
impl MainView {
    fn open_track_likes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(
            menu @ Menu {
                kind: MenuKind::LibraryTrack(rank),
                ..
            },
        ) = &self.playlist.menu
        else {
            return;
        };
        if matches!(menu.submenu, Some(TrackSubmenu::Likes { .. })) {
            return self.close_track_submenu(window, cx);
        }
        let Some(subject) = menu
            .recording
            .as_ref()
            .and_then(|entry| Subject::new(&entry.playlist, &entry.track))
        else {
            return;
        };
        let parent = self
            .root_menu_items(menu)
            .iter()
            .position(|item| matches!(item.command, Command::LibraryLikeDestinations))
            .unwrap_or_default();
        let recordings: Vec<_> = self
            .library_recordings(*rank)
            .iter()
            .filter_map(|entry| Subject::new(&entry.playlist, &entry.track))
            .collect();
        let identities = recordings
            .iter()
            .map(|recording| recording.identity.clone())
            .collect();
        if let Some(menu) = &mut self.playlist.menu {
            menu.submenu = Some(TrackSubmenu::Likes {
                recordings: identities,
            });
            menu.parent_selection = parent;
            menu.selected = 0;
            menu.submenu_scroll = ScrollHandle::new();
        }
        self.open_track_like_destinations(subject, recordings, window, cx);
        window.focus(&self.playlist.menu_focus, cx);
        cx.notify();
    }

    fn open_track_playlists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(
            menu @ Menu {
                kind: MenuKind::LibraryTrack(rank),
                ..
            },
        ) = &self.playlist.menu
        else {
            return;
        };
        let parent = self
            .root_menu_items(menu)
            .iter()
            .position(|item| matches!(item.command, Command::LibraryPlaylists))
            .unwrap_or_default();
        let recordings = self.library_recordings(*rank);
        self.close_track_like_destinations();
        let search = cx.new(|cx| {
            crate::ui::components::search_input::editor(
                "track-playlist-query",
                "Поиск плейлиста",
                0,
                cx,
            )
        });
        let observe = cx.observe(&search, |view, _, cx| {
            if let Some(menu) = &mut view.playlist.menu {
                menu.selected = 0;
            }
            cx.notify();
        });
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let check = work.clone();
            let result = crate::runtime::network()
                .spawn(move || playlist_destinations::choices(&recordings, &check))
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(Menu {
                    submenu:
                        Some(TrackSubmenu::Playlists {
                            result: ready,
                            _request: request,
                            ..
                        }),
                    ..
                }) = &mut view.playlist.menu
                else {
                    return;
                };
                if !request
                    .as_ref()
                    .is_some_and(|request| Arc::ptr_eq(&request.cancelled, &work))
                {
                    return;
                }
                *request = None;
                *ready = Some(result);
                cx.notify();
            });
        });
        if let Some(menu) = &mut self.playlist.menu {
            menu.submenu = Some(TrackSubmenu::Playlists {
                search: search.clone(),
                _observe: observe,
                result: None,
                _request: Some(super::Request {
                    cancelled,
                    _task: task,
                }),
            });
            menu.parent_selection = parent;
            menu.selected = 0;
            menu.submenu_scroll = ScrollHandle::new();
        }
        search.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    fn back_from_track_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .playlist
            .menu
            .as_ref()
            .is_some_and(|menu| menu.submenu.is_some())
        {
            self.close_track_submenu(window, cx);
        } else {
            self.dismiss_playlist_overlay(window, cx);
        }
    }

    fn close_track_submenu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_track_like_destinations();
        if let Some(menu) = &mut self.playlist.menu {
            menu.submenu = None;
            menu.selected = menu.parent_selection;
            window.focus(&self.playlist.menu_focus, cx);
            cx.notify();
        }
    }

    fn track_submenu_items(&self, submenu: &TrackSubmenu, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        if !matches!(submenu, TrackSubmenu::Likes { .. }) {
            items.push(Item::new("Назад", IconName::ChevronLeft, Command::Back));
        }
        let unavailable = |label| Item::new(label, IconName::Info, Command::Unavailable);
        match submenu {
            TrackSubmenu::Likes { .. } => items.extend(self.track_like_choices().into_iter().map(
                |(choice, enabled)| {
                    Item::new("", IconName::Heart, Command::LikeChoice { choice, enabled })
                },
            )),
            TrackSubmenu::Radio => {
                for provider in [ProviderId::Spotify, ProviderId::YandexMusic] {
                    let connected = self.connected_provider_profile(provider).is_some();
                    let item = if connected {
                        Item::new(
                            provider.display_name(),
                            IconName::Radio,
                            Command::LibraryRadio(provider),
                        )
                    } else {
                        Item::new(
                            format!("{} · нет подключения", provider.display_name()),
                            IconName::Radio,
                            Command::Unavailable,
                        )
                    };
                    items.push(item);
                }
                items.push(unavailable("Mediadeka · скоро".into()));
            }
            TrackSubmenu::Playlists { search, result, .. } => match result {
                None => items.push(unavailable("Загрузка плейлистов…".into())),
                Some(Err(error)) => items.push(unavailable(error.clone())),
                Some(Ok(choices)) => {
                    let query = crate::music::normalized(&search.read(cx).text());
                    items.extend(
                        choices
                            .targets
                            .iter()
                            .filter(|target| {
                                let name = crate::music::normalized(&format!(
                                    "{} {}",
                                    target.title,
                                    target.platform()
                                ));
                                query.split_whitespace().all(|word| name.contains(word))
                            })
                            .map(|target| {
                                Item::new(
                                    format!("{} · {}", target.title, target.platform()),
                                    IconName::ListMusic,
                                    Command::AddToPlaylist(target.clone()),
                                )
                            }),
                    );
                    if items.len() == 1 {
                        items.push(unavailable(if query.is_empty() {
                            "Нет плейлистов с доступом на запись".into()
                        } else {
                            "Ничего не найдено".into()
                        }));
                    }
                    if !choices.unavailable.is_empty() {
                        items.push(unavailable(format!(
                            "Недоступны · {}",
                            choices.unavailable.join(", ")
                        )));
                    }
                }
            },
        }
        items
    }

    fn write_track_playlist(
        &mut self,
        target: playlist_destinations::Target,
        cx: &mut Context<Self>,
    ) {
        if let playlist_destinations::Destination::Local { id, file } = target.destination {
            self.start_local_change(
                LocalChange::Append {
                    id,
                    files: vec![file],
                },
                cx,
            );
            return;
        }
        if self.playlist.track_playlist_writing {
            return;
        }
        self.playlist.track_playlist_writing = true;
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    playlist_destinations::append(&target).map(|key| (key, target.title))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.playlist.track_playlist_writing = false;
                let notice = match result {
                    Ok((key, title)) => {
                        view.playlist.snapshots.forget(&key);
                        if let Some(open) = &mut view.playlist.open
                            && open.target.key == key
                        {
                            open.request.take();
                            view.refresh_playlist(cx);
                        }
                        format!("Добавлено в плейлист «{title}»")
                    }
                    Err(error) => format!("Не удалось добавить трек. {error}"),
                };
                view.player
                    .update(cx, |bar, cx| bar.show_notice(notice, cx));
                view.finish_shutdown(cx);
            });
        })
        .detach();
    }
}
