use std::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    providers::{
        Credentials, ErrorKind, Profile, ProviderError, ProviderId, Session,
        refresh_spotify_library_access,
    },
    storage::{Account, Store, StoreError},
};

#[derive(Debug)]
pub(crate) enum AccessError {
    Store(StoreError),
    Provider(ProviderError),
}

impl From<StoreError> for AccessError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl fmt::Display for AccessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(formatter),
            Self::Provider(error) => error.fmt(formatter),
        }
    }
}

pub(crate) fn prepare(
    store: &Store,
    profile: &str,
    cancelled: &AtomicBool,
) -> Result<(Account, Credentials), AccessError> {
    prepare_with(
        store,
        profile,
        cancelled,
        None,
        refresh_spotify_library_access,
    )
}

pub(super) fn prepare_after_expired(
    store: &Store,
    profile: &str,
    cancelled: &AtomicBool,
    rejected: &Credentials,
) -> Result<(Account, Credentials), AccessError> {
    prepare_with(
        store,
        profile,
        cancelled,
        Some(rejected),
        refresh_spotify_library_access,
    )
}

pub(crate) fn prepare_for_account(
    store: &Store,
    account: &Account,
    cancelled: &AtomicBool,
    rejected: Option<&Credentials>,
) -> Result<(Account, Credentials), AccessError> {
    prepare_bound_with(
        store,
        &account.profile.id,
        cancelled,
        rejected,
        Some(account),
        refresh_spotify_library_access,
    )
}

fn prepare_with(
    store: &Store,
    profile: &str,
    cancelled: &AtomicBool,
    rejected: Option<&Credentials>,
    refresh: impl FnOnce(&mut Credentials, &Profile, &AtomicBool, bool) -> Result<bool, ProviderError>,
) -> Result<(Account, Credentials), AccessError> {
    prepare_bound_with(store, profile, cancelled, rejected, None, refresh)
}

fn prepare_bound_with(
    store: &Store,
    profile: &str,
    cancelled: &AtomicBool,
    rejected: Option<&Credentials>,
    expected: Option<&Account>,
    refresh: impl FnOnce(&mut Credentials, &Profile, &AtomicBool, bool) -> Result<bool, ProviderError>,
) -> Result<(Account, Credentials), AccessError> {
    check_cancelled(cancelled)?;
    let Some(_exchange) = store.lock_connection(ProviderId::Spotify, cancelled)? else {
        check_cancelled(cancelled)?;
        return Err(AccessError::Provider(ProviderError {
            kind: ErrorKind::Unavailable,
            message: "Доступ Spotify уже обновляется. Повторите запрос чуть позже.".into(),
        }));
    };
    check_cancelled(cancelled)?;
    let (account, mut credentials) = current_access(store, profile)?;
    if expected.is_some_and(|expected| !account.same_binding(expected)) {
        return Err(changed_connection());
    }
    let force = rejected.is_some_and(|rejected| rejected == &credentials);
    let updated = refresh(&mut credentials, &account.profile, cancelled, force)
        .map_err(AccessError::Provider)?;

    if !updated {
        let (current, current_credentials) = current_access(store, profile)?;
        if current != account || current_credentials != credentials {
            return Err(changed_connection());
        }
        return Ok((account, credentials));
    }
    let session = Session {
        provider: account.provider,
        profile: account.profile.clone(),
        capabilities: account.capabilities,
        credentials,
    };
    let Some(receipt) = store.update_account_with_receipt(&session, &account, || Some(()))? else {
        return Err(changed_connection());
    };
    check_cancelled(cancelled)?;
    let (saved, credentials) = current_access(store, profile)?;
    if !saved.same_binding(&receipt) || credentials != session.credentials {
        return Err(changed_connection());
    }
    Ok((saved, credentials))
}

fn current_access(store: &Store, profile: &str) -> Result<(Account, Credentials), AccessError> {
    let provider = ProviderId::Spotify;
    let account = store
        .account(provider, profile)?
        .ok_or_else(changed_connection)?;
    let credentials = store.credentials(&account)?.ok_or_else(|| {
        AccessError::Provider(ProviderError {
            kind: ErrorKind::Expired,
            message: "Подтвердите вход в Spotify заново.".into(),
        })
    })?;
    if !store.account_binding_is_current(&account)? {
        return Err(changed_connection());
    }
    Ok((account, credentials))
}

fn changed_connection() -> AccessError {
    AccessError::Provider(ProviderError {
        kind: ErrorKind::InvalidInput,
        message: "Подключение Spotify изменилось.".into(),
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), AccessError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(AccessError::Provider(ProviderError {
            kind: ErrorKind::Cancelled,
            message: "Запрос Spotify отменён.".into(),
        }));
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use std::{
        env, fs,
        path::PathBuf,
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use super::*;
    use crate::providers::{Capabilities, SpotifySessionCredentials};

    const PROFILE: &str = "spotify-library-fixture";

    fn session(access: &str, refresh: &str, expiration: u64) -> Session {
        Session {
            provider: ProviderId::Spotify,
            profile: Profile {
                id: PROFILE.into(),
                name: "Spotify library fixture".into(),
            },
            capabilities: Capabilities {
                home: true,
                profile_selection: false,
                device_code: false,
            },
            credentials: Credentials::Spotify {
                client_id: "fixture-client".into(),
                access_token: access.into(),
                refresh_token: refresh.into(),
                access_expires_at: Some(expiration),
                librespot: Some(SpotifySessionCredentials {
                    username: PROFILE.into(),
                    auth_data: vec![1],
                    binding: None,
                }),
            },
        }
    }

    struct Fixture {
        store: Store,
        directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new(session: &Session) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path()).unwrap();
            assert!(store.use_account(session, || Some(()), || {}).unwrap());
            Self { store, directory }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self
                .store
                .disconnect_account(ProviderId::Spotify, PROFILE, || Some(()));
        }
    }

    #[test]
    fn account_bound_access_rejects_a_reconnected_profile_before_refresh() {
        let session = session("same-access", "same-refresh", u64::MAX);
        let fixture = Fixture::new(&session);
        let store = &fixture.store;
        let previous = store
            .preferred_account(ProviderId::Spotify)
            .unwrap()
            .unwrap();
        assert!(store.account_binding_is_current(&previous).unwrap());
        let replacement = store
            .update_account_with_receipt(&session, &previous, || Some(()))
            .unwrap()
            .unwrap();
        assert!(!previous.same_binding(&replacement));
        assert!(!store.account_binding_is_current(&previous).unwrap());
        assert!(store.account_binding_is_current(&replacement).unwrap());

        let result = prepare_bound_with(
            store,
            PROFILE,
            &AtomicBool::new(false),
            Some(&session.credentials),
            Some(&previous),
            |_, _, _, _| panic!("a new binding must not refresh for an old command"),
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                ..
            }))
        ));
        assert!(
            store
                .preferred_account(ProviderId::Spotify)
                .unwrap()
                .unwrap()
                .same_binding(&replacement)
        );
        assert!(store.forget_music_account(&replacement).unwrap());
        assert!(!store.account_binding_is_current(&replacement).unwrap());
    }

    #[test]
    fn saves_both_rotated_tokens_and_returns_the_current_account_scope() {
        let before = session("old-access", "old-refresh", 1);
        let next = session("new-access", "new-refresh", 2);
        let fixture = Fixture::new(&before);
        let store = &fixture.store;
        let previous = store
            .account(ProviderId::Spotify, PROFILE)
            .unwrap()
            .unwrap();
        let cancelled = AtomicBool::new(false);
        let (account, used) = prepare_with(
            store,
            PROFILE,
            &cancelled,
            None,
            |credentials, profile, _, force| {
                assert!(!force);
                assert_eq!(profile.id, PROFILE);
                assert!(*credentials == before.credentials);
                *credentials = next.credentials.clone();
                Ok(true)
            },
        )
        .unwrap();

        let reopened = Store::open(fixture.directory.path()).unwrap();
        assert_ne!(account, previous);
        assert_eq!(
            reopened.account(ProviderId::Spotify, PROFILE).unwrap(),
            Some(account.clone())
        );
        assert!(reopened.credentials(&account).unwrap().unwrap() == next.credentials);
        assert!(used == next.credentials);
        assert!(
            !store
                .save_music_snapshot(
                    ProviderId::Spotify,
                    Some(&previous),
                    "FR",
                    "saved-albums",
                    &Vec::<String>::new()
                )
                .unwrap()
        );
        assert!(
            store
                .save_music_snapshot(
                    ProviderId::Spotify,
                    Some(&account),
                    "FR",
                    "saved-albums",
                    &Vec::<String>::new()
                )
                .unwrap()
        );

        let cancelled_grant = session("third-access", "third-refresh", 3);
        let result = prepare_with(
            store,
            PROFILE,
            &cancelled,
            None,
            |credentials, _, cancelled, _| {
                assert!(*credentials == next.credentials);
                *credentials = cancelled_grant.credentials.clone();
                cancelled.store(true, Ordering::Relaxed);
                Ok(true)
            },
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::Cancelled,
                ..
            }))
        ));
        let account = reopened
            .account(ProviderId::Spotify, PROFILE)
            .unwrap()
            .unwrap();
        assert!(reopened.credentials(&account).unwrap().unwrap() == cancelled_grant.credentials);
    }

    #[test]
    fn discards_a_grant_when_the_account_is_disconnected_during_the_exchange() {
        let fixture = Fixture::new(&session("old-access", "old-refresh", 1));
        let store = &fixture.store;
        let result = prepare_with(
            store,
            PROFILE,
            &AtomicBool::new(false),
            None,
            |credentials, _, _, _| {
                assert!(
                    store
                        .disconnect_account(ProviderId::Spotify, PROFILE, || Some(()))
                        .unwrap()
                        .is_some()
                );
                *credentials = session("new-access", "new-refresh", 2).credentials;
                Ok(true)
            },
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                ..
            }))
        ));
        assert!(
            store
                .account(ProviderId::Spotify, PROFILE)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn revoked_during_refresh_never_restores_the_binding() {
        let before = session("old-access", "old-refresh", 1);
        let fixture = Fixture::new(&before);
        let store = &fixture.store;
        let old = store
            .account(ProviderId::Spotify, PROFILE)
            .unwrap()
            .unwrap();
        let result = prepare_with(
            store,
            PROFILE,
            &AtomicBool::new(false),
            None,
            |credentials, _, _, _| {
                assert!(store.forget_music_account(&old).unwrap());
                *credentials = session("rotated-access", "rotated-refresh", 2).credentials;
                Ok(true)
            },
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                ..
            }))
        ));
        let reopened = Store::open(fixture.directory.path()).unwrap();
        let current = reopened
            .account(ProviderId::Spotify, PROFILE)
            .unwrap()
            .unwrap();
        assert_eq!(current, old);
        assert!(reopened.account_revoked(&current).unwrap());
        assert!(reopened.credentials(&current).unwrap() == Some(before.credentials));
    }

    #[test]
    fn revoked_access_is_rejected_before_and_after_unchanged_refresh() {
        let fixture = Fixture::new(&session("old-access", "old-refresh", 1));
        let store = &fixture.store;
        let old = store
            .account(ProviderId::Spotify, PROFILE)
            .unwrap()
            .unwrap();
        let result = prepare_with(
            store,
            PROFILE,
            &AtomicBool::new(false),
            None,
            |_, _, _, _| {
                assert!(store.forget_music_account(&old).unwrap());
                Ok(false)
            },
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                ..
            }))
        ));
        let called = AtomicBool::new(false);
        let result = prepare_with(
            store,
            PROFILE,
            &AtomicBool::new(false),
            None,
            |_, _, _, _| {
                called.store(true, Ordering::Relaxed);
                Ok(false)
            },
        );
        assert!(matches!(
            result,
            Err(AccessError::Provider(ProviderError {
                kind: ErrorKind::InvalidInput,
                ..
            }))
        ));
        assert!(!called.load(Ordering::Relaxed));
        assert!(store.account_revoked(&old).unwrap());
    }

    #[test]
    fn another_process_reuses_the_rotated_grant_after_waiting_on_the_exchange() {
        const CHILD_DIRECTORY: &str = "MEDIADEKA_TEST_SPOTIFY_LIBRARY_RACE";
        const READY: &str = "spotify-library-refresh-ready";
        let cancelled = AtomicBool::new(false);
        let rejected = session("rejected-access", "old-refresh", u64::MAX);
        let rotated = session("updated-access", "new-refresh", u64::MAX);
        if let Some(directory) = env::var_os(CHILD_DIRECTORY).map(PathBuf::from) {
            let store = Store::open(&directory).unwrap();
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(directory.join("spotify-connection.lock"))
                .unwrap();
            assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
            fs::write(directory.join(READY), []).unwrap();
            let (_, used) = prepare_with(
                &store,
                PROFILE,
                &cancelled,
                Some(&rejected.credentials),
                |credentials, _, _, force| {
                    assert!(!force, "the current grant has already been rotated");
                    assert!(*credentials == rotated.credentials);
                    Ok(false)
                },
            )
            .unwrap();
            assert!(used == rotated.credentials);
            return;
        }

        let fixture = Fixture::new(&rejected);
        let directory = fixture.directory.path();
        let mut child = None;
        let (_, used) = prepare_with(
            &fixture.store, PROFILE, &cancelled, Some(&rejected.credentials),
            |credentials, _, _, force| {
                assert!(force, "the rejected grant is still current");
                assert!(*credentials == rejected.credentials);
                let process = child.insert(
                    Command::new(env::current_exe().unwrap())
                        .args(["--exact", "music::spotify_access::tests::another_process_reuses_the_rotated_grant_after_waiting_on_the_exchange"])
                        .env(CHILD_DIRECTORY, directory)
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .unwrap(),
                );
                let deadline = Instant::now() + Duration::from_secs(8);
                while !directory.join(READY).exists()
                    && process.try_wait().unwrap().is_none()
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(10));
                }
                assert!(directory.join(READY).exists(), "the other process did not reach the lock");
                *credentials = rotated.credentials.clone();
                Ok(true)
            },
        ).unwrap();
        assert!(used == rotated.credentials);
        let output = child.unwrap().wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
