#[cfg(feature = "capture")]
mod acceptance;
mod content;
mod editorial;
mod feeds;
mod fluid;
mod for_you;
mod listening;
mod mix;
mod personalization;
mod shelf_motion;
mod skeleton;
mod sources;

use std::{
    cell::Cell,
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

use gpui::{AnyElement, App, Context, FocusHandle, Window, div, prelude::*, px};

use crate::{
    music::ObjectRef,
    providers::{HomeItem, ProviderId},
};

use super::{
    MainView,
    components::{Activate, button, overlay::Select},
    design_system::adaptive_layout::{AdaptiveContent, LayoutBand},
    workspace::Page,
};
use feeds::{Feed, FeedSource, Feeds};
use shelf_motion::ShelfKey;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum HomeSpace {
    All,
    Local,
    Feed(FeedSource),
}

impl HomeSpace {
    pub(super) fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    pub(super) fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    pub(super) fn feed(&self) -> Option<&FeedSource> {
        match self {
            Self::Feed(source) => Some(source),
            Self::All | Self::Local => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HomeMode {
    Overview,
    Service,
    ForYou,
}

impl HomeMode {
    pub(super) const ALL: [Self; 3] = [Self::Overview, Self::Service, Self::ForYou];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Overview => "home-mode-overview",
            Self::Service => "home-mode-service",
            Self::ForYou => "home-mode-for-you",
        }
    }

    pub(super) const fn label_key(self) -> &'static str {
        match self {
            Self::Overview => "catalog.overview",
            Self::Service => "home.service-home",
            Self::ForYou => "home.for-you",
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    glass: super::components::glass_control::Material,
    compact: bool,
    short: bool,
    editorial: bool,
    content_width: f32,
    viewport_height: f32,
    columns: usize,
    card_width: f32,
    quick_columns: usize,
    quick_width: f32,
}

impl Layout {
    fn new(
        height: gpui::Pixels,
        adaptive: AdaptiveContent,
        glass: super::components::glass_control::Material,
    ) -> Self {
        let content_width = adaptive.width.max(1.);
        let compact = adaptive.compact();
        let short = height < px(500.);
        let maximum = match adaptive.band {
            LayoutBand::Narrow => 3,
            LayoutBand::Compact if short => 5,
            LayoutBand::Compact => 4,
            LayoutBand::Single => 5,
            LayoutBand::Standard => 6,
            LayoutBand::Expanded => 7,
        };
        let quick_maximum = match adaptive.band {
            LayoutBand::Narrow => 2,
            LayoutBand::Compact | LayoutBand::Single => 3,
            _ => 4,
        };
        let gap = crate::ui::fluid_glass::tokens::space::MD;
        let fit = |minimum: f32, maximum: usize| {
            (((content_width + gap) / (minimum + gap)) as usize).clamp(1, maximum)
        };
        let columns = fit(if short { 99. } else { 120. }, maximum);
        let quick_columns = fit(168., quick_maximum);
        let cell_width = |count| (content_width - gap * (count - 1) as f32) / count as f32;
        Self {
            glass,
            compact,
            short,
            editorial: false,
            content_width,
            viewport_height: f32::from(height),
            columns,
            card_width: cell_width(columns).min(if short { 112. } else { 186. }),
            quick_columns,
            quick_width: cell_width(quick_columns).min(252.),
        }
    }

    fn section_gap(self) -> f32 {
        if self.short {
            crate::ui::fluid_glass::tokens::space::MD
        } else {
            crate::ui::fluid_glass::tokens::space::XL
        }
    }

    fn continuation_rail(self) -> bool {
        !self.short && self.content_width >= 1050.
    }
}

pub(super) struct HomeUi {
    shelf_pages: BTreeMap<ShelfKey, usize>,
    shelf_turns: BTreeMap<ShelfKey, shelf_motion::ShelfTurn>,
    shelf_tabs: BTreeMap<ShelfKey, usize>,
    space: HomeSpace,
    modes: BTreeMap<HomeSpace, HomeMode>,
    mode_select: Select,
    feeds: Feeds,
    resume: Option<(crate::playback::CollectionKey, gpui::Task<()>)>,
    mix: mix::MixUi,
    personalization: personalization::Personalization,
    personalization_focus: FocusHandle,
    shelf_origins: [Rc<Cell<f32>>; 2],
    pub(super) queue_focus: FocusHandle,
    #[cfg(feature = "capture")]
    for_you_origin: Rc<Cell<f32>>,
}

#[derive(Clone, Copy)]
struct FeedContext<'a> {
    provider: ProviderId,
    profile: Option<&'a str>,
    combined: bool,
    profile_key: Option<u64>,
}

impl<'a> FeedContext<'a> {
    fn new(source: &'a FeedSource, combined: bool) -> Self {
        Self {
            provider: source.provider,
            profile: source.profile.as_deref(),
            combined,
            profile_key: None,
        }
    }

    fn with_profile_key(mut self) -> Self {
        self.profile_key = self.profile.map(|profile| {
            let mut identity = DefaultHasher::new();
            profile.hash(&mut identity);
            identity.finish()
        });
        self
    }

    fn id(self, prefix: &str, index: usize) -> String {
        let provider = self.provider.as_str();
        match (self.combined, self.profile_key) {
            (true, Some(profile)) => format!("{prefix}-{provider}-{profile:x}-{index}"),
            (true, None) => format!("{prefix}-{provider}-{index}"),
            (false, _) => format!("{prefix}-{index}"),
        }
    }

    fn key(self) -> FeedSource {
        FeedSource {
            provider: self.provider,
            profile: self.profile.map(str::to_owned),
        }
    }
}

impl HomeUi {
    pub(in crate::ui) fn space_provider(&self) -> Option<ProviderId> {
        self.space.feed().map(|feed| feed.provider)
    }

    pub(in crate::ui) fn catalog_search_sources(
        &self,
    ) -> Option<Vec<crate::music::library::Scope>> {
        use crate::music::library::Scope;
        match &self.space {
            HomeSpace::All => None,
            HomeSpace::Local => Some(vec![Scope::Local]),
            HomeSpace::Feed(source) => {
                Some(source.profile.as_ref().map_or_else(Vec::new, |profile| {
                    vec![Scope::Provider {
                        provider: source.provider,
                        profile: profile.clone(),
                    }]
                }))
            }
        }
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.mix.is_saving() || self.personalization.is_saving()
    }
    pub(super) fn new(cx: &App) -> Self {
        Self {
            shelf_pages: BTreeMap::new(),
            shelf_turns: BTreeMap::new(),
            shelf_tabs: BTreeMap::new(),
            space: HomeSpace::All,
            modes: BTreeMap::new(),
            mode_select: Select::new(21, cx)
                .with_menu_width(224.)
                .with_trigger_width(154.),
            feeds: Feeds::default(),
            resume: None,
            mix: mix::MixUi::default(),
            personalization: personalization::Personalization::default(),
            personalization_focus: cx.focus_handle().tab_index(personalization::TOGGLE_ORDER),
            shelf_origins: Default::default(),
            queue_focus: cx
                .focus_handle()
                .tab_index(for_you::QUEUE_ORDER)
                .tab_stop(true),
            #[cfg(feature = "capture")]
            for_you_origin: Default::default(),
        }
    }

    pub(super) fn prepare_page(&mut self, page: Page) {
        self.shelf_turns.clear();
        if page != Page::Home {
            self.mode_select.reset();
            self.resume = None;
            self.mix.clear();
        }
    }
}

impl MainView {
    fn track_home_section_origin(&self, position: Rc<Cell<f32>>) -> impl IntoElement {
        let scroll = self.scroll.clone();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), _, _| {
                position.set(f32::from(
                    bounds.top() - scroll.bounds().top() - scroll.offset().y,
                ));
            },
        )
        .absolute()
        .top_0()
        .left_0()
    }

    pub(super) fn home_feed(
        &self,
        home: Option<&crate::state::HomeView>,
        window: &Window,
        refreshing: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let glass = self.glass_controls(cx);
        let adaptive = self.adaptive_content(window);
        let layout = Layout::new(window.viewport_size().height, adaptive, glass);
        let Some(home) = home else {
            let pending = skeleton::loading(
                layout,
                None,
                (!self.reduced_motion).then(|| self.presentation_time()),
            );
            return div()
                .child(fluid::heading(layout, HomeMode::Overview).mb(px(layout.section_gap())))
                .child(pending)
                .into_any_element();
        };
        let active = FeedSource::active(home);
        let sources = FeedSource::available(home);
        let visible = self.home_visible_sources(&sources);
        let mode = self.home_mode(home);
        let editorial = self.home.space.is_all() && mode == HomeMode::Overview;
        let inline_switch = mode == HomeMode::ForYou
            && self.compact_personalization()
            && layout.content_width >= 640.;
        let heading = fluid::heading(layout, mode);
        let heading = if inline_switch {
            div()
                .flex()
                .items_center()
                .gap(px(crate::ui::fluid_glass::tokens::space::LG))
                .child(heading)
                .child(self.home_personalization_panel(layout, cx))
                .into_any_element()
        } else {
            heading.into_any_element()
        };
        let header = self.home_header(
            sources::HomeHeader {
                home,
                active: &active,
                visible: &visible,
                mode,
                refreshing,
            },
            heading,
            window,
            cx,
        );
        if mode == HomeMode::ForYou {
            let for_you = self.home_for_you(&visible, &active, home, refreshing, layout, cx);
            let enabled = self.home_personalization_enabled();
            let sources: Vec<_> = visible
                .iter()
                .copied()
                .filter(|source| {
                    enabled
                        && source.profile.is_some()
                        && source.provider.capabilities().recommendations
                })
                .map(|source| {
                    (
                        FeedContext::new(source, self.home.space.is_all()),
                        self.home.feeds.get(source, &active, home, refreshing),
                    )
                })
                .collect();
            let cold = sources.iter().any(|(_, feed)| feed.cold());
            let notices = self.home_feed_notices(&sources, cx);
            let show_loading = enabled && for_you.is_none() && cold;
            let show_empty = enabled && for_you.is_none() && !cold && notices.is_empty();
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(layout.section_gap()))
                .child(header)
                .when(!inline_switch, |page| {
                    page.child(self.home_personalization_panel(layout, cx))
                })
                .children(for_you)
                .children(notices)
                .when(show_loading, |page| {
                    page.child(crate::ui::components::content_state::loading_state(
                        "home-for-you-loading",
                        crate::tr!("home.feed-loading"),
                        cx,
                    ))
                })
                .when(show_empty, |page| {
                    page.child(
                        crate::ui::components::content_state::empty_state(
                            "home-for-you-empty",
                            crate::tr!("home.feeds-empty"),
                            Some(crate::tr!("home.discovery-empty-help")),
                            guise::IconName::Sparkles,
                            cx,
                        )
                        .child(self.home_overview_action(layout, cx)),
                    )
                })
                .into_any_element();
        }
        if mode == HomeMode::Service {
            let content = visible.first().map_or_else(
                || {
                    crate::ui::components::content_state::empty_state(
                        "home-service-empty",
                        crate::tr!("home.feed-empty"),
                        None,
                        guise::IconName::Disc3,
                        cx,
                    )
                    .into_any_element()
                },
                |source| {
                    let feed = self.home.feeds.get(source, &active, home, refreshing);
                    self.music_content(FeedContext::new(source, false), feed, layout, cx)
                        .into_any_element()
                },
            );
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(layout.section_gap()))
                .child(header)
                .child(content)
                .into_any_element();
        }
        let has_service_content = visible.iter().any(|source| {
            self.home
                .feeds
                .get(source, &active, home, refreshing)
                .snapshot()
                .is_some_and(|snapshot| {
                    let home = &snapshot.home;
                    home.items.iter().enumerate().any(|(index, item)| {
                        self.home_personalization_enabled()
                            || !crate::providers::personal_mix(home, source.provider, index)
                                && !ObjectRef::from_item(source.provider, item).is_some_and(
                                    |object| {
                                        object.kind == crate::music::ObjectKind::Station
                                            && object.id == crate::music::station::MY_WAVE
                                    },
                                )
                    })
                })
        });
        let content = if let [source] = visible.as_slice() {
            let feed = self.home.feeds.get(source, &active, home, refreshing);
            (!self.home.space.is_all()
                || has_service_content
                || feed.cold()
                || feed.issue().is_some())
            .then(|| {
                self.music_content(FeedContext::new(source, false), feed, layout, cx)
                    .into_any_element()
            })
        } else if visible.is_empty() {
            None
        } else {
            let mut provider_counts = BTreeMap::<_, usize>::new();
            for source in &visible {
                *provider_counts.entry(source.provider).or_default() += 1;
            }
            let feeds = visible
                .iter()
                .copied()
                .map(|source| {
                    let context = FeedContext::new(source, true);
                    let context = if provider_counts[&source.provider] > 1 {
                        context.with_profile_key()
                    } else {
                        context
                    };
                    (
                        context,
                        self.home.feeds.get(source, &active, home, refreshing),
                    )
                })
                .collect();
            self.combined_music_content(feeds, has_service_content, layout, cx)
                .map(IntoElement::into_any_element)
        };
        if editorial {
            return self.home_editorial(
                header.into_any_element(),
                editorial::Feed {
                    visible: &visible,
                    active: &active,
                    home,
                    refreshing,
                    has_service_content,
                    content,
                },
                Layout {
                    editorial,
                    ..layout
                },
                cx,
            );
        }
        let listening::Listening {
            spotlight,
            continuation,
            sections,
        } = self.home_listening(&visible, layout, cx);
        let pins = self.home_pins(&visible, layout, cx);
        let has_listening = spotlight.is_some() || continuation.is_some();
        let show_intro =
            !has_listening && sections.is_empty() && pins.is_none() && !has_service_content;
        let discover = self.home_discovery_entry(layout, 36, cx);
        let listening =
            if layout.continuation_rail() && spotlight.is_some() && continuation.is_some() {
                div()
                    .flex()
                    .items_start()
                    .gap(px(crate::ui::fluid_glass::tokens::space::XL))
                    .child(div().flex_1().min_w_0().children(spotlight))
                    .child(
                        div()
                            .w(px(layout.quick_width))
                            .flex_none()
                            .children(continuation),
                    )
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(layout.section_gap()))
                    .children(spotlight)
                    .children(continuation)
            };
        let discovery = (has_service_content || discover.is_some()).then(|| {
            div()
                .id("home-discovery-heading")
                .w_full()
                .flex()
                .items_center()
                .gap(px(crate::ui::fluid_glass::tokens::space::SM))
                .when(has_service_content, |row| {
                    row.child(div().flex_1().min_w_0().child(fluid::section_heading(
                        "home-discovery-title",
                        crate::tr!("home.combined-feed"),
                    )))
                })
                .children(discover)
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(layout.section_gap()))
            .child(header)
            .when(self.home.space.is_local(), |page| {
                page.children(self.native_home_releases(cx))
            })
            .when(has_listening, |page| page.child(listening))
            .children(pins)
            .children(sections)
            .when(show_intro, |page| {
                page.child(self.home_library_intro(layout, cx))
            })
            .when(discovery.is_some() || content.is_some(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(crate::ui::fluid_glass::tokens::space::SM))
                        .children(discovery)
                        .children(content),
                )
            })
            .into_any_element()
    }

    pub(super) fn home_visible_sources<'a>(
        &self,
        sources: &'a [FeedSource],
    ) -> Vec<&'a FeedSource> {
        match &self.home.space {
            HomeSpace::All => {
                let guest_snapshot = self.state.home_view().is_some_and(|(home, _)| {
                    matches!(home.session, crate::state::ActiveSession::Guest)
                        && matches!(
                            home.content,
                            crate::state::HomeContent::Fresh(_)
                                | crate::state::HomeContent::Cached { .. }
                                | crate::state::HomeContent::Empty(_)
                        )
                });
                sources
                    .iter()
                    .filter(|source| source.profile.is_some() || guest_snapshot)
                    .collect()
            }
            HomeSpace::Local => Vec::new(),
            HomeSpace::Feed(selected) => sources
                .iter()
                .filter(|source| *source == selected)
                .collect(),
        }
    }

    pub(super) fn home_mode(&self, home: &crate::state::HomeView) -> HomeMode {
        resolve_home_mode(
            self.home.modes.get(&self.home.space).copied(),
            &self.home.space,
            self.service_home_supported(home),
            self.for_you_supported(),
        )
    }

    pub(super) fn service_home_supported(&self, home: &crate::state::HomeView) -> bool {
        service_home_supported_in(&self.home.space, home)
    }

    pub(in crate::ui) fn open_local_mixes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(super::workspace::Route::Home, window, cx);
        self.select_home_space(HomeSpace::Local, cx);
        self.select_home_mode_from_content(HomeMode::ForYou, window, cx);
    }

    pub(super) fn for_you_supported(&self) -> bool {
        if (self.home.space.is_local() || self.home.space.is_all())
            && self
                .playlist
                .local
                .iter()
                .any(|playlist| playlist.has_files)
        {
            return true;
        }
        if !matches!(self.home.space, HomeSpace::All | HomeSpace::Feed(_)) {
            return false;
        }
        self.state.home_view().is_some_and(|(home, _)| {
            let sources = FeedSource::available(home);
            self.home_visible_sources(&sources)
                .into_iter()
                .any(|source| {
                    source.profile.is_some() && source.provider.capabilities().recommendations
                })
        })
    }
}

fn service_home_supported_in(space: &HomeSpace, home: &crate::state::HomeView) -> bool {
    let Some(source) = space.feed() else {
        return false;
    };
    let Some(profile) = source.profile.as_deref() else {
        return false;
    };
    if let crate::state::ActiveSession::Account {
        provider,
        profile: active,
        ..
    } = &home.session
        && *provider == source.provider
        && active.id == profile
    {
        return home.session.space_capabilities().home == crate::state::SpaceSupport::Yes;
    }
    source.provider.capabilities().home
        && home
            .accounts
            .iter()
            .any(|account| account.provider == source.provider && account.profile.id == profile)
}

fn open_track(
    source: &FeedSource,
    item: HomeItem,
    view: &mut MainView,
    window: &Window,
    cx: &mut Context<MainView>,
) {
    if let Some((home, _)) = view.state.home_view()
        && FeedSource::available(home).contains(source)
    {
        if item.id == "spotify:collection:tracks" || item.id == "browse:VLLM" {
            view.show_music_page(Page::Tracks, window, cx);
        } else {
            view.open_music_item(source.provider, source.profile.as_deref(), item, window, cx);
        }
    }
}

fn openable(provider: ProviderId, item: &HomeItem) -> bool {
    ObjectRef::from_item(provider, item).is_some()
        || matches!(
            item.id.as_str(),
            "spotify:collection:tracks" | "browse:VLLM"
        )
}

fn resolve_home_mode(
    stored: Option<HomeMode>,
    space: &HomeSpace,
    service: bool,
    for_you: bool,
) -> HomeMode {
    match stored {
        Some(HomeMode::Overview) => HomeMode::Overview,
        Some(HomeMode::Service) if service => HomeMode::Service,
        Some(HomeMode::ForYou) if for_you => HomeMode::ForYou,
        Some(_) => HomeMode::Overview,
        None if space.feed().is_some_and(|source| source.profile.is_some()) && service => {
            HomeMode::Service
        }
        None => HomeMode::Overview,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(provider: ProviderId, profile: Option<&str>) -> FeedSource {
        FeedSource {
            provider,
            profile: profile.map(str::to_owned),
        }
    }

    #[test]
    fn home_space_distinguishes_all_local_and_profiles_of_one_provider() {
        let first = source(ProviderId::Spotify, Some("first"));
        let second = source(ProviderId::Spotify, Some("second"));
        let all = HomeSpace::All;
        let local = HomeSpace::Local;
        assert!(all.is_all());
        assert!(local.is_local());
        assert_eq!(HomeSpace::Feed(first.clone()).feed(), Some(&first));
        assert_ne!(HomeSpace::Feed(first), HomeSpace::Feed(second));
        assert!(!HomeSpace::Feed(source(ProviderId::Spotify, Some("first"))).is_all());
    }

    #[test]
    fn home_mode_ids_and_label_keys_are_stable() {
        assert_eq!(HomeMode::Overview.id(), "home-mode-overview");
        assert_eq!(HomeMode::Service.label_key(), "home.service-home");
        assert_eq!(HomeMode::ForYou.label_key(), "home.for-you");
        assert_eq!(HomeMode::ALL.len(), 3);
    }

    #[test]
    fn a_profile_defaults_to_service_home_and_all_defaults_to_overview() {
        let profile = HomeSpace::Feed(source(ProviderId::Spotify, Some("main")));
        assert_eq!(
            resolve_home_mode(None, &profile, true, true),
            HomeMode::Service
        );
        assert_eq!(
            resolve_home_mode(None, &HomeSpace::All, true, true),
            HomeMode::Overview
        );
        assert_eq!(
            resolve_home_mode(None, &HomeSpace::Local, true, true),
            HomeMode::Overview
        );
        assert_eq!(
            resolve_home_mode(None, &profile, false, true),
            HomeMode::Overview
        );
    }

    #[test]
    fn service_mode_uses_the_selected_provider_and_profile() {
        use crate::{
            providers::{Capabilities, Profile},
            state::{ActiveSession, HomeContent, HomeView},
            storage::AccountSummary,
        };

        let profile = Profile {
            id: "shared-id".into(),
            name: "Viewer".into(),
        };
        let mut home = HomeView {
            session: ActiveSession::Account {
                provider: ProviderId::Spotify,
                profile: profile.clone(),
                capabilities: Capabilities {
                    home: false,
                    profile_selection: false,
                    device_code: false,
                },
            },
            accounts: vec![AccountSummary {
                provider: ProviderId::YandexMusic,
                profile,
            }],
            content: HomeContent::Loading,
            switch_issue: None,
        };
        let selected = HomeSpace::Feed(source(ProviderId::YandexMusic, Some("shared-id")));
        let unavailable = HomeSpace::Feed(source(ProviderId::YandexMusic, Some("missing")));
        let active = HomeSpace::Feed(source(ProviderId::Spotify, Some("shared-id")));
        assert!(service_home_supported_in(&selected, &home));
        assert!(!service_home_supported_in(&active, &home));
        assert!(!service_home_supported_in(&unavailable, &home));
        assert!(!service_home_supported_in(&HomeSpace::All, &home));
        assert!(!service_home_supported_in(&HomeSpace::Local, &home));

        home.session = ActiveSession::Guest;
        assert!(service_home_supported_in(&selected, &home));
        assert!(!service_home_supported_in(&active, &home));
        let guest = HomeSpace::Feed(source(ProviderId::YouTubeMusic, None));
        assert!(!service_home_supported_in(&guest, &home));
    }

    #[test]
    fn an_explicit_overview_survives_the_profile_default() {
        let profile = HomeSpace::Feed(source(ProviderId::Spotify, Some("main")));
        assert_eq!(
            resolve_home_mode(Some(HomeMode::Overview), &profile, true, true),
            HomeMode::Overview
        );
    }

    #[test]
    fn an_unavailable_mode_falls_back_to_overview() {
        let profile = HomeSpace::Feed(source(ProviderId::Spotify, Some("main")));
        assert_eq!(
            resolve_home_mode(Some(HomeMode::Service), &profile, false, true),
            HomeMode::Overview
        );
        assert_eq!(
            resolve_home_mode(Some(HomeMode::ForYou), &HomeSpace::Local, true, false),
            HomeMode::Overview
        );
    }
}
