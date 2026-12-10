use std::{cell::RefCell, sync::Arc};

use crate::music::MusicPage;

use super::{
    associations::{Association, reverse_slot},
    *,
};

#[test]
fn healthy_provider_is_published_while_another_waits_and_late_data_is_cancelled() {
    let cancelled = AtomicBool::new(false);
    let (send, receive) = mpsc::channel();
    let (release, stalled) = mpsc::sync_channel(0);
    let scoped = |provider, id: &str| {
        let reference = ObjectRef::native(provider, ObjectKind::Artist, id.into()).unwrap();
        ScopedPage {
            page: Arc::new(MusicPage::new(reference, "Подтверждённый артист".into())),
            profile: Some("temporary".into()),
            receipt: None,
        }
    };
    thread::scope(|workers| {
        let slow_sender = send.clone();
        workers.spawn(move || {
            stalled.recv().unwrap();
            slow_sender
                .send(Update::Connected(Connected {
                    page: scoped(ProviderId::YandexMusic, "12"),
                    evidence: IdentityEvidence::ProviderLink,
                }))
                .unwrap();
        });
        workers.spawn(move || {
            send.send(Update::Connected(Connected {
                page: scoped(ProviderId::Jellyfin, "12"),
                evidence: IdentityEvidence::ProviderLink,
            }))
            .unwrap();
        });
        let mut seen = Vec::new();
        consume_updates(receive, &cancelled, |update| {
            let Update::Connected(connected) = update else {
                panic!("unexpected artist update")
            };
            seen.push(connected.page.page.reference.provider);
            cancelled.store(true, Ordering::Relaxed);
            release.send(()).unwrap();
        });
        assert_eq!(seen, [ProviderId::Jellyfin]);
    });
}

#[test]
fn revoked_origin_recovers_only_the_exact_alternates_cached_by_healthy_accounts() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection =
        rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let capability = r#"{"home":true,"profile_selection":false,"device_code":false}"#;
    for (provider, profile) in [
        (ProviderId::YandexMusic, "test-origin"),
        (ProviderId::Spotify, "test-connected"),
    ] {
        connection.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref) VALUES (?1, ?2, ?2, ?3, 'test-reference')",
            rusqlite::params![provider.as_str(), profile, capability],
        ).unwrap();
        connection
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)",
                rusqlite::params![provider.as_str(), profile],
            )
            .unwrap();
    }
    let origin_account = store
        .preferred_account(ProviderId::YandexMusic)
        .unwrap()
        .unwrap();
    let connected_account = store
        .preferred_account(ProviderId::Spotify)
        .unwrap()
        .unwrap();
    let primary =
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Artist, "1250".into()).unwrap();
    let alternate = ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Artist,
        "AAAAAAAAAAAAAAAAAAAAAA".into(),
    )
    .unwrap();
    let previous = MusicPage::new(primary.clone(), "Не показывать отозванный снимок".into());
    let connected = MusicPage::new(alternate.clone(), "Подтверждённый артист".into());
    let cancelled = AtomicBool::new(false);
    let req = Request {
        store: &store,
        region: "ZZ",
        cancelled: &cancelled,
        generation: store.catalog_generation().unwrap(),
    };
    assert!(
        store
            .save_music_snapshot(
                primary.provider,
                Some(&origin_account),
                "ZZ",
                "artist:1250",
                &previous
            )
            .unwrap()
    );
    assert!(
        store
            .save_music_snapshot(
                alternate.provider,
                Some(&connected_account),
                "ZZ",
                &format!("artist:{}", alternate.id),
                &connected
            )
            .unwrap()
    );
    let association = Association {
        object: alternate.clone(),
        profile: connected_account.profile.id.clone(),
        evidence: IdentityEvidence::ProviderLink,
    };
    req.store_association(
        alternate.provider,
        Some(&connected_account),
        &reverse_slot(&primary, Some(&origin_account.profile.id)),
        &association,
    );
    assert!(store.forget_music_account(&origin_account).unwrap());

    let emitted = RefCell::new(Vec::new());
    assert!(
        load(
            &store,
            "ZZ",
            &primary,
            Some(&origin_account.profile.id),
            &cancelled,
            &|update| emitted.borrow_mut().push(update),
            catalog::Sources::Connected(&[]),
        )
        .is_ok()
    );
    let updates = emitted.into_inner();
    assert!(
        updates
            .iter()
            .any(|update| matches!(update, PageUpdate::Error { hide: true, .. }))
    );
    assert!(
        !updates
            .iter()
            .any(|update| matches!(update, PageUpdate::Data(_)))
    );
    let restored = updates
        .iter()
        .rev()
        .find_map(|update| match update {
            PageUpdate::Artist(profile) => Some(profile),
            _ => None,
        })
        .unwrap();
    assert_eq!(restored.sources.len(), 1);
    assert_eq!(restored.sources[0].page.reference, alternate);
    assert_eq!(
        restored.sources[0].profile.as_deref(),
        Some(connected_account.profile.id.as_str())
    );

    let unknown_scope = RefCell::new(Vec::new());
    assert!(
        load(
            &store,
            "ZZ",
            &primary,
            Some("other-account"),
            &cancelled,
            &|update| unknown_scope.borrow_mut().push(update),
            catalog::Sources::Connected(&[]),
        )
        .is_ok()
    );
    assert!(unknown_scope.borrow().iter().all(
        |update| !matches!(update, PageUpdate::Artist(profile) if !profile.sources.is_empty())
    ));
}
