use std::{
    fs::File,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::{
    providers::{self, Credentials, ErrorKind, ProviderError, ProviderId, Session},
    runtime,
    storage::{Account, Store, StoreError},
};

use crate::state::{Issue, missing_account};

pub(in crate::state) const RENEWAL_LEAD: Duration = Duration::from_secs(5 * 60);
const COMMIT_ATTEMPTS: usize = 3;
const COMMIT_RETRY_DELAY: Duration = Duration::from_millis(25);
const MAX_COMMIT_RETRY_DELAY: Duration = Duration::from_secs(1);

pub(in crate::state) type RestoredConnection = (Result<(Session, Account), Issue>, Option<Account>);

struct PreparedConnection {
    account: Account,
    credentials: Credentials,
    _lease: Option<File>,
}

enum VerifiedConnection {
    Confirmed(Session),
    Failed {
        error: ProviderError,
        changed: Option<Session>,
    },
}

pub(in crate::state) async fn restore_connection(
    store: &Store,
    account: &Account,
    cancelled: Arc<AtomicBool>,
    proactive: bool,
) -> Result<(Session, Account), Issue> {
    restore_connection_with_receipt(store, account, cancelled, proactive)
        .await
        .0
}

pub(in crate::state) async fn restore_connection_with_receipt(
    store: &Store,
    account: &Account,
    cancelled: Arc<AtomicBool>,
    proactive: bool,
) -> RestoredConnection {
    if let Err(error) = check_restore_cancelled(&cancelled) {
        return (Err(error.into()), None);
    }
    let lease = match connection_lease(store, account.provider, &cancelled).await {
        Ok(lease) => lease,
        Err(issue) => return (Err(issue), None),
    };
    let store = store.clone();
    let account = account.clone();
    let prepare_store = store.clone();
    let prepare_cancelled = Arc::clone(&cancelled);
    let prepared = runtime::database()
        .spawn(move || prepare_connection(&prepare_store, &account, &prepare_cancelled, lease))
        .await;
    let prepared = match prepared {
        Ok(connection) => connection,
        Err(failure) => {
            let (issue, receipt) = *failure;
            return (Err(issue), receipt);
        }
    };
    let receipt = Some(prepared.account.clone());
    if let Err(error) = check_restore_cancelled(&cancelled) {
        return (Err(error.into()), receipt);
    }
    let Some(coordinator) = runtime::async_handle() else {
        return (Err(providers::worker_stopped().into()), receipt);
    };
    let (waiting, waiter) = async_channel::bounded::<()>(1);
    let running = coordinator.spawn(async move {
        let directory = store.directory().to_path_buf();
        let verify_cancelled = Arc::clone(&cancelled);
        let (prepared, verified) = runtime::network()
            .spawn(move || {
                let _cause = crate::telemetry::diagnostics::reason(if proactive {
                    "automatic_sync"
                } else {
                    "account_restore"
                });
                let verified = if waiter.is_closed() {
                    failed_verification(verification_cancelled(), None)
                } else {
                    verify_connection(&prepared, &directory, &verify_cancelled, proactive)
                };
                (prepared, verified)
            })
            .await;
        commit_connection(store, prepared, verified, cancelled).await
    });
    let result = running.await;
    drop(waiting);
    match result {
        Ok(result) => result,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => (Err(verification_cancelled().into()), receipt),
    }
}

async fn connection_lease(
    store: &Store,
    provider: ProviderId,
    cancelled: &AtomicBool,
) -> Result<Option<File>, Issue> {
    if matches!(
        provider,
        ProviderId::Spotify | ProviderId::YandexMusic | ProviderId::SoundCloud
    ) {
        let lease = store.lock_connection_async(provider, cancelled).await?;
        check_restore_cancelled(cancelled)?;
        return lease.map(Some).ok_or_else(|| {
            ProviderError {
                kind: ErrorKind::Unavailable,
                message: crate::tr!("session.already-refreshing").into(),
            }
            .into()
        });
    }
    Ok(None)
}

fn prepare_connection(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
    lease: Option<File>,
) -> Result<PreparedConnection, Box<(Issue, Option<Account>)>> {
    let mut receipt = None;
    let prepared = (|| {
        check_restore_cancelled(cancelled)?;
        let provider = account.provider;
        let account = store
            .account(provider, &account.profile.id)?
            .ok_or_else(missing_account)?;
        receipt = Some(account.clone());
        check_binding(store, &account)?;
        let credentials = read_current_credentials(store, &account)?;
        check_binding(store, &account)?;
        check_restore_cancelled(cancelled)?;
        let credentials = credentials.ok_or_else(|| ProviderError {
            kind: ErrorKind::Expired,
            message: crate::trf!(
                "session.connection-expired",
                service = provider.display_name()
            ),
        })?;
        Ok(PreparedConnection {
            account,
            credentials,
            _lease: lease,
        })
    })();
    prepared.map_err(|issue| Box::new((issue, receipt)))
}

fn verify_connection(
    prepared: &PreparedConnection,
    directory: &Path,
    cancelled: &AtomicBool,
    proactive: bool,
) -> VerifiedConnection {
    if let Err(error) = check_restore_cancelled(cancelled) {
        return failed_verification(error, None);
    }
    let account = &prepared.account;
    let saved_credentials = &prepared.credentials;
    let mut credentials = saved_credentials.clone();
    let mut session = match providers::restore_in_profile(
        account.provider,
        &account.profile,
        &mut credentials,
        directory,
        cancelled,
    ) {
        Ok(session) => session,
        Err(error) => {
            let changed = (credentials != *saved_credentials && error.kind != ErrorKind::Revoked)
                .then(|| Session {
                    provider: account.provider,
                    profile: account.profile.clone(),
                    credentials,
                    capabilities: account.capabilities,
                });
            return failed_verification(error, changed);
        }
    };
    if let Err(error) = check_identity(account, &session) {
        return failed_verification(error, None);
    }

    let deadline = session.credentials.renewal_deadline();
    let due = proactive
        && deadline == saved_credentials.renewal_deadline()
        && deadline
            .zip(providers::epoch_seconds())
            .is_some_and(|(expiry, now)| expiry <= now.saturating_add(RENEWAL_LEAD.as_secs()));
    if due && !cancelled.load(Ordering::Relaxed) {
        if let Err(error) = providers::renew(&mut session, cancelled) {
            let error = ProviderError {
                kind: if error.needs_sign_in() {
                    ErrorKind::Unavailable
                } else {
                    error.kind
                },
                message: error.message,
            };
            return failed_verification(error, Some(session));
        }
        if let Err(error) = check_identity(account, &session) {
            return failed_verification(error, None);
        }
    }
    VerifiedConnection::Confirmed(session)
}

fn failed_verification(error: ProviderError, changed: Option<Session>) -> VerifiedConnection {
    VerifiedConnection::Failed { error, changed }
}

async fn commit_connection(
    store: Store,
    mut prepared: PreparedConnection,
    mut verified: VerifiedConnection,
    cancelled: Arc<AtomicBool>,
) -> RestoredConnection {
    let mut attempts = COMMIT_ATTEMPTS;
    let mut delay = COMMIT_RETRY_DELAY;
    loop {
        attempts = attempts.saturating_sub(1);
        let commit_store = store.clone();
        let commit_cancelled = Arc::clone(&cancelled);
        let (next_prepared, next_verified, result) = runtime::database()
            .spawn(move || {
                let result =
                    finish_connection(&commit_store, &mut prepared, &verified, &commit_cancelled);
                (prepared, verified, result)
            })
            .await;
        let contended = result.as_ref().is_err_and(commit_contended);
        let pending_grant = match &next_verified {
            VerifiedConnection::Confirmed(session) => Some(session),
            VerifiedConnection::Failed { changed, .. } => changed.as_ref(),
        }
        .is_some_and(|session| session.credentials != next_prepared.credentials);
        if !contended || (attempts == 0 && !pending_grant) {
            return (result, Some(next_prepared.account));
        }
        prepared = next_prepared;
        verified = next_verified;
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(MAX_COMMIT_RETRY_DELAY);
    }
}

fn commit_contended(issue: &Issue) -> bool {
    match issue {
        Issue::Storage(StoreError::Sqlite(rusqlite::Error::SqliteFailure(error, _))) => {
            matches!(
                error.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
        }
        Issue::Storage(StoreError::Io(error)) => error.kind() == std::io::ErrorKind::TimedOut,
        _ => false,
    }
}

fn finish_connection(
    store: &Store,
    prepared: &mut PreparedConnection,
    verified: &VerifiedConnection,
    cancelled: &AtomicBool,
) -> Result<(Session, Account), Issue> {
    let account = &mut prepared.account;
    let credentials = &mut prepared.credentials;
    match verified {
        VerifiedConnection::Confirmed(session) => {
            save_connection(store, account, credentials, session)?;
            check_restore_cancelled(cancelled)?;
            let mut session = session.clone();
            crate::providers::bind_spotify_credentials(store, account, &mut session.credentials);
            Ok((session, account.clone()))
        }
        VerifiedConnection::Failed { error, changed } => {
            if let Some(session) = changed {
                save_connection(store, account, credentials, session)?;
            } else if error.kind == ErrorKind::Revoked && !cancelled.load(Ordering::Relaxed) {
                store.forget_music_account(account)?;
                check_receipt(store, account)?;
            } else if error.kind != ErrorKind::Cancelled {
                check_binding(store, account)?;
            }
            Err(error.clone().into())
        }
    }
}

fn save_connection(
    store: &Store,
    account: &mut Account,
    credentials: &mut Credentials,
    session: &Session,
) -> Result<(), Issue> {
    if session.credentials == *credentials
        && session.profile == account.profile
        && session.capabilities == account.capabilities
    {
        return check_binding(store, account);
    }
    let Some(updated) = store.update_account_with_receipt(session, account, || Some(()))? else {
        return Err(match check_binding(store, account) {
            Err(
                issue @ Issue::Provider(ProviderError {
                    kind: ErrorKind::Revoked,
                    ..
                }),
            ) => issue,
            _ => missing_account(),
        });
    };
    *account = updated;
    credentials.clone_from(&session.credentials);
    crate::music::invalidate_account_cache(session.provider, &session.profile.id);
    check_binding(store, account)
}

fn check_restore_cancelled(cancelled: &AtomicBool) -> Result<(), ProviderError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(verification_cancelled());
    }
    Ok(())
}

fn verification_cancelled() -> ProviderError {
    ProviderError {
        kind: ErrorKind::Cancelled,
        message: crate::tr!("session.verification-cancelled").into(),
    }
}

pub(in crate::state) fn check_restored_binding(
    store: &Store,
    account: &Account,
    result: &Result<(Session, Account), Issue>,
) -> Result<(), Issue> {
    if matches!(result, Err(Issue::Provider(error)) if error.kind == ErrorKind::Revoked) {
        check_receipt(store, account)
    } else {
        check_binding(store, account)
    }
}

pub(super) fn check_receipt(store: &Store, account: &Account) -> Result<(), Issue> {
    if store
        .account(account.provider, &account.profile.id)?
        .is_some_and(|current| current.same_binding(account))
    {
        return Ok(());
    }
    Err(missing_account())
}

pub(super) fn check_binding(store: &Store, account: &Account) -> Result<(), Issue> {
    if store.account_binding_is_current(account)? {
        return Ok(());
    }
    check_receipt(store, account)?;
    if store.account_revoked(account)? {
        return Err(revoked_connection(account.provider).into());
    }
    Err(missing_account())
}

pub(in crate::state) fn read_current_credentials(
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
        message: crate::tr!("session.unexpected-account").into(),
    })
}

fn revoked_connection(provider: ProviderId) -> ProviderError {
    ProviderError {
        kind: ErrorKind::Revoked,
        message: crate::trf!(
            "session.connection-revoked",
            service = provider.display_name()
        ),
    }
}

#[cfg(all(test, windows))]
mod tests;
