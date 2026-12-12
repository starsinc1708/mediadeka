use std::time::Instant;

use crate::{
    model::PublicLink,
    music::{
        CatalogId, ObjectKind, ObjectRef,
        library::{EntryKey, LibraryGroup, LibrarySort, Scope},
    },
    playlist::{PlaylistKey, PlaylistTrack},
    providers::{HomeItem, ProviderId},
    storage::SpaceKind,
};
use gpui::{ListOffset, Pixels};
use serde::{Deserialize, Serialize};

const NAVIGATION_HISTORY_LIMIT: usize = 256;

fn same_playlist(key: &PlaylistKey, target: &PlaylistKey) -> bool {
    key == target
        || matches!((key, target), (
        PlaylistKey::Source { provider: ProviderId::Spotify, profile: Some(_), id },
        PlaylistKey::Source { provider: ProviderId::Spotify, profile: None, id: other },
    ) if id == other)
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(in crate::ui) enum Page {
    #[default]
    Home,
    Search,
    History,
    Tracks,
    Albums,
    Artists,
    Playlists,
    Playlist,
    SmartPlaylist,
    Object,
    Station,
    Video,
    Transfer,
    Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) enum LibraryTab {
    Tracks,
    Albums,
    Artists,
    Playlists,
}

impl LibraryTab {
    pub(in crate::ui) const ALL: [Self; 4] =
        [Self::Tracks, Self::Albums, Self::Artists, Self::Playlists];

    pub(in crate::ui) const fn page(self) -> Page {
        match self {
            Self::Tracks => Page::Tracks,
            Self::Albums => Page::Albums,
            Self::Artists => Page::Artists,
            Self::Playlists => Page::Playlists,
        }
    }

    pub(in crate::ui) const fn id(self) -> &'static str {
        match self {
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Playlists => "playlists",
        }
    }

    pub(in crate::ui) const fn label_key(self) -> &'static str {
        match self {
            Self::Tracks => "library.tracks",
            Self::Albums => "library.albums",
            Self::Artists => "library.artists",
            Self::Playlists => "library.playlists",
        }
    }

    pub(in crate::ui) fn label(self) -> &'static str {
        crate::localization::text(self.label_key())
    }
}

impl Page {
    pub(in crate::ui) const fn library_tab(self) -> Option<LibraryTab> {
        match self {
            Self::Tracks => Some(LibraryTab::Tracks),
            Self::Albums => Some(LibraryTab::Albums),
            Self::Artists => Some(LibraryTab::Artists),
            Self::Playlists => Some(LibraryTab::Playlists),
            _ => None,
        }
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) struct Target {
    pub(in crate::ui) key: PlaylistKey,
    pub(in crate::ui) name: String,
    pub(in crate::ui) artwork: Option<String>,
    pub(in crate::ui) link: Option<String>,
}

impl Target {
    pub(in crate::ui) fn from_item(
        provider: ProviderId,
        profile: Option<&str>,
        id: String,
        item: HomeItem,
    ) -> Self {
        Self {
            key: PlaylistKey::Source {
                provider,
                profile: profile.map(str::to_owned),
                id,
            },
            name: item.title,
            artwork: item.artwork,
            link: item.url,
        }
    }

    pub(in crate::ui) fn local(id: i64, name: String) -> Self {
        Self {
            key: PlaylistKey::Local(id),
            name,
            artwork: None,
            link: None,
        }
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) enum Route {
    Home,
    Search {
        kind: ObjectKind,
        query: String,
    },
    History,
    Library(LibraryTab),
    Playlist(Target),
    SmartPlaylist(i64),
    PublicMusic {
        link: crate::model::PublicLink,
    },
    Object(MusicTarget),
    Catalog {
        id: crate::music::CatalogId,
        hint: MusicTarget,
    },
    LocalTrack(Box<LocalTrackTarget>),
    Station(MusicTarget),
    Video,
    Transfer,
    Settings,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) struct MusicTarget {
    pub(in crate::ui) object: ObjectRef,
    pub(in crate::ui) profile: Option<String>,
    pub(in crate::ui) title: String,
    pub(in crate::ui) artwork: Option<String>,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::ui) struct LocalTrackTarget {
    pub(in crate::ui) key: PlaylistKey,
    pub(in crate::ui) track: PlaylistTrack,
}

impl Route {
    pub(in crate::ui) fn page(&self) -> Page {
        match self {
            Self::Home => Page::Home,
            Self::Search { .. } => Page::Search,
            Self::History => Page::History,
            Self::Library(tab) => tab.page(),
            Self::Playlist(_) => Page::Playlist,
            Self::SmartPlaylist(_) => Page::SmartPlaylist,
            Self::PublicMusic { .. }
            | Self::Object(_)
            | Self::Catalog { .. }
            | Self::LocalTrack(_) => Page::Object,
            Self::Station(_) => Page::Station,
            Self::Video => Page::Video,
            Self::Transfer => Page::Transfer,
            Self::Settings => Page::Settings,
        }
    }

    pub(in crate::ui) fn same_destination(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::PublicMusic { link: a, .. }, Self::PublicMusic { link: b, .. }) => {
                a.same_address(b)
            }
            (Self::Catalog { id: a, .. }, Self::Catalog { id: b, .. }) => a == b,
            (Self::Object(a), Self::Object(b)) | (Self::Station(a), Self::Station(b)) => {
                a.object == b.object && a.profile == b.profile
            }
            (Self::Playlist(a), Self::Playlist(b)) => a.key == b.key,
            (Self::LocalTrack(a), Self::LocalTrack(b)) => {
                if a.track.media.is_some() && b.track.media.is_some() {
                    a.track.media == b.track.media
                } else {
                    a.key == b.key && a.track.id == b.track.id
                }
            }
            _ => self == other,
        }
    }

    pub(in crate::ui) fn music_target(&self) -> Option<&MusicTarget> {
        match self {
            Self::Object(target) | Self::Catalog { hint: target, .. } => Some(target),
            _ => None,
        }
    }

    pub(in crate::ui) fn catalog_id(&self) -> Option<&crate::music::CatalogId> {
        match self {
            Self::Catalog { id, .. } => Some(id),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
pub(in crate::ui) struct LibraryLocation {
    pub(in crate::ui) query: String,
    pub(in crate::ui) sources: Vec<Scope>,
    pub(in crate::ui) scroll: LibraryScroll,
    pub(in crate::ui) sort: LibrarySort,
    pub(in crate::ui) downloaded: bool,
    pub(in crate::ui) track_filters: crate::music::library::TrackFilters,
    pub(in crate::ui) group: Option<LibraryGroup>,
    pub(in crate::ui) ready: bool,
}

impl LibraryLocation {
    pub(in crate::ui) fn retain_current_sources(&mut self, keep: impl FnMut(&Scope) -> bool) {
        let count = self.sources.len();
        self.sources.retain(keep);
        if self.sources.len() != count {
            self.scroll = Default::default();
            self.ready = false;
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::ui) struct SpaceKey {
    pub(in crate::ui) kind: SpaceKind,
    pub(in crate::ui) provider: String,
    pub(in crate::ui) profile_id: String,
}

impl SpaceKey {
    pub(in crate::ui) fn all() -> Self {
        Self {
            kind: SpaceKind::All,
            provider: String::new(),
            profile_id: String::new(),
        }
    }

    pub(in crate::ui) fn from_sources(sources: &[Scope]) -> Self {
        match sources {
            [Scope::Local] => Self {
                kind: SpaceKind::Local,
                provider: String::new(),
                profile_id: String::new(),
            },
            [Scope::Provider { provider, profile }] => Self {
                kind: SpaceKind::Profile,
                provider: provider.as_str().to_owned(),
                profile_id: profile.clone(),
            },
            _ => Self::all(),
        }
    }

    pub(in crate::ui) fn to_sources(&self) -> Vec<Scope> {
        match self.kind {
            SpaceKind::All => Vec::new(),
            SpaceKind::Local => vec![Scope::Local],
            SpaceKind::Profile => ProviderId::ALL
                .into_iter()
                .find(|provider| provider.as_str() == self.provider)
                .map(|provider| {
                    vec![Scope::Provider {
                        provider,
                        profile: self.profile_id.clone(),
                    }]
                })
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::ui) struct SpaceView {
    pub(in crate::ui) query: String,
    pub(in crate::ui) sort: LibrarySort,
    pub(in crate::ui) downloaded: bool,
    pub(in crate::ui) group: Option<LibraryGroup>,
}

impl SpaceView {
    pub(in crate::ui) fn from_location(location: &LibraryLocation) -> Self {
        Self {
            query: location.query.clone(),
            sort: location.sort,
            downloaded: location.downloaded,
            group: location.group.clone(),
        }
    }

    pub(in crate::ui) fn apply(self, location: &mut LibraryLocation) {
        location.query = self.query;
        location.sort = self.sort;
        location.downloaded = self.downloaded;
        location.group = self.group;
    }

    pub(in crate::ui) fn decode(payload: Option<String>) -> Option<Self> {
        serde_json::from_str(payload?.as_str()).ok()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::ui) struct SpaceViewTicket {
    pub(in crate::ui) generation: u64,
    pub(in crate::ui) tab: LibraryTab,
    pub(in crate::ui) key: SpaceKey,
}

impl SpaceViewTicket {
    pub(in crate::ui) fn is_current(
        &self,
        generation: u64,
        tab: LibraryTab,
        key: &SpaceKey,
    ) -> bool {
        self.generation == generation && self.tab == tab && &self.key == key
    }
}

#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct LibraryScroll {
    pub(in crate::ui) offset: ListOffset,
    pub(in crate::ui) row: Option<EntryKey>,
}

#[derive(Clone, Default)]
pub(in crate::ui) struct PlaylistLocation {
    pub(in crate::ui) query: String,
    pub(in crate::ui) offset: ListOffset,
    pub(in crate::ui) sort: crate::ui::playlist::Sort,
    pub(in crate::ui) selection: Option<(usize, String)>,
}

#[derive(Clone, Eq, PartialEq)]
pub(in crate::ui) enum SearchResultKey {
    Public(crate::model::PublicLink),
    Saved(EntryKey),
    Catalog(ObjectRef, Option<String>),
}

#[derive(Clone, Default)]
pub(in crate::ui) struct SearchLocation {
    pub(in crate::ui) scroll: Pixels,
    pub(in crate::ui) session: Option<(ProviderId, String)>,
    pub(in crate::ui) sources: Option<crate::music::library::SearchSources>,
    pub(in crate::ui) focus: Option<SearchResultKey>,
    pub(in crate::ui) independent_scope: bool,
    pub(in crate::ui) independent_requested: bool,
}

#[derive(Clone)]
pub(in crate::ui) struct PublicRelation {
    pub(in crate::ui) link: PublicLink,
    pub(in crate::ui) disc_track: Option<(u32, u32)>,
}

/// The single page state kept by a history entry. The variant follows the
/// route kind, so one entry never carries state for two different pages.
#[derive(Clone)]
pub(in crate::ui) enum PageState {
    Scroll(Pixels),
    Search(SearchLocation),
    Artist(crate::ui::music::artist_profile::ArtistLocation),
    Release(crate::ui::music::release_profile::ReleaseLocation),
    History(ListOffset),
    Library(LibraryLocation),
    Playlist(PlaylistLocation),
}

impl PageState {
    fn for_route(route: &Route) -> Self {
        match route {
            Route::History => Self::History(ListOffset::default()),
            Route::Search { .. } => Self::Search(SearchLocation::default()),
            Route::Library(_) | Route::SmartPlaylist(_) => {
                Self::Library(LibraryLocation::default())
            }
            Route::Playlist(_) => Self::Playlist(PlaylistLocation::default()),
            _ => Self::Scroll(Pixels::ZERO),
        }
    }
}

struct Entry {
    route: Route,
    state: PageState,
    artwork_origin: Option<gpui::SpanId>,
    public_relation: Option<(PublicLink, PublicRelation)>,
    service_space: Option<ProviderId>,
}

impl Entry {
    fn new(route: Route) -> Self {
        let state = PageState::for_route(&route);
        Self {
            route,
            state,
            artwork_origin: None,
            public_relation: None,
            service_space: None,
        }
    }
}

pub(in crate::ui) struct Routes {
    history: Vec<Entry>,
    position: usize,
    selection: (u64, Instant),
}

pub(in crate::ui) enum CatalogPromotion {
    Unchanged,
    Updated,
    RestoreState,
}

impl Default for Routes {
    fn default() -> Self {
        Self::starting_at(Route::Home)
    }
}

impl Routes {
    pub(super) fn starting_at(route: Route) -> Self {
        Self {
            history: vec![Entry::new(route)],
            position: 0,
            selection: (0, Instant::now()),
        }
    }

    pub(in crate::ui) fn selection(&self) -> (u64, Instant) {
        self.selection
    }

    fn select(&mut self, position: usize) {
        self.position = position;
        self.selection = (self.selection.0.wrapping_add(1), Instant::now());
    }

    pub(in crate::ui) fn current(&self) -> &Route {
        &self.history[self.position].route
    }

    pub(in crate::ui) fn service_space(&self) -> Option<ProviderId> {
        self.history[self.position].service_space
    }

    pub(super) fn remember_service_space(&mut self, provider: Option<ProviderId>) {
        self.history[self.position].service_space = provider;
    }

    pub(super) fn video_section(&self) -> bool {
        self.history[..=self.position]
            .iter()
            .rev()
            .find(|entry| entry.route != Route::Settings)
            .is_some_and(|entry| entry.route == Route::Video)
    }

    pub(super) fn resume_music(&mut self) {
        let previous = self.history[..=self.position]
            .iter()
            .rev()
            .find(|entry| !matches!(entry.route, Route::Video | Route::Settings))
            .map(|entry| {
                (
                    entry.route.clone(),
                    entry.state.clone(),
                    entry.service_space,
                )
            });
        let (route, state, service) =
            previous.unwrap_or((Route::Home, PageState::Scroll(Pixels::ZERO), None));
        self.push(route);
        self.remember_service_space(service);
        self.remember(state);
    }

    pub(in crate::ui) fn promote_catalog(
        &mut self,
        id: CatalogId,
        hint: MusicTarget,
    ) -> CatalogPromotion {
        let matches = |entry: &Entry| entry.route.catalog_id() == Some(&id);
        let start = self.position
            - self.history[..self.position]
                .iter()
                .rev()
                .take_while(|entry| matches(entry))
                .count();
        let end = self.position
            + 1
            + self.history[self.position + 1..]
                .iter()
                .take_while(|entry| matches(entry))
                .count();
        if start == self.position && end == start + 1 && matches(&self.history[start]) {
            return CatalogPromotion::Unchanged;
        }

        let restore_state = start != self.position;
        self.history[start].service_space = self.service_space();
        self.history[start].route = Route::Catalog { id, hint };
        self.history.drain(start + 1..end);
        self.position = start;
        if restore_state {
            CatalogPromotion::RestoreState
        } else {
            CatalogPromotion::Updated
        }
    }

    pub(in crate::ui) fn restore(&mut self, route: Route) {
        self.history = vec![Entry::new(route)];
        self.select(0);
    }

    pub(in crate::ui) fn state(&self) -> &PageState {
        &self.history[self.position].state
    }

    pub(in crate::ui) fn remember(&mut self, state: PageState) {
        self.history[self.position].state = state;
    }

    pub(super) fn discard_library_scope(&mut self, scope: &Scope) {
        for entry in &mut self.history {
            if let PageState::Library(location) = &mut entry.state
                && location.sources.contains(scope)
            {
                location.retain_current_sources(|source| source != scope);
                SpaceView::default().apply(location);
            }
        }
    }

    pub(in crate::ui) fn push(&mut self, route: Route) {
        self.push_with_public_relation(route, None);
    }

    pub(super) fn push_with_public_relation(
        &mut self,
        route: Route,
        origin: Option<PublicRelation>,
    ) {
        if !self.current().same_destination(&route) {
            let public_relation = origin.and_then(|origin| match self.current() {
                Route::PublicMusic { link } => Some((link.clone(), origin)),
                _ => None,
            });
            let inherited_sources = matches!(route, Route::Library(_))
                .then(|| {
                    self.history[..=self.position]
                        .iter()
                        .rev()
                        .find_map(|entry| match (&entry.route, &entry.state) {
                            (Route::Library(_), PageState::Library(location)) => {
                                Some(location.sources.clone())
                            }
                            _ => None,
                        })
                })
                .flatten();
            self.history.truncate(self.position + 1);
            let inherit = matches!(
                route,
                Route::Object(_)
                    | Route::Catalog { .. }
                    | Route::Playlist(_)
                    | Route::Station(_)
                    | Route::LocalTrack(_)
            );
            let mut entry = Entry::new(route);
            entry.public_relation = public_relation;
            if inherit {
                entry.service_space = self.service_space();
            }
            if let Some(sources) = inherited_sources
                && let PageState::Library(location) = &mut entry.state
            {
                location.sources = sources;
            }
            self.history.push(entry);
            if self.history.len() > NAVIGATION_HISTORY_LIMIT {
                self.history.remove(0);
            }
            self.select(self.history.len() - 1);
        }
    }

    pub(super) fn public_relation_for_back(&self) -> Option<PublicRelation> {
        let Entry {
            route: Route::PublicMusic { link },
            ..
        } = self.history.get(self.position.checked_sub(1)?)?
        else {
            return None;
        };
        let (source, origin) = self.history[self.position].public_relation.as_ref()?;
        source.same_address(link).then(|| origin.clone())
    }

    pub(in crate::ui) fn can_step(&self, forward: bool) -> bool {
        if forward {
            self.position + 1 < self.history.len()
        } else {
            self.position > 0
        }
    }

    pub(super) fn record_artwork_arrival(
        &mut self,
        previous: &Route,
        source: gpui::SpanId,
    ) -> bool {
        if self.current().same_destination(previous) {
            return false;
        }
        self.history[self.position].artwork_origin = Some(source);
        true
    }

    pub(super) fn artwork_origin_for_step(&self, forward: bool) -> Option<gpui::SpanId> {
        let destination = if forward {
            self.position + 1
        } else {
            self.position
        };
        self.history.get(destination)?.artwork_origin
    }

    pub(in crate::ui) fn step(&mut self, forward: bool) {
        if self.can_step(forward) {
            if forward {
                self.select(self.position + 1);
            } else {
                self.select(self.position - 1);
            }
        }
    }

    pub(in crate::ui) fn remove_local(&mut self, id: i64) {
        self.remove_playlist(&PlaylistKey::Local(id));
    }

    pub(in crate::ui) fn remove_playlist(&mut self, key: &PlaylistKey) {
        self.remove_playlist_routes(
            |entry| matches!(&entry.route, Route::Playlist(target) if same_playlist(key, &target.key)),
        );
    }

    pub(in crate::ui) fn remove_smart(&mut self, id: i64) {
        self.remove_playlist_routes(|entry| entry.route == Route::SmartPlaylist(id));
    }

    fn remove_playlist_routes(&mut self, matches: impl Fn(&Entry) -> bool) {
        let current_deleted = matches(&self.history[self.position]);
        let mut retained_before = self.history[..self.position]
            .iter()
            .filter(|route| !matches(route))
            .count();
        self.history.retain(|route| !matches(route));
        if current_deleted {
            let fallback = Route::Library(LibraryTab::Playlists);
            if self.history.get(retained_before).map(|entry| &entry.route) != Some(&fallback) {
                if retained_before > 0 && self.history[retained_before - 1].route == fallback {
                    retained_before -= 1;
                } else {
                    self.history.insert(retained_before, Entry::new(fallback));
                }
            }
        }
        if current_deleted {
            self.select(retained_before);
        } else {
            self.position = retained_before;
        }
    }

    pub(in crate::ui) fn rename_local(&mut self, id: i64, name: &str) {
        self.rename_playlist(&PlaylistKey::Local(id), name);
    }

    pub(in crate::ui) fn rename_playlist(&mut self, key: &PlaylistKey, name: &str) {
        for entry in &mut self.history {
            if let Route::Playlist(target) = &mut entry.route
                && same_playlist(key, &target.key)
            {
                target.name = name.to_owned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_sections_restore_music_context_and_follow_history() {
        let mut routes = Routes::starting_at(Route::Library(LibraryTab::Albums));
        routes.remember(PageState::Library(LibraryLocation {
            query: "ambient".into(),
            sources: vec![Scope::Local],
            downloaded: true,
            ..Default::default()
        }));
        routes.push(Route::Video);
        routes.push(Route::Settings);
        assert!(routes.video_section());
        routes.resume_music();
        assert!(!routes.video_section());
        assert!(matches!(
            routes.current(),
            Route::Library(LibraryTab::Albums)
        ));
        assert!(matches!(routes.state(), PageState::Library(location)
            if location.query == "ambient"
                && location.sources == [Scope::Local]
                && location.downloaded));
        routes.step(false);
        assert!(routes.video_section());
        routes.step(false);
        assert!(routes.video_section());
        routes.step(false);
        assert!(!routes.video_section());
        routes.step(true);
        assert!(routes.video_section());
    }

    #[test]
    fn a_video_start_has_a_music_destination_without_clearing_history() {
        let mut routes = Routes::starting_at(Route::Video);
        routes.resume_music();
        assert!(matches!(routes.current(), Route::Home));
        assert!(routes.can_step(false));
        routes.step(false);
        assert!(routes.video_section());
    }

    fn album(id: &str) -> MusicTarget {
        MusicTarget {
            object: ObjectRef {
                provider: ProviderId::YandexMusic,
                kind: ObjectKind::Album,
                id: id.into(),
            },
            profile: None,
            title: "Альбом".into(),
            artwork: None,
        }
    }

    #[test]
    fn alias_resolved_after_back_removes_the_duplicate_forward_step() {
        let canonical = CatalogId::parse("01aa1201201201201201201201201201").unwrap();
        let first = album("11");
        let second = album("22");
        let mut routes = Routes::default();
        routes.push(Route::Object(first.clone()));
        assert!(routes.record_artwork_arrival(&Route::Home, 10));
        routes.remember(PageState::Scroll(gpui::px(24.)));
        let original = routes.selection();
        routes.push(Route::Object(second.clone()));
        assert!(routes.record_artwork_arrival(&Route::Object(first.clone()), 20));
        assert!(matches!(
            routes.promote_catalog(canonical.clone(), second),
            CatalogPromotion::Updated
        ));

        routes.step(false);
        let after_back = routes.selection();
        assert_ne!(after_back.0, original.0);
        assert!(matches!(
            routes.promote_catalog(canonical.clone(), first.clone()),
            CatalogPromotion::Updated
        ));
        assert_eq!(routes.selection(), after_back);
        assert_eq!(routes.current().catalog_id(), Some(&canonical));
        assert!(routes.current().music_target() == Some(&first));
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == gpui::px(24.)));
        assert!(!routes.can_step(true));
        assert_eq!(routes.artwork_origin_for_step(false), Some(10));
        routes.step(false);
        assert_eq!(routes.artwork_origin_for_step(true), Some(10));
    }

    #[test]
    fn alias_promotion_keeps_the_first_state_and_the_outer_navigation_steps() {
        let canonical = CatalogId::parse("01aa1201201201201201201201201201").unwrap();
        let catalog = |hint| Route::Catalog {
            id: canonical.clone(),
            hint,
        };
        let mut routes = Routes::default();
        routes.push(catalog(album("11")));
        assert!(routes.record_artwork_arrival(&Route::Home, 10));
        routes.remember(PageState::Scroll(gpui::px(24.)));
        let left = routes.current().clone();
        let middle = album("22");
        routes.push(Route::Object(middle.clone()));
        assert!(routes.record_artwork_arrival(&left, 20));
        routes.remember(PageState::Scroll(gpui::px(32.)));
        let right = catalog(album("33"));
        routes.push(right.clone());
        assert!(routes.record_artwork_arrival(&Route::Object(middle.clone()), 30));
        routes.push(Route::History);
        assert!(routes.record_artwork_arrival(&right, 40));
        let separated = album("44");
        routes.push(catalog(separated.clone()));
        assert!(routes.record_artwork_arrival(&Route::History, 50));
        for _ in 0..3 {
            routes.step(false);
        }
        let selected = routes.selection();

        assert!(matches!(
            routes.promote_catalog(canonical.clone(), middle.clone()),
            CatalogPromotion::RestoreState
        ));
        assert_eq!(routes.selection(), selected);
        assert!(routes.current().music_target() == Some(&middle));
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == gpui::px(24.)));
        assert_eq!(routes.artwork_origin_for_step(false), Some(10));
        assert_eq!(routes.artwork_origin_for_step(true), Some(40));
        assert!(matches!(
            routes.promote_catalog(canonical, middle),
            CatalogPromotion::Unchanged
        ));
        routes.step(true);
        assert!(routes.current() == &Route::History);
        assert_eq!(routes.artwork_origin_for_step(false), Some(40));
        assert_eq!(routes.artwork_origin_for_step(true), Some(50));
        routes.step(true);
        assert!(routes.current().music_target() == Some(&separated));
        assert!(!routes.can_step(true));
    }

    #[test]
    fn restored_route_starts_a_new_history() {
        let mut routes = Routes::default();
        routes.push(Route::History);
        routes.restore(Route::Settings);
        assert!(routes.current() == &Route::Settings);
        assert!(!routes.can_step(false));
        assert!(!routes.can_step(true));
        routes.push(Route::History);
        routes.step(false);
        assert!(routes.current() == &Route::Settings);
    }

    #[test]
    fn old_navigation_entries_are_evicted_without_losing_the_current_route() {
        let mut routes = Routes::default();
        for index in 0..(NAVIGATION_HISTORY_LIMIT + 5) {
            routes.push(Route::Search {
                kind: ObjectKind::Track,
                query: index.to_string(),
            });
        }
        assert!(matches!(routes.current(), Route::Search { query, .. } if query == "260"));
        let mut steps = 0;
        while routes.can_step(false) {
            routes.step(false);
            steps += 1;
        }
        assert_eq!(steps, NAVIGATION_HISTORY_LIMIT - 1);
        assert!(matches!(routes.current(), Route::Search { query, .. } if query == "5"));
    }

    #[test]
    fn artwork_origin_survives_replacing_an_entry_in_full_history() {
        let mut routes = Routes::default();
        for index in 0..NAVIGATION_HISTORY_LIMIT {
            routes.push(Route::Search {
                kind: ObjectKind::Track,
                query: index.to_string(),
            });
        }
        let previous = routes.current().clone();
        let source = crate::ui::workspace::HERO_ARTWORK_SPAN;
        assert!(!routes.record_artwork_arrival(&previous, source));
        routes.push(Route::History);
        assert_eq!(routes.position, NAVIGATION_HISTORY_LIMIT - 1);
        assert!(routes.record_artwork_arrival(&previous, source));
        assert_eq!(routes.artwork_origin_for_step(false), Some(source));
        routes.step(false);
        assert_eq!(routes.artwork_origin_for_step(true), Some(source));
    }

    #[test]
    fn library_filters_and_scroll_belong_to_history_entries() {
        let mut routes = Routes::default();
        let sources = vec![
            Scope::Provider {
                provider: ProviderId::Spotify,
                profile: "first-profile".into(),
            },
            Scope::Local,
        ];
        routes.push(Route::Library(LibraryTab::Tracks));
        routes.remember(PageState::Library(LibraryLocation {
            query: "First Filter".into(),
            sources: sources.clone(),
            scroll: LibraryScroll {
                offset: ListOffset {
                    item_ix: 42,
                    offset_in_item: gpui::px(6.),
                },
                row: None,
            },
            sort: LibrarySort::Artist,
            downloaded: true,
            ..Default::default()
        }));
        routes.push(Route::Library(LibraryTab::Albums));
        routes.remember(PageState::Library(LibraryLocation {
            query: "Saved albums".into(),
            ..Default::default()
        }));
        routes.push(Route::Library(LibraryTab::Tracks));
        assert!(matches!(routes.state(), PageState::Library(place) if place.query.is_empty()));
        routes.remember(PageState::Library(LibraryLocation {
            query: "Second Filter".into(),
            ..Default::default()
        }));
        routes.step(false);
        assert!(
            matches!(routes.state(), PageState::Library(place) if place.query == "Saved albums")
        );
        routes.step(false);
        let PageState::Library(restored) = routes.state() else {
            panic!("the first Liked entry lost its state");
        };
        assert_eq!(restored.query, "First Filter");
        assert_eq!(restored.sources, sources);
        assert_eq!(restored.sort, LibrarySort::Artist);
        assert!(restored.downloaded);
        assert_eq!(restored.scroll.offset.item_ix, 42);
        assert_eq!(restored.scroll.offset.offset_in_item, gpui::px(6.));
        routes.step(true);
        routes.step(true);
        let PageState::Library(restored) = routes.state() else {
            panic!("the second Liked entry lost its state");
        };
        assert_eq!(restored.query, "Second Filter");
    }

    #[test]
    fn a_new_library_tab_inherits_the_active_source() {
        let mut routes = Routes::default();
        routes.push(Route::Library(LibraryTab::Tracks));
        routes.remember(PageState::Library(LibraryLocation {
            sources: vec![Scope::Local],
            ..Default::default()
        }));

        routes.push(Route::Library(LibraryTab::Albums));
        let PageState::Library(albums) = routes.state() else {
            panic!("the albums tab is not a library page");
        };
        assert_eq!(albums.sources, vec![Scope::Local]);
        assert_eq!(
            SpaceKey::from_sources(&albums.sources),
            SpaceKey::from_sources(&[Scope::Local])
        );
        assert!(albums.query.is_empty());

        routes.push(Route::History);
        routes.push(Route::Library(LibraryTab::Playlists));
        let PageState::Library(playlists) = routes.state() else {
            panic!("the playlists tab is not a library page");
        };
        assert_eq!(playlists.sources, vec![Scope::Local]);

        routes.remember(PageState::Library(LibraryLocation::default()));
        routes.push(Route::Library(LibraryTab::Artists));
        let PageState::Library(artists) = routes.state() else {
            panic!("the artists tab is not a library page");
        };
        assert!(artists.sources.is_empty());
        assert_eq!(SpaceKey::from_sources(&artists.sources), SpaceKey::all());
    }

    #[test]
    fn each_page_keeps_the_state_kind_of_its_route() {
        let mut routes = Routes::default();
        routes.remember(PageState::Scroll(gpui::px(240.)));
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == gpui::px(240.)));

        routes.push(Route::Search {
            kind: ObjectKind::Album,
            query: "найденное".into(),
        });
        routes.remember(PageState::Scroll(gpui::px(96.)));
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == gpui::px(96.)));

        routes.push(Route::Playlist(Target::local(7, "Плейлист".into())));
        routes.remember(PageState::Playlist(PlaylistLocation {
            query: "строка".into(),
            offset: ListOffset {
                item_ix: 12,
                offset_in_item: gpui::px(3.),
            },
            sort: crate::ui::playlist::Sort::Artist,
            selection: Some((13, "row-13".into())),
        }));
        let PageState::Playlist(place) = routes.state() else {
            panic!("the playlist entry lost its query");
        };
        assert_eq!(place.query, "строка");
        assert_eq!(place.offset.item_ix, 12);
        assert!(place.sort == crate::ui::playlist::Sort::Artist);
        assert_eq!(place.selection, Some((13, "row-13".into())));

        routes.push(Route::Object(MusicTarget {
            object: ObjectRef {
                provider: ProviderId::Spotify,
                kind: ObjectKind::Track,
                id: "track".into(),
            },
            profile: None,
            title: "Трек".into(),
            artwork: None,
        }));
        routes.remember(PageState::Scroll(gpui::px(48.)));
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == gpui::px(48.)));
    }

    #[test]
    fn the_history_page_keeps_its_scroll_position() {
        let mut routes = Routes::default();
        routes.push(Route::History);
        routes.remember(PageState::History(ListOffset {
            item_ix: 12,
            offset_in_item: gpui::px(4.),
        }));
        routes.push(Route::Library(LibraryTab::Playlists));
        routes.step(false);
        let PageState::History(offset) = routes.state() else {
            panic!("the history entry lost its scroll position");
        };
        assert_eq!(offset.item_ix, 12);
        assert_eq!(offset.offset_in_item, gpui::px(4.));
        routes.push(Route::Library(LibraryTab::Playlists));
        routes.step(false);
        assert!(matches!(routes.state(), PageState::History(offset) if offset.item_ix == 12));
    }

    #[test]
    fn repeated_push_keeps_a_single_entry_and_its_state() {
        let mut routes = Routes::default();
        routes.push(Route::Library(LibraryTab::Playlists));
        routes.remember(PageState::Library(LibraryLocation {
            query: "Фильтр".into(),
            ..Default::default()
        }));
        routes.push(Route::Library(LibraryTab::Playlists));
        assert!(matches!(routes.state(), PageState::Library(place) if place.query == "Фильтр"));
        routes.step(false);
        assert!(routes.current() == &Route::Home);
        assert!(matches!(routes.state(), PageState::Scroll(offset) if *offset == Pixels::ZERO));
    }

    #[test]
    fn removing_a_local_playlist_returns_to_the_playlist_library() {
        let mut routes = Routes::default();
        routes.push(Route::Library(LibraryTab::Playlists));
        routes.remember(PageState::Library(LibraryLocation {
            query: "Локальный".into(),
            ..Default::default()
        }));
        routes.push(Route::Playlist(Target::local(4, "Открытый".into())));
        routes.remember(PageState::Playlist(PlaylistLocation {
            query: "фильтр".into(),
            offset: ListOffset {
                item_ix: 5,
                offset_in_item: gpui::px(1.),
            },
            ..Default::default()
        }));
        routes.remove_local(4);
        assert!(routes.current() == &Route::Library(LibraryTab::Playlists));
        assert!(matches!(routes.state(), PageState::Library(place) if place.query == "Локальный"));
        routes.step(false);
        assert!(routes.current() == &Route::Home);
    }

    #[test]
    fn deleting_a_smart_playlist_discards_its_history_and_preserves_a_manual_playlist_with_the_same_id()
     {
        let mut routes = Routes::default();
        let library = Route::Library(LibraryTab::Playlists);
        let manual = Route::Playlist(Target::local(4, "Ручной".into()));
        let smart = Route::SmartPlaylist(4);
        routes.push(library.clone());
        routes.push(manual.clone());
        routes.push(smart.clone());
        routes.push(Route::Search {
            kind: ObjectKind::Track,
            query: "Поиск".into(),
        });
        routes.push(smart.clone());
        routes.remove_smart(4);
        assert!(routes.current() == &library);
        routes.step(false);
        assert!(matches!(routes.current(), Route::Search { .. }));
        routes.step(false);
        assert!(routes.current() == &manual);
        routes.step(true);
        assert!(matches!(routes.current(), Route::Search { .. }));
        routes.step(true);
        assert!(routes.current() == &library);
        assert!(!routes.can_step(true));
    }

    #[test]
    fn space_keys_follow_the_single_selected_source() {
        assert_eq!(SpaceKey::from_sources(&[]), SpaceKey::all());
        assert_eq!(
            SpaceKey::from_sources(&[Scope::Local]),
            SpaceKey {
                kind: SpaceKind::Local,
                provider: String::new(),
                profile_id: String::new(),
            }
        );
        assert_eq!(
            SpaceKey::from_sources(&[Scope::Provider {
                provider: ProviderId::Jellyfin,
                profile: "profile-1".into(),
            }]),
            SpaceKey {
                kind: SpaceKind::Profile,
                provider: "jellyfin".into(),
                profile_id: "profile-1".into(),
            }
        );
        assert_eq!(
            SpaceKey::from_sources(&[
                Scope::Local,
                Scope::Provider {
                    provider: ProviderId::Spotify,
                    profile: "profile-1".into(),
                }
            ]),
            SpaceKey::all()
        );
        assert_eq!(
            SpaceKey::from_sources(&[
                Scope::Provider {
                    provider: ProviderId::Spotify,
                    profile: "first".into(),
                },
                Scope::Provider {
                    provider: ProviderId::Spotify,
                    profile: "second".into(),
                }
            ]),
            SpaceKey::all()
        );
    }

    #[test]
    fn a_space_key_restores_the_single_selected_source() {
        assert!(SpaceKey::all().to_sources().is_empty());
        assert_eq!(
            SpaceKey::from_sources(&[Scope::Local]).to_sources(),
            vec![Scope::Local]
        );
        let key = SpaceKey::from_sources(&[Scope::Provider {
            provider: ProviderId::Jellyfin,
            profile: "profile-1".into(),
        }]);
        assert_eq!(
            key.to_sources(),
            vec![Scope::Provider {
                provider: ProviderId::Jellyfin,
                profile: "profile-1".into(),
            }]
        );
        assert_eq!(
            SpaceKey {
                kind: SpaceKind::Profile,
                provider: "unknown".into(),
                profile_id: "profile".into(),
            }
            .to_sources(),
            Vec::new()
        );
    }

    #[test]
    fn stripping_a_source_invalidates_readiness_and_scroll() {
        let mut location = LibraryLocation {
            sources: vec![Scope::Provider {
                provider: ProviderId::Jellyfin,
                profile: "revoked".into(),
            }],
            scroll: LibraryScroll {
                offset: ListOffset {
                    item_ix: 7,
                    offset_in_item: gpui::px(2.),
                },
                row: None,
            },
            ready: true,
            ..LibraryLocation::default()
        };
        location.retain_current_sources(|scope| !matches!(scope, Scope::Provider { .. }));
        assert!(location.sources.is_empty());
        assert!(!location.ready);
        assert_eq!(location.scroll.offset.item_ix, 0);
    }

    #[test]
    fn a_restore_ticket_is_discarded_after_a_new_space_or_tab() {
        let ticket = SpaceViewTicket {
            generation: 4,
            tab: LibraryTab::Tracks,
            key: SpaceKey::from_sources(&[Scope::Local]),
        };
        assert!(ticket.is_current(
            4,
            LibraryTab::Tracks,
            &SpaceKey::from_sources(&[Scope::Local])
        ));
        assert!(!ticket.is_current(
            5,
            LibraryTab::Tracks,
            &SpaceKey::from_sources(&[Scope::Local])
        ));
        assert!(!ticket.is_current(
            4,
            LibraryTab::Albums,
            &SpaceKey::from_sources(&[Scope::Local])
        ));
        assert!(!ticket.is_current(
            4,
            LibraryTab::Tracks,
            &SpaceKey::from_sources(&[Scope::Provider {
                provider: ProviderId::Spotify,
                profile: "profile-1".into(),
            }])
        ));
    }

    #[test]
    fn a_space_view_round_trips_without_sources_or_scroll() {
        let location = LibraryLocation {
            query: "найденное".into(),
            track_filters: Default::default(),
            sources: vec![Scope::Local],
            sort: LibrarySort::Album,
            downloaded: true,
            group: Some(LibraryGroup::Album {
                title: "Альбом".into(),
                artist: "Артист".into(),
            }),
            scroll: LibraryScroll {
                offset: ListOffset {
                    item_ix: 12,
                    offset_in_item: gpui::px(3.),
                },
                row: None,
            },
            ready: true,
        };
        let saved = SpaceView::from_location(&location);
        let payload = serde_json::to_string(&saved).unwrap();
        let restored = SpaceView::decode(Some(payload)).unwrap();
        assert_eq!(restored, saved);
        let mut target = LibraryLocation::default();
        restored.apply(&mut target);
        assert_eq!(target.query, "найденное");
        assert_eq!(target.sort, LibrarySort::Album);
        assert!(target.downloaded);
        assert_eq!(
            target.group,
            Some(LibraryGroup::Album {
                title: "Альбом".into(),
                artist: "Артист".into(),
            })
        );
        assert!(target.sources.is_empty());
        assert_eq!(target.scroll.offset.item_ix, 0);
        assert_eq!(SpaceView::decode(Some("{not json".into())), None);
        assert_eq!(SpaceView::decode(None), None);
    }

    #[test]
    fn renaming_a_local_playlist_updates_every_history_entry() {
        let mut routes = Routes::default();
        routes.push(Route::Playlist(Target::local(9, "Старое".into())));
        routes.push(Route::Library(LibraryTab::Playlists));
        routes.push(Route::Playlist(Target::local(9, "Старое".into())));
        routes.rename_local(9, "Новое");
        let names = |routes: &Routes| match routes.current() {
            Route::Playlist(target) => target.name.clone(),
            _ => String::new(),
        };
        assert_eq!(names(&routes), "Новое");
        routes.step(false);
        routes.step(false);
        assert_eq!(names(&routes), "Новое");
    }
}
