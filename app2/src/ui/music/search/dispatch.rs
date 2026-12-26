use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use async_channel::Sender;

use super::{
    Entry, ObjectKind, PublicEvidence, ResultUpdate, Scope, SearchInput, SearchSources,
    UnresolvedLink,
};
use crate::{
    music::{
        PublicInput,
        library::search_saved_in,
        resolve_public_input,
        search_cache::{Dispatch, search_catalogs_in},
    },
    runtime,
};

pub(super) async fn search(
    input: SearchInput,
    sources: SearchSources,
    independent: bool,
    has_accounts: bool,
    submitted_at: Instant,
    cancelled: Arc<AtomicBool>,
    tx: Sender<ResultUpdate>,
) -> Result<(), String> {
    match input {
        SearchInput::Url(url) => {
            runtime::network()
                .spawn(move || {
                    resolve_public_input(&url, &cancelled, |result| {
                        let update = match result {
                            PublicInput::Address(object, url) => ResultUpdate::Direct(object, url),
                            PublicInput::Candidates(pages) => ResultUpdate::Candidates(pages),
                            PublicInput::Unresolved {
                                provider,
                                url,
                                error,
                            } => ResultUpdate::Unresolved(UnresolvedLink {
                                provider,
                                url,
                                error,
                            }),
                        };
                        let _ = tx.try_send(update);
                    })
                })
                .await
        }
        SearchInput::Text { kind, query } => {
            let stop = Arc::clone(&cancelled);
            let publish = tx.clone();
            let (query, sources, local) = runtime::database()
                .spawn(move || {
                    let local = saved(kind, &query, &sources, independent, &stop, &publish);
                    if has_accounts
                        && kind != ObjectKind::Playlist
                        && !stop.load(Ordering::Acquire)
                        && !matches!(&sources, SearchSources::Only(scopes) if scopes.len() < 2)
                    {
                        match crate::music::search_identity::SearchGroups::load(kind) {
                            Ok(groups) => {
                                let _ = publish.try_send(ResultUpdate::Groups(groups));
                            }
                            Err(error) => {
                                let _ = publish.try_send(ResultUpdate::Error(error.to_string()));
                            }
                        }
                    }
                    (query, sources, local)
                })
                .await;
            if cancelled.load(Ordering::Acquire) || (!has_accounts && !independent) {
                return Ok(());
            }
            runtime::network()
                .spawn(move || {
                    std::thread::scope(|scope| {
                        if independent && !cancelled.load(Ordering::Acquire) {
                            scope.spawn(|| {
                                let region = crate::model::region();
                                crate::music::independent::search_progressive(
                                    kind,
                                    &query,
                                    &region,
                                    &cancelled,
                                    |found| {
                                        if !cancelled.load(Ordering::Acquire) {
                                            let evidence = PublicEvidence::for_hits(
                                                &found.hits,
                                                &region,
                                                &local,
                                            );
                                            let _ = tx.try_send(ResultUpdate::Independent(
                                                found, evidence,
                                            ));
                                        }
                                    },
                                );
                            });
                        }
                        if !has_accounts || cancelled.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        search_catalogs_in(
                            kind,
                            &query,
                            &sources,
                            Dispatch::Submitted(submitted_at),
                            &cancelled,
                            |result| {
                                let _ = tx.try_send(match result {
                                    Ok(batch) => ResultUpdate::Catalog(batch),
                                    Err(error) => ResultUpdate::Error(error),
                                });
                            },
                        )
                    })
                })
                .await
        }
    }
}

fn saved(
    kind: ObjectKind,
    query: &str,
    sources: &SearchSources,
    independent: bool,
    cancelled: &AtomicBool,
    tx: &Sender<ResultUpdate>,
) -> Vec<Arc<Entry>> {
    let local = RefCell::new(Vec::new());
    let keys = RefCell::new(Vec::new());
    match search_saved_in(kind, query, sources, cancelled, |entries| {
        if !entries.is_empty() {
            if independent {
                local
                    .borrow_mut()
                    .extend(entries.iter().filter(|e| e.key.0 == Scope::Local).cloned());
            }
            keys.borrow_mut()
                .extend(entries.iter().map(|e| e.key.clone()));
            let _ = tx.try_send(ResultUpdate::Saved(entries));
        }
    }) {
        Ok(()) => {
            let _ = tx.try_send(ResultUpdate::SavedComplete(keys.into_inner()));
        }
        Err(error) => {
            let _ = tx.try_send(ResultUpdate::Error(error.to_string()));
        }
    }
    local.into_inner()
}

#[cfg(test)]
mod tests {
    use std::{path::Path, process::Command, sync::mpsc, thread, time::Duration};

    use super::*;
    use crate::{music::library::EntryAction, playback::can_resolve, storage::Store};

    #[test]
    fn guest_local_track_is_ready_while_all_network_workers_are_busy() {
        const CHILD: &str = "MEDIADEKA_TEST_GUEST_LOCAL_SEARCH";
        const TEST: &str = "ui::music::search::dispatch::tests::guest_local_track_is_ready_while_all_network_workers_are_busy";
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
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let store = Store::open_default().unwrap();
        assert!(store.accounts().unwrap().is_empty());
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/torrent_acquisition_chain/one.flac");
        let playlist = store
            .create_local_playlist("Guest originals", &[file])
            .unwrap();
        let title = store.local_playlist(playlist).unwrap().unwrap().tracks[0]
            .title
            .clone();
        let (ready, started) = mpsc::channel();
        let (release, blockers) = async_channel::unbounded::<()>();
        for _ in 0..4 {
            let ready = ready.clone();
            let blocker = blockers.clone();
            assert!(runtime::network().try_spawn(move || {
                ready.send(()).unwrap();
                let _ = blocker.recv_blocking();
            }));
        }
        let timeout = Duration::from_secs(5);
        for _ in 0..4 {
            started.recv_timeout(timeout).unwrap();
        }

        let (finished, observed) = mpsc::channel();
        thread::spawn(move || {
            let (updates, rows) = async_channel::unbounded();
            runtime::wait(search(
                SearchInput::new(ObjectKind::Track, &title).unwrap(),
                SearchSources::Only(vec![Scope::Local]),
                false,
                false,
                Instant::now(),
                Arc::new(AtomicBool::new(false)),
                updates,
            ))
            .unwrap();
            let matched = std::iter::from_fn(|| rows.try_recv().ok()).any(|update| {
                matches!(update, ResultUpdate::Saved(entries)
                if entries.iter().any(|row| row.title == title && matches!(&row.action,
                    EntryAction::Track(key, track) if can_resolve(key, track))))
            });
            finished.send(matched).unwrap();
        });
        let result = observed.recv_timeout(timeout);
        drop(release);
        assert!(result.expect("local-only search must complete without a network worker"));
    }
}
