use super::*;
use crate::{
    music::{ArtistReleaseMetadata, ReleaseDetails, ReleaseKind},
    providers::ProviderId,
};

const REGION: &str = "ZZ";
static NEGATIVE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn negative_test_guard() -> std::sync::MutexGuard<'static, ()> {
    NEGATIVE_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn album() -> ObjectRef {
    ObjectRef {
        provider: ProviderId::YouTubeMusic,
        kind: ObjectKind::Album,
        id: "MPRE-offline-catalog-fixture".into(),
    }
}

#[test]
fn loading_fresh_album_again_reuses_one_resident_model() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = album();
    let page = MusicPage::new(object.clone(), "Первый альбом".into());
    let flag = AtomicBool::new(false);
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let first = query
        .refresh_with(&flag, |credentials| {
            assert!(credentials.is_none());
            Ok(page)
        })
        .unwrap();
    let reopened = Store::open(directory.path()).unwrap();
    let query = PageQuery::resolve(&reopened, &object, None, REGION).unwrap();
    let cached = query.cached().unwrap().unwrap();
    assert!(cached.fresh(ObjectKind::Album));
    assert!(Arc::ptr_eq(&cached.data, &first.data));
    assert_eq!(query.receipt(&cached), query.receipt(&first));
    let second = query
        .refresh_with(&flag, |_| panic!("a fresh album started another request"))
        .unwrap();
    assert!(Arc::ptr_eq(&first.data, &second.data));
}

#[test]
fn cached_yandex_album_rebinds_tracks_without_requiring_network_or_account() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::YandexMusic;
    let object = ObjectRef::native(provider, ObjectKind::Album, "73".into()).unwrap();
    let mut previous = MusicPage::new(object.clone(), "Chosen edition".into());
    previous.tracks.push(PlaylistTrack {
        id: "20:70".into(),
        title: "Recording".into(),
        artist: String::new(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: Some("Other edition".into()),
        album_ref: ObjectRef::native(provider, ObjectKind::Album, "70".into()),
        artwork: None,
        added: None,
        duration: None,
        media: None,
    });
    store
        .save_music_snapshot(provider, None, REGION, "album:73", &previous)
        .unwrap();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let cached = query
        .refresh_with(&AtomicBool::new(false), |_| {
            panic!("unexpected network read")
        })
        .unwrap();
    let row = &cached.data.tracks[0];
    assert_eq!(row.id, "20:73");
    assert_eq!(row.album_ref.as_ref(), Some(&object));
    assert_eq!(row.album.as_deref(), Some("Chosen edition"));
    assert!(row.media.is_none());
}

#[test]
fn stale_snapshot_remains_available_when_revalidation_fails() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = album();
    let previous = MusicPage::new(object.clone(), "Сохранённый альбом".into());
    store
        .save_music_snapshot(
            object.provider,
            None,
            REGION,
            "album:MPRE-offline-catalog-fixture",
            &previous,
        )
        .unwrap();
    rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3"))
        .unwrap()
        .execute("UPDATE music_snapshot SET saved_at_ms = 0", [])
        .unwrap();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let cached = query.cached().unwrap().unwrap();
    assert!(!cached.fresh(ObjectKind::Album));
    assert_eq!(cached.data.as_ref(), &previous);
    let error = query
        .refresh_with(&AtomicBool::new(false), |_| {
            Err(access_error(ErrorKind::Network, "Нет соединения."))
        })
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Network);
    assert!(Arc::ptr_eq(
        &query.cached().unwrap().unwrap().data,
        &cached.data
    ));
}

#[test]
fn failed_page_load_is_negative_cached_until_its_short_ttl_expires() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let _guard = negative_test_guard();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = album();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let flag = AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let failing = |_: Option<&Credentials>| {
        calls.fetch_add(1, Ordering::Relaxed);
        Err(access_error(ErrorKind::Unavailable, "Каталог недоступен."))
    };
    let first = query.refresh_with(&flag, failing).unwrap_err();
    assert_eq!(first.kind, ErrorKind::Unavailable);
    let second = query
        .refresh_with(&flag, |_| {
            panic!("a cached provider failure started another request")
        })
        .unwrap_err();
    assert_eq!(second, first);
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    NEGATIVE.expire_all();
    let page = query
        .refresh_with(&flag, |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(MusicPage::new(object.clone(), "Снова доступен".into()))
        })
        .unwrap();
    assert_eq!(page.data.title, "Снова доступен");
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn an_explicit_retry_clears_the_negative_entry_for_the_object() {
    let _guard = negative_test_guard();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = album();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let flag = AtomicBool::new(false);
    query
        .refresh_with(&flag, |_| {
            Err(access_error(ErrorKind::Network, "Нет соединения."))
        })
        .unwrap_err();
    clear_negative_for(&object);
    let page = query
        .refresh_with(&flag, |_| {
            Ok(MusicPage::new(object.clone(), "Повтор удался".into()))
        })
        .unwrap();
    assert_eq!(page.data.title, "Повтор удался");
}

#[test]
fn sign_in_failures_are_not_negative_cached() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let _guard = negative_test_guard();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let query = PageQuery::resolve(&store, &album(), None, REGION).unwrap();
    let flag = AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    for _ in 0..2 {
        let error = query
            .refresh_with(&flag, |_| {
                calls.fetch_add(1, Ordering::Relaxed);
                Err(access_error(ErrorKind::Expired, "Подтвердите вход."))
            })
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Expired);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn refreshed_artist_preview_keeps_cached_discography_until_a_full_replacement() {
    let _guard = negative_test_guard();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object =
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Artist, "75".into()).unwrap();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let fresh = AtomicBool::new(false);
    let generation = store.catalog_generation().unwrap();
    let card = |id: &str| HomeItem {
        id: id.into(),
        title: id.into(),
        subtitle: "2024 · Album".into(),
        artwork: None,
        url: None,
    };
    let mut old = MusicPage::new(object.clone(), "Cached artist".into());
    old.releases = vec![card("album:1"), card("album:2")];
    let mut details = ArtistDetails {
        releases_extended: true,
        ..Default::default()
    };
    details.release_metadata.insert(
        "album:1".into(),
        ArtistReleaseMetadata {
            kind: Some(ReleaseKind::Ep),
            ..Default::default()
        },
    );
    details.release_is_single.insert("album:1".into(), false);
    old.artist_details = Some(details);
    query.persist(old, generation).unwrap();
    age_catalog_snapshots(directory.path());

    let brief = query
        .refresh_with(&fresh, |_| {
            let mut page = MusicPage::new(object.clone(), "New artist title".into());
            page.releases = vec![card("album:2")];
            Ok(page)
        })
        .unwrap();
    assert_eq!(brief.data.title, "New artist title");
    let ids = |page: &MusicPage| {
        page.releases
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&brief.data), ["album:2", "album:1"]);
    assert_eq!(
        brief.data.artist_details.as_ref().unwrap().release_metadata["album:1"].kind,
        Some(ReleaseKind::Ep)
    );
    let no_connection = query.extend_artist_with(&fresh, generation, |page, _| {
        assert_eq!(ids(page), ["album:2"]);
        Err(access_error(ErrorKind::Network, "fixture offline"))
    });
    assert!(no_connection.is_err());
    assert_eq!(
        ids(&query.cached().unwrap().unwrap().data),
        ["album:2", "album:1"]
    );
    let reopen_fetches = std::cell::Cell::new(0);
    let retry = query.extend_artist_with(&fresh, generation, |_, _| {
        reopen_fetches.set(reopen_fetches.get() + 1);
        Err(access_error(ErrorKind::Network, "fixture offline"))
    });
    assert_eq!(retry.unwrap_err().kind, ErrorKind::Network);
    assert_eq!(reopen_fetches.get(), 0);
    NEGATIVE.clear(&(query.key.clone(), generation, ReadPhase::ArtistReleases));

    let partial = query
        .extend_artist_with(&fresh, generation, |page, _| {
            page.releases.push(card("album:3"));
            page.artist_details.as_mut().unwrap().release_progress =
                Some(crate::model::ArtistReleaseProgress {
                    next_page: 1,
                    total: Some(2),
                    page_size: Some(1),
                    seen: [3].into(),
                });
            Err(access_error(ErrorKind::Network, "next page offline"))
        })
        .unwrap()
        .unwrap();
    assert_eq!(ids(&partial.data), ["album:2", "album:3", "album:1"]);
    NEGATIVE.clear(&(query.key.clone(), generation, ReadPhase::ArtistReleases));
    let reopened = Store::open(directory.path()).unwrap();
    let query = PageQuery::resolve(&reopened, &object, None, REGION).unwrap();
    let replaced = query
        .extend_artist_with(&fresh, generation, |page, _| {
            assert_eq!(ids(page), ["album:2", "album:3"]);
            assert_eq!(
                page.artist_details
                    .as_ref()
                    .unwrap()
                    .release_progress
                    .as_ref()
                    .unwrap()
                    .next_page,
                1
            );
            assert!(
                !page
                    .artist_details
                    .as_ref()
                    .unwrap()
                    .release_metadata
                    .contains_key("album:1")
            );
            page.releases.push(card("album:4"));
            page.artist_details.as_mut().unwrap().releases_extended = true;
            Ok(())
        })
        .unwrap()
        .unwrap();
    assert_eq!(ids(&replaced.data), ["album:2", "album:3", "album:4"]);
    let warm = query
        .extend_artist_with(&fresh, generation, |_, _| {
            panic!("complete discography was downloaded again")
        })
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&warm.data, &replaced.data));
}

#[test]
fn spotify_artist_fallback_keeps_discography_until_confirmed_full_scan() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Artist,
        "AAAAAAAAAAAAAAAAAAAAAA".into(),
    )
    .unwrap();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let cancel = AtomicBool::new(false);
    let mut old = MusicPage::new(object.clone(), "Known artist".into());
    old.artist_details = Some(ArtistDetails {
        releases_extended: true,
        ..Default::default()
    });
    old.releases.push(HomeItem {
        id: "album".into(),
        title: "Starlight".into(),
        subtitle: String::new(),
        url: None,
        artwork: None,
    });
    query.refresh_with(&cancel, |_| Ok(old)).unwrap();
    query.evict();
    assert!(
        !query
            .cached()
            .unwrap()
            .unwrap()
            .data
            .artist_details
            .as_ref()
            .unwrap()
            .releases_extended
    );
    age_catalog_snapshots(directory.path());
    let fallback = query
        .refresh_with(&cancel, |_| {
            Ok(MusicPage::new(object.clone(), "Updated artist".into()))
        })
        .unwrap();
    assert_eq!(fallback.data.releases.len(), 1);
    assert_eq!(
        fallback
            .data
            .artist_details
            .as_ref()
            .unwrap()
            .release_preview_ids
            .as_deref(),
        Some(&[][..]),
    );

    let generation = fallback.generation;
    let partial = query
        .extend_artist_with(&cancel, generation, |page, _| {
            let mut release = fallback.data.releases[0].clone();
            release.id = "spotify:album:0000000000000000000001".into();
            page.releases.push(release);
            let mut group_ids = std::collections::BTreeSet::new();
            group_ids.insert(page.releases[0].id.clone());
            page.artist_details.as_mut().unwrap().spotify_discography =
                Some(crate::model::SpotifyDiscographyProgress {
                    next_offset: 20,
                    total_groups: 21,
                    release_ids: group_ids.clone(),
                    group_ids,
                    incomplete_releases: false,
                });
            Err(access_error(ErrorKind::Network, "fixture offline"))
        })
        .unwrap()
        .unwrap();
    assert_eq!(partial.data.releases.len(), 2);
    let saved = query.cached().unwrap().unwrap();
    assert_eq!(saved.data, partial.data);
    assert_eq!(
        saved
            .data
            .artist_details
            .as_ref()
            .unwrap()
            .spotify_discography
            .as_ref()
            .unwrap()
            .next_offset,
        20
    );

    age_catalog_snapshots(directory.path());
    let complete = query
        .refresh_with(&cancel, |_| {
            let mut page = MusicPage::new(object.clone(), "Updated artist".into());
            page.artist_details = Some(ArtistDetails {
                releases_extended: true,
                spotify_discography: Some(crate::model::SpotifyDiscographyProgress::default()),
                ..Default::default()
            });
            Ok(page)
        })
        .unwrap();
    assert!(complete.data.releases.is_empty());
}

#[test]
fn partial_refresh_keeps_exact_tracks_and_scoped_counts_with_explicit_zero() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let object = album();
    let query = PageQuery::resolve(&store, &object, None, REGION).unwrap();
    let cancel = AtomicBool::new(false);
    let row = |id: &str| PlaylistTrack {
        id: id.into(),
        title: id.into(),
        artist: "Fixture".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: Some(object.clone()),
        artwork: None,
        added: None,
        duration: Some(42),
        media: None,
    };
    let page = |ids: &[&str]| {
        let mut page = MusicPage::new(object.clone(), "Fixture album".into());
        page.release_details = Some(ReleaseDetails {
            track_count: Some(3),
            ..Default::default()
        });
        page.tracks = ids.iter().map(|id| row(id)).collect();
        page
    };
    let mut old = page(&["a", "b", "c"]);
    old.track_play_counts = [("a".into(), 50), ("b".into(), 63), ("c".into(), 76)].into();
    query.refresh_with(&cancel, |_| Ok(old)).unwrap();
    age_catalog_snapshots(directory.path());
    let partial = query
        .refresh_with(&cancel, |_| {
            let mut incoming = page(&["a", "c"]);
            incoming.track_play_counts.insert("a".into(), 0);
            Ok(incoming)
        })
        .unwrap();
    assert_eq!(
        partial
            .data
            .tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert_eq!(partial.data.track_play_counts["a"], 0);
    assert_eq!(partial.data.track_play_counts["b"], 63);
    assert_eq!(partial.data.track_play_counts["c"], 76);

    age_catalog_snapshots(directory.path());
    let complete = query
        .refresh_with(&cancel, |_| Ok(page(&["a", "d", "e"])))
        .unwrap();
    assert_eq!(complete.data.track_play_counts, [("a".into(), 0)].into());
    let other_region = PageQuery::resolve(&store, &object, None, "US").unwrap();
    let separate = other_region
        .refresh_with(&cancel, |_| Ok(page(&["a", "d", "e"])))
        .unwrap();
    assert!(separate.data.track_play_counts.is_empty());
}

fn age_catalog_snapshots(directory: &std::path::Path) {
    rusqlite::Connection::open(directory.join("mediadeka.sqlite3"))
        .unwrap()
        .execute("UPDATE music_snapshot SET saved_at_ms = 1", [])
        .unwrap();
}

#[test]
fn memory_budget_evicts_old_pages_without_affecting_durable_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let query = PageQuery::resolve(&store, &album(), None, REGION).unwrap();
    let make = |title: &str| CachedPage {
        data: Arc::new(MusicPage::new(album(), title.into())),
        modified_ms: Some(1),
        generation: 0,
    };
    let mut cache = ResidentCache {
        entries: VecDeque::new(),
        bytes: 0,
        generations: BTreeMap::new(),
    };
    let first = query.key;
    let second = Key {
        region: "US".into(),
        ..first.clone()
    };
    cache.insert(first.clone(), make("old"), MAX_RESIDENT_BYTES / 2 + 1);
    cache.insert(second.clone(), make("new"), MAX_RESIDENT_BYTES / 2 + 1);
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.entries[0].key == second);
    cache.insert(first, make("oversized"), MAX_RESIDENT_BYTES + 1);
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.entries[0].key == second);
}

#[test]
fn retired_detail_cannot_repopulate_resident_memory_after_clear() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let query = PageQuery::resolve(&store, &album(), None, REGION).unwrap();
    let mut cache = ResidentCache {
        entries: VecDeque::new(),
        bytes: 0,
        generations: BTreeMap::new(),
    };
    let old = CachedPage {
        data: Arc::new(MusicPage::new(album(), "Old".into())),
        modified_ms: Some(1),
        generation: 0,
    };
    cache.insert(query.key.clone(), old.clone(), 1);
    cache.retire(store.directory(), 1);
    assert!(cache.entries.is_empty());
    cache.insert(query.key, old, 1);
    assert!(cache.entries.is_empty());
}

#[cfg(windows)]
#[test]
fn production_catalog_prefetch_remains_available_offline() {
    use std::{
        cell::RefCell,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    use crate::{
        music::{PageUpdate, load_page, now, prefetch_page, region},
        providers::{Capabilities, Profile, Session, yandex::test_server},
    };

    const CHILD: &str = "MEDIADEKA_CATALOG_CACHE_FIXTURE_CHILD";
    const TEST: &str =
        "music::page_cache::tests::production_catalog_prefetch_remains_available_offline";
    if std::env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    let store = Store::open_default().unwrap();
    let object = ObjectRef {
        provider: ProviderId::YandexMusic,
        kind: ObjectKind::Album,
        id: "42".into(),
    };
    let session = Session {
        provider: object.provider,
        profile: Profile {
            id: "74368".into(),
            name: "Catalog fixture".into(),
        },
        credentials: Credentials::YandexMusic {
            access_token: "fixture-catalog-access".into(),
            refresh_token: None,
            access_expires_at: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    };
    store
        .connect_account(&session, || Some(()), || {})
        .unwrap()
        .unwrap();
    struct Disconnect<'a>(&'a Store, &'a Session);
    impl Drop for Disconnect<'_> {
        fn drop(&mut self) {
            let _ = self
                .0
                .disconnect_account(self.1.provider, &self.1.profile.id, || Some(()));
        }
    }
    let _disconnect = Disconnect(&store, &session);
    // Keep the fixture on the exact source provider and out of external link matching.
    let now = now();
    assert!(
        store
            .claim_music_match(&region(), &object, now, now + 3_600)
            .unwrap()
    );

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    test_server::use_loopback(listener.local_addr().unwrap());
    let body = r#"{"result":{"id":42,"title":"Cache fixture","artists":[{"id":71,"name":"One"},{"id":72,"name":"Two"}]}}"#;
    let response = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        request.read_line(&mut line).unwrap();
        assert!(
            line.starts_with("GET /albums/42/with-tracks HTTP/"),
            "{line}"
        );
        loop {
            line.clear();
            request.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        ).unwrap();
    });

    let active_profile = Some(session.profile.id.as_str());
    let requests = telemetry::received().api_requests;
    let flag = AtomicBool::new(false);
    let cold_started = Instant::now();
    let (prefetched, bytes) = telemetry::prefetch_body_bytes(|| {
        prefetch_page(&object, active_profile, &flag)
            .unwrap()
            .unwrap()
    });
    let cold_elapsed = cold_started.elapsed();
    response.join().unwrap();
    assert_eq!(bytes, body.len() as u64);
    let (already_cached, bytes) = telemetry::prefetch_body_bytes(|| {
        prefetch_page(&object, active_profile, &flag)
            .unwrap()
            .unwrap()
    });
    assert_eq!(bytes, 0);
    assert_eq!(already_cached.receipt, prefetched.receipt);
    assert_eq!(prefetched.page.title, "Cache fixture");
    assert_eq!(prefetched.page.artists, ["One", "Two"]);
    assert_eq!(telemetry::received().api_requests - requests, 1);

    let updates = RefCell::new(Vec::new());
    let warm_started = Instant::now();
    let first_data = RefCell::new(None);
    load_page(&object, active_profile, &flag, |update| {
        if matches!(&update, PageUpdate::Data(_)) {
            first_data.replace(Some(warm_started.elapsed()));
        }
        updates.borrow_mut().push(update);
    });
    assert_eq!(telemetry::received().api_requests - requests, 1);
    assert!(matches!(
        &updates.borrow()[0],
        PageUpdate::Data(data) if data.profile == prefetched.profile
            && data.receipt == prefetched.receipt
            && Arc::ptr_eq(&data.page, &prefetched.page)
    ));
    assert!(
        !updates
            .borrow()
            .iter()
            .any(|update| matches!(update, PageUpdate::Error { .. }))
    );

    // The listener is now closed. A stale read still emits the persisted page
    // before attempting the real provider request and reporting its failure.
    rusqlite::Connection::open(store.directory().join("mediadeka.sqlite3"))
        .unwrap()
        .execute("UPDATE music_snapshot SET saved_at_ms=0", [])
        .unwrap();
    updates.borrow_mut().clear();
    load_page(&object, active_profile, &flag, |update| {
        updates.borrow_mut().push(update)
    });
    assert!(matches!(
        &updates.borrow()[0],
        PageUpdate::Data(data) if data.page.as_ref() == prefetched.page.as_ref()
            && data.receipt != prefetched.receipt
    ));
    assert!(
        updates
            .borrow()
            .iter()
            .any(|update| matches!(update, PageUpdate::Error { hide: false, .. }))
    );
    let metrics = telemetry::catalog();
    assert_eq!((metrics.fresh, metrics.stale, metrics.miss), (1, 1, 0));
    assert_eq!(
        (metrics.active, metrics.failures, metrics.cancelled),
        (0, 1, 0)
    );
    assert_eq!(metrics.resident_pages, 1);
    assert!(metrics.resident_bytes > 0);
    let latency = metrics.source_latency.unwrap();
    assert!(latency.p95 >= latency.mean);

    invalidate_account(object.provider, &session.profile.id);
    assert!(lock_resident().entries.is_empty());
    assert!(NEGATIVE.is_empty());

    println!(
        "catalog cold prefetch {:.2} ms, warm to model {:.2} ms, successful source requests 1",
        cold_elapsed.as_secs_f64() * 1_000.,
        first_data.into_inner().unwrap().as_secs_f64() * 1_000.,
    );
}
