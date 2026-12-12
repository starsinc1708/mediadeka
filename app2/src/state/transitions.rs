use std::{
    fs::File,
    ops::ControlFlow,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    providers::{self, ErrorKind, ProviderError, ProviderId, Session},
    runtime,
    storage::{Account, Startup, Store},
};

use super::{
    ActiveSession, HomeContent, Intent, Issue, Request, Screen, input_issue, invalid_response,
    missing_account,
    recovery::{check_home_binding, is_revoked_home},
};

enum LoginRoute {
    Cancelled,
    Active(Box<Session>, Account),
    Fallback(Startup),
}

impl LoginRoute {
    fn active(store: &Store, mut session: Session, binding: Account) -> Self {
        store.bind_spotify_credentials(&binding, &mut session.credentials);
        Self::Active(Box::new(session), binding)
    }
}

impl Request {
    #[cfg(test)]
    pub(crate) fn run(&self, store: &Store) -> Screen {
        runtime::wait(self.run_async(store))
    }

    pub(crate) async fn run_async(&self, store: &Store) -> Screen {
        let result = self.run_route(store).await;
        self.resolve(result)
    }

    async fn run_route(&self, store: &Store) -> Result<Screen, Issue> {
        self.check_cancelled()?;
        match self.intent {
            Intent::Startup | Intent::Refresh => {
                let route = self
                    .on_database(store, |work, store| {
                        if work.is_startup() {
                            store.retry_credential_cleanup();
                        }
                        work.prepare_route(&store)
                    })
                    .await?;
                self.load_route(store, route).await
            }
            Intent::Guest => self.select_guest(store).await,
            Intent::SwitchAccount => {
                let account = self
                    .on_database(store, |work, store| work.requested_account(&store))
                    .await?;
                self.select_existing_account(store, account).await
            }
            Intent::Disconnect(provider) => self.disconnect_account(store, provider).await,
            Intent::SignIn(_) | Intent::Connect(_) => Err(input_issue(crate::tr!("session.wait"))),
        }
    }

    #[cfg(test)]
    pub(crate) fn finish_login(
        &self,
        store: &Store,
        result: Result<Session, ProviderError>,
    ) -> Screen {
        runtime::wait(self.finish_login_async(store, result))
    }

    pub(crate) async fn finish_login_async(
        &self,
        store: &Store,
        result: Result<Session, ProviderError>,
    ) -> Screen {
        let result = self.apply_login(store, result).await;
        self.resolve(result)
    }

    async fn apply_login(
        &self,
        store: &Store,
        result: Result<Session, ProviderError>,
    ) -> Result<Screen, Issue> {
        self.check_cancelled()?;
        let session = result?;
        if !matches!(self.intent, Intent::SignIn(provider) | Intent::Connect(provider) if provider == session.provider)
            || session.profile.id.trim().is_empty()
        {
            return Err(invalid_response(crate::tr!("session.invalid-profile")));
        }
        let lock = self
            .lock_for_account_change(store, session.provider, false)
            .await?;
        let route = self
            .on_database(store, move |work, store| {
                let _lock = lock;
                work.save_login(&store, session)
            })
            .await?;
        match route {
            LoginRoute::Cancelled => Ok(Screen::Cancelled(self.intent)),
            LoginRoute::Active(session, binding) => {
                self.load_verified_home(store, *session, binding).await
            }
            LoginRoute::Fallback(route) => self.home_after_account_change(store, route).await,
        }
    }

    fn save_login(&self, store: &Store, session: Session) -> Result<LoginRoute, Issue> {
        self.begin_login_save()?;
        let committed = || {
            self.control
                .connection_committed
                .store(true, Ordering::Relaxed)
        };
        if self.intent == Intent::Connect(session.provider) {
            let route = if self.selected_account.is_some() {
                let previous = self
                    .control
                    .reconnect_account
                    .get()
                    .ok_or_else(missing_account)?;
                if previous.profile.id != session.profile.id {
                    return Err(input_issue(crate::tr!("session.same-account")));
                }
                store.reconnect_account(&session, previous, || self.commit_permit(), committed)?
            } else {
                store.connect_account(&session, || self.commit_permit(), committed)?
            };
            let Some(route) = route else {
                self.check_cancelled()?;
                return Err(missing_account());
            };
            crate::music::invalidate_account_cache(session.provider, &session.profile.id);
            return Ok(match route {
                Startup::Account(binding)
                    if self.selected_account.is_some()
                        && binding.provider == session.provider
                        && binding.profile.id == session.profile.id =>
                {
                    LoginRoute::active(store, session, binding)
                }
                route => LoginRoute::Fallback(route),
            });
        }
        let binding =
            store.use_account_with_receipt(&session, || self.commit_permit(), committed)?;
        let Some(binding) = binding else {
            return Ok(LoginRoute::Cancelled);
        };
        crate::music::invalidate_account_cache(session.provider, &session.profile.id);
        Ok(LoginRoute::active(store, session, binding))
    }

    async fn load_verified_home(
        &self,
        store: &Store,
        session: Session,
        binding: Account,
    ) -> Result<Screen, Issue> {
        let (active, content, binding) = self.load_bound_home(store, session, binding).await?;
        self.on_database(store, move |work, store| {
            work.check_cancelled()?;
            check_home_binding(&store, &binding, &content)?;
            Ok(work.home_with_content(&store, active, content))
        })
        .await
    }

    async fn disconnect_account(
        &self,
        store: &Store,
        provider: ProviderId,
    ) -> Result<Screen, Issue> {
        let Some((selected, id)) = &self.selected_account else {
            return Err(missing_account());
        };
        if *selected != provider {
            return Err(missing_account());
        }
        let lock = self.lock_for_account_change(store, provider, true).await?;
        let id = id.clone();
        let route = self
            .on_database(store, move |work, store| {
                let Some(route) =
                    store.disconnect_account(provider, &id, || work.commit_permit())?
                else {
                    work.check_cancelled()?;
                    return Err(missing_account());
                };
                crate::music::invalidate_account_cache(provider, &id);
                Ok(route)
            })
            .await?;
        if provider == ProviderId::SoundCloud {
            let directory = store.directory().to_path_buf();
            runtime::session()
                .spawn(move || {
                    let _lock = lock;
                    if let Err(error) = providers::clear_soundcloud_browser_session(
                        &directory,
                        &AtomicBool::new(false),
                    ) {
                        eprintln!("Не удалось очистить браузерную сессию SoundCloud: {error}");
                    }
                })
                .await;
        } else {
            drop(lock);
        }
        self.home_after_account_change(store, route).await
    }

    async fn lock_for_account_change(
        &self,
        store: &Store,
        provider: ProviderId,
        disconnecting: bool,
    ) -> Result<Option<File>, Issue> {
        let busy = match provider {
            ProviderId::YandexMusic => crate::tr!("session.yandex-busy"),
            ProviderId::SoundCloud if disconnecting => crate::tr!("session.soundcloud-busy"),
            _ => return Ok(None),
        };
        if let Some(lock) = store
            .lock_connection_async(provider, self.cancel_flag())
            .await?
        {
            return Ok(Some(lock));
        }
        self.check_cancelled()?;
        Err(ProviderError {
            kind: ErrorKind::Unavailable,
            message: busy.into(),
        }
        .into())
    }

    async fn home_after_account_change(
        &self,
        store: &Store,
        route: Startup,
    ) -> Result<Screen, Issue> {
        let route = if matches!(route, Startup::Welcome) {
            Startup::Guest
        } else {
            route
        };
        let session = match &route {
            Startup::Account(account) => ActiveSession::from(account),
            Startup::Guest | Startup::Welcome => ActiveSession::Guest,
        };
        let same_scope = self
            .active_session
            .as_ref()
            .is_some_and(|active| active.cache_scope() == session.cache_scope());
        let content = if same_scope {
            HomeContent::Loading
        } else {
            match self.load_route(store, route).await {
                Err(issue) => HomeContent::Empty(issue),
                Ok(screen) => return Ok(screen),
            }
        };
        Ok(self
            .on_database(store, move |work, store| {
                work.home_with_content(&store, session, content)
            })
            .await)
    }

    pub(super) fn requested_account(&self, store: &Store) -> Result<Account, Issue> {
        let Some((provider, id)) = &self.selected_account else {
            return Err(input_issue(crate::tr!("session.choose-account")));
        };
        store.account(*provider, id)?.ok_or_else(missing_account)
    }

    async fn select_existing_account(
        &self,
        store: &Store,
        account: Account,
    ) -> Result<Screen, Issue> {
        let (active, content, binding) = self.restore_account_content(store, account).await?;
        self.on_database(store, move |work, store| {
            work.check_cancelled()?;
            if !store.select_account_with_receipt(&binding, is_revoked_home(&content), || {
                work.commit_permit()
            })? {
                work.check_cancelled()?;
                return Err(missing_account());
            }
            Ok(work.home_with_content(&store, active, content))
        })
        .await
    }

    async fn select_guest(&self, store: &Store) -> Result<Screen, Issue> {
        if let Some(account) = self
            .on_database(store, |_, store| {
                store.preferred_account(ProviderId::YouTubeMusic)
            })
            .await?
        {
            return self.select_existing_account(store, account).await;
        }
        let result = self.fetch_guest_home().await?;
        let selected = self
            .on_database(store, move |work, store| {
                work.check_cancelled()?;
                if store.use_guest(|| work.commit_permit())? {
                    return Ok(ControlFlow::Break(work.guest_home(&store, result)));
                }
                work.check_cancelled()?;
                store
                    .preferred_account(ProviderId::YouTubeMusic)?
                    .map(ControlFlow::Continue)
                    .ok_or_else(missing_account)
            })
            .await?;
        match selected {
            ControlFlow::Break(screen) => Ok(screen),
            ControlFlow::Continue(account) => self.select_existing_account(store, account).await,
        }
    }

    fn prepare_route(&self, store: &Store) -> Result<Startup, Issue> {
        self.check_cancelled()?;
        let mut route = store.startup()?;
        if matches!(route, Startup::Guest)
            && store.preferred_account(ProviderId::YouTubeMusic)?.is_some()
        {
            store.upgrade_guest_route(|| self.commit_permit())?;
            self.check_cancelled()?;
            route = store.startup()?;
        }
        Ok(route)
    }

    async fn load_route(&self, store: &Store, route: Startup) -> Result<Screen, Issue> {
        match route {
            Startup::Welcome => Ok(Screen::Welcome),
            Startup::Guest => {
                let result = self.fetch_guest_home().await?;
                self.on_database(store, move |work, store| {
                    work.check_cancelled()?;
                    Ok(work.guest_home(&store, result))
                })
                .await
            }
            Startup::Account(account) => self.restore_account(store, account).await,
        }
    }

    async fn fetch_guest_home(&self) -> Result<Result<providers::Home, ProviderError>, Issue> {
        let work = self.clone();
        runtime::network()
            .spawn(move || {
                work.check_cancelled()?;
                Ok(providers::guest_home(work.cancel_flag()))
            })
            .await
    }

    async fn on_database<T: Send + 'static>(
        &self,
        store: &Store,
        work: impl FnOnce(Self, Store) -> T + Send + 'static,
    ) -> T {
        let request = self.clone();
        let store = store.clone();
        runtime::database()
            .spawn(move || work(request, store))
            .await
    }

    fn resolve(&self, result: Result<Screen, Issue>) -> Screen {
        if self.is_cancelled() {
            return Screen::Cancelled(self.intent);
        }
        match result {
            Ok(screen) => screen,
            Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled => {
                Screen::Cancelled(self.intent)
            }
            Err(issue) => self.failed(issue),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use crate::providers::{Capabilities, Credentials, Profile, SpotifySessionCredentials};

    use super::*;

    #[test]
    fn spotify_first_home_uses_the_committed_login_binding() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let provider = ProviderId::Spotify;
        let profile = Profile {
            id: "spotify-first-home".into(),
            name: "Fixture profile".into(),
        };
        let session = |access_token: &str| Session {
            provider,
            profile: profile.clone(),
            capabilities: Capabilities {
                home: true,
                profile_selection: false,
                device_code: false,
            },
            credentials: Credentials::Spotify {
                client_id: "fixture-client".into(),
                access_token: access_token.into(),
                refresh_token: "fixture-refresh".into(),
                access_expires_at: None,
                scope: None,
                librespot: Some(SpotifySessionCredentials {
                    username: profile.id.clone(),
                    auth_data: vec![1],
                    binding: None,
                }),
            },
        };

        let request = Request::new(Intent::SignIn(provider), None, None);
        let first = request.save_login(&store, session("first")).unwrap();
        let first_account = store.preferred_account(provider).unwrap().unwrap();

        let request = Request::new(
            Intent::Connect(provider),
            Some((provider, profile.id.clone())),
            None,
        );
        assert!(request.login_preparation_failure(&store).is_none());
        let next = request.save_login(&store, session("next")).unwrap();
        let next_account = store.preferred_account(provider).unwrap().unwrap();

        assert!(
            store
                .disconnect_account(provider, &profile.id, || Some(()))
                .unwrap()
                .is_some()
        );
        assert!(!first_account.same_binding(&next_account));

        for (route, account) in [(first, first_account), (next, next_account)] {
            let LoginRoute::Active(session, receipt) = route else {
                panic!("Spotify Home should use the logged-in account");
            };
            assert!(receipt.same_binding(&account));
            assert!(matches!(
                session.credentials,
                Credentials::Spotify { librespot: Some(saved), .. } if saved.binding.is_some()
            ));
        }
    }
}
