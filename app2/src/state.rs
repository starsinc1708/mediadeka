mod home;
mod home_sources;
mod maintenance;
mod recovery;
#[cfg(all(test, windows))]
mod recovery_tests;
mod transitions;

pub(crate) use home_sources::{
    HomeSourceOutcome, HomeSourceRequest, refresh_connected_feed, refresh_guest_feed,
};
pub(crate) use maintenance::{ConnectionCheck, ConnectionMaintenance};

use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError,
    atomic::{AtomicBool, Ordering},
};

use crate::{
    music::library::Scope,
    providers::{Capabilities, ErrorKind, Profile, ProviderError, ProviderId, Session},
    storage::{Account, AccountSummary, CacheScope, Snapshot, Startup, Store, StoreError},
};

use self::home::saved_snapshot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Intent {
    Startup,
    Guest,
    SignIn(ProviderId),
    Connect(ProviderId),
    Disconnect(ProviderId),
    SwitchAccount,
    Refresh,
}

impl Intent {
    fn changes_account(self) -> bool {
        matches!(
            self,
            Self::SignIn(_)
                | Self::Connect(_)
                | Self::Disconnect(_)
                | Self::SwitchAccount
                | Self::Guest
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Request {
    intent: Intent,
    control: Arc<RequestControl>,
    selected_account: Option<(ProviderId, String)>,
    active_session: Option<ActiveSession>,
}

#[derive(Debug, Default)]
struct RequestControl {
    cancelled: Arc<AtomicBool>,
    connection_committed: AtomicBool,
    reconnect_account: OnceLock<Account>,
    commit: Mutex<CommitState>,
}

#[derive(Debug, Default)]
struct CommitState {
    login_save_started: bool,
}

#[derive(Debug, Default)]
pub(crate) enum Screen {
    #[default]
    Welcome,
    Pending(Intent),
    Cancelled(Intent),
    Home(HomeView),
    Failed(Failure),
}

#[derive(Debug)]
pub(crate) struct HomeView {
    pub session: ActiveSession,
    pub content: HomeContent,
    pub accounts: Vec<AccountSummary>,
    pub switch_issue: Option<Box<Issue>>,
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveSession {
    Guest,
    Account {
        provider: ProviderId,
        profile: Profile,
        capabilities: Capabilities,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SpaceSupport {
    Yes,
    No,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SpaceCapabilities {
    pub home: SpaceSupport,
    pub track_radio: SpaceSupport,
    pub like_write: SpaceSupport,
    pub playlist_append: SpaceSupport,
    pub original_download: SpaceSupport,
    pub profile_selection: bool,
    pub device_code: bool,
}

#[derive(Debug)]
pub(crate) enum HomeContent {
    Independent,
    Loading,
    Fresh(Snapshot),
    Partial { snapshot: Snapshot, issue: Issue },
    Cached { snapshot: Snapshot, issue: Issue },
    Empty(Issue),
}

#[derive(Debug)]
pub(crate) struct Failure {
    pub intent: Intent,
    pub issue: Issue,
}

#[derive(Debug)]
pub(crate) enum Issue {
    Provider(ProviderError),
    Storage(StoreError),
}

#[derive(Default)]
pub(crate) struct State {
    account_generation: u64,
    screen: Screen,
    pending: Option<Request>,
    home_preview: Option<HomeView>,
    previous_home: Option<HomeView>,
}

impl State {
    pub(crate) fn note_connection_problem(
        &mut self,
        provider: ProviderId,
        profile: &str,
        error: ProviderError,
    ) -> bool {
        let Screen::Home(view) = &mut self.screen else {
            return false;
        };
        if view.session.cache_scope() != CacheScope::Account(provider, profile) {
            return false;
        }
        view.content.connection_problem(error)
    }

    pub(crate) fn replace_connection_feed(
        &mut self,
        provider: ProviderId,
        profile: &str,
        content: HomeContent,
    ) -> bool {
        let Screen::Home(view) = &mut self.screen else {
            return false;
        };
        if view.session.cache_scope() != CacheScope::Account(provider, profile) {
            return false;
        }
        view.content = content;
        true
    }
    pub(crate) fn screen(&self) -> &Screen {
        &self.screen
    }

    pub(crate) fn has_pending_account_change(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|request| request.intent.changes_account())
    }

    pub(crate) fn connection_check_generation(&self) -> Option<u64> {
        (!self.has_pending_account_change()).then_some(self.account_generation)
    }

    pub(crate) fn home_view(&self) -> Option<(&HomeView, bool)> {
        match &self.screen {
            Screen::Home(home) => Some((home, false)),
            Screen::Pending(Intent::Startup) => self.home_preview.as_ref().map(|home| (home, true)),
            Screen::Pending(Intent::SwitchAccount | Intent::Guest) => self
                .home_preview
                .as_ref()
                .or(self.previous_home.as_ref())
                .map(|home| (home, true)),
            Screen::Pending(Intent::Refresh | Intent::Disconnect(_)) => {
                self.previous_home.as_ref().map(|home| (home, true))
            }
            Screen::Pending(Intent::Connect(_))
            | Screen::Cancelled(Intent::Connect(_))
            | Screen::Failed(Failure {
                intent: Intent::Connect(_),
                ..
            }) => self.previous_home.as_ref().map(|home| (home, false)),
            _ => None,
        }
    }

    pub(crate) fn set_home_preview(&mut self, request: &Request, home: HomeView) -> bool {
        if !matches!(
            request.intent,
            Intent::Startup | Intent::SwitchAccount | Intent::Guest
        ) || !self.accepts(request)
        {
            return false;
        }
        self.home_preview = Some(home);
        true
    }

    pub(crate) fn keeps_cached_preview(&self, next: &Screen) -> bool {
        self.home_preview.as_ref().is_some_and(|preview| {
            matches!(preview.content, HomeContent::Fresh(_))
                && match next {
                    Screen::Home(home) => {
                        preview.session.cache_scope() == home.session.cache_scope()
                    }
                    _ => matches!(self.screen, Screen::Pending(Intent::Startup)),
                }
        })
    }

    pub(crate) fn has_youtube_account(&self) -> bool {
        let home = self.home_view().map(|(home, _)| home);
        home.is_some_and(|home| {
            matches!(
                home.session,
                ActiveSession::Account {
                    provider: ProviderId::YouTubeMusic,
                    ..
                }
            ) || home
                .accounts
                .iter()
                .any(|account| account.provider == ProviderId::YouTubeMusic)
        })
    }

    pub(crate) fn begin(&mut self, intent: Intent) -> Request {
        self.begin_request(intent, None)
    }

    pub(crate) fn begin_account(&mut self, provider: ProviderId, profile_id: String) -> Request {
        self.begin_request(Intent::SwitchAccount, Some((provider, profile_id)))
    }

    fn begin_request(
        &mut self,
        intent: Intent,
        selected_account: Option<(ProviderId, String)>,
    ) -> Request {
        self.cancel();
        if intent.changes_account() {
            self.account_generation = self.account_generation.wrapping_add(1);
        }
        if matches!(
            intent,
            Intent::Refresh
                | Intent::SwitchAccount
                | Intent::Guest
                | Intent::Connect(_)
                | Intent::Disconnect(_)
        ) && matches!(self.screen, Screen::Home(_))
            && let Screen::Home(home) = std::mem::take(&mut self.screen)
        {
            self.previous_home = Some(home);
        }
        let selected_account = match intent {
            Intent::Connect(provider) | Intent::Disconnect(provider) => {
                self.previous_home.as_ref().and_then(|home| {
                    home.accounts
                        .iter()
                        .find(|account| account.provider == provider)
                        .map(|account| (provider, account.profile.id.clone()))
                })
            }
            _ => selected_account,
        };
        let request = Request::new(
            intent,
            selected_account,
            matches!(
                intent,
                Intent::Guest | Intent::Connect(_) | Intent::Disconnect(_)
            )
            .then(|| self.previous_home.as_ref().map(|home| home.session.clone()))
            .flatten(),
        );
        self.screen = Screen::Pending(intent);
        self.pending = Some(request.clone());
        request
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(request) = self.pending.take() {
            request.retire();
            self.restore_after_cancel(request.intent);
        }
    }

    pub(crate) fn cancel_remote_login_for_shutdown(&mut self) -> bool {
        let Some(request) = self
            .pending
            .as_ref()
            .filter(|request| matches!(request.intent, Intent::SignIn(_) | Intent::Connect(_)))
        else {
            return false;
        };
        if !request.try_cancel_remote_login() {
            return false;
        }
        let intent = request.intent;
        self.pending = None;
        self.restore_after_cancel(intent);
        true
    }

    fn restore_after_cancel(&mut self, intent: Intent) {
        let preview = self.home_preview.take().filter(|home| {
            intent == Intent::Startup && matches!(home.content, HomeContent::Fresh(_))
        });
        self.screen = self
            .previous_home
            .take()
            .or(preview)
            .map_or(Screen::Cancelled(intent), Screen::Home);
    }

    pub(crate) fn dismiss_connection(&mut self) -> bool {
        if let Some(request) = self.pending.as_ref()
            && matches!(request.intent, Intent::Connect(_))
            && !request.cancel_connection()
        {
            // Let the completed connection reach the UI before closing its modal.
            return false;
        }
        if matches!(
            self.screen,
            Screen::Pending(Intent::Connect(_))
                | Screen::Cancelled(Intent::Connect(_))
                | Screen::Failed(Failure {
                    intent: Intent::Connect(_),
                    ..
                })
        ) {
            self.cancel();
            if let Some(home) = self.previous_home.take() {
                self.screen = Screen::Home(home);
            }
        }
        true
    }

    pub(crate) fn can_leave_login(&self) -> bool {
        self.pending.as_ref().is_none_or(|request| {
            !matches!(request.intent, Intent::SignIn(_) | Intent::Connect(_))
                || request.cancel_connection()
        })
    }

    pub(crate) fn reset(&mut self) {
        self.cancel();
        self.previous_home = None;
        self.screen = Screen::Welcome;
    }

    pub(crate) fn accepts(&self, request: &Request) -> bool {
        self.pending.as_ref().is_some_and(|pending| {
            Arc::ptr_eq(&pending.control, &request.control) && !request.is_cancelled()
        })
    }

    pub(crate) fn finish(&mut self, request: &Request, next: Screen) -> bool {
        if !self.accepts(request) {
            return false;
        }
        request.retire();
        self.pending = None;
        if matches!(request.intent, Intent::Connect(_)) && !matches!(next, Screen::Home(_)) {
            self.screen = next;
            return true;
        }
        let preview = self
            .home_preview
            .take()
            .filter(|_| request.intent == Intent::Startup);
        let previous = self.previous_home.take().or(preview);
        self.screen = match (previous, next) {
            (Some(previous), Screen::Home(mut home))
                if matches!(request.intent, Intent::Connect(_) | Intent::Disconnect(_))
                    && !request.reconnects(&previous.session)
                    && previous.session.cache_scope() == home.session.cache_scope() =>
            {
                home.content = previous.content;
                Screen::Home(home)
            }
            (Some(home), Screen::Cancelled(_)) if !matches!(home.content, HomeContent::Loading) => {
                Screen::Home(home)
            }
            (Some(mut home), Screen::Failed(failure))
                if matches!(request.intent, Intent::Startup | Intent::Refresh) =>
            {
                home.content = match home.content {
                    HomeContent::Fresh(snapshot)
                    | HomeContent::Partial { snapshot, .. }
                    | HomeContent::Cached { snapshot, .. } => HomeContent::Cached {
                        snapshot,
                        issue: failure.issue,
                    },
                    HomeContent::Independent => {
                        home.switch_issue = Some(Box::new(failure.issue));
                        HomeContent::Independent
                    }
                    HomeContent::Loading | HomeContent::Empty(_) => {
                        HomeContent::Empty(failure.issue)
                    }
                };
                Screen::Home(home)
            }
            (Some(mut home), Screen::Failed(failure)) => {
                home.switch_issue = Some(Box::new(failure.issue));
                Screen::Home(home)
            }
            (_, next) => next,
        };
        true
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Request {
    pub(crate) fn is_startup(&self) -> bool {
        self.intent == Intent::Startup
    }

    pub(crate) fn disconnect_target(&self) -> Option<(ProviderId, &str)> {
        if matches!(self.intent, Intent::Disconnect(_)) {
            self.selected_account
                .as_ref()
                .map(|(provider, profile)| (*provider, profile.as_str()))
        } else {
            None
        }
    }

    fn new(
        intent: Intent,
        selected_account: Option<(ProviderId, String)>,
        active_session: Option<ActiveSession>,
    ) -> Self {
        Self {
            intent,
            control: Arc::new(RequestControl::default()),
            selected_account,
            active_session,
        }
    }

    pub(crate) fn cancel_flag(&self) -> &AtomicBool {
        &self.control.cancelled
    }

    fn cancel_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.control.cancelled)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel_flag().load(Ordering::SeqCst)
    }

    fn retire(&self) {
        let _commit = self.lock_commit();
        self.cancel_flag().store(true, Ordering::SeqCst);
    }

    fn cancel_connection(&self) -> bool {
        let _commit = self.lock_commit();
        self.cancel_uncommitted_login()
    }

    fn try_cancel_remote_login(&self) -> bool {
        let commit = match self.control.commit.try_lock() {
            Ok(commit) => commit,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        !commit.login_save_started && self.cancel_uncommitted_login()
    }

    fn cancel_uncommitted_login(&self) -> bool {
        if self.control.connection_committed.load(Ordering::Relaxed) {
            return false;
        }
        self.cancel_flag().store(true, Ordering::SeqCst);
        true
    }

    fn lock_commit(&self) -> MutexGuard<'_, CommitState> {
        self.control
            .commit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn commit_permit(&self) -> Option<MutexGuard<'_, CommitState>> {
        // Preparation, I/O wait for the write transaction, and vault writes happen before this
        // guard. Cancellation and the final SQLite commit share one ordering point.
        let commit = self.lock_commit();
        (!self.is_cancelled()).then_some(commit)
    }

    fn begin_login_save(&self) -> Result<(), Issue> {
        let mut commit = self.lock_commit();
        self.check_cancelled()?;
        commit.login_save_started = true;
        Ok(())
    }

    pub(crate) fn store_failure(&self, error: StoreError) -> Screen {
        self.failed(Issue::Storage(error))
    }

    pub(crate) fn login_preparation_failure(&self, store: &Store) -> Option<Screen> {
        if matches!(self.intent, Intent::Connect(_))
            && self.selected_account.is_some()
            && self.control.reconnect_account.get().is_none()
        {
            match self.requested_account(store) {
                Ok(account) => {
                    let _ = self.control.reconnect_account.set(account);
                }
                Err(issue) => return Some(self.failed(issue)),
            }
        }
        None
    }

    pub(crate) fn reconnected_provider(&self) -> Option<ProviderId> {
        self.control
            .reconnect_account
            .get()
            .filter(|_| self.control.connection_committed.load(Ordering::Relaxed))
            .map(|account| account.provider)
    }

    fn reconnects(&self, active: &ActiveSession) -> bool {
        self.control.reconnect_account.get().is_some_and(|account| {
            active.cache_scope() == CacheScope::Account(account.provider, &account.profile.id)
        })
    }

    pub(crate) fn home_preview(&self, store: &Store) -> Option<HomeView> {
        if self.is_cancelled() {
            return None;
        }
        let account = match self.intent {
            Intent::Startup => match store.startup().ok()? {
                Startup::Welcome | Startup::Guest => None,
                Startup::Account(account) => Some(account),
            },
            Intent::SwitchAccount => Some(self.requested_account(store).ok()?),
            Intent::Guest if self.active_session.is_some() => None,
            _ => return None,
        };
        let Some(account) = account else {
            return Some(self.home_view(store, ActiveSession::Guest, HomeContent::Independent));
        };
        let session = ActiveSession::from(&account);
        let snapshot = saved_snapshot(store, &session).filter(|_| {
            store
                .credentials(&account)
                .is_ok_and(|credentials| credentials.is_some())
                && store.account_binding_is_current(&account).unwrap_or(false)
        });
        let content = snapshot.map_or(HomeContent::Loading, HomeContent::Fresh);
        (!self.is_cancelled()).then(|| self.home_view(store, session, content))
    }

    fn check_cancelled(&self) -> Result<(), Issue> {
        if self.is_cancelled() {
            return Err(Issue::Provider(ProviderError {
                kind: ErrorKind::Cancelled,
                message: crate::tr!("session.cancelled").into(),
            }));
        }
        Ok(())
    }

    fn failed(&self, issue: Issue) -> Screen {
        self.failed_for(self.intent, issue)
    }

    fn failed_for(&self, intent: Intent, issue: Issue) -> Screen {
        Screen::Failed(Failure { intent, issue })
    }
}

impl ActiveSession {
    fn cache_scope(&self) -> CacheScope<'_> {
        match self {
            Self::Guest => CacheScope::Guest,
            Self::Account {
                provider, profile, ..
            } => CacheScope::Account(*provider, &profile.id),
        }
    }

    pub(crate) fn scope(&self) -> Option<Scope> {
        match self {
            Self::Guest => None,
            Self::Account {
                provider, profile, ..
            } => Some(Scope::Provider {
                provider: *provider,
                profile: profile.id.clone(),
            }),
        }
    }

    pub(crate) fn space_capabilities(&self) -> SpaceCapabilities {
        match self {
            Self::Guest => SpaceCapabilities {
                home: SpaceSupport::Yes,
                track_radio: SpaceSupport::Unknown,
                like_write: SpaceSupport::Yes,
                playlist_append: SpaceSupport::Yes,
                original_download: SpaceSupport::No,
                profile_selection: false,
                device_code: false,
            },
            Self::Account {
                provider,
                capabilities,
                ..
            } => {
                let declared = provider.capabilities();
                SpaceCapabilities {
                    home: support(capabilities.home && declared.home),
                    track_radio: support(declared.track_radio),
                    like_write: support(declared.like_write),
                    playlist_append: support(declared.playlist_append),
                    original_download: support(declared.original_download),
                    profile_selection: capabilities.profile_selection && declared.profile_selection,
                    device_code: capabilities.device_code && declared.device_code,
                }
            }
        }
    }
}

fn support(available: bool) -> SpaceSupport {
    if available {
        SpaceSupport::Yes
    } else {
        SpaceSupport::No
    }
}

impl From<&Account> for ActiveSession {
    fn from(account: &Account) -> Self {
        Self::Account {
            provider: account.provider,
            profile: account.profile.clone(),
            capabilities: account.capabilities,
        }
    }
}

impl From<Session> for ActiveSession {
    fn from(session: Session) -> Self {
        Self::Account {
            provider: session.provider,
            profile: session.profile,
            capabilities: session.capabilities,
        }
    }
}

impl std::fmt::Display for Issue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider(error) => formatter.write_str(&error.message),
            Self::Storage(error) => error.fmt(formatter),
        }
    }
}

impl From<StoreError> for Issue {
    fn from(error: StoreError) -> Self {
        Self::Storage(error)
    }
}

impl From<ProviderError> for Issue {
    fn from(error: ProviderError) -> Self {
        Self::Provider(error)
    }
}

fn invalid_response(message: &str) -> Issue {
    Issue::Provider(ProviderError {
        kind: ErrorKind::InvalidResponse,
        message: message.into(),
    })
}

fn input_issue(message: &str) -> Issue {
    Issue::Provider(ProviderError {
        kind: ErrorKind::InvalidInput,
        message: message.into(),
    })
}

fn missing_account() -> Issue {
    input_issue(crate::tr!("session.changed"))
}

#[cfg(test)]
#[path = "state/tests.rs"]
mod tests;
