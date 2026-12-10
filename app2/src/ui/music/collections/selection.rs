use std::{collections::BTreeSet, sync::atomic::AtomicBool};

use gpui::Context;

use crate::{
    music::{
        library::{EntryAction, EntryKey, playlist_destinations},
        likes::{self, Subject},
    },
    playback::{QueueEntry, can_resolve},
    playlist::{PlaylistKey, PlaylistTrack},
    storage::Store,
    ui::{MainView, music::PlaybackAction},
};

use super::Library;

#[derive(Default)]
pub(super) struct Selection {
    keys: BTreeSet<EntryKey>,
    anchor: Option<EntryKey>,
}

#[derive(Default)]
pub(super) struct Remote {
    epoch: u64,
    pub(super) loading: bool,
    pub(super) choices: Option<Result<playlist_destinations::BatchChoices, String>>,
}

impl Remote {
    pub(super) fn begin(&mut self) -> u64 {
        self.epoch += 1;
        self.loading = true;
        self.choices = None;
        self.epoch
    }

    pub(super) fn cancel(&mut self) {
        self.epoch += 1;
        self.loading = false;
        self.choices = None;
    }
}

impl Selection {
    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(super) fn contains(&self, key: &EntryKey) -> bool {
        self.keys.contains(key)
    }

    fn toggle(&mut self, key: EntryKey) {
        if !self.keys.remove(&key) {
            self.keys.insert(key.clone());
        }
        self.anchor = Some(key);
    }

    fn extend(&mut self, keys: impl IntoIterator<Item = EntryKey>) {
        self.keys.extend(keys);
    }

    pub(super) fn clear(&mut self) {
        self.keys.clear();
        self.anchor = None;
    }
}

fn range_from_anchor(
    anchor_rank: Option<usize>,
    rank: usize,
    row_key: impl Fn(usize) -> Option<EntryKey>,
) -> Vec<EntryKey> {
    let start = anchor_rank.unwrap_or(rank);
    let (from, to) = (start.min(rank), start.max(rank));
    (from..=to).filter_map(row_key).collect()
}

impl Library {
    pub(super) fn row_key(&self, rank: usize) -> Option<EntryKey> {
        self.row_at(rank)
            .and_then(|row| row.entries().next())
            .filter(|entry| matches!(&entry.action, EntryAction::Track(..)))
            .map(|entry| entry.key.clone())
    }

    pub(super) fn selection_len(&self) -> usize {
        self.selection.len()
    }

    pub(super) fn row_is_selected(&self, rank: usize) -> bool {
        self.row_key(rank)
            .is_some_and(|key| self.selection.contains(&key))
    }

    pub(super) fn selection_click(&mut self, rank: usize, control: bool, shift: bool) {
        let Some(key) = self.row_key(rank) else {
            return;
        };
        if control {
            self.selection.toggle(key);
        } else if shift {
            let anchor_rank = self
                .selection
                .anchor
                .as_ref()
                .and_then(|anchor| self.row_rank(anchor));
            let keys = range_from_anchor(anchor_rank, rank, |index| self.row_key(index));
            if self.selection.anchor.is_none() {
                self.selection.anchor = Some(key);
            }
            self.selection.extend(keys);
        } else {
            self.selection.clear();
        }
    }

    pub(super) fn selection_toggle(&mut self, rank: usize) {
        if let Some(key) = self.row_key(rank) {
            self.selection.toggle(key);
        }
    }

    pub(super) fn selection_all_visible(&mut self) {
        let visible = self.visible_window();
        let keys: Vec<_> = visible.filter_map(|rank| self.row_key(rank)).collect();
        if let Some(first) = keys.first().cloned() {
            self.selection.anchor = Some(first);
        }
        self.selection.extend(keys);
    }

    pub(super) fn selection_clear(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.selection.clear();
        self.selection_playlists_open = false;
        self.selection_remote.cancel();
        true
    }

    fn selection_queue_entries(&self) -> Vec<QueueEntry> {
        let mut ranks: Vec<_> = self
            .selection
            .keys
            .iter()
            .filter_map(|key| self.row_rank(key))
            .collect();
        ranks.sort_unstable();
        ranks
            .into_iter()
            .filter_map(|rank| self.selection_track_at(rank))
            .enumerate()
            .map(|(index, (playlist, track))| QueueEntry {
                playlist,
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            })
            .collect()
    }

    fn selection_recordings(&self) -> Vec<(Subject, Vec<Subject>)> {
        self.selection
            .keys
            .iter()
            .filter_map(|key| {
                let rank = self.row_rank(key)?;
                let row = self.row_at(rank)?;
                let recordings = row
                    .entries()
                    .filter_map(|entry| match &entry.action {
                        EntryAction::Track(key, track) => Subject::new(key, track),
                        _ => None,
                    })
                    .collect();
                let entry = row.playback_entry(self.row_sources(), self.row_downloaded_filter());
                let EntryAction::Track(key, track) = &entry.action else {
                    return None;
                };
                Some((Subject::new(key, track)?, recordings))
            })
            .collect()
    }

    pub(super) fn selection_tracks(&self) -> Vec<(PlaylistKey, PlaylistTrack)> {
        self.selection
            .keys
            .iter()
            .filter_map(|key| self.selection_track_at(self.row_rank(key)?))
            .collect()
    }

    fn selection_track_at(&self, rank: usize) -> Option<(PlaylistKey, PlaylistTrack)> {
        let entry = self
            .row_at(rank)?
            .playback_entry(self.row_sources(), self.row_downloaded_filter());
        match &entry.action {
            EntryAction::Track(key, track) => Some((key.clone(), track.clone())),
            _ => None,
        }
    }
}

impl MainView {
    pub(in crate::ui) fn dismiss_library_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if self.music.collections.selection_clear() {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn selection_add_to_queue(&mut self, cx: &mut Context<Self>) {
        let tracks = self.music.collections.selection_tracks();
        let total = tracks.len();
        let playable: Vec<_> = tracks
            .iter()
            .filter(|(key, track)| can_resolve(key, track))
            .collect();
        let done = playable.len();
        if done > 0 {
            self.play_music_tracks(
                playable.iter().map(|(key, track)| (key.clone(), track)),
                PlaybackAction::Append,
                cx,
            );
        }
        self.selection_notice(
            "library.selection-queued",
            &[("done", &done), ("total", &total)],
            cx,
        );
    }

    pub(super) fn selection_save_favorites(&mut self, cx: &mut Context<Self>) {
        let selected = self.music.collections.selection_recordings();
        let total = selected.len();
        let defaults = self.like_defaults();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let cancelled = AtomicBool::new(false);
                    likes::save_selected(&store, &selected, &defaults, &cancelled)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(saved) => {
                        for change in saved.changes {
                            view.apply_library_like(change, cx);
                        }
                        if saved.failed.is_empty() {
                            view.selection_notice(
                                "library.selection-saved",
                                &[("done", &saved.done), ("total", &total)],
                                cx,
                            );
                        } else {
                            let providers = saved.failed.join(", ");
                            view.selection_notice(
                                "library.selection-saved-partial",
                                &[
                                    ("done", &saved.done),
                                    ("total", &total),
                                    ("providers", &providers),
                                ],
                                cx,
                            );
                        }
                    }
                    Err(error) => view.player.update(cx, |bar, cx| bar.show_notice(error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn selection_playlists_toggle(&mut self, cx: &mut Context<Self>) {
        let open = self.music.collections.selection_playlists_open;
        self.music.collections.selection_playlists_open = !open;
        if open {
            self.music.collections.selection_remote.cancel();
        } else {
            self.load_selection_playlists(cx);
        }
        cx.notify();
    }

    fn load_selection_playlists(&mut self, cx: &mut Context<Self>) {
        let recordings = self.music.collections.selection_queue_entries();
        let epoch = self.music.collections.selection_remote.begin();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    let cancelled = AtomicBool::new(false);
                    playlist_destinations::selection_choices(&recordings, &cancelled)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let remote = &mut view.music.collections.selection_remote;
                if remote.epoch != epoch {
                    return;
                }
                remote.loading = false;
                remote.choices = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn selection_add_to_remote_playlist(
        &mut self,
        target: playlist_destinations::BatchTarget,
        cx: &mut Context<Self>,
    ) {
        let total = target.total();
        self.music.collections.selection_playlists_open = false;
        self.music.collections.selection_remote.cancel();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || playlist_destinations::append_selected(&target))
                .await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    (0, Some(error)) => {
                        let notice =
                            crate::trf!("library.selection-playlist-failed", error = error);
                        view.player
                            .update(cx, |bar, cx| bar.show_notice(notice, cx));
                    }
                    (done, Some(error)) => view.selection_notice(
                        "library.selection-playlisted-partial",
                        &[("done", &done), ("total", &total), ("error", &error)],
                        cx,
                    ),
                    (done, None) => view.selection_notice(
                        "library.selection-playlisted",
                        &[("done", &done), ("total", &total)],
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn selection_add_to_playlist(&mut self, id: i64, cx: &mut Context<Self>) {
        let tracks = self.music.collections.selection_tracks();
        let total = tracks.len();
        self.music.collections.selection_playlists_open = false;
        self.music.collections.selection_remote.cancel();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::disk()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let mut done = 0;
                    for (_, track) in tracks {
                        if store
                            .set_manual_playlist_membership(id, &track, true)
                            .is_ok()
                        {
                            done += 1;
                        }
                    }
                    Ok::<_, String>(done)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(done) => {
                        view.refresh_local_playlists(cx);
                        view.selection_notice(
                            "library.selection-playlisted",
                            &[("done", &done), ("total", &total)],
                            cx,
                        );
                    }
                    Err(error) => view.player.update(cx, |bar, cx| bar.show_notice(error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selection_notice(
        &mut self,
        key: &str,
        arguments: &[(&str, &dyn std::fmt::Display)],
        cx: &mut Context<Self>,
    ) {
        let text = crate::localization::format_for(crate::localization::active(), key, arguments);
        self.player.update(cx, |bar, cx| bar.show_notice(text, cx));
        self.music.collections.selection_clear();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::library::{EntryId, Scope};

    fn key(id: &str) -> EntryKey {
        EntryKey(Scope::Local, EntryId::Source(id.to_owned()))
    }

    #[test]
    fn shift_click_extends_the_range_from_the_anchor() {
        let rows = [key("a"), key("b"), key("c"), key("d")];
        let row_key = |rank: usize| rows.get(rank).cloned();
        let mut selection = Selection::default();
        selection.toggle(rows[1].clone());
        let anchor = selection
            .anchor
            .as_ref()
            .and_then(|anchor| rows.iter().position(|row| row == anchor));
        let keys = range_from_anchor(anchor, 3, row_key);
        selection.extend(keys);
        assert_eq!(
            selection.keys.iter().collect::<Vec<_>>(),
            [&rows[1], &rows[2], &rows[3]]
        );
        assert_eq!(selection.anchor.as_ref(), Some(&rows[1]));
    }

    #[test]
    fn ctrl_click_toggles_and_a_plain_click_clears() {
        let mut selection = Selection::default();
        selection.toggle(key("a"));
        assert!(selection.contains(&key("a")));
        selection.toggle(key("a"));
        assert!(!selection.contains(&key("a")));
        selection.toggle(key("b"));
        selection.clear();
        assert_eq!(selection.len(), 0);
        assert!(selection.anchor.is_none());
    }

    #[test]
    fn a_new_projection_clears_the_selection() {
        let mut library = Library::default();
        library.selection.toggle(key("a"));
        library.install_projected_results(Default::default(), Default::default(), false);
        assert_eq!(library.selection_len(), 0);
    }

    #[test]
    fn filtering_clears_the_selection() {
        let mut library = Library::default();
        library.selection.toggle(key("a"));
        library.change_filters(|location| location.query = "query".into());
        assert_eq!(library.selection_len(), 0);
    }
}
