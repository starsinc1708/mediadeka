use std::{
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use crate::{
    music::{MusicPage, ObjectKind, ObjectRef},
    providers::ProviderId,
};

use super::*;

#[test]
fn recent_discovery_is_reserved_once_and_resets_after_reconnect_and_cache_clear() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let db = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let provider = ProviderId::YandexMusic;
    db.execute(
        "INSERT INTO account(provider,profile_id,display_name,capabilities,credential_ref) VALUES (?1,'test','Target',?2,'initial')",
        rusqlite::params![provider.as_str(), r#"{"home":true,"profile_selection":false,"device_code":false}"#],
    ).unwrap();
    db.execute(
        "INSERT INTO account_source(provider,profile_id) VALUES (?1,'test')",
        [provider.as_str()],
    )
    .unwrap();
    let target = || store.account(provider, "test").unwrap().unwrap();
    let object = ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Artist,
        "AAAAAAAAAAAAAAAAAAAAAA".into(),
    )
    .unwrap();
    let source = ScopedPage {
        page: Arc::new(MusicPage::new(object, "Fixture name".into())),
        profile: None,
        receipt: None,
    };
    let cancel = AtomicBool::new(false);
    let scope = || Discovery {
        store: &store,
        region: "ZZ",
        generation: store.catalog_generation().unwrap(),
        cancelled: &cancel,
    };
    let previous = target();
    let (started, running) = mpsc::sync_channel(0);
    let (release, paused) = mpsc::sync_channel(0);
    thread::scope(|workers| {
        let lead = scope();
        let source = &source;
        let previous = &previous;
        let first = workers.spawn(move || {
            discover(lead, source, None, previous, || {
                started.send(()).unwrap();
                paused.recv_timeout(Duration::from_secs(3)).unwrap();
                None::<()>
            })
        });
        running.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            discover(scope(), source, None, previous, || panic!(
                "parallel lookup reached provider"
            )),
            None::<()>
        );
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), None);
    });
    assert_eq!(
        discover(scope(), &source, None, &previous, || panic!(
            "warm lookup reached provider"
        )),
        None::<()>
    );
    db.execute(
        "UPDATE account SET credential_ref='reconnected' WHERE provider=?1 AND profile_id='test'",
        [provider.as_str()],
    )
    .unwrap();
    let reconnected = target();
    assert_eq!(
        discover(scope(), &source, None, &previous, || Some(1)),
        None
    );
    assert_eq!(
        discover(scope(), &source, None, &reconnected, || Some(2)),
        Some(2)
    );
    db.execute(
        "UPDATE music_snapshot SET saved_at_ms=1 WHERE slot GLOB 'catalog-discovery:*'",
        [],
    )
    .unwrap();
    assert_eq!(
        discover(scope(), &source, None, &reconnected, || Some(3)),
        Some(3)
    );
    let stale = scope();
    store.clear_catalog_snapshots().unwrap();
    assert_eq!(
        discover(stale, &source, None, &reconnected, || Some(4)),
        None
    );
    assert_eq!(
        discover(scope(), &source, None, &reconnected, || {
            cancel.store(true, Ordering::Relaxed);
            Some(5)
        }),
        None
    );
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(
        discover(scope(), &source, None, &reconnected, || Some(6)),
        Some(6)
    );
}
