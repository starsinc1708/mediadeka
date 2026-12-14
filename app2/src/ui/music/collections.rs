#[cfg(feature = "capture")]
mod acceptance;
mod cards;
mod filters;
mod group;
mod header;
mod library_pages;
mod list;
mod menu;
mod motion;
#[cfg(all(test, windows, feature = "capture"))]
mod native_refresh;
mod selection;
mod sync;
mod tracks;
pub(super) use tracks::TrackTable;
mod views;
pub(super) use menu::CollectionMenu;
pub(super) use views::CollectionViews;

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui::{App, Context, Task, Window};

use crate::{
    music::{
        ObjectKind,
        library::{
            CollectionUpdate, Entry, EntryAction, EntryId, EntryKey, LibraryGroup, LibraryResults,
            LikeChange, MatchLinks, Scope, load_collections, playlist_entry, read_local_library,
        },
        likes::LikeIdentity,
    },
    playback::{CollectionKey, CollectionPlan, QueueEntry},
    playlist::{PlaylistKey, PlaylistTrack},
    providers::{ProviderId, collections::CollectionKind},
    storage::Store,
    ui::{
        MainView,
        fluid_glass::PageAtmosphere,
        workspace::{
            LibraryLocation, LibraryScroll, LibraryTab, Page, PageState, SpaceKey, SpaceView,
            SpaceViewTicket,
        },
    },
};

use super::run_job;

pub(super) const LIBRARY_FILTER_ORDER: isize = 31;

pub(super) struct Source {
    pub(super) entries: Arc<[Entry]>,
}

#[derive(Default)]
pub(super) struct Library {
    pub(super) sources: BTreeMap<ProviderId, Source>,
    local: Arc<[Entry]>,
    matches: MatchLinks,
    changes: BTreeMap<EntryKey, Option<Arc<[Entry]>>>,
    downloads: HashSet<LikeIdentity>,
    download_refresh: Option<Task<()>>,
    folder_refresh: Option<Task<()>>,
    local_read: u64,
    results: LibraryResults,
    errors: BTreeMap<ProviderId, (String, bool)>,
    error: Option<String>,
    location: LibraryLocation,
    filters_open: bool,
    list: list::LibraryList,
    library_pages: Option<library_pages::LibraryPages>,
    selection: selection::Selection,
    selection_playlists_open: bool,
    selection_remote: selection::Remote,
    sync: sync::Sync,
    sync_clear: Option<Task<()>>,
    space_generation: u64,
    space_ready: bool,
    space_restore: Option<Task<()>>,
    space_scroll: BTreeMap<SpaceKey, LibraryScroll>,
}

impl LibraryTab {
    fn kind(self) -> CollectionKind {
        match self {
            Self::Tracks => CollectionKind::Liked,
            Self::Albums => CollectionKind::Albums,
            Self::Artists => CollectionKind::Artists,
            Self::Playlists => CollectionKind::Playlists,
        }
    }
}

impl Library {
    fn group_artwork(&self) -> Option<&str> {
        self.row_at(0)?.entry(self.row_sources()).artwork.as_deref()
    }

    fn narrows_results(&self) -> bool {
        !self.location.query.trim().is_empty()
            || self.location.downloaded
            || self.location.group.is_some()
    }

    fn shows_filter_controls(&self) -> bool {
        self.results.unfiltered > 0
            || self.narrows_results()
            || self.location.sort != crate::music::library::LibrarySort::default()
    }

    fn acknowledge_changes(&mut self, scope: &Scope, entries: &[Entry]) -> bool {
        if !self.changes.keys().any(|key| &key.0 == scope) {
            return false;
        }
        let count = self.changes.len();
        let marks: std::collections::HashMap<_, _> = entries
            .iter()
            .map(|entry| (&entry.key, entry.liked))
            .collect();
        self.changes.retain(|key, change| {
            if &key.0 != scope {
                return true;
            }
            let actual = marks.get(key).copied();
            let expected = change.as_ref().map(|changed| changed[0].liked);
            actual != expected
        });
        self.changes.len() != count
    }

    fn local_album_plan(&self, selected: &PlaylistTrack) -> Option<(CollectionPlan, usize)> {
        let group @ LibraryGroup::Album { title, artist } = self.location.group.as_ref()? else {
            return None;
        };
        let entries: Vec<_> = self
            .local
            .iter()
            .filter_map(|entry| match &entry.action {
                EntryAction::Track(key @ PlaylistKey::Local(_), track)
                    if entry.downloaded && group.contains(track) =>
                {
                    Some((key, track))
                }
                _ => None,
            })
            .enumerate()
            .map(|(index, (playlist, track))| QueueEntry {
                playlist: playlist.clone(),
                playlist_revision: None,
                recommendations: Vec::new(),
                index,
                track: track.clone(),
            })
            .collect();
        let start = entries
            .iter()
            .position(|entry| entry.track.id == selected.id)?;
        let album = CollectionKey::LocalAlbum {
            title: title.clone(),
            artist: artist.clone(),
        };
        Some((
            CollectionPlan::from_entries(album, title.clone(), None, entries),
            start,
        ))
    }
}

impl MainView {
    pub(super) fn filter_library(&mut self, query: String, cx: &mut Context<Self>) {
        if self.music.collections.location.query != query {
            self.change_library_filters(|location| location.query = query, cx);
        }
    }
    pub(in crate::ui) fn fluid_local_group_exposure(&self) -> Option<f32> {
        use crate::ui::fluid_glass::tokens::atmosphere;
        match self.music.collections.location.group.as_ref()? {
            LibraryGroup::Album { .. } => Some(atmosphere::ALBUM),
            LibraryGroup::Artist(_) => Some(atmosphere::ARTIST),
        }
    }

    pub(in crate::ui) fn local_group_atmosphere(&self) -> Option<PageAtmosphere<'_>> {
        let library = &self.music.collections;
        match library.location.group.as_ref()? {
            LibraryGroup::Album { title, artist } => Some(PageAtmosphere::local(
                ObjectKind::Album,
                &[title, artist],
                library.group_artwork(),
            )),
            LibraryGroup::Artist(name) => {
                Some(PageAtmosphere::local(ObjectKind::Artist, &[name], None))
            }
        }
    }

    pub(in crate::ui) fn library_location(&self, cx: &App) -> LibraryLocation {
        let library = &self.music.collections;
        LibraryLocation {
            query: if self.music_page() == Page::SmartPlaylist {
                String::new()
            } else {
                self.music.filter.read(cx).text()
            },
            scroll: library.scroll(),
            ready: library.space_ready,
            ..library.location.clone()
        }
    }

    pub(super) fn restore_library(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        let mut location = match self.workspace.routes.state() {
            PageState::Library(location) => location.clone(),
            _ => LibraryLocation::default(),
        };
        if location.sources.is_empty()
            && let Some(selection) = self.take_restored_space_selection()
        {
            location.sources = selection.to_sources();
            location.ready = false;
        }
        location.retain_current_sources(|scope| match scope {
            Scope::Local => true,
            Scope::Provider { provider, profile } => {
                self.library_profile_is_current(*provider, profile)
            }
        });
        self.music.filter.update(cx, |field, cx| {
            field.set_text(&location.query, cx);
            field.set_placeholder(crate::tr!("library.search"), cx);
        });
        self.music.collections.init(location, cx);
        self.music.collections.space_ready = self.music.collections.location.ready;
        self.music.collections.library_pages = Some(Default::default());
        if !self.music.collections.space_ready {
            self.request_space_view_restore(tab, cx);
        }
        if let Some(kind) = tab.collection_kind() {
            self.music.collection_views.load(kind, cx);
        }
        self.load_music_collections(tab, cx);
        self.sync_library_local_playlists(cx);
    }

    pub(in crate::ui) fn open_local_tracks(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Tracks, window, cx);
        if self.is_tracks_table() && self.music.collections.location.sources != [Scope::Local] {
            self.change_library_filters(|location| location.sources = vec![Scope::Local], cx);
        }
    }

    pub(in crate::ui) fn space_view_ready(&self) -> bool {
        self.music.collections.space_ready
    }

    pub(super) fn remember_space_scroll(&mut self, key: SpaceKey, scroll: LibraryScroll) {
        self.music.collections.space_scroll.insert(key, scroll);
    }

    pub(super) fn restore_space_scroll(&mut self, key: &SpaceKey) -> bool {
        let scroll = self
            .music
            .collections
            .space_scroll
            .get(key)
            .cloned()
            .unwrap_or_default();
        let remembered = self.music.collections.space_scroll.contains_key(key);
        self.music.collections.location.scroll = scroll.clone();
        self.music.collections.set_pending_scroll(scroll);
        remembered
    }

    pub(in crate::ui) fn request_space_view_restore(
        &mut self,
        tab: LibraryTab,
        cx: &mut Context<Self>,
    ) {
        let key = SpaceKey::from_sources(&self.music.collections.location.sources);
        let generation = self.music.collections.space_generation.wrapping_add(1);
        self.music.collections.space_generation = generation;
        self.music.collections.space_restore = None;
        if let Some(saved) = self.pending_space_view(&key, tab) {
            self.set_space_view(saved, cx);
            self.music.collections.space_ready = true;
            return;
        }
        self.set_space_view(SpaceView::default(), cx);
        let ticket = SpaceViewTicket {
            generation,
            tab,
            key: key.clone(),
        };
        let tab_id = tab.id();
        self.music.collections.space_restore = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    store.space_view(key.kind, &key.provider, &key.profile_id, tab_id)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if let Ok(saved) = result {
                    view.finish_space_view_restore(ticket, saved, cx);
                }
            });
        }));
    }

    fn finish_space_view_restore(
        &mut self,
        ticket: SpaceViewTicket,
        saved: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let key = SpaceKey::from_sources(&self.music.collections.location.sources);
        let Some(tab) = self.music_page().library_tab() else {
            return;
        };
        if !ticket.is_current(self.music.collections.space_generation, tab, &key)
            || !self.space_key_connected(&key)
        {
            return;
        }
        self.music.collections.space_ready = true;
        if let Some(saved) = SpaceView::decode(saved) {
            self.set_space_view(saved, cx);
            self.rebuild_active_library(cx);
            self.reset_list_prefetch(cx);
            cx.notify();
        }
    }

    fn set_space_view(&mut self, saved: SpaceView, cx: &mut Context<Self>) {
        saved.apply(&mut self.music.collections.location);
        let query = &self.music.collections.location.query;
        self.music
            .filter
            .update(cx, |field, cx| field.set_text(query, cx));
    }

    pub(in crate::ui) fn open_smart_collection(&mut self, cx: &mut Context<Self>) {
        let location = match self.workspace.routes.state() {
            PageState::Library(location) => location.clone(),
            _ => Default::default(),
        };
        self.music.collections.init(location, cx);
        self.music.collections.space_ready = self.music.collections.location.ready;
        self.music.collections.library_pages = Some(Default::default());
        self.load_music_collections(LibraryTab::Tracks, cx);
        self.rebuild_active_library(cx);
    }

    pub(in crate::ui) fn rebuild_smart_collection(&mut self, cx: &mut Context<Self>) {
        if self.smart_playlist().is_some() {
            self.rebuild_active_library(cx);
        }
    }

    pub(in crate::ui) fn reset_smart_collection(&mut self, cx: &mut Context<Self>) {
        self.schedule_smart_expiry(None, cx);
        if self.music.collections.revoke_library_projection() {
            self.reset_list_prefetch(cx);
            self.dismiss_library_track_menu(cx);
        }
        self.rebuild_smart_collection(cx);
        cx.notify();
    }

    pub(in crate::ui) fn refresh_smart_accounts(&mut self, cx: &mut Context<Self>) {
        if self.music_page() != Page::SmartPlaylist || self.smart_playlist().is_none() {
            return;
        }
        let current: Vec<_> = self
            .state
            .home_view()
            .into_iter()
            .flat_map(|(home, _)| &home.accounts)
            .map(|account| (account.provider, account.profile.id.clone()))
            .collect();
        let library = &mut self.music.collections;
        let active = |scope: &Scope| match scope {
            Scope::Local => true,
            Scope::Provider { provider, profile } => current
                .iter()
                .any(|(id, name)| provider == id && profile == name),
        };
        library
            .sources
            .retain(|_, source| source.entries.iter().all(|entry| active(&entry.key.0)));
        library.changes.retain(|key, _| active(&key.0));
        self.refresh_library(cx);
        self.reset_smart_collection(cx);
    }

    pub(in crate::ui) fn invalidate_smart_account(
        &mut self,
        provider: ProviderId,
        profile: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.music_page() != Page::SmartPlaylist || self.smart_playlist().is_none() {
            return;
        }
        let library = &mut self.music.collections;
        let revoked = |scope: &Scope| {
            matches!(
                scope,
                Scope::Provider { provider: id, profile: name }
                    if *id == provider && profile.is_none_or(|profile| profile == name)
            )
        };
        if library.sources.get(&provider).is_some_and(|source| {
            profile.is_none() || source.entries.iter().any(|entry| revoked(&entry.key.0))
        }) {
            library.sources.remove(&provider);
        }
        library.changes.retain(|key, _| !revoked(&key.0));
        self.reset_smart_collection(cx);
    }

    fn active_collection_tab(&self) -> Option<LibraryTab> {
        if self.smart_playlist().is_some() {
            Some(LibraryTab::Tracks)
        } else {
            self.music_page().library_tab()
        }
    }

    pub(in crate::ui) fn refresh_library(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_collection_tab() {
            if self.smart_playlist().is_some() {
                self.rebuild_active_library(cx);
            }
            self.music.request = None;
            self.load_music_collections(tab, cx);
        }
    }

    pub(in crate::ui) fn refresh_local_folder_library(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self
            .active_collection_tab()
            .filter(|tab| *tab != LibraryTab::Playlists)
        else {
            return;
        };
        let library = &mut self.music.collections;
        library.local_read += 1;
        let read = library.local_read;
        let selection = self.workspace.routes.selection().0;
        library.folder_refresh = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || read_local_library(&Store::open_default()?, tab.kind()))
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.workspace.routes.selection().0 != selection
                    || view.active_collection_tab() != Some(tab)
                    || view.music.collections.local_read != read
                {
                    return;
                }
                match result {
                    Ok(entries) => {
                        if view.receive_library_update(tab, CollectionUpdate::Local(entries), cx) {
                            view.rebuild_active_library(cx);
                        }
                    }
                    Err(error) => view.music.collections.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn apply_library_like(&mut self, change: LikeChange, cx: &mut Context<Self>) {
        if self.active_collection_tab() != Some(LibraryTab::Tracks)
            || matches!(&change.key.0, Scope::Provider { provider, profile }
                if !self.library_profile_is_current(*provider, profile))
        {
            return;
        }
        let library = &mut self.music.collections;
        if let Some(link) = change.link
            && !library.matches.choices.contains(&link)
        {
            library.matches.choices.push(link);
        }
        library
            .changes
            .insert(change.key, change.entry.map(|entry| Arc::from([entry])));
        self.rebuild_active_library(cx);
    }

    pub(in crate::ui) fn remove_unlisted_library_row(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
    ) {
        if self.active_collection_tab() != Some(LibraryTab::Tracks) {
            return;
        }
        let library = &mut self.music.collections;
        library
            .changes
            .insert(EntryKey(Scope::Local, EntryId::Source(path)), None);
        if self.smart_playlist().is_some() {
            self.reset_smart_collection(cx);
        } else if self.music.collections.revoke_library_projection() {
            self.reset_list_prefetch(cx);
            self.dismiss_library_track_menu(cx);
        }
    }

    pub(in crate::ui) fn refresh_library_downloads(&mut self, cx: &mut Context<Self>) {
        if self.active_collection_tab() != Some(LibraryTab::Tracks) {
            return;
        }
        if self
            .smart_playlist()
            .is_some_and(|playlist| playlist.rules.offline_only)
        {
            self.rebuild_active_library(cx);
            return;
        }
        self.music.collections.download_refresh = Some(cx.spawn(async |view, cx| {
            let downloaded = crate::runtime::database()
                .spawn(move || Store::open_default()?.cached_recordings())
                .await;
            let _ = view.update(cx, |view, cx| {
                let library = &mut view.music.collections;
                library.download_refresh = None;
                match downloaded {
                    Ok(downloaded) if library.downloads != downloaded => {
                        library.downloads = downloaded;
                        view.rebuild_active_library(cx);
                    }
                    Ok(_) => {}
                    Err(error) => library.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn sync_library_local_playlists(&mut self, cx: &mut Context<Self>) {
        if self.music_page() == Page::Playlists {
            self.music.collections.local = self.playlist.local.iter().map(playlist_entry).collect();
            self.rebuild_active_library(cx);
            cx.notify();
        }
    }

    fn load_music_collections(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        if self.music.request.is_some() {
            return;
        }
        let library = &mut self.music.collections;
        library.error = None;
        library.sync.begin();
        library.sync_clear = None;
        let rebuild = library.retry_library_projection();
        library.folder_refresh = None;
        library.local_read += 1;
        let read = library.local_read;
        self.music.request = Some(run_job(
            cx,
            move |cancelled, tx| {
                load_collections(tab.kind(), cancelled, |update| {
                    let _ = tx.try_send(update);
                })
                .map_err(|error| error.to_string())
            },
            move |view, update, cx| {
                if matches!(&update, CollectionUpdate::Local(_))
                    && view.music.collections.local_read != read
                {
                    return;
                }
                if view.receive_library_update(tab, update, cx) {
                    view.rebuild_active_library(cx);
                }
                cx.notify();
            },
            |view, result, cx| {
                let library = &mut view.music.collections;
                if let Err(error) = result {
                    library.error = Some(error);
                }
                let settled = library.error.is_none() && library.errors.is_empty();
                if library.sync.complete() && settled {
                    library.sync_clear = Some(cx.spawn(async move |view, cx| {
                        cx.background_executor().timer(Duration::from_secs(4)).await;
                        let _ = view.update(cx, |view, cx| {
                            view.music.collections.sync.clear();
                            cx.notify();
                        });
                    }));
                }
                library.finish_position();
                view.request_library_window(cx);
            },
        ));
        if rebuild {
            self.rebuild_active_library(cx);
        }
        cx.notify();
    }

    fn receive_library_update(
        &mut self,
        tab: LibraryTab,
        update: CollectionUpdate,
        cx: &mut Context<Self>,
    ) -> bool {
        match update {
            CollectionUpdate::Local(local) if tab != LibraryTab::Playlists => {
                let library = &mut self.music.collections;
                let acknowledged = library.acknowledge_changes(&Scope::Local, &local);
                let changed = library.local.as_ref() != local.as_slice();
                if changed {
                    library.local = local.into();
                }
                changed || acknowledged
            }
            CollectionUpdate::Local(_) => false,
            CollectionUpdate::Links(mut links) => {
                let library = &mut self.music.collections;
                if !library.changes.is_empty() {
                    for choice in &library.matches.choices {
                        if !links.choices.contains(choice) {
                            links.choices.push(choice.clone());
                        }
                    }
                }
                let changed = library.matches != links;
                library.matches = links;
                changed
            }
            CollectionUpdate::Downloads(downloads) => {
                let smart_offline = self
                    .smart_playlist()
                    .is_some_and(|playlist| playlist.rules.offline_only);
                let library = &mut self.music.collections;
                let changed = library.downloads != downloads;
                library.downloads = downloads;
                changed || smart_offline
            }
            CollectionUpdate::Progress { done, total } => {
                self.music.collections.sync.progress(done, total);
                false
            }
            CollectionUpdate::Issue(message) => {
                self.music.collections.error = Some(message);
                false
            }
            CollectionUpdate::Data {
                provider,
                profile,
                entries,
            } if self.library_profile_is_current(provider, &profile) => {
                let library = &mut self.music.collections;
                library.errors.remove(&provider);
                let acknowledged =
                    library.acknowledge_changes(&Scope::Provider { provider, profile }, &entries);
                if library
                    .sources
                    .get(&provider)
                    .is_some_and(|source| source.entries == entries)
                {
                    return acknowledged;
                }
                library.sources.insert(provider, Source { entries });
                true
            }
            CollectionUpdate::Error {
                provider,
                profile,
                message,
                hide,
            } if self.library_profile_is_current(provider, &profile) => {
                let library = &mut self.music.collections;
                library.errors.insert(provider, (message, hide));
                if hide {
                    let removed = library.sources.remove(&provider).is_some();
                    library
                        .changes
                        .retain(|key, _| key.0.provider() != Some(provider));
                    let revoked = Scope::Provider {
                        provider,
                        profile: profile.clone(),
                    };
                    let count = library.location.sources.len();
                    library.location.sources.retain(|scope| *scope != revoked);
                    let selected = library.location.sources.len() != count;
                    if (removed || selected) && library.revoke_library_projection() {
                        self.reset_list_prefetch(cx);
                        self.dismiss_library_track_menu(cx);
                    }
                    self.forget_account_playlists(provider, Some(&profile), cx);
                }
                hide
            }
            _ => false,
        }
    }

    fn library_profile_is_current(&self, provider: ProviderId, profile: &str) -> bool {
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts
                .iter()
                .any(|account| account.provider == provider && account.profile.id == profile)
        })
    }

    pub(in crate::ui) fn reveal_library_filter(&mut self) -> bool {
        let tracks = self.is_tracks_table();
        let library = &mut self.music.collections;
        if !tracks && !library.shows_filter_controls() {
            return false;
        }
        library.filters_open = true;
        library.reveal();
        true
    }

    pub(in crate::ui) fn current_library_group(&self) -> Option<&LibraryGroup> {
        (self.music_page() == Page::Tracks)
            .then_some(self.music.collections.location.group.as_ref())
            .flatten()
    }

    pub(in crate::ui) fn open_library_group(
        &mut self,
        group: LibraryGroup,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_music_page(Page::Tracks, window, cx);
        self.change_library_view(
            |location| location.sources = vec![Scope::Local],
            Some(SpaceView {
                group: Some(group),
                ..SpaceView::default()
            }),
            cx,
        );
    }

    pub(in crate::ui) fn discard_disconnected_library_view(
        &mut self,
        key: &SpaceKey,
        cx: &mut Context<Self>,
    ) {
        if self.music_page().library_tab().is_some()
            && &SpaceKey::from_sources(&self.music.collections.location.sources) == key
        {
            self.change_library_filters(|location| location.sources.clear(), cx);
        }
        self.music.collections.space_scroll.remove(key);
    }

    fn play_local_album_track(&mut self, selected: &PlaylistTrack, cx: &mut Context<Self>) -> bool {
        let Some((plan, start)) = self.music.collections.local_album_plan(selected) else {
            return false;
        };
        self.ensure_playlist_favorites(&plan.entries[start].playlist, cx);
        let entries = plan.entries.clone();
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| {
                playback.play_collection(entries, start, Arc::new(plan))
            });
        });
        true
    }
}
