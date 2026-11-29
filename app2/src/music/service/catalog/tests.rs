use std::cell::RefCell;

use crate::music::{ReleaseDetails, ReleaseKind};

use super::*;

#[test]
fn unavailable_old_bookmark_adopts_only_previously_verified_public_alternate() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let source = ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Album,
        "BBBBBBBBBBBBBBBBBBBBBB".into(),
    )
    .unwrap();
    let allowed =
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Album, "101".into()).unwrap();
    let weak = ObjectRef::native(
        ProviderId::YouTubeMusic,
        ObjectKind::Album,
        "MPREweak".into(),
    )
    .unwrap();
    for page in [&allowed, &weak] {
        let data = MusicPage::new(page.clone(), "Сохранённое издание".into());
        assert!(
            store
                .save_music_snapshot(
                    page.provider,
                    None,
                    "ZZ",
                    &format!("album:{}", page.id),
                    &data
                )
                .unwrap()
        );
    }
    let old = CatalogBinding::new(source.clone(), None, source.url()).unwrap();
    let bookmark = store.resolve_catalog_binding(&old).unwrap();
    let link = |object: &ObjectRef, evidence| {
        serde_json::json!({
            "platform": object.provider.as_str(),
            "id": object.id,
            "url": object.url().unwrap(),
            "evidence": evidence,
            "checked_at": 1,
        })
    };
    assert!(store.claim_music_match("ZZ", &source, 1, 2).unwrap());
    store
        .save_music_match(
            "ZZ",
            &[source],
            2,
            3,
            &serde_json::json!({
                "links": [link(&allowed, "UPC/EAN и треклист"), link(&weak, "Издание и треклист")]
            }),
        )
        .unwrap();

    let updates = RefCell::new(Vec::new());
    let cancelled = AtomicBool::new(false);
    assert!(
        load_scoped(&store, "ZZ", &bookmark, &cancelled, &|update| updates
            .borrow_mut()
            .push(update))
        .is_ok()
    );
    assert!(updates.borrow().iter().any(|update| matches!(update, PageUpdate::Release(profile) if profile.sources.iter().any(|page| page.page.reference == allowed))));
    assert!(!updates.borrow().iter().any(|update| matches!(update, PageUpdate::Release(profile) if profile.sources.iter().any(|page| page.page.reference == weak))));
    let reopened = Store::open(directory.path()).unwrap();
    let alternate = CatalogBinding::new(allowed, None, None).unwrap();
    assert_eq!(
        reopened.get_catalog_binding(&alternate).unwrap(),
        Some(bookmark.clone())
    );
    assert_eq!(
        reopened
            .catalog_entity(&bookmark)
            .unwrap()
            .unwrap()
            .bindings
            .len(),
        2
    );
}

#[test]
fn verified_release_uses_one_route_and_preserves_active_preference_after_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let database = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let insert = |provider: ProviderId, profile: &str| {
        database.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref) VALUES (?1, ?2, ?2, ?3, 'catalog-test-reference')",
            rusqlite::params![provider.as_str(), profile, r#"{"home":true,"profile_selection":false,"device_code":false}"#],
        ).unwrap();
        database
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)",
                rusqlite::params![provider.as_str(), profile],
            )
            .unwrap();
        store.account(provider, profile).unwrap().unwrap()
    };
    let spotify = insert(ProviderId::Spotify, "spotify-fixture");
    let yandex = insert(ProviderId::YandexMusic, "yandex-fixture");
    let binding = |provider, native: &str, profile: &str| {
        CatalogBinding::new(
            ObjectRef::native(provider, ObjectKind::Album, native.into()).unwrap(),
            Some(profile.into()),
            None,
        )
        .unwrap()
    };
    let left = binding(
        spotify.provider,
        "AAAAAAAAAAAAAAAAAAAAAA",
        &spotify.profile.id,
    );
    let right = binding(yandex.provider, "100", &yandex.profile.id);
    let left_id = store.resolve_catalog_binding(&left).unwrap();
    let right_id = store.resolve_catalog_binding(&right).unwrap();
    assert_ne!(left_id, right_id);
    for (version, account, link) in [(&left, &spotify, &right), (&right, &yandex, &left)] {
        let mut page = MusicPage::new(version.object.clone(), "Подтверждённый релиз".into());
        page.barcode = Some("0012345678905".into());
        page.release_details = Some(ReleaseDetails {
            kind: Some(ReleaseKind::Ep),
            profile_links: vec![link.object.clone()],
            ..Default::default()
        });
        assert!(
            store
                .save_music_snapshot(
                    account.provider,
                    Some(account),
                    "ZZ",
                    &format!("album:{}", version.object.id),
                    &page
                )
                .unwrap()
        );
    }
    database.execute("UPDATE music_snapshot SET saved_at_ms=1 WHERE provider='yandex-music' AND slot='album:100'", []).unwrap();

    let run = |store: &Store, id: &CatalogId| {
        let result = RefCell::new(Vec::new());
        let cancelled = AtomicBool::new(false);
        assert!(
            load_scoped(store, "ZZ", id, &cancelled, &|update| result
                .borrow_mut()
                .push(update))
            .is_ok()
        );
        result.into_inner()
    };
    let merged = run(&store, &left_id);
    assert!(matches!(merged.first(), Some(PageUpdate::Catalog(id)) if id == &left_id));
    assert_eq!(
        store.catalog_entity(&right_id).unwrap().unwrap().id,
        left_id
    );
    assert!(store.set_catalog_preference(&left_id, &right).unwrap());

    let reopened = Store::open(directory.path()).unwrap();
    let alias = run(&reopened, &right_id);
    assert!(matches!(alias.first(), Some(PageUpdate::Catalog(id)) if id == &left_id));
    assert!(
        matches!(alias.iter().find(|update| matches!(update, PageUpdate::Data(_))), Some(PageUpdate::Data(page)) if page.page.reference == right.object && page.profile.as_deref() == right.profile.as_deref())
    );
    assert!(alias.iter().any(
        |update| matches!(update, PageUpdate::Release(profile) if profile.sources.len() == 2)
    ));

    assert!(reopened.forget_music_account(&spotify).unwrap());
    let surviving = run(&reopened, &left_id);
    assert!(surviving.iter().all(|update| {
        match update {
            PageUpdate::Data(page) => page.page.reference == right.object,
            PageUpdate::Release(profile) => profile
                .sources
                .iter()
                .all(|page| page.page.reference == right.object),
            _ => true,
        }
    }));
    assert!(
        surviving
            .iter()
            .any(|update| matches!(update, PageUpdate::Data(_)))
    );
    assert_eq!(
        reopened
            .catalog_entity(&left_id)
            .unwrap()
            .unwrap()
            .bindings
            .len(),
        2
    );
}
