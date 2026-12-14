use std::{collections::BTreeSet, sync::Arc};

use gpui::{Context, Div, Role, div, prelude::*, px};
use guise::{Icon, IconName};

use crate::{
    playlist::PlaylistKey,
    tr, trf,
    ui::{
        MainView,
        components::{Activate, button},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        workspace::Page,
    },
};

use super::{OpenPlaylist, spotify::Action as SpotifyAction};

#[derive(Default)]
pub(super) struct Selection {
    snapshot: Option<(PlaylistKey, Option<u64>)>,
    rows: BTreeSet<usize>,
    anchor: Option<usize>,
    revision: Arc<()>,
}

impl Selection {
    pub(super) fn sync(&mut self, open: &OpenPlaylist) {
        let snapshot = open
            .snapshot()
            .map(|snapshot| (open.target.key.clone(), snapshot.revision));
        if self.snapshot != snapshot {
            self.clear();
            self.snapshot = snapshot;
        } else if !self.rows.is_empty() {
            let visible: BTreeSet<_> = open.visible.iter().copied().collect();
            let before = self.rows.len();
            self.rows.retain(|row| visible.contains(row));
            if before != self.rows.len() {
                self.revision = Arc::new(());
            }
            self.anchor = self.anchor.filter(|row| visible.contains(row));
        } else if self.anchor.is_some_and(|row| !open.visible.contains(&row)) {
            self.anchor = None;
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(super) fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    pub(super) fn reset(&mut self, row: usize) {
        self.revision = Arc::new(());
        self.rows.clear();
        self.anchor = Some(row);
    }

    pub(super) fn clear(&mut self) {
        self.revision = Arc::new(());
        self.rows.clear();
        self.anchor = None;
    }

    fn click(&mut self, visible: &[usize], row: usize, toggle: bool, range: bool) {
        if range && let Some(target) = visible.iter().position(|index| *index == row) {
            self.revision = Arc::new(());
            let anchor = self
                .anchor
                .and_then(|anchor| visible.iter().position(|index| *index == anchor))
                .unwrap_or(target);
            self.rows.extend(
                visible[anchor.min(target)..=anchor.max(target)]
                    .iter()
                    .copied(),
            );
            self.anchor = Some(visible[anchor]);
        } else if toggle {
            self.revision = Arc::new(());
            if !self.rows.remove(&row) {
                self.rows.insert(row);
            }
            self.anchor = Some(row);
        }
    }

    pub(super) fn ordered<'a>(
        &'a self,
        open: &'a OpenPlaylist,
    ) -> impl Iterator<Item = usize> + 'a {
        open.visible
            .iter()
            .copied()
            .filter(|row| self.contains(*row))
    }
}

impl MainView {
    pub(super) fn playlist_selection_click(
        &mut self,
        row: usize,
        toggle: bool,
        range: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &self.playlist.open {
            self.playlist
                .selection
                .click(&open.visible, row, toggle, range);
            cx.notify();
        }
    }

    pub(super) fn dismiss_playlist_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if self.music_page() != Page::Playlist || self.playlist.selection.is_empty() {
            return false;
        }
        self.playlist.selection.clear();
        cx.notify();
        true
    }

    pub(super) fn playlist_selection_actions(&self, cx: &Context<Self>) -> Div {
        let count = self.playlist.selection.rows.len();
        let label = trf!("library.selection-count", count = count);
        let material = self.glass_controls(cx);
        let action = |id, label: &'static str, order, icon| {
            ControlVariant::GhostIcon.paint(
                button(id, label, order)
                    .size(px(size::SM))
                    .flex_none()
                    .justify_center()
                    .tooltip(guise::tooltip(label))
                    .child(Icon::new(icon).pixel_size(px(space::LG))),
                material,
                ControlState::default(),
            )
        };
        let playable = self.playlist.open.as_ref().is_some_and(|open| {
            open.playlist().is_some_and(|playlist| {
                self.playlist.selection.ordered(open).any(|row| {
                    playlist
                        .tracks
                        .get(row)
                        .is_some_and(|track| open.can_play_track(track))
                })
            })
        });
        let remove = self
            .spotify_owned_playlist()
            .and_then(OpenPlaylist::complete_snapshot)
            .is_some();
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(space::XS))
            .child(
                div()
                    .id("playlist-selection-count")
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .min_w_0()
                    .truncate()
                    .text_size(px(text::CAPTION))
                    .child(label),
            )
            .when(playable, |bar| {
                bar.child(
                    action(
                        "playlist-selection-next",
                        tr!("playlist.play-next"),
                        35,
                        IconName::ListStart,
                    )
                    .on_activate(
                        cx.listener(|view, _, _, cx| view.queue_playlist_selection(true, cx)),
                    ),
                )
                .child(
                    action(
                        "playlist-selection-queue",
                        tr!("library.selection-queue"),
                        36,
                        IconName::ListMusic,
                    )
                    .on_activate(
                        cx.listener(|view, _, _, cx| view.queue_playlist_selection(false, cx)),
                    ),
                )
            })
            .when((1..=256).contains(&count), |bar| {
                bar.child(
                    action(
                        "playlist-selection-download",
                        tr!("acq.bulk-title"),
                        37,
                        IconName::Download,
                    )
                    .on_activate(cx.listener(|view, _, window, cx| {
                        if let Some(open) = &view.playlist.open
                            && let Some(playlist) = open.playlist()
                        {
                            let tracks = view
                                .playlist
                                .selection
                                .ordered(open)
                                .filter_map(|row| playlist.tracks.get(row).cloned())
                                .collect();
                            view.open_bulk_acquisition(
                                tr!("acq.bulk-selection").into(),
                                tracks,
                                window,
                                cx,
                            );
                        }
                    })),
                )
            })
            .child(
                action(
                    "playlist-selection-favorite",
                    tr!("library.selection-favorite"),
                    38,
                    IconName::Heart,
                )
                .on_activate(cx.listener(|view, _, _, cx| view.save_playlist_selection(cx))),
            )
            .when(remove, |bar| {
                bar.child(
                    action(
                        "playlist-selection-remove-spotify",
                        tr!("playlist.spotify.remove-selected"),
                        39,
                        IconName::Trash,
                    )
                    .on_activate(cx.listener(|view, _, window, cx| {
                        let rows = view.playlist.selection.rows.iter().copied().collect();
                        if let Some(command) =
                            view.spotify_edit_command(SpotifyAction::Remove(rows))
                        {
                            view.open_spotify_editor(command, window, cx);
                        }
                    })),
                )
            })
            .child(
                action(
                    "playlist-selection-clear",
                    tr!("library.selection-clear"),
                    if remove { 40 } else { 39 },
                    IconName::X,
                )
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.dismiss_playlist_selection(cx);
                })),
            )
    }

    fn queue_playlist_selection(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(open) = &self.playlist.open else {
            return;
        };
        let entries = self
            .playlist
            .selection
            .ordered(open)
            .filter_map(|row| open.queue_entry(row))
            .collect::<Vec<_>>();
        let count = self.playlist.selection.rows.len();
        if let Some(done) = self.enqueue_tracks(entries, next, cx) {
            let notice = trf!("library.selection-queued", done = done, total = count);
            self.player
                .update(cx, |bar, cx| bar.show_notice(notice, cx));
            if done > 0 {
                self.dismiss_playlist_selection(cx);
            }
        }
    }

    fn save_playlist_selection(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.playlist.open else {
            return;
        };
        let Some(playlist) = open.playlist() else {
            return;
        };
        let selected = self
            .playlist
            .selection
            .ordered(open)
            .filter_map(|index| playlist.tracks.get(index))
            .filter_map(|track| crate::music::likes::Subject::new(&open.target.key, track))
            .map(|subject| (subject, Vec::new()))
            .collect();
        let route = self.workspace.routes.current().clone();
        let revision = self.playlist.selection.revision.clone();
        self.save_selected_favorites(
            selected,
            self.playlist.selection.rows.len(),
            move |view, cx| {
                if view.workspace.routes.current() == &route
                    && Arc::ptr_eq(&view.playlist.selection.revision, &revision)
                {
                    view.dismiss_playlist_selection(cx);
                }
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_selection_reanchors_after_filtering() {
        let mut selection = Selection::default();
        selection.reset(0);
        let visible = [3, 1, 2];
        selection.click(&visible, 3, false, true);
        selection.click(&visible, 2, false, true);
        assert_eq!(selection.rows, BTreeSet::from([1, 2, 3]));
    }

    #[test]
    fn playlist_selection_extends_in_visible_order_and_keeps_occurrences_distinct() {
        let mut selection = Selection::default();
        let visible = [4, 2, 1, 0];
        selection.click(&visible, 2, true, false);
        selection.click(&visible, 0, false, true);
        assert_eq!(selection.rows, BTreeSet::from([0, 1, 2]));
        selection.click(&visible, 1, true, false);
        assert_eq!(selection.rows, BTreeSet::from([0, 2]));
        selection.reset(4);
        selection.click(&visible, 2, false, true);
        assert_eq!(selection.rows, BTreeSet::from([2, 4]));
    }
}
