use std::{sync::Arc, time::Instant};

use gpui::{
    App, Context, FocusHandle, IntoElement, Pixels, Role, SharedString, Window, div, prelude::*, px,
};
use guise::{Button, IconName, Variant};

use crate::{
    model::{
        PublicLink,
        reference::{yandex_track_id, yandex_valid_track_id},
    },
    music::{
        ObjectKind, ObjectRef, ScopedPage, SearchInput,
        independent::{CatalogHit, CatalogSearch},
        library::{Entry, EntryAction, EntryKey, Scope, SearchSources},
        search_cache::SearchBatch,
        search_identity::{PublicEvidence, SearchGroups},
    },
    playback::{QueueEntry, can_resolve},
    providers::{HomeItem, ProviderError, ProviderId},
    ui::{
        MainView,
        components::{
            Activate,
            content_state::{error_state, loading_state, refresh_indicator},
            section_tab, track_row,
        },
        design_system::controls::ControlVariant,
        fluid_glass::tokens,
        playlist::{navigation::Destination, popup::MenuKind},
        workspace::{MusicTarget, Page, PageState, Route, SearchLocation, SearchResultKey, Target},
    },
};

use super::{
    FIRST_RESULT_TAB_INDEX, PlaybackAction, SEARCH_COVER, SearchArtwork, SearchRowStyle,
    detail::{object_entry, playlist_key},
    heading,
    prefetch::entry_target,
    row, run_scheduled_job, status,
};

mod dispatch;
#[cfg(all(test, windows, feature = "capture"))]
mod native_soundcloud;

pub(in crate::ui) type SearchSession = Option<(ProviderId, String)>;

pub(super) struct Search {
    arriving: Option<(ObjectKind, String, SearchLocation)>,
    return_focus: Option<SearchResultKey>,
    active_sources: SearchSources,
    kind: ObjectKind,
    independent: Vec<PublicRow>,
    partial_sources: bool,
    results_expired: bool,
    independent_scope: bool,
    candidates: Vec<ResultRow>,
    saved: Vec<SavedRow>,
    groups: Option<SearchGroups>,
    representatives: Vec<usize>,
    direct: Option<(ObjectRef, String)>,
    unresolved: Option<UnresolvedLink>,
    failed: bool,
    submitted: bool,
    next_tab: isize,
}

struct PublicRow {
    hit: CatalogHit,
    evidence: PublicEvidence,
    focus: FocusHandle,
    native: Option<SearchResultKey>,
}

fn saved_file_present(entry: &Entry) -> bool {
    !matches!(&entry.action, EntryAction::Track(crate::playlist::PlaylistKey::Local(_), track) if matches!(track.media, Some(crate::playlist::Media::File(_))))
        || entry.downloaded
}

fn has_link(hit: &CatalogHit, link: &PublicLink) -> bool {
    std::iter::once(&hit.link)
        .chain(&hit.sources)
        .any(|l| l.same_address(link))
}

impl PublicRow {
    fn overlaps(&self, hit: &CatalogHit) -> bool {
        std::iter::once(&hit.link)
            .chain(&hit.sources)
            .any(|l| has_link(&self.hit, l))
    }
}

struct UnresolvedLink {
    provider: ProviderId,
    url: String,
    error: ProviderError,
}

struct ResultRow {
    candidate: ScopedPage,
    focus: FocusHandle,
}

struct SavedRow {
    entry: Arc<Entry>,
    focus: FocusHandle,
    object: Option<ObjectRef>,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            arriving: None,
            return_focus: None,
            active_sources: SearchSources::Only(vec![Scope::Local]),
            kind: ObjectKind::Track,
            independent: Vec::new(),
            independent_scope: false,
            partial_sources: false,
            results_expired: false,
            candidates: Vec::new(),
            saved: Vec::new(),
            groups: None,
            representatives: Vec::new(),
            direct: None,
            unresolved: None,
            failed: false,
            submitted: false,
            next_tab: super::FIRST_RESULT_TAB_INDEX,
        }
    }
}

impl Search {
    pub(super) fn expire_public_hits(&mut self) {
        let before = self.independent.len();
        self.independent
            .retain(|row| !super::public_catalog::limited_hit(&row.hit));
        if self.independent.len() != before {
            self.results_expired = true;
        }
    }

    pub(super) fn clear_results(&mut self) {
        let arriving = self.arriving.take();
        *self = Self {
            arriving,
            ..Self::default()
        };
    }

    fn append(&mut self, pages: impl IntoIterator<Item = ScopedPage>, cx: &App) {
        for candidate in pages {
            if self.saved.iter().any(|saved| saved.matches(&candidate)) {
                continue;
            }
            if let Some(row) = self
                .candidates
                .iter_mut()
                .find(|row| same_result(&row.candidate, &candidate))
            {
                row.candidate = candidate;
            } else {
                let focus = self.row_focus(cx);
                self.candidates.push(ResultRow { candidate, focus });
            }
        }
    }

    fn accept_batch(&mut self, batch: SearchBatch, cx: &App) {
        if batch.complete {
            self.candidates.retain(|row| {
                let candidate = &row.candidate;
                candidate.page.reference.provider != batch.provider
                    || candidate.profile.as_deref() != Some(batch.profile.as_str())
                    || batch.pages.iter().any(|page| same_result(candidate, page))
            });
        }
        self.append(batch.pages.iter().cloned(), cx);
    }

    fn candidate(&self, wanted: &ScopedPage) -> Option<&ScopedPage> {
        self.candidates
            .iter()
            .find(|row| same_result(&row.candidate, wanted))
            .map(|row| &row.candidate)
    }

    fn saved_entry(&self, key: &EntryKey) -> Option<Arc<Entry>> {
        self.saved
            .iter()
            .find(|row| &row.entry.key == key)
            .map(|row| Arc::clone(&row.entry))
    }

    fn append_saved(&mut self, entries: Vec<Arc<Entry>>, cx: &App) {
        for entry in entries {
            let object = entry.object();
            let index = self.saved.iter().position(|row| row.entry.key == entry.key);
            let focus = match index {
                Some(index) => self.saved[index].focus.clone(),
                None => self.row_focus(cx),
            };
            let row = SavedRow {
                entry,
                focus,
                object,
            };
            self.candidates
                .retain(|candidate| !row.matches(&candidate.candidate));
            if let Some(index) = index {
                self.saved[index] = row;
            } else {
                self.saved.push(row);
            }
        }
    }

    fn public_focus(&self, link: &PublicLink) -> Option<FocusHandle> {
        let row = self.independent.iter().find(|r| has_link(&r.hit, link))?;
        match &row.native {
            Some(SearchResultKey::Saved(key)) => self
                .saved
                .iter()
                .find(|s| &s.entry.key == key)
                .map(|s| s.focus.clone()),
            Some(SearchResultKey::Catalog(object, profile)) => self
                .candidates
                .iter()
                .find(|s| &s.candidate.page.reference == object && &s.candidate.profile == profile)
                .map(|s| s.focus.clone()),
            _ => Some(row.focus.clone()),
        }
    }

    fn visible_saved(&self) -> impl Iterator<Item = (usize, &SavedRow)> {
        self.saved
            .iter()
            .enumerate()
            .filter(|(i, _)| self.representative(*i) == *i)
    }

    fn visible_candidates(&self) -> impl Iterator<Item = (usize, &ResultRow)> {
        self.candidates
            .iter()
            .enumerate()
            .filter(|(i, _)| self.representative(self.saved.len() + *i) == self.saved.len() + *i)
    }

    fn native_focus(&self, index: usize) -> Option<FocusHandle> {
        let index = self.representative(index);
        if let Some(row) = self.saved.get(index) {
            Some(row.focus.clone())
        } else {
            self.candidates
                .get(index - self.saved.len())
                .map(|r| r.focus.clone())
        }
    }

    fn project_native(&mut self, focused: Option<&FocusHandle>) {
        let Some(groups) = &self.groups else { return };
        let saved = self.saved.iter().map(|row| {
            let ready = saved_file_present(&row.entry)
                && match &row.entry.action {
                    EntryAction::Track(key, track) => can_resolve(key, track),
                    _ => true,
                };
            (
                groups.entry(&row.entry),
                row.entry.title.clone(),
                ready,
                &row.focus,
            )
        });
        let candidates = self.candidates.iter().map(|row| {
            let page = &row.candidate.page;
            let ready = page.reference.kind != ObjectKind::Track
                || page
                    .tracks
                    .first()
                    .is_some_and(|track| can_resolve(&playlist_key(&row.candidate), track));
            (
                groups.object(page.reference.clone()),
                crate::model::qualified_track_title(&page.title, page.version.as_deref()),
                ready,
                &row.focus,
            )
        });
        let mut best = std::collections::BTreeMap::new();
        let keys: Vec<_> = saved
            .chain(candidates)
            .enumerate()
            .map(|(index, (group, title, ready, focus))| {
                let key = (
                    group?,
                    if self.kind == ObjectKind::Artist {
                        Default::default()
                    } else {
                        crate::music::identity::version_markers(&title)
                    },
                );
                let score = (ready, focused == Some(focus));
                let choice = best.entry(key.clone()).or_insert((score, index));
                if score > choice.0 {
                    *choice = (score, index);
                }
                Some(key)
            })
            .collect();
        self.representatives = keys
            .into_iter()
            .enumerate()
            .map(|(i, key)| key.map_or(i, |k| best[&k].1))
            .collect();
    }

    fn representative(&self, index: usize) -> usize {
        self.representatives.get(index).copied().unwrap_or(index)
    }

    fn project_public(&mut self, focused: Option<&FocusHandle>) {
        self.project_native(focused);
        let assignments: Vec<_> = self
            .independent
            .iter()
            .map(|public| {
                let index = self
                    .saved
                    .iter()
                    .position(|s| public.evidence.matches_entry(&s.entry))
                    .or_else(|| {
                        self.candidates
                            .iter()
                            .position(|s| public.evidence.matches_page(&s.candidate))
                            .map(|i| self.saved.len() + i)
                    })?;
                let index = self.representative(index);
                if let Some(row) = self.saved.get(index) {
                    Some(SearchResultKey::Saved(row.entry.key.clone()))
                } else {
                    let row = &self.candidates[index - self.saved.len()];
                    Some(SearchResultKey::Catalog(
                        row.candidate.page.reference.clone(),
                        row.candidate.profile.clone(),
                    ))
                }
            })
            .collect();
        for (index, row) in self.independent.iter_mut().enumerate() {
            row.native = assignments[index]
                .as_ref()
                .filter(|key| {
                    !assignments
                        .iter()
                        .enumerate()
                        .any(|(i, other)| i != index && other.as_ref() == Some(*key))
                })
                .cloned();
            let native_focus = match &row.native {
                Some(SearchResultKey::Saved(key)) => self
                    .saved
                    .iter_mut()
                    .find(|r| &r.entry.key == key)
                    .map(|r| &mut r.focus),
                Some(SearchResultKey::Catalog(object, profile)) => self
                    .candidates
                    .iter_mut()
                    .find(|r| {
                        &r.candidate.page.reference == object && &r.candidate.profile == profile
                    })
                    .map(|r| &mut r.focus),
                _ => None,
            };
            if let Some(native) = native_focus
                && (focused == Some(&row.focus)
                    || (focused != Some(native) && row.focus.tab_index < native.tab_index))
            {
                std::mem::swap(&mut row.focus, native);
            }
        }
    }

    fn row_focus(&mut self, cx: &App) -> FocusHandle {
        let focus = cx.focus_handle().tab_index(self.next_tab).tab_stop(true);
        self.next_tab = self.next_tab.saturating_add(1);
        focus
    }
}

fn same_result(a: &ScopedPage, b: &ScopedPage) -> bool {
    a.page.reference == b.page.reference && a.profile == b.profile
}

impl SavedRow {
    fn matches(&self, candidate: &ScopedPage) -> bool {
        let reference = &candidate.page.reference;
        let same_scope = matches!(&self.entry.key.0, Scope::Provider { provider, profile }
            if *provider == reference.provider && Some(profile.as_str()) == candidate.profile.as_deref());
        same_scope
            && self.object.as_ref().is_some_and(|object| {
                object == reference
                    || (object.provider == ProviderId::YandexMusic
                        && reference.provider == ProviderId::YandexMusic
                        && object.kind == ObjectKind::Track
                        && reference.kind == ObjectKind::Track
                        && yandex_valid_track_id(&object.id)
                        && yandex_valid_track_id(&reference.id)
                        && yandex_track_id(&object.id) == yandex_track_id(&reference.id))
            })
    }
}

fn musicbrainz_search_explanation(problem: crate::model::MbidProblem) -> &'static str {
    match problem {
        crate::model::MbidProblem::NeedsType => crate::tr!("search.mbid-type"),
        crate::model::MbidProblem::Invalid => crate::tr!("search.mbid-invalid"),
    }
}

fn public_text_query(kind: ObjectKind, text: &str) -> bool {
    matches!(
        kind,
        ObjectKind::Track | ObjectKind::Album | ObjectKind::Artist
    ) && crate::model::musicbrainz_query(kind, text).is_none()
        && matches!(SearchInput::new(kind, text), Some(SearchInput::Text { .. }))
        && crate::music::independent::public_query(text.trim())
}

fn same_catalog_search(route: &Route, kind: ObjectKind, query: &str) -> bool {
    matches!(route, Route::Search { kind: current, query: text } if *current == kind && text == query)
}

fn public_request_intent(
    route: &Route,
    state: &PageState,
    session: &SearchSession,
    kind: ObjectKind,
    query: &str,
    independent_scope: bool,
    explicitly_submitted: bool,
) -> bool {
    if !independent_scope {
        return false;
    }
    if explicitly_submitted {
        return public_text_query(kind, query);
    }
    matches!(route, Route::Search { query: text, .. } if text == query)
        && matches!(state, PageState::Search(location)
            if location.independent_requested && &location.session == session)
        && (kind == ObjectKind::Playlist || public_text_query(kind, query))
}

fn rebase_independent_search(location: &mut SearchLocation, session: &SearchSession) -> bool {
    if !location.independent_scope || &location.session == session {
        return false;
    }
    location.session = session.clone();
    location.sources = Some(SearchSources::Only(vec![Scope::Local]));
    true
}

fn requests_public_catalog(
    location: &SearchLocation,
    session: &SearchSession,
    kind: ObjectKind,
    query: &str,
) -> bool {
    location.independent_scope
        && location.independent_requested
        && &location.session == session
        && public_text_query(kind, query)
}

fn retains_public_request(
    location: &SearchLocation,
    session: &SearchSession,
    kind: ObjectKind,
    query: &str,
    input: &str,
) -> bool {
    location.independent_requested
        && &location.session == session
        && input.trim() == query
        && public_text_query(kind, query)
}

enum ResultUpdate {
    Saved(Vec<Arc<Entry>>),
    SavedComplete(Vec<EntryKey>),
    Groups(SearchGroups),
    Independent(CatalogSearch, Vec<PublicEvidence>),
    Catalog(SearchBatch),
    Candidates(Vec<ScopedPage>),
    Error(String),
    Direct(ObjectRef, String),
    Unresolved(UnresolvedLink),
}

impl MainView {
    pub(in crate::ui) fn searches_connected_catalogs(&self) -> bool {
        self.has_search_sources(&self.music.search.active_sources)
    }

    fn has_search_sources(&self, sources: &SearchSources) -> bool {
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts
                .iter()
                .any(|account| sources.includes_account(account.provider, &account.profile.id))
        })
    }

    pub(in crate::ui) fn catalog_search_session(&self) -> SearchSession {
        self.state
            .home_view()
            .and_then(|(home, _)| match &home.session {
                crate::state::ActiveSession::Guest => None,
                crate::state::ActiveSession::Account {
                    provider, profile, ..
                } => Some((*provider, profile.id.clone())),
            })
    }

    pub(in crate::ui) fn catalog_search_origin(&self, cx: &App) -> SearchSources {
        let page = self.music_page();
        let scoped = if page == Page::Search {
            return self.connected_search_sources(&self.music.search.active_sources);
        } else if page == Page::History {
            self.history.space().cloned().map(|space| vec![space])
        } else if page.library_tab().is_some() {
            let sources = self.library_location(cx).sources;
            (!sources.is_empty()).then_some(sources)
        } else {
            self.home.catalog_search_sources()
        };
        let requested = scoped.map_or(SearchSources::All, SearchSources::Only);
        self.connected_search_sources(&requested)
    }

    pub(in crate::ui) fn independent_search_scope(&self, cx: &App) -> bool {
        let page = self.music_page();
        if page == Page::Search {
            match self.workspace.routes.state() {
                PageState::Search(location) if location.sources.is_some() => {
                    location.independent_scope
                        && (location.session == self.catalog_search_session()
                            || (self.workspace.routes.service_space().is_none()
                                && self.home.catalog_search_sources().is_none()))
                }
                _ => self.home.catalog_search_sources().is_none(),
            }
        } else if page == Page::History {
            self.history.space().is_none()
        } else if page.library_tab().is_some() {
            self.library_location(cx).sources.is_empty()
        } else {
            self.workspace.routes.service_space().is_none()
                && self.home.catalog_search_sources().is_none()
        }
    }

    fn connected_search_sources(&self, requested: &SearchSources) -> SearchSources {
        let mut sources: Vec<_> = requested
            .includes_local()
            .then_some(Scope::Local)
            .into_iter()
            .chain(
                self.state
                    .home_view()
                    .into_iter()
                    .flat_map(|(home, _)| home.accounts.iter())
                    .filter(|account| {
                        requested.includes_account(account.provider, &account.profile.id)
                    })
                    .map(|account| Scope::Provider {
                        provider: account.provider,
                        profile: account.profile.id.clone(),
                    }),
            )
            .collect();
        sources.sort_unstable();
        sources.dedup();
        SearchSources::Only(sources)
    }

    pub(in crate::ui) fn catalog_search_location(&self, scroll: Pixels) -> SearchLocation {
        let mut location = match self.workspace.routes.state() {
            PageState::Search(location) => location.clone(),
            _ => SearchLocation::default(),
        };
        location.scroll = scroll;
        location
    }

    pub(super) fn remember_catalog_result_focus(&mut self, focus: SearchResultKey) {
        if let PageState::Search(location) = self.workspace.routes.state() {
            let location = SearchLocation {
                focus: Some(focus),
                ..location.clone()
            };
            self.workspace.routes.remember(PageState::Search(location));
        }
    }

    pub(in crate::ui) fn take_catalog_search_focus(&mut self, allow: bool) -> Option<FocusHandle> {
        if self.music_page() != Page::Search {
            return None;
        }
        let search = &mut self.music.search;
        let wanted = search.return_focus.as_ref()?;
        if !allow {
            search.return_focus = None;
            return None;
        }
        let handle = match wanted {
            SearchResultKey::Public(link) => search.public_focus(link),
            SearchResultKey::Saved(key) => search
                .saved
                .iter()
                .position(|row| &row.entry.key == key)
                .and_then(|i| search.native_focus(i)),
            SearchResultKey::Catalog(object, profile) => search
                .candidates
                .iter()
                .position(|row| {
                    &row.candidate.page.reference == object && &row.candidate.profile == profile
                })
                .and_then(|i| search.native_focus(search.saved.len() + i)),
        };
        if handle.is_some() || self.music.request.is_none() {
            search.return_focus = None;
        }
        handle
    }

    pub(in crate::ui) fn retarget_catalog_search(
        &mut self,
        scope: Option<&Scope>,
        cx: &mut Context<Self>,
    ) {
        self.music.catalog_address = None;
        let Route::Search { kind, query } = self.workspace.routes.current().clone() else {
            return;
        };
        let requested = scope
            .cloned()
            .map_or(SearchSources::All, |scope| SearchSources::Only(vec![scope]));
        let sources = self.connected_search_sources(&requested);
        let session = self.catalog_search_session();
        let independent_scope = scope.is_none() && self.home.catalog_search_sources().is_none();
        let same_scope = matches!(self.workspace.routes.state(),
            PageState::Search(location) if location.sources.as_ref() == Some(&sources) && location.session == session && location.independent_scope==independent_scope);
        let was_url = matches!(SearchInput::new(kind, &query), Some(SearchInput::Url(_)));
        if !same_scope || was_url {
            let input = self.workspace.search.text(cx);
            let independent_requested = matches!(self.workspace.routes.state(),
                PageState::Search(location)
                    if retains_public_request(location, &session, kind, &query, &input));
            self.workspace
                .routes
                .remember(PageState::Search(SearchLocation {
                    session,
                    independent_scope,
                    independent_requested,
                    sources: Some(sources),
                    ..SearchLocation::default()
                }));
            self.stop_workspace_scrolling();
            self.cancel_workspace_scroll_restore();
            self.reset_scroll();
            self.restart_catalog_search(kind, query, cx);
        }
    }

    fn restart_catalog_search(&mut self, kind: ObjectKind, query: String, cx: &mut Context<Self>) {
        self.music.request = None;
        self.music.catalog_address = None;
        self.music.search.clear_results();
        self.search_music(kind, query, cx);
    }

    pub(in crate::ui) fn global_search_pending(&self) -> bool {
        self.music_page() == Page::Search && self.music.request.is_some()
    }

    /// Enter in the global field searches the catalogs for the current
    /// category, or `Track` outside the search page. Typing alone never
    /// changes the route.
    pub(in crate::ui) fn submit_global_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        let query = self.workspace.search.text(cx).trim().to_owned();
        let kind = match self.workspace.routes.current() {
            Route::Search { kind, .. } => *kind,
            _ => ObjectKind::Track,
        };
        self.submit_catalog(kind, query, window, cx);
    }

    pub(in crate::ui) fn submit_catalog(
        &mut self,
        kind: ObjectKind,
        query: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.music.catalog_address = None;
        if let Some(result) = crate::model::musicbrainz_query(kind, &query) {
            let explanation = match result {
                Ok(link) if self.independent_search_scope(cx) => {
                    let route = Route::PublicMusic { link: link.clone() };
                    if self.workspace.routes.current().same_destination(&route) {
                        if self.music.request.is_none()
                            && self
                                .music
                                .public_detail
                                .as_ref()
                                .is_some_and(Result::is_err)
                        {
                            self.load_public_detail(link, cx);
                        }
                    } else {
                        self.navigate(route, window, cx);
                    }
                    return;
                }
                Ok(_) => crate::tr!("search.mbid-scope"),
                Err(problem) => musicbrainz_search_explanation(problem),
            };
            self.player
                .update(cx, |bar, cx| bar.show_notice(explanation.into(), cx));
            return;
        }
        if let Some(SearchInput::Url(url)) = SearchInput::new(kind, &query)
            && let Some(object) = ObjectRef::from_url(&url)
            && !crate::music::is_soundcloud_set(&object)
        {
            self.open_search_address(object, url, window, cx);
            return;
        }
        if self.open_catalogue_address(kind, &query, window, cx) {
            return;
        }
        self.show_submitted_catalog_query(kind, query, window, cx);
    }

    pub(super) fn show_submitted_catalog_query(
        &mut self,
        kind: ObjectKind,
        query: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_catalog_query_with_intent(kind, query, window, cx, true);
    }

    pub(in crate::ui) fn show_catalog_query(
        &mut self,
        kind: ObjectKind,
        query: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_catalog_query_with_intent(kind, query, window, cx, false);
    }

    fn show_catalog_query_with_intent(
        &mut self,
        kind: ObjectKind,
        query: String,
        window: &Window,
        cx: &mut Context<Self>,
        explicitly_submitted: bool,
    ) {
        let session = self.catalog_search_session();
        let sources = self.catalog_search_origin(cx);
        let explicit_url = explicitly_submitted
            && matches!(SearchInput::new(kind, &query), Some(SearchInput::Url(_)));
        let independent_scope = self.independent_search_scope(cx);
        let independent_requested = public_request_intent(
            self.workspace.routes.current(),
            self.workspace.routes.state(),
            &session,
            kind,
            &query,
            independent_scope,
            explicitly_submitted,
        );
        let direct_location = SearchLocation {
            independent_scope,
            independent_requested,
            session,
            sources: Some(sources),
            ..SearchLocation::default()
        };
        if same_catalog_search(self.workspace.routes.current(), kind, &query) {
            let changed = !matches!(self.workspace.routes.state(), PageState::Search(location)
                if location.sources == direct_location.sources && location.session == direct_location.session && location.independent_requested==direct_location.independent_requested && location.independent_scope==direct_location.independent_scope);
            if changed {
                self.workspace
                    .routes
                    .remember(PageState::Search(direct_location));
                self.music.request = None;
                self.music.search.clear_results();
            }
            if self.music.request.is_none() {
                self.search_music_request(kind, query, explicit_url, cx);
            }
        } else {
            self.music.search.arriving = Some((kind, query.clone(), direct_location));
            self.navigate(
                Route::Search {
                    kind,
                    query: query.clone(),
                },
                window,
                cx,
            );
            self.music.search.arriving = None;
            if explicit_url && same_catalog_search(self.workspace.routes.current(), kind, &query) {
                self.search_music_request(kind, query, true, cx);
            }
        }
    }

    pub(in crate::ui) fn catalog_search_accounts_changed(&mut self, cx: &mut Context<Self>) {
        self.music.catalog_address = None;
        if let Route::Search { kind, query } = self.workspace.routes.current().clone() {
            self.restart_catalog_search(kind, query, cx);
        }
        self.retarget_search_palette(cx);
    }

    pub(super) fn search_music(&mut self, kind: ObjectKind, query: String, cx: &mut Context<Self>) {
        self.search_music_request(kind, query, false, cx);
    }

    fn search_music_request(
        &mut self,
        kind: ObjectKind,
        query: String,
        explicit_url: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some((wanted_kind, wanted_query, location)) = self.music.search.arriving.take()
            && wanted_kind == kind
            && wanted_query == query
        {
            self.workspace.routes.remember(PageState::Search(location));
        }
        let session = self.catalog_search_session();
        let mut location = match self.workspace.routes.state() {
            PageState::Search(location) => location.clone(),
            _ => SearchLocation::default(),
        };
        if rebase_independent_search(&mut location, &session) {
            self.workspace
                .routes
                .remember(PageState::Search(location.clone()));
        }
        let matching_session = location.session == session;
        self.music.search.independent_scope = location.independent_scope && matching_session;
        let independent = requests_public_catalog(&location, &session, kind, &query);

        let requested = match location.sources {
            Some(sources) if matching_session => sources,
            Some(sources) => SearchSources::Only(
                sources
                    .includes_local()
                    .then_some(Scope::Local)
                    .into_iter()
                    .collect(),
            ),
            None => SearchSources::Only(vec![Scope::Local]),
        };
        self.music.search.return_focus = matching_session.then_some(location.focus).flatten();
        let sources = self.connected_search_sources(&requested);
        self.music.search.active_sources = sources.clone();
        self.music.search.kind = kind;
        let Some(input) = SearchInput::new(kind, &query) else {
            cx.notify();
            return;
        };
        if crate::model::musicbrainz_query(kind, &query).is_some() {
            cx.notify();
            return;
        }
        if !explicit_url && matches!(&input, SearchInput::Url(_)) {
            cx.notify();
            return;
        }
        self.music.search.submitted = true;
        self.music.search.failed = false;
        self.music.search.direct = None;
        self.music.search.unresolved = None;
        if matches!(&input, SearchInput::Text { .. })
            && !independent
            && !sources.includes_local()
            && !sources.includes_remote()
        {
            cx.notify();
            return;
        }
        let has_accounts = self.has_search_sources(&sources);
        let submitted_at = Instant::now();
        self.music.request = Some(run_scheduled_job(
            cx,
            move |cancelled, tx| {
                dispatch::search(
                    input,
                    sources,
                    independent,
                    has_accounts,
                    submitted_at,
                    cancelled,
                    tx,
                )
            },
            |view, update, cx| {
                let limited = if let ResultUpdate::Independent(found, _) = &update {
                    Some(found.hits.iter().any(super::public_catalog::limited_hit))
                } else {
                    None
                };
                let entity = cx.entity_id();
                let focused = cx
                    .with_window(entity, |window, cx| window.focused(cx))
                    .flatten();
                let search = &mut view.music.search;
                match update {
                    ResultUpdate::Independent(result, evidence) => {
                        search.partial_sources = !result.failures.is_empty();
                        search.results_expired = false;
                        let mut old = std::mem::take(&mut search.independent);
                        for (hit, evidence) in result.hits.into_iter().zip(evidence) {
                            let existing = focused
                                .as_ref()
                                .and_then(|focused| {
                                    old.iter()
                                        .position(|row| &row.focus == focused && row.overlaps(&hit))
                                })
                                .or_else(|| {
                                    old.iter()
                                        .position(|row| row.hit.link.same_address(&hit.link))
                                })
                                .or_else(|| old.iter().position(|row| row.overlaps(&hit)));
                            let focus = existing
                                .map(|i| old.swap_remove(i).focus)
                                .unwrap_or_else(|| search.row_focus(cx));
                            search.independent.push(PublicRow {
                                hit,
                                evidence,
                                focus,
                                native: None,
                            });
                        }
                    }
                    ResultUpdate::Groups(groups) => search.groups = Some(groups),
                    ResultUpdate::Saved(entries) => search.append_saved(entries, cx),
                    ResultUpdate::SavedComplete(keys) => {
                        search.saved.retain(|row| keys.contains(&row.entry.key))
                    }
                    ResultUpdate::Catalog(batch) => search.accept_batch(batch, cx),
                    ResultUpdate::Candidates(pages) => search.append(pages, cx),
                    ResultUpdate::Error(error) => {
                        eprintln!("Не удалось получить результаты поиска Mediadeka: {error}");
                        search.failed = true;
                    }
                    ResultUpdate::Direct(object, url) => search.direct = Some((object, url)),
                    ResultUpdate::Unresolved(link) => search.unresolved = Some(link),
                }
                search.project_public(focused.as_ref());
                if let Some(limited) = limited {
                    view.arm_public_expiry(limited, cx);
                }
                cx.notify();
            },
            |view, result, _| {
                if let Err(error) = result {
                    eprintln!("Не удалось завершить поиск Mediadeka: {error}");
                    view.music.search.failed = true;
                }
            },
        ));
        cx.notify();
    }

    pub(super) fn open_search_address(
        &mut self,
        object: ObjectRef,
        url: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let profile = self
            .connected_provider_profile(object.provider)
            .map(str::to_owned);
        if object.kind == ObjectKind::Playlist {
            let url = if object.provider == ProviderId::Jellyfin {
                Some(url)
            } else {
                crate::music::links::public_link(&url).map(|link| link.url)
            };
            let item = HomeItem {
                id: object.id.clone(),
                title: crate::tr!("playlist.type").into(),
                subtitle: String::new(),
                url,
                artwork: None,
            };
            self.show_playlist(
                Target::from_item(object.provider, profile.as_deref(), object.id, item),
                window,
                cx,
            );
        } else {
            self.open_music_target(
                MusicTarget {
                    object,
                    profile,
                    title: String::new(),
                    artwork: None,
                },
                window,
                cx,
            );
        }
    }

    pub(in crate::ui) fn catalog_search_view(
        &self,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let search = &self.music.search;
        let pending = self.music.request.is_some();
        let row_style = track_row::Style::new(cx, self.fluid_high_contrast(cx));
        let controls = self.glass_controls(cx);
        let title_size = if compact {
            tokens::text::PAGE_TITLE_COMPACT
        } else {
            tokens::text::PAGE_TITLE
        };
        let query = match self.workspace.routes.current() {
            Route::Search { query, .. } => query.clone(),
            _ => String::new(),
        };
        let catalogs = self.searches_connected_catalogs();
        let no_connected_accounts = self
            .state
            .home_view()
            .is_none_or(|(home, _)| home.accounts.is_empty());
        let fresh = self.fresh_public_display();
        let visible_public = |r: &&PublicRow| fresh || !super::public_catalog::limited_hit(&r.hit);
        let public_only: Vec<_> = search
            .independent
            .iter()
            .filter(visible_public)
            .filter(|r| r.native.is_none())
            .collect();
        let has_results = !search.saved.is_empty()
            || !search.candidates.is_empty()
            || !search.independent.is_empty();
        let link = matches!(
            SearchInput::new(search.kind, &query),
            Some(SearchInput::Url(_))
        );
        div()
            .id("music-catalog-search")
            .accessibility_id("music-catalog-search")
            .role(gpui::Role::Group)
            .aria_label(crate::tr!("navigation.search"))
            .flex()
            .flex_col()
            .max_w(px(1040.))
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(tokens::space::SM))
                    .child(
                        heading("music-search-title", crate::tr!("navigation.search"))
                            .pb(px(5.))
                            .text_size(px(title_size)),
                    )
                    .child(div().w(px(tokens::size::XS)).flex_none().children(
                        (pending && has_results).then(|| {
                            refresh_indicator(
                                "music-search-refreshing",
                                crate::tr!("search.refreshing"),
                                cx,
                            )
                        }),
                    )),
            )
            .when(
                !catalogs
                    && !search.independent_scope
                    && no_connected_accounts
                    && search.unresolved.is_none()
                    && (query.trim().is_empty() || search.saved.is_empty()),
                |page| {
                    page.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(status(
                                "music-search-guest-scope",
                                crate::tr!("search.scope-hint"),
                            ))
                            .child(
                                ControlVariant::TextAction
                                    .text_button(
                                        Button::new(
                                            "music-search-connect",
                                            crate::tr!("search.connect-service"),
                                        )
                                        .variant(Variant::Default)
                                        .tab_order(23),
                                        controls,
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.show_connections_settings(window, cx);
                                    })),
                            ),
                    )
                },
            )
            .when(
                search.independent_scope && query.trim().is_empty(),
                |page| {
                    page.child(status(
                        "public-catalog-scope",
                        crate::tr!("independent.scope"),
                    ))
                },
            )
            .child(
                div()
                    .id("catalog-search-categories")
                    .accessibility_id("catalog-search-categories")
                    .role(Role::TabList)
                    .aria_label(crate::tr!("search.categories"))
                    .flex()
                    .flex_wrap()
                    .gap(px(tokens::space::XS))
                    .children(
                        [
                            (ObjectKind::Track, crate::tr!("library.tracks")),
                            (ObjectKind::Album, crate::tr!("search.albums-and-singles")),
                            (ObjectKind::Artist, crate::tr!("search.artists")),
                            (ObjectKind::Playlist, crate::tr!("library.playlists")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (kind, name))| {
                            section_tab(
                                ("catalog-search-kind", index),
                                name,
                                search.kind == kind,
                                24 + index as isize,
                                controls,
                            )
                            .on_activate(cx.listener({
                                let query = query.clone();
                                move |view, _, window, cx| {
                                    if view.music.search.kind != kind {
                                        view.show_catalog_query(kind, query.clone(), window, cx);
                                    }
                                }
                            }))
                        }),
                    ),
            )
            .when(
                search.kind == ObjectKind::Playlist && search.independent_scope,
                |page| {
                    page.child(status(
                        "music-playlist-scope",
                        crate::tr!("search.playlists-scope"),
                    ))
                },
            )
            .when(
                search.results_expired || has_results && search.failed && !pending,
                |page| {
                    page.child(status(
                        "public-catalog-status",
                        if search.results_expired {
                            crate::tr!("independent.expired")
                        } else {
                            crate::tr!("search.partial-results")
                        },
                    ))
                },
            )
            .when(
                !pending
                    && !link
                    && (search.failed
                        || search.partial_sources && !has_results
                        || search.results_expired)
                    && self.workspace.search.text(cx).trim() == query,
                |page| {
                    let kind = search.kind;
                    let submitted = query.clone();
                    page.child(
                        div().flex().child(
                            ControlVariant::SecondaryButton
                                .text_button(
                                    Button::new(
                                        "music-search-retry",
                                        crate::tr!("search.retry-results"),
                                    )
                                    .variant(Variant::Light)
                                    .tab_order(28),
                                    controls,
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    if same_catalog_search(
                                        view.workspace.routes.current(),
                                        kind,
                                        &submitted,
                                    ) && view.workspace.search.text(cx).trim() == submitted
                                        && !view.global_search_pending()
                                    {
                                        view.focus_workspace_page();
                                        view.restart_catalog_search(kind, submitted.clone(), cx);
                                    }
                                })),
                        ),
                    )
                },
            )
            .when(query.trim().is_empty(), |page| {
                page.child(status(
                    "music-search-prompt",
                    crate::tr!("search.input-hint"),
                ))
            })
            .when(
                !pending
                    && search.submitted
                    && search.candidates.is_empty()
                    && search.saved.is_empty()
                    && search.independent.is_empty()
                    && search.direct.is_none()
                    && search.unresolved.is_none()
                    && !search.failed,
                |page| {
                    page.child(crate::ui::components::content_state::empty_state(
                        "music-search-empty",
                        if search.partial_sources {
                            crate::tr!("independent.empty-partial")
                        } else if !search.active_sources.includes_local()
                            && !search.active_sources.includes_remote()
                            && !link
                        {
                            crate::tr!("search.scope-unavailable")
                        } else if no_connected_accounts && !search.independent_scope && !link {
                            crate::tr!("search.empty-disconnected")
                        } else {
                            crate::tr!("search.empty")
                        },
                        (!search.partial_sources).then(|| crate::tr!("search.try-another")),
                        IconName::Search,
                        cx,
                    ))
                },
            )
            .when(
                link && !pending
                    && !search.submitted
                    && self.workspace.search.text(cx).trim() == query,
                |page| {
                    let address = query.clone();
                    page.child(
                        div().flex().child(
                            ControlVariant::SecondaryButton
                                .text_button(
                                    Button::new(
                                        "music-search-check-link",
                                        crate::tr!("search.check-link"),
                                    )
                                    .variant(Variant::Light)
                                    .tab_order(42),
                                    controls,
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.music_page() == Page::Search
                                        && view.workspace.search.text(cx).trim() == address
                                        && !view.music.search.submitted
                                        && !view.global_search_pending()
                                    {
                                        view.focus_workspace_page();
                                        view.submit_global_search(window, cx);
                                    }
                                })),
                        ),
                    )
                },
            )
            .when_some(search.direct.clone(), |page, (object, url)| {
                page.child(
                    div().flex().child(
                        ControlVariant::SecondaryButton
                            .text_button(
                                Button::new(
                                    "music-search-open-url",
                                    crate::trf!(
                                        "catalog.open-in-app",
                                        name = object.provider.display_name()
                                    ),
                                )
                                .variant(Variant::Light)
                                .tab_order(42),
                                controls,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.music_page() == Page::Search
                                    && view.music.search.direct.as_ref().is_some_and(
                                        |(current, address)| current == &object && address == &url,
                                    )
                                {
                                    view.open_search_address(
                                        object.clone(),
                                        url.clone(),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    ),
                )
            })
            .when_some(search.unresolved.as_ref(), |page, link| {
                page.child(self.unresolved_search_link(link, cx))
            })
            .children(search.visible_saved().map(|(index, saved)| {
                let entry = &saved.entry;
                let current = self.music_entry_is_current(&entry.action, cx);
                let subtitle = entry.subtitle.clone();
                let playable = saved_file_present(entry)
                    && matches!(&entry.action,
                    EntryAction::Track(key, track) if can_resolve(key, track));
                let play = playable.then(|| {
                    let key = entry.key.clone();
                    row_style
                        .cover_play_button(
                            format!("music-search-saved-play-{index}"),
                            crate::trf!("queue.play-title", title = entry.title),
                            FIRST_RESULT_TAB_INDEX + index as isize,
                            SEARCH_COVER,
                        )
                        .on_activate_at(cx.listener(move |view, origin, window, cx| {
                            cx.stop_propagation();
                            if view.music_page() != Page::Search {
                                return;
                            }
                            if let Some(entry) = view.music.search.saved_entry(&key)
                                && saved_file_present(&entry)
                                && let EntryAction::Track(key, track) = &entry.action
                                && can_resolve(key, track)
                            {
                                view.play_from_fluid_row(*origin, window, cx, |view, _, cx| {
                                    view.play_library_track(key, track, cx);
                                });
                            }
                        }))
                });
                let result = row(
                    ("music-search-saved", index),
                    index,
                    entry.title.clone(),
                    subtitle,
                    SearchArtwork {
                        url: entry.artwork.as_deref(),
                        seed: crate::ui::fluid_glass::artwork::Seed::entry(&entry.action),
                        play,
                    },
                    None,
                    SearchRowStyle::Fluid {
                        current: current.then_some(&self.player_snapshot.status),
                        row_style,
                    },
                )
                .relative()
                .children(self.prefetch_visibility_probe(entry_target(entry)))
                .track_focus(&saved.focus)
                .on_activate(cx.listener({
                    let key = entry.key.clone();
                    move |view, _, window, cx| {
                        if view.music_page() == Page::Search
                            && let Some(entry) = view.music.search.saved_entry(&key)
                        {
                            view.remember_catalog_result_focus(SearchResultKey::Saved(key.clone()));
                            view.open_saved_search_entry(&entry, window, cx);
                        }
                    }
                }));
                let action = playable
                    .then(|| {
                        self.music_queue_button(
                            format!("studio-search-queue-{index}"),
                            500 + index as isize,
                            &entry.action,
                            cx,
                        )
                    })
                    .flatten();
                let menu = self.search_track_actions(index, cx);
                if current || action.is_some() || menu.is_some() {
                    let result = div()
                        .flex()
                        .items_center()
                        .child(result.flex_1().min_w_0())
                        .children(action)
                        .children(menu);
                    row_style.surface(result, current).into_any_element()
                } else {
                    result.into_any_element()
                }
            }))
            .children(search.visible_candidates().map(|(index, entry)| {
                let candidate = &entry.candidate;
                let page = &candidate.page;
                let current = self
                    .player
                    .read(cx)
                    .catalogue_track_status(&page.reference, candidate.profile.as_deref());
                let order = search.saved.len() + index;
                let play = if page.reference.kind == ObjectKind::Track {
                    let key = playlist_key(candidate);
                    page.tracks
                        .first()
                        .filter(|track| can_resolve(&key, track))
                        .map(|_| {
                            let candidate = candidate.clone();
                            row_style
                                .cover_play_button(
                                    format!("{}-play", scoped_candidate_id(&candidate)),
                                    crate::trf!("queue.play-title", title = page.title),
                                    FIRST_RESULT_TAB_INDEX + order as isize,
                                    SEARCH_COVER,
                                )
                                .on_activate_at(cx.listener(move |view, origin, window, cx| {
                                    cx.stop_propagation();
                                    if view.music_page() != Page::Search {
                                        return;
                                    }
                                    if let Some(candidate) =
                                        view.music.search.candidate(&candidate).cloned()
                                    {
                                        let key = playlist_key(&candidate);
                                        if let Some(track) = candidate
                                            .page
                                            .tracks
                                            .first()
                                            .filter(|track| can_resolve(&key, track))
                                        {
                                            view.play_from_fluid_row(
                                                *origin,
                                                window,
                                                cx,
                                                |view, _, cx| {
                                                    view.play_music_tracks(
                                                        [(key.clone(), track)],
                                                        PlaybackAction::Play,
                                                        cx,
                                                    );
                                                },
                                            );
                                        }
                                    }
                                }))
                        })
                } else {
                    None
                };
                let result =
                    row(
                        scoped_candidate_id(candidate),
                        order,
                        page.title.clone(),
                        candidate_label(page),
                        SearchArtwork {
                            url: page.artwork.as_deref(),
                            seed: None,
                            play,
                        },
                        None,
                        SearchRowStyle::Fluid { current, row_style },
                    )
                    .relative()
                    .children(self.prefetch_visibility_probe([Destination::Object(
                        candidate_target(candidate),
                    )]))
                    .track_focus(&entry.focus)
                    .on_activate(cx.listener({
                        let candidate = candidate.clone();
                        move |view, _, window, cx| {
                            if view.music_page() == Page::Search
                                && let Some(candidate) =
                                    view.music.search.candidate(&candidate).cloned()
                            {
                                view.remember_catalog_result_focus(SearchResultKey::Catalog(
                                    candidate.page.reference.clone(),
                                    candidate.profile.clone(),
                                ));
                                view.open_candidate(&candidate, window, cx);
                            }
                        }
                    }));
                if let Some(menu) = self.search_track_actions(order, cx) {
                    let result = div()
                        .flex()
                        .items_center()
                        .child(result.flex_1().min_w_0())
                        .child(menu);
                    row_style
                        .surface(result, current.is_some())
                        .into_any_element()
                } else {
                    row_style
                        .surface(result, current.is_some())
                        .into_any_element()
                }
            }))
            .when(!public_only.is_empty(), |page| {
                page.child(status(
                    "public-catalog-label",
                    crate::tr!("independent.title"),
                ))
            })
            .children(public_only.iter().enumerate().map(|(index, row)| {
                self.public_catalog_row(
                    &row.hit,
                    super::public_catalog::PublicRowKind::Search(&row.focus),
                    search.saved.len() + search.candidates.len() + index,
                    cx,
                )
            }))
            .when(
                pending
                    && search.saved.is_empty()
                    && search.candidates.is_empty()
                    && search.independent.is_empty()
                    && search.direct.is_none()
                    && search.unresolved.is_none(),
                |page| {
                    let label = if link {
                        crate::tr!("search.opening-link")
                    } else if search.independent_scope {
                        crate::tr!("independent.searching")
                    } else if catalogs {
                        crate::tr!("search.connected")
                    } else {
                        crate::tr!("search.local")
                    };
                    page.child(loading_state("music-search-loading", label, cx))
                },
            )
            .when(search.failed && !has_results && !pending, |page| {
                page.child(error_state(
                    "music-search-error-0",
                    crate::tr!("search.failed"),
                    None,
                    cx,
                ))
            })
    }

    fn unresolved_search_link(
        &self,
        link: &UnresolvedLink,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let action = if link.error.needs_sign_in() {
            self.provider_recovery_action("music-search-source-connect", link.provider, 42, cx)
        } else {
            let url = link.url.clone();
            Button::new("music-search-source-retry", crate::tr!("action.retry"))
                .tab_order(42)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.music_page() == Page::Search
                        && view
                            .music
                            .search
                            .unresolved
                            .as_ref()
                            .is_some_and(|link| link.url == url)
                    {
                        view.focus_workspace_page();
                        view.search_music_request(view.music.search.kind, url.clone(), true, cx);
                    }
                }))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(status(
                "music-search-source-error",
                link.error.message.clone(),
            ))
            .child(
                ControlVariant::TextAction
                    .text_button(action.variant(Variant::Light), self.glass_controls(cx)),
            )
    }

    pub(in crate::ui) fn search_track_entry(&self, index: usize) -> Option<QueueEntry> {
        if self.music_page() != Page::Search {
            return None;
        }
        let search = &self.music.search;
        if let Some(saved) = search.saved.get(index) {
            let EntryAction::Track(key, track) = &saved.entry.action else {
                return None;
            };
            return Some(object_entry(key, index, track));
        }
        let result = search.candidates.get(index - search.saved.len())?;
        (result.candidate.page.reference.kind == ObjectKind::Track).then_some(())?;
        let track = result.candidate.page.tracks.first()?;
        Some(object_entry(&playlist_key(&result.candidate), index, track))
    }

    fn search_track_actions(&self, index: usize, cx: &Context<Self>) -> Option<gpui::Div> {
        let entry = self.search_track_entry(index)?;
        let order = 500 + index as isize;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .child(self.like_control(
                    ("search-track-like", index),
                    order,
                    &entry.playlist,
                    &entry.track,
                    cx,
                ))
                .child(self.playlist_menu_trigger(
                    format!("search-track-menu-{index}"),
                    crate::trf!("track.actions-title", title = entry.track.title),
                    IconName::Ellipsis,
                    order,
                    MenuKind::SearchTrack(index),
                    cx,
                )),
        )
    }

    pub(in crate::ui) fn open_saved_search_entry(
        &mut self,
        entry: &Entry,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match &entry.action {
            EntryAction::Track(key, track) => {
                if let Some(target) = crate::ui::playlist::navigation::track_destination(key, track)
                {
                    self.follow_playlist_link(target, window, cx);
                }
            }
            action => self.activate_library_entry(
                action,
                &entry.title,
                entry.artwork.as_deref(),
                window,
                cx,
            ),
        }
    }

    fn open_candidate(&mut self, candidate: &ScopedPage, window: &Window, cx: &mut Context<Self>) {
        let page = &candidate.page;
        let object = page.reference.clone();
        if object.kind == ObjectKind::Playlist {
            let item = HomeItem {
                id: object.id.clone(),
                title: page.title.clone(),
                subtitle: String::new(),
                url: page.url.clone(),
                artwork: page.artwork.clone(),
            };
            self.show_playlist(
                Target::from_item(
                    object.provider,
                    candidate.profile.as_deref(),
                    object.id,
                    item,
                ),
                window,
                cx,
            );
        } else {
            self.open_music_target(candidate_target(candidate), window, cx);
        }
    }
}

fn candidate_target(candidate: &ScopedPage) -> MusicTarget {
    let page = &candidate.page;
    MusicTarget {
        object: page.reference.clone(),
        profile: candidate.profile.clone(),
        title: page.title.clone(),
        artwork: page.artwork.clone(),
    }
}

fn scoped_candidate_id(candidate: &ScopedPage) -> SharedString {
    let identity = candidate_id(&candidate.page.reference);
    match &candidate.profile {
        Some(profile) => format!(
            "{identity}-profile-{:x}",
            std::hash::BuildHasher::hash_one(
                &std::hash::BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::new(),
                profile
            )
        )
        .into(),
        None => identity,
    }
}

fn candidate_id(object: &ObjectRef) -> SharedString {
    format!(
        "music-catalog-result-{}-{}-{}",
        object.provider.as_str(),
        object.kind.path(),
        object.id,
    )
    .into()
}

fn candidate_label(page: &crate::music::MusicPage) -> String {
    let mut details = page.artists.clone();
    details.extend(page.album.clone());
    details.extend(page.year.map(|year| year.to_string()));
    details.extend(page.version.clone());
    details.extend(
        page.duration
            .map(|ms| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)),
    );
    details.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_row_identity_includes_provider_and_object_kind() {
        let primary = ObjectRef {
            provider: ProviderId::Spotify,
            kind: ObjectKind::Track,
            id: "123".into(),
        };
        let other_provider = ObjectRef {
            provider: ProviderId::YandexMusic,
            ..primary.clone()
        };
        let other_kind = ObjectRef {
            kind: ObjectKind::Album,
            ..primary.clone()
        };
        assert_ne!(candidate_id(&primary), candidate_id(&other_provider));
        assert_ne!(candidate_id(&primary), candidate_id(&other_kind));
        assert_eq!(candidate_id(&primary), candidate_id(&primary.clone()));
    }
}

#[cfg(test)]
mod independent_query_tests {
    use super::{
        ObjectKind, PageState, ProviderId, Route, Scope, SearchLocation, SearchSources,
        public_request_intent, public_text_query, rebase_independent_search,
        requests_public_catalog, retains_public_request,
    };

    #[test]
    fn changing_spaces_keeps_only_the_same_submitted_public_query() {
        let session = None;
        let query = "Овсянкин";
        let kind = ObjectKind::Artist;
        let all_music = SearchLocation {
            independent_scope: true,
            independent_requested: true,
            ..Default::default()
        };
        let local = SearchLocation {
            independent_scope: false,
            independent_requested: retains_public_request(&all_music, &session, kind, query, query),
            ..Default::default()
        };
        assert!(requests_public_catalog(&all_music, &session, kind, query));
        assert!(!requests_public_catalog(&local, &session, kind, query));
        let back_to_all = SearchLocation {
            independent_scope: true,
            independent_requested: retains_public_request(&local, &session, kind, query, query),
            ..Default::default()
        };
        assert!(requests_public_catalog(&back_to_all, &session, kind, query));

        for input in ["другой артист", ""] {
            assert!(!retains_public_request(
                &local, &session, kind, query, input
            ));
        }
        let other_session = Some((super::ProviderId::YandexMusic, "other".into()));
        assert!(!retains_public_request(
            &local,
            &other_session,
            kind,
            query,
            query
        ));
        assert!(!requests_public_catalog(
            &back_to_all,
            &other_session,
            kind,
            query
        ));
        assert!(!retains_public_request(
            &local,
            &session,
            ObjectKind::Playlist,
            query,
            query
        ));
        let all_from_local_only = SearchLocation {
            independent_scope: true,
            independent_requested: retains_public_request(
                &SearchLocation::default(),
                &session,
                kind,
                query,
                query,
            ),
            ..Default::default()
        };
        assert!(!requests_public_catalog(
            &all_from_local_only,
            &session,
            kind,
            query
        ));
        for address in [
            "https://music.apple.com/us/artist/42",
            "mbid:artist:89ad4ac3-39f7-470e-963a-56509c546377",
            "89ad4ac3-39f7-470e-963a-56509c546377",
        ] {
            assert!(!retains_public_request(
                &local, &session, kind, address, address
            ));
            assert!(!requests_public_catalog(
                &back_to_all,
                &session,
                kind,
                address
            ));
        }
    }

    #[test]
    fn a_saved_all_music_search_keeps_only_its_public_and_local_intent_after_disconnect() {
        let spotify = ProviderId::Spotify;
        let scopes = SearchSources::Only(vec![
            Scope::Local,
            Scope::Provider {
                provider: spotify,
                profile: "old".into(),
            },
        ]);
        let mut location = SearchLocation {
            independent_scope: true,
            independent_requested: true,
            session: Some((spotify, "old".into())),
            sources: Some(scopes.clone()),
            ..Default::default()
        };
        let mut strict_location = SearchLocation {
            independent_scope: false,
            ..location.clone()
        };

        assert!(rebase_independent_search(&mut location, &None));
        assert_eq!(
            location.sources,
            Some(SearchSources::Only(vec![Scope::Local]))
        );
        for kind in [ObjectKind::Artist, ObjectKind::Album] {
            assert!(requests_public_catalog(&location, &None, kind, "Овсянкин"));
            assert!(!requests_public_catalog(
                &strict_location,
                &None,
                kind,
                "Овсянкин"
            ));
        }
        assert!(!rebase_independent_search(&mut strict_location, &None));
        assert_eq!(strict_location.sources, Some(scopes));
    }

    #[test]
    fn submitted_search_survives_two_playlist_round_trips_without_public_playlist_requests() {
        let query = "ILLIT";
        let mut route = Route::Search {
            kind: ObjectKind::Track,
            query: query.into(),
        };
        let mut state = PageState::Search(SearchLocation {
            independent_requested: true,
            independent_scope: true,
            ..Default::default()
        });
        for kind in [
            ObjectKind::Artist,
            ObjectKind::Playlist,
            ObjectKind::Artist,
            ObjectKind::Playlist,
            ObjectKind::Album,
        ] {
            let intent = public_request_intent(&route, &state, &None, kind, query, true, false);
            assert!(intent);
            assert!(!public_request_intent(
                &route, &state, &None, kind, "changed", true, false
            ));
            let location = SearchLocation {
                independent_scope: true,
                independent_requested: intent,
                ..Default::default()
            };
            assert_eq!(
                requests_public_catalog(&location, &None, kind, query),
                kind != ObjectKind::Playlist
            );
            route = Route::Search {
                kind,
                query: query.into(),
            };
            state = PageState::Search(location);
        }
    }

    #[test]
    fn changing_artist_to_album_reuses_public_intent() {
        let session = None;
        let query = "Овсянкин";
        let artist = Route::Search {
            kind: ObjectKind::Artist,
            query: query.into(),
        };
        let approved = PageState::Search(SearchLocation {
            independent_scope: true,
            independent_requested: true,
            ..Default::default()
        });
        let requested = |kind, text, all, submit| {
            public_request_intent(&artist, &approved, &session, kind, text, all, submit)
        };
        assert!(public_text_query(ObjectKind::Artist, query));
        assert!(public_text_query(ObjectKind::Album, query));
        assert!(requested(ObjectKind::Artist, query, true, false));
        assert!(!requested(ObjectKind::Artist, query, false, false));
        assert!(requested(ObjectKind::Album, query, true, false));
        assert!(!requested(ObjectKind::Album, query, false, true));
        assert!(requested(ObjectKind::Album, query, true, true));
        assert!(!requested(ObjectKind::Artist, "другой артист", true, false));
        assert!(!requested(ObjectKind::Playlist, query, true, true));
    }

    #[test]
    fn guest_all_music_routes_public_text_but_local_only_does_not() {
        use super::{MainView, Scope, SearchSources};
        use crate::{
            appearance::Appearance,
            state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
        };
        use gpui::TestAppContext;

        let mut cx = TestAppContext::single();
        let window = cx.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                let startup = view.state.begin(Intent::Startup);
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        content: HomeContent::Loading,
                        accounts: Vec::new(),
                        switch_issue: None,
                    })
                ));
                assert!(view.catalog_search_session().is_none());
                assert!(view.independent_search_scope(cx));
                assert!(!view.has_search_sources(&view.catalog_search_origin(cx)));

                view.workspace.routes.push(Route::Search {
                    kind: ObjectKind::Artist,
                    query: "Овсянкин".into(),
                });
                let scopes = SearchSources::Only(vec![Scope::Local]);
                for all_music in [true, false] {
                    view.workspace
                        .routes
                        .remember(PageState::Search(SearchLocation {
                            independent_scope: all_music,
                            sources: Some(scopes.clone()),
                            ..Default::default()
                        }));
                    assert_eq!(view.independent_search_scope(cx), all_music);
                }
            })
            .unwrap();
    }

    #[test]
    fn only_music_text_is_forwarded_to_public_catalogs() {
        for value in ["Овсянкин", "AC/DC 1979", "Artist: Album"] {
            assert!(public_text_query(ObjectKind::Album, value));
        }
        for value in [
            "",
            "MAGNET:?xt=urn:btih:example",
            "file:///tmp/private.flac",
            "https://example.test/secret?token=x",
            r"C:\Music\artist.flac",
            "/home/user/private",
            "mailto:private@example.test",
            "mediadeka://album/test",
            "spotify:track:secret",
        ] {
            assert!(!public_text_query(ObjectKind::Album, value));
        }
    }
}
