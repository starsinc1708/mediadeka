use crate::{localization, tr, trf};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Div, Role, Window, div, prelude::*, px, rgb};
use guise::{Button, Icon, IconName, Size, Variant};

use crate::{
    storage::ImportProgress,
    ui::{
        components::{Activate, button},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::space,
        settings::presentation,
        theme::PRIMARY,
    },
};

use super::{
    Content, MainView, OpenPlaylist, PlaylistUi, actions::Edit, labels::status_label,
    popup::MenuKind,
};
use crate::{
    playlist::{PlaylistKey, library::LocalChange},
    storage::{LocalPlaylistSummary, playlist_name},
};

pub(super) enum PendingEdit {
    Create {
        name: String,
    },
    Rename {
        id: i64,
        saved: String,
        name: String,
    },
    Delete {
        id: i64,
        summary: Option<(usize, LocalPlaylistSummary)>,
    },
    RemoveTrack {
        id: i64,
        index: usize,
        path: String,
        revision: Option<u64>,
        selected: bool,
    },
}

impl PlaylistUi {
    pub(super) fn preview_local_edit(&mut self, change: &LocalChange) -> bool {
        self.pending_local_edit = match change {
            LocalChange::Create { name, files } if files.is_empty() => playlist_name(name)
                .ok()
                .map(|name| PendingEdit::Create { name: name.into() }),
            LocalChange::Rename { id, name } => playlist_name(name).ok().and_then(|name| {
                let saved = self.local_name(*id)?.to_owned();
                self.set_local_name(*id, name);
                Some(PendingEdit::Rename {
                    id: *id,
                    saved,
                    name: name.into(),
                })
            }),
            LocalChange::Delete(id) => {
                let summary = self
                    .local
                    .iter()
                    .position(|item| item.id == *id)
                    .map(|index| (index, self.local.remove(index)));
                Some(PendingEdit::Delete { id: *id, summary })
            }
            LocalChange::RemoveTrack {
                id,
                index,
                path,
                revision,
            } => {
                let selected = self.open.as_mut().is_some_and(|open| {
                    if open.target.key == PlaylistKey::Local(*id) && open.selected == Some(*index) {
                        open.selected = None;
                        true
                    } else {
                        false
                    }
                });
                Some(PendingEdit::RemoveTrack {
                    id: *id,
                    index: *index,
                    path: path.clone(),
                    revision: *revision,
                    selected,
                })
            }
            _ => None,
        };
        matches!(
            self.pending_local_edit,
            Some(PendingEdit::Rename { .. } | PendingEdit::Delete { .. })
        )
    }

    pub(super) fn local_name(&self, id: i64) -> Option<&str> {
        self.open
            .as_ref()
            .filter(|open| open.target.key == PlaylistKey::Local(id))
            .map(|open| {
                open.playlist()
                    .map_or(open.target.name.as_str(), |playlist| playlist.name.as_str())
            })
            .or_else(|| {
                self.local
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.name.as_str())
            })
    }

    pub(super) fn pending_local_name(&self, key: &PlaylistKey) -> Option<&str> {
        match &self.pending_local_edit {
            Some(PendingEdit::Rename { id, name, .. }) if *key == PlaylistKey::Local(*id) => {
                Some(name)
            }
            _ => None,
        }
    }

    pub(super) fn set_local_name(&mut self, id: i64, name: &str) -> bool {
        if let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.target.key == PlaylistKey::Local(id))
        {
            open.target.name = name.to_owned();
            if let Content::Loaded(snapshot) = &mut open.content
                && snapshot.playlist.name != name
            {
                Arc::make_mut(snapshot).playlist.name = name.to_owned();
            }
        }
        if let Some(summary) = self.local.iter_mut().find(|item| item.id == id) {
            summary.name = name.to_owned();
            return true;
        }
        false
    }

    pub(super) fn projected_removed_track(&self, open: &OpenPlaylist) -> Option<usize> {
        let PendingEdit::RemoveTrack {
            id,
            index,
            path,
            revision,
            ..
        } = self.pending_local_edit.as_ref()?
        else {
            return None;
        };
        let snapshot = open.snapshot()?;
        (open.target.key == PlaylistKey::Local(*id)
            && snapshot.revision == *revision
            && snapshot
                .playlist
                .tracks
                .get(*index)
                .is_some_and(|track| &track.id == path))
        .then_some(*index)
    }

    pub(super) fn undo_local_edit_preview(
        &mut self,
        pending: PendingEdit,
        cx: &mut Context<MainView>,
    ) {
        match pending {
            PendingEdit::Rename { id, saved, .. } => {
                self.set_local_name(id, &saved);
            }
            PendingEdit::Delete {
                summary: Some((index, summary)),
                ..
            } => {
                self.local.insert(index.min(self.local.len()), summary);
            }
            PendingEdit::RemoveTrack {
                id,
                index,
                path,
                revision,
                selected: true,
            } => {
                if let Some(open) = self.open.as_mut()
                    && open.target.key == PlaylistKey::Local(id)
                    && open.selected.is_none()
                    && open.snapshot().is_some_and(|snapshot| {
                        snapshot.revision == revision
                            && snapshot
                                .playlist
                                .tracks
                                .get(index)
                                .is_some_and(|track| track.id == path)
                    })
                {
                    open.selected = Some(index);
                }
                self.project(false, cx);
            }
            PendingEdit::RemoveTrack { .. } => self.project(false, cx),
            _ => {}
        }
    }
}

pub(super) struct Import {
    pub(super) target: Option<i64>,
    pub(super) connected_folder: bool,
    pub(super) cancelled: Arc<AtomicBool>,
    pub(super) progress: ImportProgress,
}

impl Drop for Import {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl MainView {
    pub(super) fn cancel_playlist_import(&mut self, cx: &mut Context<Self>) {
        if let Some(import) = &self.playlist.import {
            import.cancelled.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub(in crate::ui) fn open_library_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = crate::ui::workspace::Page::Playlists;
        self.show_music_page(page, window, cx);
        if self.music_page() == page && !self.playlist.local_busy {
            self.show_playlist_menu(MenuKind::Import, Default::default(), window, cx);
            self.request_workspace_focus(self.playlist.menu_focus.clone());
        }
    }

    pub(in crate::ui) fn local_playlist_toolbar(&self, cx: &Context<Self>) -> Div {
        let ui = &self.playlist;
        let create = ControlVariant::TextAction
            .paint(
                button("playlist-create", tr!("playlist.create"), 25)
                    .h(px(32.))
                    .px(px(8.))
                    .gap(px(6.))
                    .text_size(px(13.))
                    .child(Icon::new(IconName::Plus).pixel_size(px(16.)))
                    .child(tr!("playlist.create-button")),
                self.glass_controls(cx),
                ControlState {
                    disabled: ui.local_busy,
                    ..ControlState::default()
                },
            )
            .when(!ui.local_busy, |control| {
                control.on_activate(cx.listener(|view, _, window, cx| {
                    view.edit_local_playlist(Edit::Create, window, cx);
                }))
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .text_color(rgb(PRIMARY))
            .child(create)
            .child(self.playlist_menu_trigger(
                "playlist-import",
                tr!("playlist.import"),
                IconName::Import,
                26,
                MenuKind::Import,
                cx,
            ))
    }

    pub(in crate::ui) fn local_playlist_feedback(&self, cx: &Context<Self>) -> Option<Div> {
        let operation = self.playlist_operation_status(None, cx);
        let editor = self.local_editor(cx);
        let notice = self.playlist.notice.as_ref();
        if operation.is_none() && editor.is_none() && notice.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_color(rgb(PRIMARY))
                .children(operation)
                .children(editor)
                .children(
                    notice.map(|notice| status_label("playlist-library-notice", notice.clone())),
                ),
        )
    }

    pub(in crate::ui) fn local_folder_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let ui = &self.playlist;
        let glass = self.glass_controls(cx);
        let connect = ControlVariant::SecondaryButton
            .text_button(
                Button::new("settings-connect-folder", tr!("playlist.folder.connect")),
                glass,
            )
            .size(Size::Xs)
            .disabled(!interactive || ui.local_busy)
            .tab_order(699)
            .on_click(cx.listener(|view, _, _, cx| {
                view.choose_playlist_paths(super::actions::ImportPaths::ConnectedFolder, cx);
            }));
        let info = presentation::intro(
            tr!("settings.library.music-folders"),
            tr!("settings.library.music-folders-description"),
            cx,
        );
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                presentation::control_row()
                    .child(div().flex_1().min_w(px(128.)).child(info))
                    .child(presentation::row_actions().child(connect)),
            )
            .children(
                ui.import
                    .as_ref()
                    .filter(|import| import.connected_folder)
                    .map(|import| self.import_status(import, cx)),
            )
            .children(
                ui.folder_notice
                    .as_ref()
                    .map(|notice| status_label("settings-folder-notice", notice.clone())),
            )
    }

    pub(super) fn playlist_operation_status(
        &self,
        target: Option<i64>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        self.playlist
            .import
            .as_ref()
            .filter(|import| !import.connected_folder && import.target == target)
            .map(|import| self.import_status(import, cx))
            .or_else(|| {
                if self.playlist.edit.is_some() {
                    return None;
                }
                let label = match self.playlist.pending_local_edit.as_ref()? {
                    PendingEdit::Create { name } if target.is_none() => {
                        trf!("playlist.creating", name)
                    }
                    PendingEdit::Rename { id, name, .. }
                        if target.is_none_or(|target| target == *id) =>
                    {
                        trf!("playlist.saving", name)
                    }
                    PendingEdit::Delete { id, .. } if target.is_none_or(|target| target == *id) => {
                        tr!("playlist.deleting").into()
                    }
                    PendingEdit::RemoveTrack { id, .. } if target == Some(*id) => {
                        tr!("playlist.removing-track").into()
                    }
                    _ => return None,
                };
                Some(div().child(status_label("playlist-local-pending", label)))
            })
    }

    fn import_status(&self, import: &Import, cx: &Context<Self>) -> Div {
        let number = |count: usize| localization::active().integer(count as u64);
        let (label, titles) = match &import.progress {
            ImportProgress::Discovering { found: 0 } => {
                (tr!("playlist.import.discovering").to_owned(), None)
            }
            ImportProgress::Discovering { found } => {
                (trf!("playlist.import.found", found = number(*found)), None)
            }
            ImportProgress::Reading {
                processed,
                reused,
                unreadable,
                titles,
            } => {
                let processed = number(*processed);
                let reused = number(*reused);
                let label = if *unreadable == 0 {
                    trf!("playlist.import.processed", processed, reused)
                } else {
                    trf!(
                        "playlist.import.processed-errors",
                        processed,
                        reused,
                        unreadable = number(*unreadable)
                    )
                };
                (label, Some(titles.join(" · ")))
            }
            ImportProgress::Appending { count, titles } => (
                trf!("playlist.import.adding", count = number(*count)),
                Some(titles.join(" · ")),
            ),
        };
        let cancelled = import.cancelled.load(Ordering::Relaxed);
        let appending = matches!(&import.progress, ImportProgress::Appending { .. });
        let mut preview = titles.filter(|titles| !titles.is_empty()).map(|titles| {
            div()
                .id("playlist-import-preview")
                .accessibility_id("playlist-import-preview")
                .role(Role::Label)
                .aria_label(titles.clone())
                .tooltip(guise::tooltip(titles.clone()))
                .min_w_0()
                .truncate()
                .child(titles)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(status_label("playlist-import-progress", label))
                    .children(
                        preview
                            .take_if(|_| appending)
                            .map(|preview| preview.flex_1().max_w(px(420.))),
                    )
                    .child(
                        Button::new(
                            "playlist-cancel-import",
                            if cancelled {
                                tr!("playlist.import.canceling")
                            } else if import.connected_folder {
                                tr!("playlist.folder.cancel-connect")
                            } else {
                                tr!("playlist.import.cancel")
                            },
                        )
                        .tab_order(if import.connected_folder { 700 } else { 29 })
                        .disabled(cancelled)
                        .on_click(cx.listener(|view, _, _, cx| view.cancel_playlist_import(cx))),
                    ),
            )
            .children(preview)
    }

    pub(super) fn local_editor(&self, cx: &Context<Self>) -> Option<Div> {
        let ui = &self.playlist;
        let edit = ui.edit?;
        let folder = ui.open.as_ref().is_some_and(OpenPlaylist::follows_folder);
        let label = match edit {
            Edit::Create => tr!("playlist.create-button"),
            Edit::Rename(_) => tr!("playlist.rename-save"),
            Edit::Delete(_) if folder => tr!("playlist.folder.disconnect"),
            Edit::Delete(_) => tr!("playlist.delete"),
        };
        Some(
            div()
                .pt(px(5.))
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .when(matches!(edit, Edit::Delete(_)), |editor| {
                    editor.child(if folder {
                        tr!("playlist.folder.disconnect-question")
                    } else {
                        tr!("playlist.delete-question")
                    })
                })
                .when(!matches!(edit, Edit::Delete(_)), |editor| {
                    editor.child(div().w_full().max_w(px(720.)).child(ui.editor.clone()))
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child({
                            let button = Button::new(
                                "playlist-confirm-edit",
                                if ui.local_busy {
                                    match edit {
                                        Edit::Create => tr!("playlist.creating-short"),
                                        Edit::Rename(_) => tr!("playlist.saving-short"),
                                        Edit::Delete(_) if folder => {
                                            tr!("playlist.folder.disconnecting")
                                        }
                                        Edit::Delete(_) => tr!("playlist.deleting-short"),
                                    }
                                } else {
                                    label
                                },
                            )
                            .variant(Variant::Light);
                            let action = if matches!(edit, Edit::Delete(_)) {
                                ControlVariant::DestructiveButton
                                    .text_button(button, self.glass_controls(cx))
                            } else {
                                ControlVariant::DialogAction
                                    .dialog_button(button, self.glass_controls(cx))
                            };
                            action.disabled(ui.local_busy).tab_order(27).on_click(
                                cx.listener(|view, _, _, cx| view.submit_local_change(cx)),
                            )
                        })
                        .child(
                            Button::new("playlist-cancel-edit", tr!("playlist.cancel"))
                                .variant(Variant::Default)
                                .disabled(ui.local_busy)
                                .track_focus(&ui.edit_cancel_focus)
                                .tab_order(28)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.dismiss_local_editor(window, cx);
                                })),
                        ),
                ),
        )
    }
}
