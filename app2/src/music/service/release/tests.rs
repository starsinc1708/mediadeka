use std::{cell::RefCell, sync::Arc};

use crate::{
    music::{MusicPage, ReleaseDetails, ReleaseKind},
    playlist::PlaylistTrack,
};

use super::{
    evidence::{Evidence, verify},
    *,
};

const UPC: &str = "0012345678905";
const RELEASE_ID: &str = "12345678-1234-1234-1234-1234567890ab";
const SPOTIFY_ID: &str = "AAAAAAAAAAAAAAAAAAAAAA";

fn album(provider: ProviderId, id: &str) -> MusicPage {
    let reference = ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap();
    let mut page = MusicPage::new(reference, "Starlight".into());
    page.artists = vec!["The Echoes".into()];
    page.release_details = Some(ReleaseDetails {
        kind: Some(ReleaseKind::Ep),
        date: Some("2024-03-22".into()),
        track_count: Some(2),
        ..Default::default()
    });
    page.tracks = ["Intro", "Starlight"]
        .into_iter()
        .map(|title| PlaylistTrack {
            id: title.to_owned(),
            title: title.to_owned(),
            artist: page.artists[0].clone(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: Some(page.title.clone()),
            album_ref: Some(page.reference.clone()),
            artwork: None,
            added: None,
            duration: Some(60),
            media: None,
        })
        .collect();
    page
}

#[test]
fn release_needs_stable_evidence_and_rejects_edition_conflicts() {
    let mut origin = album(ProviderId::Spotify, SPOTIFY_ID);
    let mut alternate = album(ProviderId::YandexMusic, "17");
    assert_eq!(verify(&origin, &alternate), None);
    origin.barcode = Some(UPC.into());
    alternate.barcode = Some(UPC[1..].into());
    assert_eq!(verify(&origin, &alternate), Some(Evidence::Barcode));

    for version in ["Deluxe", "Live", "Remastered"] {
        let mut changed = alternate.clone();
        changed.version = Some(version.into());
        assert_eq!(verify(&origin, &changed), None);
    }
    let mut changed = alternate.clone();
    changed.tracks.swap(0, 1);
    assert_eq!(verify(&origin, &changed), None);
    let mut changed = alternate.clone();
    changed.release_details.as_mut().unwrap().kind = Some(ReleaseKind::Single);
    assert_eq!(verify(&origin, &changed), None);
    let mut changed = alternate.clone();
    changed.release_details.as_mut().unwrap().date = Some("2025".into());
    assert_eq!(verify(&origin, &changed), None);
    let mut changed = alternate.clone();
    changed.release_details.as_mut().unwrap().track_count = Some(3);
    assert_eq!(verify(&origin, &changed), None);
    let mut changed = alternate.clone();
    changed.barcode = Some("000123456789".into());
    assert_eq!(verify(&origin, &changed), None);
    let mut changed = alternate.clone();
    changed.artists = vec!["Different Echoes".into()];
    assert_eq!(verify(&origin, &changed), None);
}

#[test]
fn exact_musicbrainz_release_handles_localized_title_and_id_conflicts() {
    let mut origin = album(ProviderId::Spotify, SPOTIFY_ID);
    let mut alternative = album(ProviderId::Jellyfin, "17");
    origin
        .release_details
        .as_mut()
        .unwrap()
        .musicbrainz_release_id = Some(RELEASE_ID.into());
    alternative
        .release_details
        .as_mut()
        .unwrap()
        .musicbrainz_release_id = Some(RELEASE_ID.to_ascii_uppercase());
    alternative.title = "Звёздный свет".into();
    assert_eq!(
        verify(&origin, &alternative),
        Some(Evidence::MusicBrainzRelease)
    );
    alternative
        .release_details
        .as_mut()
        .unwrap()
        .musicbrainz_release_id = Some("12345678-1234-1234-1234-1234567890ac".into());
    origin.release_details.as_mut().unwrap().profile_links = vec![alternative.reference.clone()];
    assert_eq!(verify(&origin, &alternative), None);
}

#[test]
fn healthy_variant_emits_before_stalled_provider_and_late_update_is_cancelled() {
    let cancel = AtomicBool::new(false);
    let (send, receive) = mpsc::channel();
    let (resume, stalled) = mpsc::sync_channel(0);
    thread::scope(|workers| {
        let slow_sender = send.clone();
        workers.spawn(move || {
            stalled.recv().unwrap();
            slow_sender
                .send(Update::Variant(ProviderId::Spotify, None))
                .unwrap();
        });
        workers.spawn(move || {
            let page = album(ProviderId::YandexMusic, "17");
            let scoped = ScopedPage {
                page: Arc::new(page),
                profile: Some("healthy".into()),
                receipt: None,
            };
            send.send(Update::Variant(
                ProviderId::YandexMusic,
                Some(Box::new(Variant {
                    page: scoped,
                    evidence: Evidence::Barcode,
                    proof: None,
                })),
            ))
            .unwrap();
        });
        let mut seen = Vec::new();
        consume(receive, &cancel, |update| {
            let Update::Variant(provider, Some(variant)) = update else {
                panic!("late or unexpected release update")
            };
            seen.push(provider);
            assert_eq!(variant.page.profile.as_deref(), Some("healthy"));
            cancel.store(true, Ordering::Relaxed);
            resume.send(()).unwrap();
        });
        assert_eq!(seen, [ProviderId::YandexMusic]);
    });
}

#[test]
fn release_load_preserves_exact_origin_and_recovers_scoped_alternate_after_revocation() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let connection =
        rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let capability = r#"{"home":true,"profile_selection":false,"device_code":false}"#;
    for (provider, profile) in [
        (ProviderId::Spotify, "origin"),
        (ProviderId::YandexMusic, "alternate"),
    ] {
        connection.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref) VALUES (?1, ?2, ?2, ?3, 'release-test-reference')",
            rusqlite::params![provider.as_str(), profile, capability],
        ).unwrap();
        connection
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)",
                rusqlite::params![provider.as_str(), profile],
            )
            .unwrap();
    }
    let mut origin = album(ProviderId::Spotify, SPOTIFY_ID);
    let mut alternate = album(ProviderId::YandexMusic, "17");
    origin.barcode = Some(UPC.into());
    alternate.barcode = Some(UPC[1..].into());
    let placeholder = &mut origin.tracks[0];
    placeholder.title = crate::localization::base_text("catalog.unavailable-track-title").into();
    placeholder.artist.clear();
    placeholder.duration = None;
    assert_eq!(verify(&origin, &alternate), None);
    origin.release_details.as_mut().unwrap().profile_links = vec![alternate.reference.clone()];
    assert_eq!(verify(&origin, &alternate), Some(Evidence::CatalogueLink));
    assert!(!verified_album_order(&origin, &alternate));
    let seed = |page: &MusicPage| {
        let account = store
            .preferred_account(page.reference.provider)
            .unwrap()
            .unwrap();
        assert!(
            store
                .save_music_snapshot(
                    page.reference.provider,
                    Some(&account),
                    "ZZ",
                    &format!("album:{}", page.reference.id),
                    page
                )
                .unwrap()
        );
        account
    };
    let account = seed(&origin);
    let alternate_account = seed(&alternate);
    let cancel = AtomicBool::new(false);
    let run = |requested: &ObjectRef, profile: Option<&str>| {
        let result = RefCell::new(Vec::new());
        assert!(
            load(
                &store,
                "ZZ",
                requested,
                profile,
                &cancel,
                &|update| result.borrow_mut().push(update),
                catalog::Sources::Connected(&[]),
            )
            .is_ok()
        );
        result.into_inner()
    };
    let initial = run(&origin.reference, Some("origin"));
    assert!(
        matches!(initial.first(), Some(PageUpdate::Data(page)) if page.page.reference == origin.reference)
    );
    assert_eq!(
        last_sources(&initial),
        [
            (&origin.reference, Some("origin")),
            (&alternate.reference, Some("alternate"))
        ]
    );
    let reversed = run(&alternate.reference, Some("alternate"));
    assert_eq!(
        last_sources(&reversed),
        [
            (&alternate.reference, Some("alternate")),
            (&origin.reference, Some("origin"))
        ]
    );
    let request = Request {
        store: &store,
        region: "ZZ",
        cancelled: &cancel,
        generation: store.catalog_generation().unwrap(),
    };
    let origin_scope = Origin {
        object: &origin.reference,
        profile: Some("origin".into()),
        account: Some(account.clone()),
    };
    let alternate_scope = Origin {
        object: &alternate.reference,
        profile: Some("alternate".into()),
        account: Some(alternate_account.clone()),
    };
    let superseded = request
        .association(&origin_scope, &alternate_account)
        .unwrap();
    let mut conflicting = alternate.clone();
    conflicting.version = Some("Deluxe".into());
    seed(&conflicting);
    assert_eq!(
        last_sources(&run(&origin.reference, Some("origin"))),
        [(&origin.reference, Some("origin"))]
    );
    assert!(
        request
            .association(&origin_scope, &alternate_account)
            .is_none()
    );
    assert!(request.association(&alternate_scope, &account).is_none());
    seed(&alternate);
    run(&origin.reference, Some("origin"));
    request.forget(&origin_scope, &alternate_account, &superseded);
    assert!(
        request
            .association(&origin_scope, &alternate_account)
            .is_some()
    );
    assert!(request.association(&alternate_scope, &account).is_some());
    assert!(store.forget_music_account(&account).unwrap());
    let offline = run(&origin.reference, Some("origin"));
    assert!(
        offline
            .iter()
            .any(|update| matches!(update, PageUpdate::Error { hide: true, .. }))
    );
    assert!(
        !offline
            .iter()
            .any(|update| matches!(update, PageUpdate::Data(_)))
    );
    assert_eq!(
        last_sources(&offline),
        [(&alternate.reference, Some("alternate"))]
    );
    assert!(last_sources(&run(&origin.reference, Some("different-profile"))).is_empty());
    assert!(store.forget_music_account(&alternate_account).unwrap());
    assert!(last_sources(&run(&origin.reference, Some("origin"))).is_empty());
}

fn last_sources(updates: &[PageUpdate]) -> Vec<(&ObjectRef, Option<&str>)> {
    updates
        .iter()
        .rev()
        .find_map(|update| {
            let PageUpdate::Release(profile) = update else {
                return None;
            };
            Some(
                profile
                    .sources
                    .iter()
                    .map(|source| (&source.page.reference, source.profile.as_deref()))
                    .collect(),
            )
        })
        .unwrap_or_default()
}
