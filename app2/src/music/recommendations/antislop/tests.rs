use std::sync::atomic::AtomicUsize;

use crate::providers::ErrorKind;

use super::*;

fn key(provider: ProviderId) -> PlaylistKey {
    PlaylistKey::Station {
        provider,
        profile: Some("fixture".into()),
        id: "track:1".into(),
    }
}

fn track(provider: ProviderId, id: &str) -> PlaylistTrack {
    PlaylistTrack {
        id: id.into(),
        title: "Title".into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(180),
        media: Some(Media::Provider {
            provider,
            id: id.into(),
        }),
    }
}

#[test]
fn exact_yandex_identity_ignores_album_and_requires_agreeing_source_and_media() {
    use ProviderId::{SoundCloud, YandexMusic};

    let yandex = key(YandexMusic);
    let soundcloud = key(SoundCloud);
    let mut entry = track(YandexMusic, "41:4");
    entry.id = "41:5".into();
    assert_eq!(canonical_id(&yandex, &entry), Some("41"));
    assert_eq!(canonical_id(&soundcloud, &entry), None);
    assert_eq!(canonical_id(&PlaylistKey::Local(1), &entry), None);
    assert_eq!(canonical_id(&yandex, &track(SoundCloud, "41")), None);
    assert_eq!(canonical_id(&yandex, &track(YandexMusic, "0:5")), None);
    assert_eq!(canonical_id(&yandex, &track(YandexMusic, "41:bad")), None);
    entry.id = "40".into();
    assert_eq!(canonical_id(&yandex, &entry), None);
    entry.media = None;
    assert_eq!(canonical_id(&yandex, &entry), Some("40"));
    entry.media = Some(Media::Url("https://example.com/40".into()));
    assert_eq!(canonical_id(&yandex, &entry), None);
    entry.media = None;
    entry.artist.clear();
    entry.duration = None;
    assert_eq!(canonical_id(&yandex, &entry), None);
}

#[test]
fn classifies_only_confirmed_tracks_and_reuses_successes_but_retries_errors() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    store.set_antislop_enabled(true).unwrap();
    let cancelled = AtomicBool::new(false);
    let evidence = Evidence::default();
    let key = key(ProviderId::YandexMusic);
    let entries = ["41:4", "41:5", "42", "43"].map(|id| track(ProviderId::YandexMusic, id));
    let failures = AtomicUsize::new(0);
    let calls = AtomicUsize::new(0);
    let read = |id: &str, _: Instant, _: &AtomicBool| {
        calls.fetch_add(1, Ordering::Relaxed);
        match id {
            "41" => Ok(true),
            "42" => Ok(false),
            "43" => {
                failures.fetch_add(1, Ordering::Relaxed);
                Err(ProviderError {
                    kind: ErrorKind::Network,
                    message: "Fixture timeout".into(),
                })
            }
            _ => panic!("expected a canonical fixture ID"),
        }
    };
    let classify = |access| {
        Filter::new(&store, access, &cancelled).excluded(
            &evidence,
            entries.iter().map(|track| (&key, track)),
            &read,
        )
    };

    assert!(classify(Access::Saved).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(classify(Access::Live), HashSet::from(["41".to_owned()]));
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(classify(Access::Saved), HashSet::from(["41".to_owned()]));
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert!(store.restore_antislop_track("41").unwrap());
    assert!(classify(Access::Live).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    assert_eq!(failures.load(Ordering::Relaxed), 2);

    evidence.lock().known.get_mut("41").unwrap().0 = Instant::now();
    assert_eq!(known(&evidence.lock().known, "41"), None);
    assert!(classify(Access::Live).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 6);
}

#[test]
fn toggle_and_cancellation_during_a_lookup_prevent_stale_exclusions() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let key = key(ProviderId::YandexMusic);
    let track = track(ProviderId::YandexMusic, "51");
    let cancelled = AtomicBool::new(false);
    let evidence = Evidence::default();
    store.set_antislop_enabled(true).unwrap();
    let filter = |cancelled: &AtomicBool| {
        Filter::new(&store, Access::Live, cancelled).excluded(
            &evidence,
            [(&key, &track)].into_iter(),
            &|_, _, _| {
                store.set_antislop_enabled(false).unwrap();
                Ok(true)
            },
        )
    };
    assert!(filter(&cancelled).is_empty());
    assert!(store.antislop_exclusions().unwrap().is_empty());

    store.set_antislop_enabled(true).unwrap();
    let evidence = Evidence::default();
    let suppressed = Filter::new(&store, Access::Live, &cancelled).excluded(
        &evidence,
        [(&key, &track)].into_iter(),
        &|_, _, cancelled| {
            cancelled.store(true, Ordering::Relaxed);
            Ok(true)
        },
    );
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(suppressed.is_empty());
    assert_eq!(known(&evidence.lock().known, "51"), None);
    assert!(store.antislop_exclusions().unwrap().is_empty());
}
