use std::{collections::BTreeMap, sync::Arc};

use gpui::{Context, Task};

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
    active: &FeedSource,
    sources: &[FeedSource],
) -> Option<super::HomeSpace> {
    let selected = space.feed()?;
    (selected != active && !sources.contains(selected)).then_some(super::HomeSpace::All)
}

#[derive(Default)]
pub(super) struct Feeds(BTreeMap<FeedSource, Entry>);

struct Entry {
    content: Option<HomeContent>,
    job: Option<Job>,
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
            HomeContent::Loading | HomeContent::Fresh(_) => None,
        }
    }
}

fn snapshot(content: &HomeContent) -> Option<&Snapshot> {
    match content {
        HomeContent::Fresh(snapshot)
        | HomeContent::Partial { snapshot, .. }
        | HomeContent::Cached { snapshot, .. } => Some(snapshot),
        HomeContent::Loading | HomeContent::Empty(_) => None,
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
                job: None,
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
        if source == active {
            return Feed {
                content: Some(&view.content),
                refreshing,
            };
        }
        let entry = self.0.get(source);
        Feed {
            content: entry.and_then(|entry| entry.content.as_ref()),
            refreshing: entry.is_none_or(|entry| entry.job.is_some()),
        }
    }
}

impl MainView {
    pub(in crate::ui) fn apply_connection_checks(
        &mut self,
        checks: Vec<ConnectionCheck>,
        cx: &mut Context<Self>,
    ) {
        for check in checks {
            if check
                .problem
                .as_ref()
                .is_some_and(|error| error.kind == ErrorKind::Revoked)
            {
                self.forget_account_playlists(
                    check.account.provider,
                    Some(&check.account.profile.id),
                    cx,
                );
            }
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
            let active = FeedSource::active(home);
            let source = FeedSource {
                provider: check.account.provider,
                profile: Some(check.account.profile.id.clone()),
            };
            if let Some(error) = check.problem {
                if source == active {
                    if self.state.note_connection_problem(
                        check.account.provider,
                        &check.account.profile.id,
                        error,
                    ) {
                        cx.notify();
                    }
                } else if let Some(entry) = self.home.feeds.0.get_mut(&source)
                    && entry.job.is_none()
                    && let Some(content) = &mut entry.content
                    && content.connection_problem(error)
                {
                    cx.notify();
                }
            } else if self
                .home
                .feeds
                .get(&source, &active, home, busy)
                .content
                .is_some_and(can_retry_feed)
            {
                let update_active = source == active;
                self.request_home_source(source, HomeSourceRequest::default(), update_active, cx);
            }
        }
    }
    pub(in crate::ui) fn invalidate_home_source(&mut self, provider: ProviderId) {
        self.home
            .feeds
            .0
            .retain(|source, _| source.provider != provider);
    }

    pub(in crate::ui) fn sync_home_sources(&mut self, cx: &mut Context<Self>) {
        if self.waiting_for_workspace_frame() {
            return;
        }
        let Some((view, _)) = self.state.home_view() else {
            return;
        };
        let active = FeedSource::active(view);
        let mut sources = FeedSource::available(view);
        sources.retain(|source| source != &active);
        self.home
            .feeds
            .0
            .retain(|source, _| sources.contains(source));
        if let Some(space) = retained_home_space(&self.home.space, &active, &sources) {
            self.home.space = space;
        }
        if self.music_page() == super::Page::Home {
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
        let Some((home, busy)) = self.state.home_view() else {
            return;
        };
        if source == FeedSource::active(home) {
            if !busy {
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
        let entry = self.home.feeds.0.entry(source.clone()).or_insert(Entry {
            content: Some(HomeContent::Loading),
            job: None,
        });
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
                cx.background_executor().spawn(crate::state::refresh_connected_feed(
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
                    if let Some(entry) = view.home.feeds.entry_for(&source, &work)
                        && matches!(entry.content, Some(HomeContent::Loading))
                    {
                        entry.content = Some(HomeContent::Fresh(snapshot));
                        cx.notify();
                    }
                });
            }
            let result = result.await;
            let _ = view.update(cx, |view, cx| {
                if update_active {
                    if view.home.feeds.entry_for(&source, &work).is_some() {
                        view.home.feeds.0.remove(&source);
                        if let (Ok(HomeSourceOutcome::Content(content)), Some(profile)) =
                            (result, source.profile.as_deref())
                            && view.state.replace_connection_feed(source.provider, profile, content)
                        {
                            cx.notify();
                        }
                    }
                    return;
                }
                let next = match result {
                    Ok(HomeSourceOutcome::Content(content)) => content,
                    Ok(HomeSourceOutcome::Obsolete { still_connected }) => {
                        if let Some(reschedule) = view.home.feeds.finish_obsolete(&source, &work, still_connected) {
                            if reschedule {
                                view.sync_home_sources(cx);
                            }
                            cx.notify();
                        }
                        return;
                    }
                    Err(issue) => HomeContent::Empty(issue),
                };
                if let Some(entry) = view.home.feeds.entry_for(&source, &work) {
                    entry.content = Some(match (
                        next,
                        entry.content.take(),
                    ) {
                        (HomeContent::Empty(issue), before)
                            if !matches!(&issue, Issue::Provider(error) if error.kind == ErrorKind::Revoked) => match before {
                            Some(HomeContent::Fresh(snapshot)
                            | HomeContent::Cached { snapshot, .. }
                            | HomeContent::Partial { snapshot, .. }) => {
                                HomeContent::Cached { snapshot, issue }
                            }
                            _ => HomeContent::Empty(issue),
                        },
                        (content, _) => content,
                    });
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
        if entry.content.as_ref().and_then(snapshot).is_some() {
            return Some(false);
        }
        if still_connected {
            self.0.remove(source);
        } else {
            entry.content = None;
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
                &active,
                &remaining
            ),
            None
        );
        assert_eq!(
            retained_home_space(&super::super::HomeSpace::Feed(other.clone()), &active, &[]),
            Some(super::super::HomeSpace::All)
        );
        assert_eq!(
            retained_home_space(&super::super::HomeSpace::Feed(other), &active, &remaining),
            None
        );
        assert_eq!(
            retained_home_space(&super::super::HomeSpace::All, &active, &remaining),
            None
        );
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
            },
        );
        assert_eq!(feeds.finish_obsolete(&source, &shown, true), Some(false));
        assert_eq!(
            feeds.0[&source].content.as_ref().and_then(super::snapshot),
            Some(&snapshot)
        );
        assert!(feeds.0[&source].job.is_none());
    }
}
