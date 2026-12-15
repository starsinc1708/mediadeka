#[cfg(feature = "capture")]
pub(super) mod acceptance;
pub(super) mod actions;
pub(super) mod artwork;
mod favorites;
mod folders;
mod hero;
mod labels;
mod loading;
mod local;
mod membership;
pub(super) mod navigation;
mod page;
pub(super) mod popup;
mod scrollbar;
mod selection;
mod snapshot;
mod spotify;
mod table;
pub(super) mod visibility;

use crate::{localization, tr, trf};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{cell::Cell, collections::HashMap};

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, ListAlignment, ListOffset, ListState, Pixels,
    Subscription, Task, px,
};
use guise::TextInput;

use crate::{
    appearance::PlaylistColumnWidths,
    playback::{QueueEntry, can_resolve},
    playlist::{Playlist, PlaylistKey, PlaylistTrack},
    providers::ProviderId,
    storage::LocalPlaylistSummary,
};

use super::{
    MainView,
    components::{overlay, search_input},
    connections::SourceFailure,
    workspace::{PlaylistLocation, Target},
};

pub(super) const SORT_TRIGGER_WIDTH: f32 = 132.;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Sort {
    #[default]
    Playlist,
    Title,
    Artist,
    Added,
}

impl Sort {
    pub(super) const ALL: [Self; 4] = [Self::Playlist, Self::Title, Self::Artist, Self::Added];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Playlist => tr!("playlist.order.playlist"),
            Self::Title => tr!("playlist.order.title"),
            Self::Artist => tr!("playlist.order.artist"),
            Self::Added => tr!("playlist.order.recent"),
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Playlist => "playlist",
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Added => "added",
        }
    }
}

enum Content {
    Loading,
    Partial {
        snapshot: Arc<snapshot::Snapshot>,
        total: Option<usize>,
    },
    Loaded(Arc<snapshot::Snapshot>),
    Error(SourceFailure),
}

fn matches_playlist_account(
    key: &PlaylistKey,
    provider: ProviderId,
    profile: Option<&str>,
) -> bool {
    matches!(key, PlaylistKey::Source { provider: owner, profile: id, .. }
        if *owner == provider && profile.is_none_or(|profile| id.as_deref().is_none_or(|id| id == profile)))
}

struct Request {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct OpenPlaylist {
    target: Target,
    content: Content,
    request: Option<Request>,
    refresh_error: Option<SourceFailure>,
    /// One slot per original occurrence. Sorting and filtering only change this projection.
    visible: Vec<usize>,
    selected: Option<usize>,
    visible_audio: bool,
}

impl OpenPlaylist {
    fn can_play_track(&self, track: &PlaylistTrack) -> bool {
        self.snapshot().and_then(|snapshot| snapshot.folder_online) != Some(false)
            && can_resolve(&self.target.key, track)
    }

    fn queue_entry(&self, index: usize) -> Option<QueueEntry> {
        let snapshot = self.snapshot()?;
        let track = snapshot.playlist.tracks.get(index)?;
        self.can_play_track(track).then(|| QueueEntry {
            playlist: self.target.key.clone(),
            playlist_revision: snapshot.revision,
            index,
            track: track.clone(),
            recommendations: Vec::new(),
        })
    }

    fn playlist(&self) -> Option<&Playlist> {
        self.snapshot().map(|snapshot| &snapshot.playlist)
    }

    fn snapshot(&self) -> Option<&Arc<snapshot::Snapshot>> {
        match &self.content {
            Content::Loaded(snapshot) | Content::Partial { snapshot, .. } => Some(snapshot),
            _ => None,
        }
    }

    fn complete_snapshot(&self) -> Option<&Arc<snapshot::Snapshot>> {
        if let Content::Loaded(snapshot) = &self.content {
            Some(snapshot)
        } else {
            None
        }
    }

    fn load_progress(&self) -> Option<String> {
        let Content::Partial { snapshot, total } = &self.content else {
            return None;
        };
        let locale = localization::active();
        let loaded = locale.integer(snapshot.playlist.tracks.len() as u64);
        Some(total.map_or_else(
            || loaded.clone(),
            |total| {
                trf!(
                    "playlist.loading-progress",
                    loaded,
                    total = locale.integer(total as u64)
                )
            },
        ))
    }

    fn duration(&self) -> Option<u64> {
        self.complete_snapshot()?.duration
    }

    fn project(
        &mut self,
        query: &str,
        playable_only: bool,
        sort: Sort,
        removed: Option<usize>,
        unavailable: Option<&[bool]>,
    ) {
        let (Content::Loaded(snapshot) | Content::Partial { snapshot, .. }) = &self.content else {
            return;
        };
        let tokens = &snapshot.tokens;
        let tracks = &snapshot.playlist.tracks;
        self.visible.clear();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let playable = |track: &PlaylistTrack| {
            snapshot.folder_online != Some(false) && can_resolve(&self.target.key, track)
        };
        self.visible
            .extend(tokens.iter().enumerate().filter_map(|(index, text)| {
                (removed != Some(index)
                    && (!playable_only
                        || (playable(&tracks[index])
                            && unavailable
                                .is_none_or(|missing| missing.get(index) == Some(&false))))
                    && terms.iter().all(|term| {
                        text.title.contains(term)
                            || text.artist.contains(term)
                            || text.album.contains(term)
                    }))
                .then_some(index)
            }));
        match sort {
            Sort::Playlist => {}
            Sort::Title => self
                .visible
                .sort_by(|&a, &b| tokens[a].title.cmp(&tokens[b].title)),
            Sort::Artist => self
                .visible
                .sort_by(|&a, &b| tokens[a].artist.cmp(&tokens[b].artist)),
            Sort::Added => self
                .visible
                .sort_by(|&a, &b| tracks[b].added.cmp(&tracks[a].added)),
        }
        self.visible_audio = if !playable_only && terms.is_empty() && removed.is_none() {
            snapshot.has_audio
        } else {
            snapshot.has_audio
                && self
                    .visible
                    .iter()
                    .any(|&index| can_resolve(&self.target.key, &tracks[index]))
        };
    }
}

struct FileFilter {
    snapshot: std::sync::Weak<snapshot::Snapshot>,
    unavailable: Option<Vec<bool>>,
    _task: Task<()>,
}

pub(super) struct PlaylistUi {
    pub(super) search: Entity<TextInput>,
    editor: Entity<TextInput>,
    list: ListState,
    row_focus: super::components::focus_rows::FocusRows<(usize, String)>,
    row_height: Pixels,
    open: Option<OpenPlaylist>,
    snapshots: snapshot::Cache,
    menu: Option<popup::Menu>,
    menu_focus: FocusHandle,
    import_focus: FocusHandle,
    sort_select: overlay::Select,
    query: String,
    // Row projections can replace the entire virtual list while its pinned
    // filter is focused. Keep the compact hero above the new first result.
    filter_anchor: Cell<Option<Pixels>>,
    /// A restored row position waits here until the playlist has data.
    pending_offset: Option<ListOffset>,
    pending_selection: Option<(usize, String)>,
    sort: Sort,
    playable_only: bool,
    file_filter: Option<FileFilter>,
    selection: selection::Selection,
    column_widths: PlaylistColumnWidths,
    column_widths_changed: bool,
    column_save: Option<Task<()>>,
    pub(in crate::ui) favorites: favorites::Marks,
    pub(in crate::ui) local: Vec<LocalPlaylistSummary>,
    local_task: Option<Task<()>>,
    folder_watch: Option<folders::FolderWatch>,
    import: Option<local::Import>,
    pending_local_edit: Option<local::PendingEdit>,
    edit: Option<actions::Edit>,
    edit_cancel_focus: FocusHandle,
    edit_return_focus: Option<FocusHandle>,
    local_busy: bool,
    track_playlist_writing: bool,
    spotify: spotify::Edits,
    notice: Option<String>,
    folder_notice: Option<String>,
    _search_subscription: Subscription,
}

impl MainView {
    /// The playlist row shown in the track tab, when one is selected.
    pub(in crate::ui) fn selected_playlist_track(
        &self,
    ) -> Option<(&PlaylistKey, Option<u64>, usize, &PlaylistTrack)> {
        let open = self.playlist.open.as_ref()?;
        let index = open.selected?;
        let snapshot = open.snapshot()?;
        let track = snapshot.playlist.tracks.get(index)?;
        Some((&open.target.key, snapshot.revision, index, track))
    }
}

impl PlaylistUi {
    pub(in crate::ui) fn restore_column_widths(&mut self, widths: PlaylistColumnWidths) {
        if !self.column_widths_changed {
            self.column_widths = widths;
        }
    }

    pub(in crate::ui) fn refresh_language(&self, cx: &mut Context<MainView>) {
        self.search.update(cx, |field, cx| {
            let label = tr!("playlist.search");
            field.set_labels(label, label, tr!("navigation.search"), cx);
        });
        self.editor.update(cx, |field, cx| {
            let label = tr!("playlist.name");
            field.set_labels(label, label, label, cx);
        });
        self.spotify.refresh_language(cx);
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.local_busy
            || self.track_playlist_writing
            || self.column_save.is_some()
            || self.spotify.writing()
    }

    pub(super) fn has_loaded_content(&self, target: &Target) -> bool {
        self.open.as_ref().is_some_and(|open| {
            open.target.key == target.key
                && match &open.content {
                    Content::Partial { .. } => !open.visible.is_empty(),
                    Content::Loaded(_) => true,
                    Content::Loading | Content::Error(_) => false,
                }
        })
    }

    pub(super) fn location(&self, cx: &App) -> PlaylistLocation {
        PlaylistLocation {
            query: self.search.read(cx).text(),
            offset: self.list.logical_scroll_top(),
            sort: self.sort,
            selection: self
                .open
                .as_ref()
                .and_then(|open| {
                    let index = open.selected?;
                    open.snapshot()?
                        .playlist
                        .tracks
                        .get(index)
                        .map(|track| (index, track.id.clone()))
                })
                .or_else(|| self.pending_selection.clone()),
        }
    }

    pub(super) fn new(cx: &mut Context<MainView>) -> Self {
        let search = cx.new(|cx| {
            search_input::editor("playlist-search", tr!("playlist.search"), 35, cx)
                .short_placeholder(tr!("navigation.search"))
        });
        let subscription = cx.observe(&search, |view, field, cx| {
            let query = field.read(cx).text().trim().to_lowercase();
            let ui = &mut view.playlist;
            if ui.query != query {
                ui.query = query;
                ui.project(true, cx);
                view.reset_list_prefetch(cx);
                cx.notify();
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(200.));
        Self {
            search,
            editor: cx.new(|cx| {
                TextInput::new(cx)
                    .id("playlist-name")
                    .placeholder(tr!("playlist.name"))
                    .accessible_name(tr!("playlist.name"))
                    .tab_order(26)
            }),
            list,
            row_focus: Default::default(),
            row_height: px(crate::appearance::TrackDensity::default().row_height()),
            open: None,
            snapshots: snapshot::Cache::default(),
            menu: None,
            menu_focus: cx.focus_handle(),
            import_focus: cx.focus_handle(),
            sort_select: overlay::Select::new(36, cx)
                .with_menu_width(235.)
                .with_trigger_width(SORT_TRIGGER_WIDTH),
            query: String::new(),
            filter_anchor: Cell::new(None),
            pending_offset: None,
            pending_selection: None,
            sort: Sort::default(),
            playable_only: false,
            file_filter: None,
            selection: Default::default(),
            column_widths: Default::default(),
            column_widths_changed: false,
            column_save: None,
            favorites: favorites::Marks::default(),
            local: Vec::new(),
            local_task: None,
            folder_watch: None,
            import: None,
            pending_local_edit: None,
            edit: None,
            edit_cancel_focus: cx.focus_handle(),
            edit_return_focus: None,
            local_busy: false,
            track_playlist_writing: false,
            spotify: spotify::Edits::new(cx),
            notice: None,
            folder_notice: None,
            _search_subscription: subscription,
        }
    }

    fn is_filtered(&self) -> bool {
        !self.query.is_empty() || self.playable_only
    }

    fn clear_filters(&mut self, cx: &mut Context<MainView>) {
        self.playable_only = false;
        self.query.clear();
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.project(true, cx);
    }

    fn refresh_file_filter(&mut self, cx: &mut Context<MainView>) {
        let local = self
            .open
            .as_ref()
            .filter(|open| self.playable_only && matches!(open.target.key, PlaylistKey::Local(_)));
        let Some(snapshot) = local.and_then(OpenPlaylist::snapshot) else {
            self.file_filter = None;
            return;
        };
        let source = Arc::downgrade(snapshot);
        if self
            .file_filter
            .as_ref()
            .is_some_and(|filter| filter.snapshot.ptr_eq(&source))
        {
            return;
        }
        let snapshot = snapshot.clone();
        let requested = source.clone();
        let task = cx.spawn(async move |view, cx| {
            let unavailable = crate::runtime::disk()
                .spawn(move || snapshot.unavailable_files())
                .await;
            let _ = view.update(cx, |view, cx| {
                if let Some(filter) = view
                    .playlist
                    .file_filter
                    .as_mut()
                    .filter(|filter| filter.snapshot.ptr_eq(&requested))
                {
                    filter.unavailable = Some(unavailable);
                    view.playlist.project(true, cx);
                    view.reset_list_prefetch(cx);
                    cx.notify();
                }
            });
        });
        self.file_filter = Some(FileFilter {
            snapshot: source,
            unavailable: None,
            _task: task,
        });
    }

    fn project(&mut self, preserve_hero_scroll: bool, cx: &mut Context<MainView>) {
        self.refresh_file_filter(cx);
        let removed = self
            .open
            .as_ref()
            .and_then(|open| self.projected_removed_track(open));
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let previous = self.list.logical_scroll_top();
        let unavailable = self
            .file_filter
            .as_ref()
            .map(|filter| filter.unavailable.as_deref().unwrap_or_default());
        open.project(
            &self.query,
            self.playable_only,
            self.sort,
            removed,
            unavailable,
        );
        self.selection.sync(open);
        let keys = open
            .playlist()
            .map(|data| {
                let mut next = HashMap::new();
                let occurrences = data
                    .tracks
                    .iter()
                    .map(|track| {
                        let occurrence = next.entry(track.id.as_str()).or_insert(0);
                        let value = *occurrence;
                        *occurrence += 1;
                        value
                    })
                    .collect::<Vec<_>>();
                open.visible
                    .iter()
                    .map(|&i| (occurrences[i], data.tracks[i].id.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.row_focus
            .sync(&self.list, keys, page::PREFIX_ROWS, 1, self.row_height, cx);
        let restored = self.pending_offset.filter(|offset| {
            open.complete_snapshot().is_some()
                || (open.snapshot().is_some()
                    && offset.item_ix < open.visible.len() + page::PREFIX_ROWS)
        });
        if let Some(offset) = restored {
            self.pending_offset = None;
            self.list.scroll_to(offset);
        } else if preserve_hero_scroll {
            if let Some(offset) = self.filter_anchor.get().filter(|_| previous.item_ix > 0) {
                self.list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: offset,
                });
            } else if previous.item_ix < page::PREFIX_ROWS {
                self.list.scroll_to(previous);
            }
        }
    }
}
