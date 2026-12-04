use std::collections::BTreeSet;

use gpui::Context;

use crate::{
    music::{
        library::{EntryAction, EntryKey, LikeChange},
        likes::{self, Subject},
    },
    playback::can_resolve,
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
        true
    }

    pub(super) fn selection_tracks(&self) -> Vec<(PlaylistKey, PlaylistTrack)> {
        let scopes = self.row_sources();
        let downloaded = self.row_downloaded_filter();
        self.selection
            .keys
            .iter()
            .filter_map(|key| {
                let rank = self.row_rank(key)?;
                let entry = self.row_at(rank)?.playback_entry(scopes, downloaded);
                match &entry.action {
                    EntryAction::Track(key, track) => Some((key.clone(), track.clone())),
                    _ => None,
                }
            })
            .collect()
    }
}

impl MainView {
    pub(super) fn selection_clear(&mut self, cx: &mut Context<Self>) {
        if self.music.collections.selection_clear() {
            cx.notify();
        }
    }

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
        self.selection_notice("library.selection-queued", done, total, cx);
    }

    pub(super) fn selection_save_favorites(&mut self, cx: &mut Context<Self>) {
        let tracks = self.music.collections.selection_tracks();
        let total = tracks.len();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || -> Result<(usize, Vec<LikeChange>), String> {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let cancelled = std::sync::atomic::AtomicBool::new(false);
                    let mut changes = Vec::new();
                    let mut done = 0;
                    for (key, track) in tracks {
                        let Some(subject) = Subject::new(&key, &track) else {
                            continue;
                        };
                        if let Ok(change) = likes::set_local(&store, &subject, true, &cancelled) {
                            done += 1;
                            changes.push(change);
                        }
                    }
                    Ok((done, changes))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok((done, changes)) => {
                        for change in changes {
                            view.apply_library_like(change, cx);
                        }
                        view.selection_notice("library.selection-saved", done, total, cx);
                    }
                    Err(error) => view.player.update(cx, |bar, cx| bar.show_notice(error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn selection_add_to_playlist(&mut self, id: i64, cx: &mut Context<Self>) {
        let tracks = self.music.collections.selection_tracks();
        let total = tracks.len();
        self.music.collections.selection_playlists_open = false;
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
                        view.selection_notice("library.selection-playlisted", done, total, cx);
                    }
                    Err(error) => view.player.update(cx, |bar, cx| bar.show_notice(error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selection_notice(&mut self, key: &str, done: usize, total: usize, cx: &mut Context<Self>) {
        let text = crate::localization::format_for(
            crate::localization::active(),
            key,
            &[("done", &done), ("total", &total)],
        );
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
