mod object;
mod organization;

use crate::{tr, trf};

use gpui::{
    AnyWindowHandle, ClipboardItem, Context, Div, ElementId, EntityId, FocusHandle, KeyDownEvent,
    Role, ScrollHandle, SharedString, Stateful, Toggled, Window, div, prelude::*, px,
};
use guise::IconName;

use crate::{
    appearance::{TrackColumn, TrackDensity},
    music::{
        library::playlist_destinations,
        likes::{LikeIdentity, Subject},
    },
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{ProviderId, yandex::PlaylistVisibility},
};

use crate::ui::{
    Escape, ShiftTab, Tab,
    components::overlay::{self, MenuLayout, TriggerBounds},
    design_system::controls::{ControlState, ControlVariant},
    likes::TrackLikeChoice,
    settings::OriginalRequest,
    theme::{playlist, primary, secondary},
};

use super::{
    MainView,
    actions::{Edit, ImportPaths, QueueAction},
    membership::{PlaylistMembershipMenu, RemoteWrite, local_path, local_recording},
    navigation::{self, Destination, track_links},
    spotify::{Action as SpotifyAction, EditCommand as SpotifyEdit},
    visibility::{VisibilityMenu, visibility_action, visibility_label},
};
use crate::ui::components::{Activate, button};

const WIDTH: f32 = 235.;
const LINKS_WIDTH: f32 = 278.;
const MENU_MAX_HEIGHT: f32 = 440.;
const SUBMENU_MAX_HEIGHT: f32 = 360.;
const MENU_VIEWPORT_FRACTION: f32 = 0.74;
const LIBRARY_RADIO_PROVIDERS: [ProviderId; 2] = [ProviderId::Spotify, ProviderId::YandexMusic];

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
    Likes { recordings: Vec<LikeIdentity> },
    Playlists(Box<PlaylistMembershipMenu>),
}

#[derive(Clone)]
enum Command {
    Queue(QueueAction, Option<usize>),
    TrackRadio,
    LibraryRadioMenu,
    LibraryRadio(ProviderId),
    LibraryPlaylists,
    AddToPlaylist {
        menu: EntityId,
        target: playlist_destinations::Target,
        enabled: bool,
    },
    SetLocalMembership {
        menu: EntityId,
        id: i64,
        present: bool,
        enabled: bool,
    },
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
    PlayableOnly,
    Album,
    Date,
    CopyLink(String),
    CopyMusicLink {
        platform: String,
        url: String,
    },
    ToggleMusicPlatformSearch,
    FindOriginal(OriginalRequest),
    MakeAvailableOffline,
    AlbumAvailableOffline,
    ObjectAppend,
    ObjectRadio,
    PinObject(crate::ui::workspace::pins::PinRequest),
    Refresh,
    ChangeVisibility(PlaylistVisibility),
    RemoveLocalTrack(usize),
    AddFiles(i64),
    ExportLocalPlaylist(i64),
    Import(ImportPaths),
    Edit(Edit),
    Spotify(SpotifyEdit),
}

fn original_track_item(track: &PlaylistTrack) -> Option<Item> {
    if matches!(&track.media, Some(Media::File(_))) {
        return None;
    }
    let request = OriginalRequest::from_track(track)?;
    Some(Item::new(
        request.label(),
        IconName::Download,
        Command::FindOriginal(request),
    ))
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
            Self::Unavailable
                | Self::LikeChoice { enabled: false, .. }
                | Self::AddToPlaylist { enabled: false, .. }
                | Self::SetLocalMembership { enabled: false, .. }
        )
    }

    fn is_playlist_choice(&self) -> bool {
        matches!(
            self,
            Self::AddToPlaylist { .. } | Self::SetLocalMembership { .. }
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
            let row = matches!(
                kind,
                MenuKind::Track(_) | MenuKind::ObjectTrack(_) | MenuKind::LibraryTrack(_)
            );
            let size = if row {
                playlist::metrics::CONTROL_SMALL
            } else {
                playlist::metrics::CONTROL
            };
            let trigger = button(id, title.clone(), order)
                .size(px(size))
                .flex_none()
                .justify_center();
            if row {
                trigger
                    .rounded(px(6.))
                    .text_color(if expanded { primary() } else { secondary() })
                    .hover(|trigger| trigger.text_color(primary()))
                    .child(overlay::menu_icon(glyph))
            } else {
                ControlVariant::GhostIcon.paint(
                    trigger.child(overlay::menu_icon(glyph)),
                    material,
                    ControlState {
                        expanded,
                        ..ControlState::default()
                    },
                )
            }
            .when(!expanded, |trigger| trigger.tooltip(guise::tooltip(title)))
        };
        let trigger = if kind == MenuKind::Import && self.playlist.local_busy {
            trigger
                .tab_stop(false)
                .cursor_default()
                .opacity(0.55)
                .aria_description(tr!("playlist.import.in-progress"))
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
        if matches!(kind, MenuKind::ObjectLinks { .. }) {
            self.request_music_sources(cx);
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
        self.close_playlist_visibility();
        let restore = window.focused(cx);
        let mut menu = Menu {
            kind,
            window: window.window_handle(),
            bounds,
            restore,
            selected: 0,
            radio,
            recording,
            submenu: None,
            parent_selection: 0,
            scroll: ScrollHandle::new(),
            submenu_scroll: ScrollHandle::new(),
        };
        menu.selected = self
            .root_menu_items(&menu)
            .iter()
            .position(|item| item.command.enabled())
            .unwrap_or_default();
        self.playlist.menu = Some(menu);
        window.focus(&self.playlist.menu_focus, cx);
        if kind == MenuKind::Playlist {
            self.open_playlist_visibility(cx);
        }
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
            self.close_playlist_visibility();
            if let Some(restore) = menu.restore {
                window.focus(&restore, cx);
            }
            cx.notify();
            true
        } else {
            self.dismiss_local_editor(window, cx)
                || self.dismiss_spotify_editor(window, cx)
                || self.dismiss_playlist_selection(cx)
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
        let search = match menu.submenu {
            Some(TrackSubmenu::Playlists(choices)) => Some(choices.search),
            _ => None,
        };
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if view.playlist.menu.is_none()
                        && (view.playlist.menu_focus.is_focused(window)
                            || search
                                .as_ref()
                                .is_some_and(|field| field.read(cx).is_focused(window)))
                    {
                        window.focus(view.library_row_fallback_focus(), cx);
                    }
                });
            });
        });
    }

    pub(in crate::ui) fn refresh_library_track_menu(&mut self, cx: &mut Context<Self>) {
        let Some(Menu {
            kind: MenuKind::LibraryTrack(rank),
            recording: Some(recording),
            submenu,
            ..
        }) = self.playlist.menu.as_ref()
        else {
            return;
        };
        let local = match submenu {
            Some(TrackSubmenu::Playlists(choices)) => choices.local_path(),
            _ => None,
        };
        let current_rank = match local {
            Some(path) => self.library_local_recording_rank(path),
            None => Some(*rank),
        };
        let updated = current_rank.and_then(|index| {
            let row = self.library_recording(index)?;
            let same_recording =
                row.playlist == recording.playlist && row.track.id == recording.track.id;
            let matches = match (local, submenu) {
                (Some(path), _) => {
                    local_recording(&row, &self.library_recordings(index))
                        .as_ref()
                        .and_then(local_path)
                        == Some(path)
                }
                (_, Some(TrackSubmenu::Likes { recordings })) => {
                    same_recording
                        || self.library_recordings(index).iter().any(|entry| {
                            LikeIdentity::from_track(&entry.playlist, &entry.track)
                                .is_some_and(|identity| recordings.contains(&identity))
                        })
                }
                _ => same_recording,
            };
            matches.then_some((index, row))
        });
        let Some((index, updated)) = updated else {
            self.dismiss_library_track_menu(cx);
            return;
        };
        let restore = (index != *rank).then(|| self.library_row_fallback_focus().clone());
        if let Some(menu) = self.playlist.menu.as_mut() {
            menu.kind = MenuKind::LibraryTrack(index);
            menu.recording = Some(updated);
            if let Some(restore) = restore {
                menu.restore = Some(restore);
            }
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
        let layout = MenuLayout::new(window, width)
            .with_viewport_budget(MENU_VIEWPORT_FRACTION, px(MENU_MAX_HEIGHT));
        let items = self.root_menu_items(menu);
        let bounds = layout.geometry(anchor, align_end, menu_metrics(&items, false));
        let (bounds, panel, child) = if let Some(submenu) = &menu.submenu {
            let searching = matches!(submenu, TrackSubmenu::Playlists(_));
            let likes = matches!(submenu, TrackSubmenu::Likes { .. });
            let choices = self.track_submenu_items(submenu);
            let child_layout = MenuLayout::new(window, LINKS_WIDTH)
                .with_viewport_budget(MENU_VIEWPORT_FRACTION, px(SUBMENU_MAX_HEIGHT));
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
        let scroll = if child {
            &menu.submenu_scroll
        } else {
            &menu.scroll
        };
        layout
            .pinned()
            .frame(
                if likes {
                    "like-destinations-submenu"
                } else if level == PopupLevel::Side {
                    "playlist-submenu"
                } else {
                    "playlist-menu"
                },
                match (&menu.submenu, child, menu.kind) {
                    (Some(TrackSubmenu::Playlists(_)), true, _) => tr!("playlist.membership.title"),
                    (Some(TrackSubmenu::Radio), true, _) => tr!("playlist.track-radio"),
                    (Some(TrackSubmenu::Likes { .. }), true, _) => tr!("likes.destinations"),
                    (_, _, MenuKind::Import) => tr!("playlist.import"),
                    _ => tr!("playlist.actions-short"),
                },
                material,
            )
            .when(active, |panel| panel.track_focus(&self.playlist.menu_focus))
            .when_some(
                match (&menu.submenu, child) {
                    (Some(TrackSubmenu::Playlists(choices)), true) => Some(&choices.search),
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
                        .child(tr!("playlist.no-actions")),
                )
            })
            .child(
                div()
                    .id(if likes {
                        "like-destinations-body"
                    } else if level == PopupLevel::Side {
                        "playlist-submenu-body"
                    } else {
                        "playlist-menu-body"
                    })
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .children(items.into_iter().enumerate().map(|(index, item)| {
                        if let Command::LikeChoice { choice, enabled } = item.command {
                            return self.track_like_row(
                                choice,
                                layout,
                                enabled && index == cursor && focused,
                                cx,
                            );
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
                            (_, Command::SetLocalMembership { id, .. }) => {
                                format!("track-playlist-local-{id}").into()
                            }
                            (_, Command::LibraryQueue { next: false }) => {
                                "library-track-enqueue".into()
                            }
                            (_, Command::LibraryQueue { next: true }) => {
                                "library-track-next".into()
                            }
                            (_, Command::LibraryLikeDestinations) => {
                                "library-track-like-destinations".into()
                            }
                            (_, Command::Import(ImportPaths::Files)) => {
                                "playlist-import-files".into()
                            }
                            (_, Command::Import(ImportPaths::Folder)) => {
                                "playlist-import-folder".into()
                            }
                            (_, Command::Import(ImportPaths::M3u)) => "playlist-import-m3u".into(),
                            (_, Command::ExportLocalPlaylist(_)) => "playlist-export-m3u8".into(),
                            (_, Command::Spotify(command)) => command.id().into(),
                            (_, Command::Density(density)) => {
                                format!("playlist-density-{}", density.as_str()).into()
                            }
                            (MenuKind::LibraryTrack(row), Command::Navigate(_)) => {
                                format!("library-open-track-{row}").into()
                            }
                            _ => ("playlist-menu-action", index).into(),
                        };
                        let enabled = item.command.enabled();
                        let pointed = enabled && index == cursor;
                        let submenu = item.command.opens_submenu();
                        let expanded = !active && pointed;
                        let membership = matches!(item.command, Command::SetLocalMembership { .. });
                        let checked = match item.command {
                            Command::Density(density) => Some(self.track_density == density),
                            Command::SetLocalMembership { present, .. } => Some(!present),
                            _ => None,
                        };
                        let label = match item.command {
                            Command::SetLocalMembership { present: true, .. } => {
                                trf!("playlist.membership.add-track", title = item.title).into()
                            }
                            Command::SetLocalMembership { present: false, .. } => {
                                trf!("playlist.membership.remove-track", title = item.title).into()
                            }
                            _ => item.title.clone(),
                        };
                        let row = overlay::active_descendant(
                            button(id, label, 400 + index as isize)
                                .tab_stop(false)
                                .role(if membership {
                                    Role::MenuItemCheckBox
                                } else {
                                    Role::MenuItem
                                }),
                            pointed,
                            &self.playlist.menu_focus,
                            window,
                        )
                        .when_some(checked, |row, checked| {
                            if membership {
                                row.aria_toggled(Toggled::from(checked))
                            } else {
                                row.aria_selected(checked)
                            }
                        });
                        let row = if enabled {
                            overlay::menu_item(
                                row,
                                layout,
                                material,
                                pointed && (focused || !active),
                            )
                            .when(
                                item.command.destructive() && !material.contrast(),
                                |row| {
                                    row.text_color(gpui::rgb(crate::ui::fluid_glass::tokens::ERROR))
                                },
                            )
                        } else {
                            overlay::menu_item_disabled(row, layout, material)
                                .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                        };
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
                                            && matches!(
                                                level,
                                                PopupLevel::Parent { opens_left: true }
                                            ) {
                                            IconName::ChevronLeft
                                        } else {
                                            IconName::ChevronRight
                                        };
                                        row.child(overlay::menu_icon(glyph))
                                    })
                                    .when(enabled, |row| {
                                        let activate = cx.listener(move |view, _, window, cx| {
                                            if view.accepts_library_action(actions.as_ref()) {
                                                view.execute_menu(item.command.clone(), window, cx);
                                            }
                                        });
                                        if submenu {
                                            row.on_toggle(expanded, activate)
                                        } else {
                                            row.on_activate(activate)
                                        }
                                    }),
                            )
                            .into_any_element()
                    }))
                    .children(like_status),
            )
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
        let items = self.menu_items(menu);
        let key = event.keystroke.key.as_str();
        if key != "tab" && event.keystroke.modifiers.modified() {
            return;
        }
        let searching = matches!(menu.submenu, Some(TrackSubmenu::Playlists(_)));
        let submenu_open = menu.submenu.is_some();
        if key == "escape"
            || (key == "left" && submenu_open && self.playlist.menu_focus.is_focused(window))
        {
            self.back_from_track_menu(window, cx);
        } else if searching && key == "enter" && !self.playlist.menu_focus.is_focused(window) {
            if let Some(selected) = items
                .iter()
                .position(|item| item.command.is_playlist_choice() && item.command.enabled())
                && let Some(menu) = &mut self.playlist.menu
            {
                menu.selected = selected;
                menu.submenu_scroll.scroll_to_item(selected);
                window.focus(&self.playlist.menu_focus, cx);
                cx.notify();
            }
        } else if matches!(key, "enter" | "space" | "right")
            && self.playlist.menu_focus.is_focused(window)
        {
            if let Some(item) = items.get(menu.selected.min(items.len().saturating_sub(1)))
                && item.command.enabled()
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
        let items = self.menu_items(menu);
        let count = items.len();
        if let Some(menu) = self.playlist.menu.as_mut().filter(|_| count > 0) {
            let step = if reverse { count - 1 } else { 1 };
            if let Some(index) = (1..=count)
                .map(|offset| (menu.selected.min(count - 1) + offset * step) % count)
                .find(|&index| items[index].command.enabled())
            {
                menu.selected = index;
                if menu.submenu.is_some() {
                    menu.submenu_scroll.scroll_to_item(index);
                } else {
                    menu.scroll.scroll_to_item(index);
                }
            }
            window.focus(&self.playlist.menu_focus, cx);
            cx.notify();
        }
        true
    }

    fn menu_items(&self, menu: &Menu) -> Vec<Item> {
        if let Some(submenu) = &menu.submenu {
            return self.track_submenu_items(submenu);
        }
        self.root_menu_items(menu)
    }

    fn root_menu_items(&self, menu: &Menu) -> Vec<Item> {
        let kind = menu.kind;
        let radio = menu.radio.as_ref().map(|_| {
            Item::new(
                tr!("playlist.track-radio"),
                IconName::Radio,
                Command::TrackRadio,
            )
        });
        let ui = &self.playlist;
        let items = match (kind, &ui.open) {
            (MenuKind::LibraryTrack(_), _) => menu
                .recording
                .iter()
                .flat_map(|entry| {
                    let destination = navigation::track_destination(&entry.playlist, &entry.track)
                        .map(|destination| {
                            Item::new(
                                tr!("playlist.open-track-page"),
                                IconName::AudioLines,
                                Command::Navigate(destination),
                            )
                        });
                    let like = Subject::new(&entry.playlist, &entry.track).map(|_| {
                        Item::new(
                            tr!("likes.destinations"),
                            IconName::Heart,
                            Command::LibraryLikeDestinations,
                        )
                    });
                    let mut items = Vec::new();
                    if self.is_tracks_table()
                        && let MenuKind::LibraryTrack(index) = kind
                    {
                        if self
                            .library_queue_recording(index)
                            .is_some_and(|entry| entry.is_playable())
                        {
                            items.push(Item::new(
                                tr!("playlist.play-next"),
                                IconName::ListStart,
                                Command::LibraryQueue { next: true },
                            ));
                            items.push(Item::new(
                                tr!("playlist.queue-end"),
                                IconName::ListEnd,
                                Command::LibraryQueue { next: false },
                            ));
                        }
                        if self.library_radio_providers().next().is_some() {
                            items.push(Item::new(
                                tr!("playlist.track-radio"),
                                IconName::Radio,
                                Command::LibraryRadioMenu,
                            ));
                        }
                    }
                    items.extend(destination);
                    items.extend(original_track_item(&entry.track));
                    if self.is_tracks_table() {
                        items.push(Item::new(
                            tr!("playlist.membership.title"),
                            IconName::ListMusic,
                            Command::LibraryPlaylists,
                        ));
                    }
                    items.into_iter().chain(like)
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
                            tr!("playlist.playback-context"),
                            IconName::ListMusic,
                            Command::Navigate(target),
                        )
                    });
                    let source = navigation::track_target(&entry.playlist, &entry.track)
                        .and_then(|target| target.object.url())
                        .map(|url| {
                            Item::new(
                                tr!("playlist.open-provider"),
                                IconName::ExternalLink,
                                Command::OpenSource(url),
                            )
                        });
                    items
                        .chain(context)
                        .chain(source)
                        .chain(original_track_item(&entry.track))
                })
                .collect(),
            (MenuKind::Import, _) => [
                (
                    tr!("playlist.import.audio"),
                    IconName::FileAudio,
                    ImportPaths::Files,
                ),
                (
                    tr!("playlist.import.folder"),
                    IconName::FolderOpen,
                    ImportPaths::Folder,
                ),
                (
                    tr!("playlist.import.m3u"),
                    IconName::ListMusic,
                    ImportPaths::M3u,
                ),
            ]
            .into_iter()
            .map(|(label, icon, kind)| Item::new(label, icon, Command::Import(kind)))
            .collect(),
            (MenuKind::ObjectLinks { can_search }, _) => object::links(self, can_search),
            (MenuKind::ObjectHero { playable }, _) => object::hero(self, playable),
            (MenuKind::ObjectTrack(index), _) => {
                let mut items: Vec<_> = radio.into_iter().collect();
                if let Some(entry) = self.object_radio_entry(index) {
                    items.extend(track_links(&entry.playlist, &entry.track).map(|link| {
                        Item::new(link.label, link.glyph, Command::Navigate(link.destination))
                    }));
                    items.extend(original_track_item(&entry.track));
                }
                items
            }
            (_, None) => radio.into_iter().collect(),
            (MenuKind::Columns { album, date }, Some(_)) => {
                let (show_album, added) = (
                    self.track_column_visibility.shows(TrackColumn::Album),
                    self.track_column_visibility.shows(TrackColumn::Date),
                );
                let mut items = vec![Item::new(
                    if self.playlist.playable_only {
                        tr!("playlist.show-unavailable-tracks")
                    } else {
                        tr!("playlist.show-playable-tracks")
                    },
                    IconName::ListFilter,
                    Command::PlayableOnly,
                )];
                if album {
                    items.push(Item::new(
                        if show_album {
                            tr!("playlist.hide-album")
                        } else {
                            tr!("playlist.show-album")
                        },
                        IconName::LayoutGrid,
                        Command::Album,
                    ));
                }
                if date {
                    items.push(Item::new(
                        if added {
                            tr!("playlist.hide-date")
                        } else {
                            tr!("playlist.show-date")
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
                            tr!("action.listen"),
                            IconName::Play,
                            Command::Queue(QueueAction::Play, row),
                        ));
                    }
                    items.push(Item::new(
                        tr!("playlist.play-next"),
                        IconName::ListStart,
                        Command::Queue(QueueAction::Next, row),
                    ));
                    items.push(Item::new(
                        tr!("playlist.queue-end"),
                        IconName::ListEnd,
                        Command::Queue(QueueAction::End, row),
                    ));
                }
                items.extend(radio);
                if let Some(track) = row.and_then(|index| playlist?.tracks.get(index)) {
                    if let Some(index) = row {
                        items.push(Item::new(
                            tr!("playlist.details"),
                            IconName::Info,
                            Command::Details(index),
                        ));
                    }
                    items.extend(track_links(&open.target.key, track).map(|link| {
                        Item::new(link.label, link.glyph, Command::Navigate(link.destination))
                    }));
                    items.extend(original_track_item(track));
                    if let Some(index) = row
                        && matches!(open.target.key, PlaylistKey::Local(_))
                        && matches!(track.media, Some(Media::File(_)))
                        && !open.follows_folder()
                        && !ui.local_busy
                    {
                        items.push(Item::new(
                            tr!("playlist.remove-track"),
                            IconName::Trash,
                            Command::RemoveLocalTrack(index),
                        ));
                    }
                    if let Some(index) = row
                        && self.spotify_owned_playlist().is_some()
                    {
                        let positions = if ui.selection.contains(index) {
                            ui.selection.ordered(open).collect::<Vec<_>>()
                        } else {
                            vec![index]
                        };
                        let label = if positions.len() > 1 {
                            tr!("playlist.spotify.remove-selected")
                        } else {
                            tr!("playlist.remove-track")
                        };
                        if let Some(command) =
                            self.spotify_edit_command(SpotifyAction::Remove(positions))
                        {
                            items.push(Item::new(
                                label,
                                IconName::Trash,
                                Command::Spotify(command),
                            ));
                        }
                        let moves = [
                            (
                                index.checked_sub(1),
                                tr!("playlist.spotify.move-up"),
                                IconName::ArrowUp,
                            ),
                            (
                                index.checked_add(1),
                                tr!("playlist.spotify.move-down"),
                                IconName::ArrowDown,
                            ),
                        ];
                        for (to, label, icon) in moves {
                            if let Some(to) = to
                                && let Some(command) = self
                                    .spotify_edit_command(SpotifyAction::Move { from: index, to })
                            {
                                items.push(Item::new(label, icon, Command::Spotify(command)));
                            }
                        }
                    }
                } else if row.is_none() {
                    let mut remove = None;
                    if matches!(open.content, super::Content::Loaded(_))
                        && playlist
                            .is_some_and(|playlist| (1..=256).contains(&playlist.tracks.len()))
                    {
                        items.push(Item::new(
                            tr!("acq.bulk-title"),
                            IconName::Download,
                            Command::MakeAvailableOffline,
                        ));
                    }
                    if let Some(destination) = navigation::owner(open) {
                        items.push(Item::new(
                            tr!("playlist.owner-profile"),
                            IconName::UserRound,
                            Command::Navigate(destination),
                        ));
                    }
                    if matches!(open.target.key, PlaylistKey::Source { .. })
                        && playlist.is_some()
                        && open.request.is_none()
                    {
                        items.push(Item::new(
                            tr!("playlist.refresh"),
                            IconName::Repeat,
                            Command::Refresh,
                        ));
                    }
                    if let PlaylistKey::Local(id) = open.target.key
                        && playlist.is_some()
                    {
                        if !ui.local_busy && !open.is_empty_local() && !open.follows_folder() {
                            items.push(Item::new(
                                tr!("playlist.add-files"),
                                IconName::Plus,
                                Command::AddFiles(id),
                            ));
                        }
                        if !ui.local_busy {
                            items.push(Item::new(
                                tr!("playlist.export"),
                                IconName::FileMusic,
                                Command::ExportLocalPlaylist(id),
                            ));
                        }
                        items.push(Item::new(
                            tr!("playlist.rename"),
                            IconName::Pencil,
                            Command::Edit(Edit::Rename(id)),
                        ));
                        remove = Some(Item::new(
                            if open.follows_folder() {
                                tr!("playlist.folder.disconnect")
                            } else {
                                tr!("playlist.delete")
                            },
                            IconName::Trash,
                            Command::Edit(Edit::Delete(id)),
                        ));
                    }
                    if let Some(link) = playlist
                        .and_then(|playlist| playlist.link.as_ref())
                        .or(open.target.link.as_ref())
                    {
                        items.push(Item::new(
                            tr!("playlist.copy-link"),
                            IconName::Link,
                            Command::CopyLink(link.clone()),
                        ));
                    }
                    let visibility: Option<(SharedString, Command)> =
                        match self.playlist_visibility_menu() {
                            Some(VisibilityMenu::Loading) => Some((
                                tr!("playlist.visibility.loading").into(),
                                Command::Unavailable,
                            )),
                            Some(VisibilityMenu::Saving) => Some((
                                tr!("playlist.visibility.saving").into(),
                                Command::Unavailable,
                            )),
                            Some(VisibilityMenu::Error(error)) => {
                                Some((error.into(), Command::Unavailable))
                            }
                            Some(VisibilityMenu::Ready { current, next }) => {
                                items.push(Item::new(
                                    visibility_label(current),
                                    IconName::Info,
                                    Command::Unavailable,
                                ));
                                Some((
                                    visibility_action(next).into(),
                                    Command::ChangeVisibility(next),
                                ))
                            }
                            None => None,
                        };
                    if let Some((title, command)) = visibility {
                        items.push(Item::new(title, IconName::Info, command));
                    }
                    for (action, label, icon) in [
                        (
                            SpotifyAction::Metadata,
                            tr!("playlist.spotify.edit-details"),
                            IconName::Pencil,
                        ),
                        (
                            SpotifyAction::Visibility,
                            tr!("playlist.spotify.visibility"),
                            IconName::Eye,
                        ),
                        (
                            SpotifyAction::Cover,
                            tr!("playlist.spotify.cover"),
                            IconName::Image,
                        ),
                        (
                            SpotifyAction::Delete,
                            tr!("playlist.spotify.delete"),
                            IconName::Trash,
                        ),
                    ] {
                        if let Some(command) = self.spotify_edit_command(action) {
                            items.push(Item::new(label, icon, Command::Spotify(command)));
                        }
                    }
                    items.extend(remove);
                }
                items
            }
        };
        match kind {
            MenuKind::Import | MenuKind::Columns { .. } => items,
            _ => organization::group_actions(items),
        }
    }

    fn execute_menu(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Unavailable => return,
            Command::Back => return self.close_track_submenu(window, cx),
            Command::LibraryPlaylists => return self.open_track_playlists(window, cx),
            Command::AddToPlaylist {
                menu,
                target,
                enabled: true,
            } => {
                self.refresh_library_track_menu(cx);
                let current = self.playlist.menu.as_ref().is_some_and(|open| {
                    matches!((&open.kind, &open.submenu),
                        (MenuKind::LibraryTrack(rank), Some(TrackSubmenu::Playlists(choices)))
                        if choices.search.entity_id() == menu
                            && choices.matches_recordings(&self.library_recordings(*rank)))
                });
                if !current {
                    if self
                        .track_playlist_menu_mut()
                        .is_some_and(|state| state.search.entity_id() == menu)
                    {
                        self.close_track_submenu(window, cx);
                    }
                    return;
                }
                return self.write_remote_playlist_membership(menu, target, window, cx);
            }
            Command::AddToPlaylist { .. } => return,
            Command::ChangeVisibility(visibility) => {
                return self.change_playlist_visibility(visibility, cx);
            }
            Command::LibraryLikeDestinations => return self.open_track_likes(window, cx),
            Command::SetLocalMembership {
                menu,
                id,
                present,
                enabled: true,
            } => {
                if let Some(popup) = &self.playlist.menu
                    && let Some(index) = self.menu_items(popup).iter().position(|item| {
                        matches!(item.command, Command::SetLocalMembership { id: row, .. } if row == id)
                    })
                    && let Some(popup) = &mut self.playlist.menu
                {
                    popup.selected = index;
                }
                return self.write_manual_playlist_membership(menu, id, present, window, cx);
            }
            Command::SetLocalMembership { .. } => return,
            Command::LikeChoice { choice, enabled } => {
                if enabled {
                    self.activate_like_choice(choice, window, cx);
                }
                return;
            }
            Command::LibraryRadioMenu => {
                if self
                    .playlist
                    .menu
                    .as_ref()
                    .is_some_and(|menu| matches!(menu.submenu, Some(TrackSubmenu::Radio)))
                {
                    return self.close_track_submenu(window, cx);
                }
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
                    if self.shared_room_accept_entries(std::slice::from_ref(&entry), None, next, cx)
                    {
                        return;
                    }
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
                                tr!("playlist.queued-next")
                            } else {
                                tr!("playlist.queued")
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
            Command::Unavailable
            | Command::Back
            | Command::LibraryPlaylists
            | Command::AddToPlaylist { .. }
            | Command::ChangeVisibility(_)
            | Command::LibraryLikeDestinations
            | Command::SetLocalMembership { .. }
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
            Command::FindOriginal(request) => self.open_original_acquisition(request, window, cx),
            Command::AlbumAvailableOffline => {
                if let Some((title, tracks)) = self.album_offline_info() {
                    self.open_bulk_acquisition(title.to_owned(), tracks.to_vec(), window, cx);
                }
            }
            Command::MakeAvailableOffline => {
                let Some(open) = self.playlist.open.as_ref() else {
                    return;
                };
                if !matches!(open.content, super::Content::Loaded(_)) {
                    return;
                }
                if let Some(playlist) = open.playlist() {
                    self.open_bulk_acquisition(
                        playlist.name.clone(),
                        playlist.tracks.clone(),
                        window,
                        cx,
                    );
                }
            }
            Command::ObjectAppend => self.enqueue_open_object(cx),
            Command::ObjectRadio => self.start_open_object_radio(window, cx),
            Command::PinObject(pin) => self.toggle_pin(pin, cx),
            Command::Refresh => self.refresh_playlist(cx),
            Command::RemoveLocalTrack(index) => self.remove_local_playlist_track(index, cx),
            Command::AddFiles(id) => self.add_files_to_playlist(id, cx),
            Command::ExportLocalPlaylist(id) => self.export_local_playlist(id, cx),
            Command::Import(kind) => self.choose_playlist_paths(kind, cx),
            Command::Edit(edit) => self.edit_local_playlist(edit, window, cx),
            Command::Spotify(command) => self.open_spotify_editor(command, window, cx),
            Command::Density(density) => self.choose_track_density(density, cx),
            Command::PlayableOnly => {
                self.playlist.playable_only = !self.playlist.playable_only;
                self.playlist.project(true, cx);
                self.reset_list_prefetch(cx);
            }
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
        if matches!(menu.submenu, Some(TrackSubmenu::Playlists(_))) {
            return self.close_track_submenu(window, cx);
        }
        let parent = self
            .root_menu_items(menu)
            .iter()
            .position(|item| matches!(item.command, Command::LibraryPlaylists))
            .unwrap_or_default();
        let recordings = self.library_recordings(*rank);
        let local = menu
            .recording
            .as_ref()
            .and_then(|recording| local_recording(recording, &recordings));
        self.close_track_like_destinations();
        let choices = PlaylistMembershipMenu::new(local, recordings, cx);
        let search = choices.search.clone();
        if let Some(menu) = &mut self.playlist.menu {
            menu.submenu = Some(TrackSubmenu::Playlists(Box::new(choices)));
            menu.parent_selection = parent;
            menu.selected = 0;
            menu.submenu_scroll = ScrollHandle::new();
        }
        search.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    pub(super) fn track_playlist_menu_mut(&mut self) -> Option<&mut PlaylistMembershipMenu> {
        match self.playlist.menu.as_mut()?.submenu.as_mut()? {
            TrackSubmenu::Playlists(choices) => Some(choices.as_mut()),
            _ => None,
        }
    }

    pub(super) fn reset_track_playlist_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.playlist.menu {
            menu.selected = 0;
        }
        cx.notify();
    }

    pub(super) fn track_playlist_local_recording(&self) -> Option<PlaylistTrack> {
        let MenuKind::LibraryTrack(rank) = self.playlist.menu.as_ref()?.kind else {
            return None;
        };
        local_recording(
            &self.library_recording(rank)?,
            &self.library_recordings(rank),
        )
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

    fn library_radio_providers(&self) -> impl Iterator<Item = ProviderId> + '_ {
        LIBRARY_RADIO_PROVIDERS
            .into_iter()
            .filter(|provider| self.connected_provider_profile(*provider).is_some())
    }

    fn track_submenu_items(&self, submenu: &TrackSubmenu) -> Vec<Item> {
        let mut items = Vec::new();
        if !matches!(submenu, TrackSubmenu::Likes { .. }) {
            items.push(Item::new(
                tr!("navigation.back"),
                IconName::ChevronLeft,
                Command::Back,
            ));
        }
        let unavailable = |label| Item::new(label, IconName::Info, Command::Unavailable);
        match submenu {
            TrackSubmenu::Likes { .. } => items.extend(self.track_like_choices().into_iter().map(
                |(choice, enabled)| {
                    Item::new("", IconName::Heart, Command::LikeChoice { choice, enabled })
                },
            )),
            TrackSubmenu::Radio => {
                items.extend(self.library_radio_providers().map(|provider| {
                    Item::new(
                        provider.display_name(),
                        IconName::Radio,
                        Command::LibraryRadio(provider),
                    )
                }));
            }
            TrackSubmenu::Playlists(menu) => {
                let menu_id = menu.search.entity_id();
                if let Some(local) = &menu.local {
                    match &local.rows {
                        None => {
                            items.push(unavailable(tr!("playlist.membership.loading-local").into()))
                        }
                        Some(Err(error)) => items.push(unavailable(error.clone())),
                        Some(Ok(rows)) => {
                            items.extend(rows.visible().map(|row| {
                                let title = if local.pending == Some(row.id) {
                                    trf!("playlist.membership.saving", title = row.title)
                                } else {
                                    row.title.clone()
                                };
                                Item::new(
                                    title,
                                    IconName::ListMusic,
                                    Command::SetLocalMembership {
                                        menu: menu_id,
                                        id: row.id,
                                        present: !row.present,
                                        enabled: !self.playlist.local_busy,
                                    },
                                )
                            }));
                        }
                    }
                    if let Some(error) = &local.error {
                        items.push(unavailable(error.clone()));
                    }
                }
                match &menu.remote {
                    None => items.push(unavailable(
                        tr!("playlist.membership.loading-providers").into(),
                    )),
                    Some(Err(error)) => items.push(unavailable(error.clone())),
                    Some(Ok(choices)) => {
                        let separate = items.len() > 1;
                        for (index, target) in choices.targets.visible().enumerate() {
                            let title = &target.title;
                            let name = target.destination();
                            let (provider, profile) = target.provider_profile();
                            let mut enabled = !self.playlist.track_playlist_writing
                                && self.connected_provider_profile(provider) == Some(profile);
                            let write = choices.write(target);
                            let label = match write {
                                Some(RemoteWrite::Pending) => {
                                    enabled = false;
                                    trf!(
                                        "playlist.membership.saving",
                                        title = format!("{title} · {name}")
                                    )
                                }
                                Some(RemoteWrite::Added) => {
                                    enabled = false;
                                    trf!(
                                        "playlist.membership.already-added-to",
                                        title = title,
                                        provider = name
                                    )
                                }
                                Some(RemoteWrite::Failed { failure, .. }) if failure.retry => {
                                    trf!(
                                        "playlist.membership.retry-to",
                                        title = title,
                                        provider = name
                                    )
                                }
                                Some(RemoteWrite::Failed { .. }) => {
                                    enabled = false;
                                    trf!(
                                        "playlist.membership.not-written-to",
                                        title = title,
                                        provider = name
                                    )
                                }
                                None => trf!(
                                    "playlist.membership.add-provider",
                                    title = title,
                                    provider = name
                                ),
                            };
                            items.push(
                                Item::new(
                                    label,
                                    IconName::ListMusic,
                                    Command::AddToPlaylist {
                                        menu: menu_id,
                                        target: target.clone(),
                                        enabled,
                                    },
                                )
                                .separated(separate && index == 0),
                            );
                            if let Some(RemoteWrite::Failed { failure, .. }) = write {
                                items.push(unavailable(failure.message.clone()));
                            }
                        }
                        if !choices.unavailable.is_empty() {
                            items.push(unavailable(trf!(
                                "playlist.membership.unavailable",
                                providers = choices.unavailable.join(", ")
                            )));
                        }
                    }
                }
                if items.len() == 1 {
                    items.push(unavailable(if menu.query.is_empty() {
                        tr!("playlist.membership.no-writable").into()
                    } else {
                        tr!("playlist.membership.no-results").into()
                    }));
                }
            }
        }
        items
    }
}
