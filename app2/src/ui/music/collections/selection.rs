mod preview;

use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::AtomicBool},
};

use gpui::{Context, FocusHandle, Window};

use crate::{
    music::{
        library::{EntryAction, EntryKey, playlist_destinations},
        likes::{self, Subject},
    },
    playback::QueueEntry,
    playlist::{PlaylistKey, PlaylistTrack},
    storage::Store,
    ui::{MainView, workspace::Route},
};

use super::Library;

#[derive(Default)]
pub(super) struct Selection {
    rows: BTreeMap<EntryKey, SelectedTrack>,
    anchor: Option<EntryKey>,
    revision: Arc<()>,
}

struct SelectedTrack {
    rank: usize,
    primary: usize,
    recordings: Vec<(PlaylistKey, PlaylistTrack)>,
}

impl SelectedTrack {
    fn primary(&self) -> &(PlaylistKey, PlaylistTrack) {
        &self.recordings[self.primary]
    }
}

#[derive(Default)]
pub(super) struct Remote {
    preview: preview::Preview<(playlist_destinations::BatchTarget, FocusHandle)>,
    choice_focus: Vec<FocusHandle>,
    pub(super) loading: bool,
    pub(super) choices: Option<Result<playlist_destinations::BatchChoices, String>>,
}

impl Remote {
    pub(super) fn epoch(&self) -> u64 {
        self.preview.epoch()
    }

    pub(super) fn destination(
        &self,
    ) -> Option<(&playlist_destinations::BatchTarget, &FocusHandle)> {
        self.preview
            .selected()
            .map(|(target, focus)| (target, focus))
    }

    pub(super) fn choice_focus(&self, index: usize) -> Option<&FocusHandle> {
        self.choice_focus.get(index)
    }

    fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        self.loading = true;
        self.choices = None;
        self.choice_focus.clear();
        self.preview.begin()
    }

    pub(super) fn cancel(&mut self) {
        self.preview.cancel();
        self.loading = false;
        self.choices = None;
        self.choice_focus.clear();
    }
}

impl Selection {
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(super) fn contains(&self, key: &EntryKey) -> bool {
        self.rows.contains_key(key)
    }

    fn toggle(&mut self, (key, row): (EntryKey, SelectedTrack)) {
        self.revision = Arc::new(());
        if self.rows.remove(&key).is_none() {
            self.rows.insert(key.clone(), row);
        }
        self.anchor = Some(key);
    }

    fn extend(&mut self, rows: impl IntoIterator<Item = (EntryKey, SelectedTrack)>) {
        self.revision = Arc::new(());
        self.rows.extend(rows);
    }

    pub(super) fn clear(&mut self) {
        self.revision = Arc::new(());
        self.rows.clear();
        self.anchor = None;
    }
}

fn range_from_anchor<T>(
    anchor_rank: Option<usize>,
    rank: usize,
    row: impl Fn(usize) -> Option<T>,
) -> Vec<T> {
    let start = anchor_rank.unwrap_or(rank);
    let (from, to) = (start.min(rank), start.max(rank));
    (from..=to).filter_map(row).collect()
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
        if control {
            self.selection_toggle(rank);
        } else if shift {
            let Some(key) = self.row_key(rank) else {
                return;
            };
            let anchor_rank = self
                .selection
                .anchor
                .as_ref()
                .and_then(|anchor| self.row_rank(anchor));
            let rows = range_from_anchor(anchor_rank, rank, |index| self.selected_track(index));
            if self.selection.anchor.is_none() {
                self.selection.anchor = Some(key);
            }
            self.selection.extend(rows);
            self.dismiss_selection_destinations();
        } else {
            self.selection_clear();
        }
    }

    pub(super) fn selection_toggle(&mut self, rank: usize) {
        if let Some(selected) = self.selected_track(rank) {
            self.selection.toggle(selected);
            self.dismiss_selection_destinations();
        }
    }

    pub(super) fn selection_all_visible(&mut self, window: &Window) {
        let rows: Vec<_> = self
            .painted_track_ranks(window)
            .filter_map(|rank| self.selected_track(rank))
            .collect();
        if let Some((first, _)) = rows.first() {
            self.selection.anchor = Some(first.clone());
        }
        self.selection.extend(rows);
        self.dismiss_selection_destinations();
    }

    fn dismiss_selection_destinations(&mut self) {
        self.selection_playlists_open = false;
        self.selection_remote.cancel();
    }

    pub(super) fn selection_clear(&mut self) -> bool {
        let active = !self.selection.is_empty();
        self.selection.clear();
        self.dismiss_selection_destinations();
        active
    }

    fn selection_in_order(&self) -> Vec<&SelectedTrack> {
        let mut rows: Vec<_> = self.selection.rows.values().collect();
        rows.sort_unstable_by_key(|row| row.rank);
        rows
    }

    fn selection_queue_entries(&self) -> Vec<QueueEntry> {
        self.selection_tracks()
            .into_iter()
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
        self.selection_in_order()
            .into_iter()
            .filter_map(|row| {
                let (playlist, track) = row.primary();
                let subject = Subject::new(playlist, track)?;
                let recordings = row
                    .recordings
                    .iter()
                    .filter_map(|(key, track)| Subject::new(key, track))
                    .collect();
                Some((subject, recordings))
            })
            .collect()
    }

    pub(super) fn selection_tracks(&self) -> Vec<(PlaylistKey, PlaylistTrack)> {
        self.selection_in_order()
            .into_iter()
            .map(|row| row.primary().clone())
            .collect()
    }

    fn selected_track(&self, rank: usize) -> Option<(EntryKey, SelectedTrack)> {
        let row = self.row_at(rank)?;
        let key = self.row_key(rank)?;
        let primary = row.playback_entry(self.row_sources(), self.row_downloaded_filter());
        let mut recordings = Vec::new();
        let mut selected = None;
        for entry in row.entries() {
            if let EntryAction::Track(playlist, track) = &entry.action {
                if std::ptr::eq(entry, primary) {
                    selected = Some(recordings.len());
                }
                recordings.push((playlist.clone(), track.clone()));
            }
        }
        Some((
            key,
            SelectedTrack {
                rank,
                primary: selected?,
                recordings,
            },
        ))
    }
}

impl MainView {
    pub(in crate::ui) fn dismiss_library_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let library = &mut self.music.collections;
        if library.selection_playlists_open {
            let epoch = library.selection_remote.epoch();
            if library.selection_remote.preview.take(epoch).is_none() {
                library.dismiss_selection_destinations();
            }
            cx.notify();
            return true;
        }
        if self.music.collections.selection_clear() {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn selection_add_to_queue(&mut self, next: bool, cx: &mut Context<Self>) {
        let tracks = self.music.collections.selection_queue_entries();
        let total = tracks.len();
        let Some(done) = self.enqueue_tracks(tracks, next, cx) else {
            return;
        };
        self.selection_notice(
            "library.selection-queued",
            &[("done", &done), ("total", &total)],
            cx,
        );
        if done > 0 {
            self.music.collections.selection_clear();
        }
    }

    pub(super) fn selection_save_favorites(&mut self, cx: &mut Context<Self>) {
        let selected = self.music.collections.selection_recordings();
        let total = self.music.collections.selection_len();
        let token = self.library_selection_token();
        self.save_selected_favorites(
            selected,
            total,
            move |view, cx| view.finish_library_selection(&token, cx),
            cx,
        );
    }

    pub(in crate::ui) fn save_selected_favorites(
        &mut self,
        selected: Vec<(Subject, Vec<Subject>)>,
        total: usize,
        finish: impl FnOnce(&mut MainView, &mut Context<MainView>) + 'static,
        cx: &mut Context<Self>,
    ) {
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
                        if saved.done > 0 {
                            finish(view, cx);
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
        let (epoch, cancelled) = self.music.collections.selection_remote.begin();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || playlist_destinations::selection_choices(&recordings, &cancelled))
                .await;
            let _ = view.update(cx, |view, cx| {
                let remote = &mut view.music.collections.selection_remote;
                if !remote.preview.finish(epoch) {
                    return;
                }
                remote.loading = false;
                remote.choice_focus = result.as_ref().map_or_else(
                    |_| Vec::new(),
                    |choices| {
                        choices
                            .targets
                            .iter()
                            .map(|_| cx.focus_handle().tab_index(46).tab_stop(true))
                            .collect()
                    },
                );
                remote.choices = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn selection_choose_remote_playlist(
        &mut self,
        epoch: u64,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let remote = &mut self.music.collections.selection_remote;
        let target = remote
            .choices
            .as_ref()
            .and_then(|choices| choices.as_ref().ok())
            .and_then(|choices| choices.targets.get(index));
        if let Some((target, focus)) = target.zip(remote.choice_focus.get(index)) {
            remote
                .preview
                .choose(epoch, (target.clone(), focus.clone()));
            cx.notify();
        }
    }

    pub(super) fn selection_cancel_remote_playlist(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.music.collections.selection_remote.preview.take(epoch);
        cx.notify();
    }

    pub(super) fn selection_confirm_remote_playlist(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let Some((target, _)) = self.music.collections.selection_remote.preview.take(epoch) else {
            return;
        };
        let total = target.total();
        let token = self.library_selection_token();
        self.music.collections.selection_playlists_open = false;
        self.music.collections.selection_remote.cancel();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || playlist_destinations::append_selected(&target))
                .await;
            let _ = view.update(cx, |view, cx| {
                if result.0 > 0 {
                    view.finish_library_selection(&token, cx);
                }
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
        let token = self.library_selection_token();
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
                        if done > 0 {
                            view.finish_library_selection(&token, cx);
                        }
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

    fn library_selection_token(&self) -> (Route, Arc<()>) {
        (
            self.workspace.routes.current().clone(),
            self.music.collections.selection.revision.clone(),
        )
    }

    fn finish_library_selection(
        &mut self,
        (route, revision): &(Route, Arc<()>),
        cx: &mut Context<Self>,
    ) {
        if self.workspace.routes.current() == route
            && Arc::ptr_eq(&self.music.collections.selection.revision, revision)
        {
            self.music.collections.selection_clear();
            cx.notify();
        }
    }

    fn selection_notice(
        &mut self,
        key: &str,
        arguments: &[(&str, &dyn std::fmt::Display)],
        cx: &mut Context<Self>,
    ) {
        let text = crate::localization::format_for(crate::localization::active(), key, arguments);
        self.player.update(cx, |bar, cx| bar.show_notice(text, cx));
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

    fn selected(id: &str, rank: usize) -> (EntryKey, SelectedTrack) {
        (
            key(id),
            SelectedTrack {
                rank,
                primary: 0,
                recordings: vec![(
                    PlaylistKey::Local(1),
                    serde_json::from_value(serde_json::json!({
                        "id": id, "title": id, "artist": "Artist"
                    }))
                    .unwrap(),
                )],
            },
        )
    }

    #[test]
    fn shift_click_extends_the_range_from_the_anchor() {
        let rows = [key("a"), key("b"), key("c"), key("d")];
        let row_at = |rank: usize| ["a", "b", "c", "d"].get(rank).map(|id| selected(id, rank));
        let mut selection = Selection::default();
        selection.toggle(selected("b", 1));
        let anchor = selection
            .anchor
            .as_ref()
            .and_then(|anchor| rows.iter().position(|row| row == anchor));
        let keys = range_from_anchor(anchor, 3, row_at);
        selection.extend(keys);
        assert_eq!(
            selection.rows.keys().collect::<Vec<_>>(),
            [&rows[1], &rows[2], &rows[3]]
        );
        assert_eq!(selection.anchor.as_ref(), Some(&rows[1]));
    }

    #[test]
    fn ctrl_click_toggles_and_a_plain_click_clears() {
        let mut selection = Selection::default();
        selection.toggle(selected("a", 0));
        assert!(selection.contains(&key("a")));
        selection.toggle(selected("a", 0));
        assert!(!selection.contains(&key("a")));
        selection.toggle(selected("b", 1));
        selection.clear();
        assert_eq!(selection.len(), 0);
        assert!(selection.anchor.is_none());
    }

    #[test]
    fn a_new_projection_clears_the_selection() {
        let mut library = Library::default();
        library.selection.toggle(selected("a", 0));
        library.install_projected_results(Default::default(), Default::default(), false);
        assert_eq!(library.selection_len(), 0);
    }

    #[test]
    fn filtering_clears_the_selection() {
        let mut library = Library::default();
        library.selection.toggle(selected("a", 0));
        library.change_filters(|location| location.query = "query".into());
        assert_eq!(library.selection_len(), 0);
    }

    #[test]
    fn completed_bulk_write_keeps_a_new_selection() {
        let mut app = gpui::TestAppContext::single();
        let window = app.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(
                window,
                cx,
                false,
                Some(true),
                crate::appearance::Appearance::default(),
            )
        });
        window
            .update(&mut app, |view, _, cx| {
                let selection = &mut view.music.collections.selection;
                selection.toggle(selected("old", 0));
                let old = view.library_selection_token();
                let selection = &mut view.music.collections.selection;
                selection.clear();
                selection.toggle(selected("new", 1));
                view.finish_library_selection(&old, cx);
                assert!(view.music.collections.selection.contains(&key("new")));
                let current = view.library_selection_token();
                view.finish_library_selection(&current, cx);
                assert!(view.music.collections.selection.is_empty());
            })
            .unwrap();
    }
}
