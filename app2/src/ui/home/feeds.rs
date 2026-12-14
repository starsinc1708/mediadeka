use std::{collections::BTreeMap, sync::Arc};

use gpui::{Context, Task, px};

use crate::{
    providers::{ErrorKind, ProviderId},
    state::{
        ActiveSession, ConnectionCheck, HomeContent, HomeSourceOutcome, HomeSourceRequest,
        HomeView, Issue,
    },
    storage::Snapshot,
};

use super::MainView;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::ui) struct FeedSource {
    pub(super) provider: ProviderId,
    pub(super) profile: Option<String>,
}

impl FeedSource {
    pub(super) fn active(home: &HomeView) -> Self {
        match &home.session {
            ActiveSession::Guest => Self {
                provider: guest_provider(),
                profile: None,
            },
            ActiveSession::Account {
                provider, profile, ..
            } => Self {
                provider: *provider,
                profile: Some(profile.id.clone()),
            },
        }
    }

    fn active_feed(home: &HomeView) -> Option<Self> {
        (!matches!(home.content, HomeContent::Independent)).then(|| Self::active(home))
    }

    fn is_active(&self, active: &Self, home: &HomeView) -> bool {
        self == active && !matches!(home.content, HomeContent::Independent)
    }

    pub(super) fn available(home: &HomeView) -> Vec<Self> {
        let mut sources: Vec<_> = home
            .accounts
            .iter()
            .map(|account| Self {
                provider: account.provider,
                profile: Some(account.profile.id.clone()),
            })
            .collect();
        let guest = guest_provider();
        if !sources.iter().any(|source| source.provider == guest) {
            sources.push(Self {
                provider: guest,
                profile: None,
            });
        }
        sources
    }
}

fn guest_provider() -> ProviderId {
    ProviderId::ALL
        .into_iter()
        .find(|provider| provider.capabilities().guest_home)
        .unwrap_or(ProviderId::YouTubeMusic)
}

fn retained_home_space(
    space: &super::HomeSpace,
    active: Option<&FeedSource>,
    sources: &[FeedSource],
) -> Option<super::HomeSpace> {
    let selected = space.feed()?;
    (Some(selected) != active && !sources.contains(selected)).then_some(super::HomeSpace::All)
}

#[derive(Default)]
pub(super) struct Feeds(BTreeMap<FeedSource, Entry>);

#[derive(Default)]
struct Entry {
    content: Option<HomeContent>,
    deferred: Option<HomeContent>,
    job: Option<Job>,
}

impl Entry {
    fn publish(&mut self, next: HomeContent, defer: bool) {
        let revoked = matches!(&next, HomeContent::Empty(Issue::Provider(error)) if error.kind == ErrorKind::Revoked);
        if revoked {
            self.job = None;
        }
        let previous = self.deferred.as_ref().or(self.content.as_ref());
        let next = match next {
            HomeContent::Empty(issue) if !revoked => match previous.and_then(snapshot) {
                Some(snapshot) => HomeContent::Cached {
                    snapshot: snapshot.clone(),
                    issue,
                },
                None => HomeContent::Empty(issue),
            },
            next => next,
        };
        if defer && !revoked {
            self.deferred = Some(next);
        } else {
            self.deferred = None;
            self.content = Some(next);
        }
    }
}

struct Job {
    request: Arc<HomeSourceRequest>,
    _task: Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.request.cancel();
    }
}

#[derive(Clone, Copy)]
pub(super) struct Feed<'a> {
    pub(super) content: Option<&'a HomeContent>,
    pub(super) refreshing: bool,
}

impl<'a> Feed<'a> {
    pub(super) fn cold(self) -> bool {
        self.snapshot().is_none()
            && self.issue().is_none()
            && (self.refreshing || matches!(self.content, Some(HomeContent::Loading)))
    }

    pub(super) fn can_refresh(self) -> bool {
        !self.refreshing
            && !self.cold()
            && !matches!(self.issue(), Some(Issue::Provider(error)) if error.needs_sign_in())
    }

    #[cfg(feature = "capture")]
    pub(super) fn status(self) -> &'static str {
        if self.refreshing || matches!(self.content, Some(HomeContent::Loading)) {
            return crate::tr!("home.source-refreshing");
        }
        if self.content.is_none() {
            return crate::tr!("home.source-disconnected");
        }
        match self.issue() {
            Some(Issue::Provider(error)) if error.needs_sign_in() => {
                crate::tr!("home.source-sign-in")
            }
            Some(Issue::Provider(error)) if error.kind == ErrorKind::Network => {
                crate::tr!("home.source-offline")
            }
            Some(_) => crate::tr!("home.source-refresh-failed"),
            None => crate::tr!("home.source-connected"),
        }
    }

    pub(super) fn snapshot(self) -> Option<&'a Snapshot> {
        self.content.and_then(snapshot)
    }

    pub(super) fn issue(self) -> Option<&'a Issue> {
        match self.content? {
            HomeContent::Partial { issue, .. }
            | HomeContent::Cached { issue, .. }
            | HomeContent::Empty(issue) => Some(issue),
            HomeContent::Independent | HomeContent::Loading | HomeContent::Fresh(_) => None,
        }
    }
}

fn snapshot(content: &HomeContent) -> Option<&Snapshot> {
    match content {
        HomeContent::Fresh(snapshot)
        | HomeContent::Partial { snapshot, .. }
        | HomeContent::Cached { snapshot, .. } => Some(snapshot),
        HomeContent::Independent | HomeContent::Loading | HomeContent::Empty(_) => None,
    }
}

fn can_retry_feed(content: &HomeContent) -> bool {
    match content {
        HomeContent::Partial { issue, .. }
        | HomeContent::Cached { issue, .. }
        | HomeContent::Empty(issue) => {
            matches!(issue, Issue::Provider(error) if error.kind != ErrorKind::Revoked)
        }
        _ => false,
    }
}

impl Feeds {
    #[cfg(feature = "capture")]
    pub(super) fn set_for_capture(&mut self, source: FeedSource, content: HomeContent) {
        self.0.insert(
            source,
            Entry {
                content: Some(content),
                ..Entry::default()
            },
        );
    }

    pub(super) fn get<'a>(
        &'a self,
        source: &FeedSource,
        active: &FeedSource,
        view: &'a HomeView,
        refreshing: bool,
    ) -> Feed<'a> {
        let entry = self.0.get(source);
        let pending = entry.is_some_and(|entry| entry.job.is_some() || entry.deferred.is_some());
        if source.is_active(active, view) {
            return Feed {
                content: Some(&view.content),
                refreshing: refreshing || pending,
            };
        }
        Feed {
            content: entry.and_then(|entry| entry.content.as_ref()),
            refreshing: entry.is_none() || pending,
        }
    }
}

impl MainView {
    fn defer_home_source_update(&self) -> bool {
        self.music_page() == super::Page::Home
            && !self.home.space.is_local()
            && self.scroll.offset().y < px(0.)
    }

    pub(in crate::ui) fn publish_deferred_home_sources(&mut self) {
        if !self
            .home
            .feeds
            .0
            .values()
            .any(|entry| entry.deferred.is_some())
        {
            return;
        }
        let Some((home, busy)) = self.state.home_view() else {
            return;
        };
        let active = FeedSource::active_feed(home);
        self.home.feeds.0.retain(|source, entry| {
            if active.as_ref() == Some(source) {
                if busy {
                    return true;
                }
                if let Some(content) = entry.deferred.take()
                    && let Some(profile) = source.profile.as_deref()
                {
                    self.state
                        .replace_connection_feed(source.provider, profile, content);
                }
                return entry.job.is_some();
            }
            if let Some(content) = entry.deferred.take() {
                entry.content = Some(content);
            }
            true
        });
    }

    #[cfg(feature = "capture")]
    pub(super) fn publish_home_source_for_capture(
        &mut self,
        source: FeedSource,
        content: HomeContent,
        cx: &mut Context<Self>,
    ) {
        let defer = self.defer_home_source_update();
        self.home
            .feeds
            .0
            .entry(source)
            .or_default()
            .publish(content, defer);
        cx.notify();
    }

    pub(in crate::ui) fn apply_connection_checks(
        &mut self,
        generation: u64,
        checks: Vec<ConnectionCheck>,
        cx: &mut Context<Self>,
    ) {
        if self.state.connection_check_generation() != Some(generation) {
            return;
        }
        let mut refresh_accounts = false;
        for check in checks {
            let Some((home, busy)) = self.state.home_view() else {
                return;
            };
            if busy
                || !home.accounts.iter().any(|account| {
                    account.provider == check.account.provider
                        && account.profile.id == check.account.profile.id
                })
            {
                continue;
            }
            refresh_accounts = true;
            let active = FeedSource::active(home);
            let source = FeedSource {
                provider: check.account.provider,
                profile: Some(check.account.profile.id.clone()),
            };
            if let Some(error) = check.problem {
                if error.kind == ErrorKind::Revoked {
                    self.forget_account_playlists(
                        check.account.provider,
                        Some(&check.account.profile.id),
                        cx,
                    );
                }
                if source == active {
                    if error.kind == ErrorKind::Revoked {
                        self.home.feeds.0.remove(&source);
                    } else if let Some(content) = self
                        .home
                        .feeds
                        .0
                        .get_mut(&source)
                        .and_then(|entry| entry.deferred.as_mut())
                    {
                        content.connection_problem(error.clone());
                    }
                    if self.state.note_connection_problem(
                        check.account.provider,
                        &check.account.profile.id,
                        error,
                    ) {
                        cx.notify();
                    }
                } else if let Some(entry) = self.home.feeds.0.get_mut(&source) {
                    if error.kind == ErrorKind::Revoked {
                        entry.publish(HomeContent::Empty(Issue::Provider(error)), false);
                        cx.notify();
                    } else if entry.job.is_none()
                        && let Some(content) = entry.deferred.as_mut().or(entry.content.as_mut())
                        && content.connection_problem(error)
                    {
                        cx.notify();
                    }
                }
            } else if !self.for_you_sources_paused() {
                let feed = self.home.feeds.get(&source, &active, home, busy);
                if !feed.refreshing && feed.content.is_some_and(can_retry_feed) {
                    let update_active = source == active;
                    self.request_home_source(
                        source,
                        HomeSourceRequest::default(),
                        update_active,
                        cx,
                    );
                }
            }
        }
        if refresh_accounts {
            self.refresh_sound_source_accounts(cx);
        }
    }
    pub(in crate::ui) fn invalidate_home_source(&mut self, provider: ProviderId) {
        self.home
            .feeds
            .0
            .retain(|source, _| source.provider != provider);
    }

    pub(super) fn for_you_sources_paused(&self) -> bool {
        !self.home_personalization_enabled()
            && self.music_page() == super::Page::Home
            && self
                .state
                .home_view()
                .is_some_and(|(home, _)| self.home_mode(home) == super::HomeMode::ForYou)
    }

    pub(super) fn suspend_home_personal_sources(&mut self) {
        if self.for_you_sources_paused() {
            self.home.feeds.0.retain(|_, entry| {
                entry.job = None;
                entry.deferred = None;
                if matches!(entry.content, Some(HomeContent::Loading)) {
                    entry.content = None;
                }
                entry.content.is_some()
            });
        }
    }

    pub(in crate::ui) fn sync_home_sources(&mut self, cx: &mut Context<Self>) {
        if self.waiting_for_workspace_frame() {
            return;
        }
        let Some((view, _)) = self.state.home_view() else {
            return;
        };
        let active = FeedSource::active_feed(view);
        let mut sources = FeedSource::available(view);
        let connected =
            |source: &FeedSource| Some(source) == active.as_ref() || sources.contains(source);
        self.home
            .shelf_pages
            .retain(|(source, _), _| connected(source));
        self.home
            .shelf_tabs
            .retain(|(source, _), _| connected(source));
        sources.retain(|source| Some(source) != active.as_ref());
        self.home.feeds.0.retain(|source, entry| {
            sources.contains(source)
                || (Some(source) == active.as_ref()
                    && (entry.deferred.is_some() || entry.job.is_some()))
        });
        if let Some(space) = retained_home_space(&self.home.space, active.as_ref(), &sources) {
            self.home.space = space;
        }
        if self.music_page() == super::Page::Home {
            self.load_home_personalization(cx);
            self.sync_home_daily_mix(cx);
            if self.for_you_sources_paused() {
                self.suspend_home_personal_sources();
                return;
            }
            if self.history.needs_load() {
                self.load_history(cx);
            }
            for source in self.home_visible_sources(&sources) {
                if !self.home.feeds.0.contains_key(source) {
                    self.request_home_source(
                        source.clone(),
                        HomeSourceRequest::for_startup(),
                        false,
                        cx,
                    );
                }
            }
        }
    }

    pub(super) fn refresh_home_source(&mut self, source: FeedSource, cx: &mut Context<Self>) {
        if self.for_you_sources_paused() {
            return;
        }
        let Some((home, busy)) = self.state.home_view() else {
            return;
        };
        if source.is_active(&FeedSource::active(home), home) {
            if !busy {
                self.home.feeds.0.remove(&source);
                self.run(crate::state::Intent::Refresh, cx);
            }
            return;
        }
        self.request_home_source(source, HomeSourceRequest::default(), false, cx);
    }

    fn request_home_source(
        &mut self,
        source: FeedSource,
        request: HomeSourceRequest,
        update_active: bool,
        cx: &mut Context<Self>,
    ) {
        let entry = self.home.feeds.0.entry(source.clone()).or_default();
        if entry.job.is_some() {
            return;
        }
        entry.content.get_or_insert(HomeContent::Loading);
        let request = Arc::new(request);
        let work = request.clone();
        let query = source.clone();
        let task = cx.spawn(async move |view, cx| {
            let (sender, receiver) = async_channel::bounded(1);
            let cached_request = work.clone();
            let result = if let Some(profile) = query.profile.clone() {
                cx.background_executor()
                    .spawn(crate::state::refresh_connected_feed(
                        (*cached_request).clone(),
                        (!update_active).then_some(sender),
                        query.provider,
                        profile,
                    ))
            } else {
                cx.background_executor().spawn(async move {
                    crate::state::refresh_guest_feed((*cached_request).clone(), sender)
                        .await
                        .map(HomeSourceOutcome::Content)
                })
            };
            if let Ok(snapshot) = receiver.recv().await {
                let _ = view.update(cx, |view, cx| {
                    let defer = view.defer_home_source_update();
                    if let Some(entry) = view.home.feeds.entry_for(&source, &work)
                        && matches!(entry.content, Some(HomeContent::Loading))
                        && entry.deferred.is_none()
                    {
                        entry.publish(HomeContent::Fresh(snapshot), defer);
                        cx.notify();
                    }
                });
            }
            let result = result.await;
            let _ = view.update(cx, |view, cx| {
                if update_active {
                    let defer = view.defer_home_source_update();
                    if let Some(entry) = view.home.feeds.entry_for(&source, &work) {
                        if let Ok(HomeSourceOutcome::Content(content)) = result
                            && let Some(profile) = source.profile.as_deref()
                        {
                            entry.publish(content, defer);
                            if entry.deferred.is_some() {
                                entry.job = None;
                                cx.notify();
                                return;
                            }
                            if let Some(content) = entry.content.take() {
                                view.state.replace_connection_feed(
                                    source.provider,
                                    profile,
                                    content,
                                );
                            }
                        }
                        view.home.feeds.0.remove(&source);
                        cx.notify();
                    }
                    return;
                }
                let next = match result {
                    Ok(HomeSourceOutcome::Content(content)) => content,
                    Ok(HomeSourceOutcome::Obsolete { still_connected }) => {
                        if let Some(reschedule) =
                            view.home
                                .feeds
                                .finish_obsolete(&source, &work, still_connected)
                        {
                            if reschedule {
                                view.sync_home_sources(cx);
                            }
                            cx.notify();
                        }
                        return;
                    }
                    Err(issue) => HomeContent::Empty(issue),
                };
                let defer = view.defer_home_source_update();
                if let Some(entry) = view.home.feeds.entry_for(&source, &work) {
                    entry.publish(next, defer);
                    entry.job = None;
                    cx.notify();
                }
            });
        });
        entry.job = Some(Job {
            request,
            _task: task,
        });
        cx.notify();
    }
}

impl Feeds {
    fn finish_obsolete(
        &mut self,
        source: &FeedSource,
        request: &Arc<HomeSourceRequest>,
        still_connected: bool,
    ) -> Option<bool> {
        let entry = self.entry_for(source, request)?;
        entry.job = None;
        if !still_connected {
            entry.content = None;
            entry.deferred = None;
        } else if entry
            .deferred
            .as_ref()
            .or(entry.content.as_ref())
            .and_then(snapshot)
            .is_some()
        {
            return Some(false);
        }
        if still_connected {
            self.0.remove(source);
        }
        Some(still_connected)
    }

    fn entry_for(
        &mut self,
        source: &FeedSource,
        request: &Arc<HomeSourceRequest>,
    ) -> Option<&mut Entry> {
        self.0.get_mut(source).filter(|entry| {
            entry
                .job
                .as_ref()
                .is_some_and(|job| Arc::ptr_eq(&job.request, request))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_active_profile_space_survives_source_sync() {
        let active = FeedSource {
            provider: ProviderId::Spotify,
            profile: Some("main".into()),
        };
        let other = FeedSource {
            provider: ProviderId::YandexMusic,
            profile: Some("other".into()),
        };
        let remaining = vec![other.clone()];
        assert_eq!(
            retained_home_space(
                &super::super::HomeSpace::Feed(active.clone()),
                Some(&active),
                &remaining
            ),
            None
        );
        assert_eq!(
            retained_home_space(
                &super::super::HomeSpace::Feed(other.clone()),
                Some(&active),
                &[]
            ),
            Some(super::super::HomeSpace::All)
        );
        assert_eq!(
            retained_home_space(
                &super::super::HomeSpace::Feed(other),
                Some(&active),
                &remaining
            ),
            None
        );
        assert_eq!(
            retained_home_space(&super::super::HomeSpace::All, Some(&active), &remaining),
            None
        );
    }

    #[test]
    fn connecting_youtube_releases_the_guest_selection_and_keeps_real_profiles() {
        use super::super::HomeSpace;
        use crate::{providers::Profile, storage::AccountSummary};

        let mut home = HomeView {
            session: ActiveSession::Guest,
            content: HomeContent::Independent,
            accounts: Vec::new(),
            switch_issue: None,
        };
        let guest = HomeSpace::Feed(FeedSource::active(&home));
        let retained = |home: &HomeView, selected: &HomeSpace| {
            retained_home_space(
                selected,
                FeedSource::active_feed(home).as_ref(),
                &FeedSource::available(home),
            )
        };
        assert_eq!(retained(&home, &guest), None);
        home.accounts.push(AccountSummary {
            provider: ProviderId::YouTubeMusic,
            profile: Profile {
                id: "my-youtube".into(),
                name: "YouTube fixture".into(),
            },
        });
        assert_eq!(retained(&home, &guest), Some(HomeSpace::All));
        let selected = HomeSpace::Feed(FeedSource {
            provider: ProviderId::YouTubeMusic,
            profile: Some("my-youtube".into()),
        });
        assert_eq!(retained(&home, &selected), None);
    }

    #[test]
    fn obsolete_feed_removes_only_the_owned_cold_rebind() {
        let source = FeedSource {
            provider: ProviderId::Jellyfin,
            profile: Some("fixture".into()),
        };
        let mut feeds = Feeds::default();
        let first = Arc::new(HomeSourceRequest::default());
        let replacement = Arc::new(HomeSourceRequest::default());
        let job = |request: &Arc<HomeSourceRequest>| Job {
            request: request.clone(),
            _task: Task::ready(()),
        };
        feeds.0.insert(
            source.clone(),
            Entry {
                content: Some(HomeContent::Loading),
                job: Some(job(&first)),
                ..Entry::default()
            },
        );
        assert_eq!(feeds.finish_obsolete(&source, &replacement, true), None);
        assert!(feeds.entry_for(&source, &first).is_some());
        assert_eq!(feeds.finish_obsolete(&source, &first, true), Some(true));
        assert!(!feeds.0.contains_key(&source));

        feeds.0.insert(
            source.clone(),
            Entry {
                content: Some(HomeContent::Loading),
                job: Some(job(&replacement)),
                ..Entry::default()
            },
        );
        assert_eq!(feeds.finish_obsolete(&source, &first, true), None);
        assert_eq!(
            feeds.finish_obsolete(&source, &replacement, false),
            Some(false)
        );
        let detached = &feeds.0[&source];
        assert!(detached.job.is_none() && detached.content.is_none());

        let snapshot = Snapshot::received(crate::providers::Home {
            title: "Visible preview".into(),
            items: Vec::new(),
            sections: Vec::new(),
        });
        let shown = Arc::new(HomeSourceRequest::default());
        feeds.0.insert(
            source.clone(),
            Entry {
                content: Some(HomeContent::Fresh(snapshot.clone())),
                job: Some(job(&shown)),
                ..Entry::default()
            },
        );
        assert_eq!(feeds.finish_obsolete(&source, &shown, true), Some(false));
        assert_eq!(
            feeds.0[&source].content.as_ref().and_then(super::snapshot),
            Some(&snapshot)
        );
        assert!(feeds.0[&source].job.is_none());
    }

    #[test]
    fn late_feed_waits_for_publication_and_revocation_discards_it() {
        let snapshot = Snapshot::received(crate::providers::Home {
            title: "Late feed".into(),
            items: Vec::new(),
            sections: Vec::new(),
        });
        let network = Issue::Provider(crate::providers::ProviderError {
            kind: ErrorKind::Network,
            message: String::new(),
        });
        let revoked = Issue::Provider(crate::providers::ProviderError {
            kind: ErrorKind::Revoked,
            message: String::new(),
        });
        let mut entry = Entry {
            content: Some(HomeContent::Loading),
            deferred: None,
            job: Some(Job {
                request: Arc::new(HomeSourceRequest::default()),
                _task: Task::ready(()),
            }),
        };
        entry.publish(HomeContent::Fresh(snapshot.clone()), true);
        entry.publish(HomeContent::Empty(network), true);
        assert!(matches!(entry.content, Some(HomeContent::Loading)));
        assert!(
            matches!(entry.deferred, Some(HomeContent::Cached { snapshot: ref cached, .. }) if cached == &snapshot)
        );
        entry.publish(HomeContent::Empty(revoked), true);
        assert!(entry.deferred.is_none());
        assert!(matches!(entry.content, Some(HomeContent::Empty(_))));
        assert!(entry.job.is_none());
    }
}
