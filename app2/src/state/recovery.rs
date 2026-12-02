use std::{
    ops::ControlFlow,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use crate::{
    providers::{self, Credentials, ErrorKind, ProviderError, ProviderId, Session},
    storage::{Account, Store},
};

use super::{
    ActiveSession, HomeContent, Intent, Issue, Request, Screen,
    home::{is_temporary, saved_snapshot},
    missing_account,
};

const SPOTIFY_FEED_TTL: Duration = Duration::from_secs(5 * 60);
pub(super) const RENEWAL_LEAD: Duration = Duration::from_secs(5 * 60);
type PreparedHome = ControlFlow<(ActiveSession, HomeContent), (Session, Account)>;

impl Request {
    pub(super) fn restore_account(&self, store: &Store, account: Account) -> Result<Screen, Issue> {
        let (session, content) = self.restore_account_content(store, account)?;
        Ok(self.home_with_content(store, session, content))
    }

    pub(super) fn restore_account_content(
        &self,
        store: &Store,
        account: Account,
    ) -> Result<(ActiveSession, HomeContent), Issue> {
        let restored = restore_connection(store, &account, self.cancel_flag(), false);
        let (session, binding) = match self.prepare_restored_home(store, &account, restored)? {
            ControlFlow::Break(feed) => return Ok(feed),
            ControlFlow::Continue(ready) => ready,
        };
        let result = providers::load_home(&session, self.cancel_flag());
        self.finish_restored_home(store, session, &binding, result)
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
        if result
            .as_ref()
            .is_err_and(|error| error.kind == ErrorKind::Revoked)
            && let Some(current) = store.account(session.provider, &session.profile.id)?
            && store.credentials(&current)?.as_ref() == Some(&session.credentials)
        {
            store.forget_music_account(&current)?;
        }
        let active = ActiveSession::from(session);
        let content = self.bound_home_content(store, binding, result)?;
        Ok((active, content))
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

/// Confirm identity and persist renewed credentials without reading a feed or changing the route.
pub(super) fn restore_connection(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
    proactive: bool,
) -> Result<(Session, Account), Issue> {
    restore_connection_with_receipt(store, account, cancelled, proactive, &mut None)
}

pub(super) fn restore_connection_with_receipt(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
    proactive: bool,
    receipt: &mut Option<Account>,
) -> Result<(Session, Account), Issue> {
    let provider = account.provider;
    if cancelled.load(Ordering::Relaxed) {
        return Err(ProviderError {
            kind: ErrorKind::Cancelled,
            message: "Проверка подключения отменена.".into(),
        }
        .into());
    }
    let _lock = if matches!(
        provider,
        ProviderId::Spotify | ProviderId::YandexMusic | ProviderId::SoundCloud
    ) {
        Some(
            store
                .lock_connection(provider, cancelled)?
                .ok_or_else(|| ProviderError {
                    kind: if cancelled.load(Ordering::Relaxed) {
                        ErrorKind::Cancelled
                    } else {
                        ErrorKind::Unavailable
                    },
                    message: "Подключение уже обновляется.".into(),
                })?,
        )
    } else {
        None
    };
    let account = receipt.insert(
        store
            .account(provider, &account.profile.id)?
            .ok_or_else(missing_account)?,
    );
    if store.account_revoked(account)? {
        return Err(revoked_connection(provider).into());
    }
    let credentials = read_current_credentials(store, account)?;
    let mut credentials = credentials.ok_or_else(|| ProviderError {
        kind: ErrorKind::Expired,
        message: format!(
            "Подключение к {} истекло. Войдите снова.",
            provider.display_name()
        ),
    })?;
    let saved_credentials = credentials.clone();
    let result = providers::restore_in_profile(
        provider,
        &account.profile,
        &mut credentials,
        store.directory(),
        cancelled,
    );
    let mut session = match result {
        Ok(session) => session,
        Err(error) => {
            if credentials != saved_credentials && error.kind != ErrorKind::Revoked {
                let rotated = Session {
                    provider,
                    profile: account.profile.clone(),
                    credentials: credentials.clone(),
                    capabilities: account.capabilities,
                };
                if let Ok(Some(binding)) =
                    store.update_account_with_receipt(&rotated, account, || Some(()))
                {
                    *account = binding;
                    crate::music::invalidate_account_cache(provider, &rotated.profile.id);
                }
            }
            if error.kind == ErrorKind::Revoked && !cancelled.load(Ordering::Relaxed) {
                store.forget_music_account(account)?;
            }
            return Err(error.into());
        }
    };
    check_identity(account, &session)?;

    let deadline = session.credentials.renewal_deadline();
    let due = proactive
        && deadline == saved_credentials.renewal_deadline()
        && deadline
            .zip(providers::epoch_seconds())
            .is_some_and(|(expiry, now)| expiry <= now.saturating_add(RENEWAL_LEAD.as_secs()));
    let renewal_error = if due && !cancelled.load(Ordering::Relaxed) {
        match providers::renew(&mut session, cancelled) {
            Ok(()) => {
                check_identity(account, &session)?;
                None
            }
            // The current session just passed verification. A failed early exchange
            // leaves it usable and gets a later retry.
            Err(error) => Some(ProviderError {
                kind: if error.needs_sign_in() {
                    ErrorKind::Unavailable
                } else {
                    error.kind
                },
                message: error.message,
            }),
        }
    } else {
        None
    };

    let changed = session.credentials != saved_credentials
        || session.profile != account.profile
        || session.capabilities != account.capabilities;
    if changed {
        *account = store
            .update_account_with_receipt(&session, account, || Some(()))?
            .ok_or_else(missing_account)?;
        crate::music::invalidate_account_cache(provider, &session.profile.id);
    } else if store.account(provider, &account.profile.id)?.as_ref() != Some(&*account) {
        return Err(missing_account());
    }
    if let Some(error) = renewal_error {
        return Err(error.into());
    }
    Ok((session, account.clone()))
}

pub(super) fn read_current_credentials(
    store: &Store,
    account: &Account,
) -> Result<Option<Credentials>, Issue> {
    let credentials = store.credentials(account)?;
    let current = store.account(account.provider, &account.profile.id)?;
    if current.as_ref() != Some(account) {
        return Err(missing_account());
    }
    Ok(credentials)
}

fn check_identity(account: &Account, session: &Session) -> Result<(), ProviderError> {
    if session.provider == account.provider && session.profile.id == account.profile.id {
        return Ok(());
    }
    Err(ProviderError {
        kind: ErrorKind::Expired,
        message: "Сервис вернул другой профиль. Войдите снова в сохранённый аккаунт.".into(),
    })
}

fn revoked_connection(provider: ProviderId) -> ProviderError {
    ProviderError {
        kind: ErrorKind::Revoked,
        message: format!(
            "Доступ к {} отозван. Войдите снова.",
            provider.display_name()
        ),
    }
}
