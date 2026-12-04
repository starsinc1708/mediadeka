mod connection;

use std::{ops::ControlFlow, time::Duration};

use crate::{
    providers::{self, ErrorKind, ProviderError, ProviderId, Session},
    runtime,
    storage::{Account, Store},
};

#[cfg(all(test, windows))]
pub(super) use self::connection::read_current_credentials;
pub(super) use self::connection::{
    RENEWAL_LEAD, RestoredConnection, restore_connection, restore_connection_with_receipt,
};
use self::connection::{check_binding, check_receipt, check_restored_binding};

use super::{
    ActiveSession, HomeContent, Intent, Issue, Request, Screen,
    home::{is_temporary, saved_snapshot},
};

const SPOTIFY_FEED_TTL: Duration = Duration::from_secs(5 * 60);
type PreparedHome = ControlFlow<(ActiveSession, HomeContent), (Session, Account)>;

impl Request {
    pub(super) async fn restore_account(
        &self,
        store: &Store,
        account: Account,
    ) -> Result<Screen, Issue> {
        let (session, content, binding) = self.restore_account_content(store, account).await?;
        let request = self.clone();
        let store = store.clone();
        runtime::database()
            .spawn(move || {
                request.check_cancelled()?;
                check_home_binding(&store, &binding, &content)?;
                Ok(request.home_with_content(&store, session, content))
            })
            .await
    }

    pub(super) async fn restore_account_content(
        &self,
        store: &Store,
        account: Account,
    ) -> Result<(ActiveSession, HomeContent, Account), Issue> {
        let (restored, receipt) =
            restore_connection_with_receipt(store, &account, self.cancel_handle(), false).await;
        let binding = receipt.unwrap_or(account);
        let prepare = self.clone();
        let store_for_prepare = store.clone();
        let ready = runtime::database()
            .spawn(move || {
                prepare.check_cancelled()?;
                check_restored_binding(&store_for_prepare, &binding, &restored)?;
                let prepared =
                    prepare.prepare_restored_home(&store_for_prepare, &binding, restored)?;
                Ok::<_, Issue>(match prepared {
                    ControlFlow::Break((active, content)) => {
                        check_home_binding(&store_for_prepare, &binding, &content)?;
                        ControlFlow::Break((active, content, binding))
                    }
                    ControlFlow::Continue(ready) => ControlFlow::Continue(ready),
                })
            })
            .await?;
        let (session, binding) = match ready {
            ControlFlow::Break(feed) => return Ok(feed),
            ControlFlow::Continue(ready) => ready,
        };
        self.load_bound_home(store, session, binding).await
    }

    pub(super) async fn load_bound_home(
        &self,
        store: &Store,
        session: Session,
        binding: Account,
    ) -> Result<(ActiveSession, HomeContent, Account), Issue> {
        let request = self.clone();
        let (session, result) = runtime::network()
            .spawn(move || {
                request.check_cancelled()?;
                let result = providers::load_home(&session, request.cancel_flag());
                Ok::<_, Issue>((session, result))
            })
            .await?;
        let request = self.clone();
        let store = store.clone();
        runtime::database()
            .spawn(move || {
                let (active, content) =
                    request.finish_restored_home(&store, session, &binding, result)?;
                Ok((active, content, binding))
            })
            .await
    }

    pub(super) fn prepare_restored_home(
        &self,
        store: &Store,
        account: &Account,
        restored: Result<(Session, Account), Issue>,
    ) -> Result<PreparedHome, Issue> {
        let active = ActiveSession::from(account);
        let (session, binding) = match restored {
            Ok(value) => value,
            Err(Issue::Provider(error)) => {
                return self
                    .restore_error(store, active, error)
                    .map(ControlFlow::Break);
            }
            Err(issue) => return Err(issue),
        };
        self.check_cancelled()?;
        if matches!(self.intent, Intent::Startup | Intent::SwitchAccount)
            && account.provider == ProviderId::Spotify
            && let Some(snapshot) = saved_snapshot(store, &active)
            && snapshot.is_recent(SPOTIFY_FEED_TTL)
        {
            return Ok(ControlFlow::Break((
                ActiveSession::from(session),
                HomeContent::Fresh(snapshot),
            )));
        }
        Ok(ControlFlow::Continue((session, binding)))
    }

    fn finish_restored_home(
        &self,
        store: &Store,
        session: Session,
        binding: &Account,
        result: Result<providers::HomeUpdate, ProviderError>,
    ) -> Result<(ActiveSession, HomeContent), Issue> {
        self.check_cancelled()?;
        let revoked = result
            .as_ref()
            .is_err_and(|error| error.kind == ErrorKind::Revoked);
        if revoked {
            store.forget_music_account(binding)?;
            check_receipt(store, binding)?;
        } else {
            check_binding(store, binding)?;
        }
        let content = self.bound_home_content(store, binding, result)?;
        if revoked {
            check_receipt(store, binding)?;
        } else {
            check_binding(store, binding)?;
        }
        self.check_cancelled()?;
        Ok((ActiveSession::from(session), content))
    }

    pub(super) fn restore_error(
        &self,
        store: &Store,
        active: ActiveSession,
        error: ProviderError,
    ) -> Result<(ActiveSession, HomeContent), Issue> {
        if error.kind == ErrorKind::Cancelled {
            return Err(error.into());
        }
        if matches!(
            self.intent,
            Intent::Startup | Intent::Guest | Intent::Disconnect(_)
        ) || is_temporary(&error)
            || error.needs_sign_in()
        {
            // Keep the source picker available when the active account needs to sign in again.
            let content = self.home_content(store, &active, Err(error));
            return Ok((active, content));
        }
        Err(error.into())
    }
}

pub(super) fn is_revoked_home(content: &HomeContent) -> bool {
    matches!(
        content,
        HomeContent::Empty(Issue::Provider(error)) |
        HomeContent::Cached { issue: Issue::Provider(error), .. }
        if error.kind == ErrorKind::Revoked
    )
}

pub(super) fn check_home_binding(
    store: &Store,
    binding: &Account,
    content: &HomeContent,
) -> Result<(), Issue> {
    if is_revoked_home(content) {
        check_receipt(store, binding)
    } else {
        check_binding(store, binding)
    }
}
