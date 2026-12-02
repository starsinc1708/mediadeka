//! A single account or guest feed refresh, independent of the active session.

use std::sync::atomic::AtomicBool;

use async_channel::Sender;

use crate::{
    providers::{self, Home, HomeUpdate, ProviderError, ProviderId},
    storage::{Account, Snapshot, Store, StoreError},
};

use super::{
    ActiveSession, HomeContent, Intent, Issue, Request, home::read_snapshot, input_issue,
    missing_account,
};

#[derive(Clone)]
pub(crate) struct HomeSourceRequest(Request);

impl Default for HomeSourceRequest {
    fn default() -> Self {
        Self(Request::new(Intent::Refresh, None, None))
    }
}

impl HomeSourceRequest {
    pub(crate) fn for_startup() -> Self {
        Self(Request::new(Intent::Startup, None, None))
    }

    pub(crate) fn cancel(&self) {
        self.0.retire();
    }

    pub(crate) fn cached(
        &self,
        store: &Store,
        provider: ProviderId,
        profile: Option<&str>,
    ) -> Result<Option<Snapshot>, Issue> {
        self.0.check_cancelled()?;
        let account = current_account(store, provider, profile)?;
        let session = account
            .as_ref()
            .map_or(ActiveSession::Guest, ActiveSession::from);
        let snapshot = read_snapshot(store, &session)?;
        current_account(store, provider, profile)?;
        self.0.check_cancelled()?;
        Ok(snapshot)
    }

    pub(crate) fn refresh(
        &self,
        store: &Store,
        provider: ProviderId,
        profile: Option<&str>,
    ) -> Result<HomeContent, Issue> {
        self.0.check_cancelled()?;
        let content = if let Some(account) = current_account(store, provider, profile)? {
            self.0.restore_account_content(store, account)?.1
        } else {
            let result = providers::guest_home(self.0.cancel_flag()).map(HomeUpdate::Complete);
            self.0.check_cancelled()?;
            self.0.home_content(store, &ActiveSession::Guest, result)
        };
        current_account(store, provider, profile)?;
        self.0.check_cancelled()?;
        Ok(content)
    }
}

pub(crate) async fn refresh_guest_feed(
    request: HomeSourceRequest,
    cached: Sender<Snapshot>,
) -> Result<HomeContent, Issue> {
    refresh_guest_feed_with(
        request,
        cached,
        Store::open_default,
        providers::guest_home,
        || {},
    )
    .await
}

async fn refresh_guest_feed_with(
    request: HomeSourceRequest,
    cached: Sender<Snapshot>,
    open: impl FnOnce() -> Result<Store, StoreError> + Send + 'static,
    fetch: impl FnOnce(&AtomicBool) -> Result<Home, ProviderError> + Send + 'static,
    before_finish: impl FnOnce() + Send + 'static,
) -> Result<HomeContent, Issue> {
    let prepare = request.clone();
    let prepared = crate::runtime::database()
        .spawn(move || {
            let store = open().map_err(Issue::Storage)?;
            let snapshot = prepare
                .cached(&store, ProviderId::YouTubeMusic, None)
                .ok()
                .flatten();
            prepare.0.check_cancelled()?;
            current_account(&store, ProviderId::YouTubeMusic, None)?;
            Ok::<_, Issue>((store, snapshot))
        })
        .await;
    if let Ok((_, Some(snapshot))) = &prepared {
        let _ = cached.try_send(snapshot.clone());
    }
    drop(cached);
    let (store, _) = prepared?;
    let network_request = request.clone();
    let result = crate::runtime::network()
        .spawn(move || {
            network_request.0.check_cancelled()?;
            let result = fetch(network_request.0.cancel_flag()).map(HomeUpdate::Complete);
            network_request.0.check_cancelled()?;
            Ok::<_, Issue>(result)
        })
        .await?;
    crate::runtime::database()
        .spawn(move || {
            before_finish();
            request.0.check_cancelled()?;
            current_account(&store, ProviderId::YouTubeMusic, None)?;
            let content = request
                .0
                .home_content(&store, &ActiveSession::Guest, result);
            current_account(&store, ProviderId::YouTubeMusic, None)?;
            request.0.check_cancelled()?;
            Ok(content)
        })
        .await
}

fn current_account(
    store: &Store,
    provider: ProviderId,
    profile: Option<&str>,
) -> Result<Option<Account>, Issue> {
    if let Some(profile) = profile {
        return store
            .account(provider, profile)?
            .map(Some)
            .ok_or_else(missing_account);
    }
    if provider != ProviderId::YouTubeMusic {
        return Err(input_issue(
            "Гостевая подборка доступна только в YouTube Music.",
        ));
    }
    if store.preferred_account(provider)?.is_some() {
        return Err(missing_account());
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        providers::{Capabilities, ErrorKind, Home},
        storage::{CacheScope, Startup},
    };
    use rusqlite::{Connection, params};

    fn snapshot(title: &str, received_at_ms: i64) -> Snapshot {
        Snapshot {
            home: Home {
                title: title.into(),
                items: Vec::new(),
                sections: Vec::new(),
            },
            received_at_ms,
        }
    }

    #[test]
    fn guest_feed_keeps_network_capacity_while_sqlite_writer_is_blocked() {
        use std::{process::Command, sync::mpsc, thread, time::Duration};

        const CHILD: &str = "MEDIADEKA_TEST_GUEST_FEED_POOLS";
        const TEST: &str = "state::home_sources::tests::guest_feed_keeps_network_capacity_while_sqlite_writer_is_blocked";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let output = Command::new(std::env::current_exe().unwrap())
                .args([TEST, "--exact", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_NATIVE_E2E", "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert!(store.use_guest(|| Some(())).unwrap());
        let previous = snapshot("cached", 1);
        store
            .save_session_cache(CacheScope::Guest, &previous, || Some(()))
            .unwrap();
        let writer = Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (ready, ready_rx) = mpsc::channel();
        let (release, releases) = async_channel::bounded::<()>(3);
        let mut blockers = Vec::new();
        for _ in 0..3 {
            let ready = ready.clone();
            let releases = releases.clone();
            blockers.push(thread::spawn(move || {
                crate::runtime::wait(crate::runtime::network().spawn(move || {
                    ready.send(()).unwrap();
                    let _ = releases.recv_blocking();
                }));
            }));
        }
        for _ in 0..3 {
            ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        let request = HomeSourceRequest::default();
        let run_request = request.clone();
        let worker_store = store.clone();
        let (cached, cached_rx) = async_channel::bounded(1);
        let (fetch_started, fetch_rx) = mpsc::channel();
        let (finish_started, finish_rx) = mpsc::channel();
        let (done, done_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = crate::runtime::wait(refresh_guest_feed_with(
                run_request,
                cached,
                move || Ok(worker_store),
                move |_| {
                    fetch_started.send(()).unwrap();
                    Ok(Home {
                        title: "fresh".into(),
                        items: Vec::new(),
                        sections: Vec::new(),
                    })
                },
                move || {
                    finish_started.send(()).unwrap();
                },
            ));
            done.send(result).unwrap();
        });
        let (cached_result, cached_done) = mpsc::channel();
        let cache_reader = thread::spawn(move || {
            let _ = cached_result.send(cached_rx.recv_blocking());
        });
        assert_eq!(
            cached_done
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap(),
            previous
        );
        fetch_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        finish_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let (marker, observed) = mpsc::channel();
        let marker_thread = thread::spawn(move || {
            crate::runtime::wait(crate::runtime::network().spawn(move || {
                marker.send(()).unwrap();
            }));
        });
        observed
            .recv_timeout(Duration::from_secs(2))
            .expect("guest database wait must not occupy the network worker");
        let (db_marker, db_observed) = mpsc::channel();
        let db_thread = thread::spawn(move || {
            crate::runtime::wait(crate::runtime::database().spawn(move || {
                db_marker.send(()).unwrap();
            }));
        });
        assert!(matches!(
            db_observed.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        request.cancel();
        writer.execute_batch("ROLLBACK").unwrap();
        assert!(
            matches!(done_rx.recv_timeout(Duration::from_secs(3)).unwrap(), Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled)
        );
        db_observed.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(store.cache(CacheScope::Guest).unwrap(), Some(previous));
        for _ in 0..3 {
            release.send_blocking(()).unwrap();
        }
        for blocker in blockers {
            blocker.join().unwrap();
        }
        marker_thread.join().unwrap();
        db_thread.join().unwrap();
        cache_reader.join().unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn bound_home_rejects_stale_same_profile_writes_and_merge() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let database = Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
        let provider = ProviderId::YouTubeMusic;
        let capabilities = serde_json::to_string(&Capabilities {
            home: true,
            profile_selection: true,
            device_code: false,
        })
        .unwrap();
        database.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES (?1, 'own', 'YouTube', ?2, 'old')",
            params![provider.as_str(), capabilities],
        ).unwrap();
        database
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, 'own')",
                [provider.as_str()],
            )
            .unwrap();
        let old = store.preferred_account(provider).unwrap().unwrap();
        let old_snapshot = snapshot("old", 1);
        assert!(
            store
                .save_bound_cache(&old, &old_snapshot, || Some(()))
                .unwrap()
        );
        database
            .execute(
                "DELETE FROM account_source WHERE provider = ?1",
                [provider.as_str()],
            )
            .unwrap();
        database
            .execute(
                "UPDATE account SET credential_ref = 'new' WHERE provider = ?1",
                [provider.as_str()],
            )
            .unwrap();
        database
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, 'own')",
                [provider.as_str()],
            )
            .unwrap();
        let current = store.preferred_account(provider).unwrap().unwrap();
        let fresh = snapshot("fresh", 2);
        assert!(
            store
                .save_bound_cache(&current, &fresh, || Some(()))
                .unwrap()
        );
        let late = snapshot("late", 3);
        let request = HomeSourceRequest::default();
        assert!(
            request
                .0
                .bound_home_content(&store, &old, Ok(HomeUpdate::Complete(late.home.clone())))
                .is_err()
        );
        assert!(!store.save_bound_cache(&old, &late, || Some(())).unwrap());
        let merged = std::sync::atomic::AtomicBool::new(false);
        assert!(
            store
                .merge_bound_cache(
                    &old,
                    |previous| {
                        merged.store(true, std::sync::atomic::Ordering::Relaxed);
                        (previous.unwrap().clone(), ())
                    },
                    || Some(())
                )
                .unwrap()
                .is_none()
        );
        assert!(!merged.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(
            store.cache(CacheScope::Account(provider, "own")).unwrap(),
            Some(fresh.clone())
        );
        assert!(
            !store
                .save_bound_cache(&current, &late, || None::<()>)
                .unwrap()
        );
        assert_eq!(
            store.cache(CacheScope::Account(provider, "own")).unwrap(),
            Some(fresh)
        );
    }

    #[test]
    fn source_cache_is_scoped_and_a_connected_youtube_blocks_guest_updates() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let provider = ProviderId::YouTubeMusic;
        let guest = snapshot("Guest", 1);
        let signed_in = snapshot("Connected YouTube", 2);
        assert!(store.use_guest(|| Some(())).unwrap());
        store
            .save_session_cache(CacheScope::Guest, &guest, || Some(()))
            .unwrap();
        let guest_request = HomeSourceRequest::default();
        assert_eq!(
            guest_request.cached(&store, provider, None).unwrap(),
            Some(guest.clone())
        );

        let database = Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
        let capabilities = serde_json::to_string(&Capabilities {
            home: true,
            profile_selection: true,
            device_code: false,
        })
        .unwrap();
        database.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES (?1, 'own', 'YouTube', ?2, 'test-reference')",
            params![provider.as_str(), capabilities],
        ).unwrap();
        database
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, 'own')",
                [provider.as_str()],
            )
            .unwrap();
        store
            .save_session_cache(
                CacheScope::Account(provider, "own"),
                &signed_in,
                || Some(()),
            )
            .unwrap();

        store
            .save_cache(
                CacheScope::Account(provider, "another"),
                &snapshot("Other profile", 3),
                || Some(()),
            )
            .unwrap();

        let signed_in_request = HomeSourceRequest::default();
        assert_eq!(
            signed_in_request
                .cached(&store, provider, Some("own"))
                .unwrap(),
            Some(signed_in)
        );
        assert!(
            signed_in_request
                .cached(&store, provider, Some("another"))
                .is_err()
        );
        assert!(
            signed_in_request
                .refresh(&store, provider, Some("another"))
                .is_err()
        );
        assert!(guest_request.cached(&store, provider, None).is_err());
        assert!(guest_request.refresh(&store, provider, None).is_err());
        store
            .save_session_cache(CacheScope::Guest, &snapshot("Late guest", 3), || Some(()))
            .unwrap();
        assert_eq!(store.cache(CacheScope::Guest).unwrap(), Some(guest));
        assert!(matches!(store.startup().unwrap(), Startup::Guest));
    }

    #[test]
    fn cancelled_request_does_not_start_or_publish_a_feed() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let request = HomeSourceRequest::default();
        let worker = request.clone();
        request.cancel();
        assert!(
            matches!(worker.cached(&store, ProviderId::YouTubeMusic, None), Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled)
        );
        assert!(
            matches!(worker.refresh(&store, ProviderId::YouTubeMusic, None), Err(Issue::Provider(error)) if error.kind == ErrorKind::Cancelled)
        );
        assert!(matches!(store.startup().unwrap(), Startup::Welcome));
    }
}
