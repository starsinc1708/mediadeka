use crate::{music::ReleaseDetails, playlist::Media, providers::ProviderId};

use super::*;

#[test]
fn album_audio_uses_the_exact_cached_occurrence_and_rejects_ambiguous_or_revoked_sources() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let region = region();
    let sqlite = rusqlite::Connection::open(directory.path().join("mediadeka.sqlite3")).unwrap();
    let provider = ProviderId::YandexMusic;
    sqlite.execute(
        "INSERT INTO account(provider,profile_id,display_name,capabilities,credential_ref) VALUES (?1,'album-fixture','Yandex',?2,'fixture')",
        rusqlite::params![provider.as_str(), r#"{"home":true,"profile_selection":false,"device_code":false}"#],
    ).unwrap();
    sqlite
        .execute(
            "INSERT INTO account_source(provider,profile_id) VALUES (?1,'album-fixture')",
            [provider.as_str()],
        )
        .unwrap();
    let account = store.preferred_account(provider).unwrap().unwrap();
    let page = |provider, id: &str, tracks: [&str; 3]| {
        let object = ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap();
        let mut page = MusicPage::new(object.clone(), "An edition".into());
        page.artists = vec!["Its artist".into()];
        page.release_details = Some(ReleaseDetails {
            track_count: Some(3),
            ..Default::default()
        });
        page.tracks = tracks
            .into_iter()
            .zip(["Repeat", "Middle", "Repeat"])
            .map(|(id, title)| PlaylistTrack {
                id: id.into(),
                title: title.into(),
                artist: "Its artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album: Some(page.title.clone()),
                album_ref: Some(object.clone()),
                artwork: None,
                added: None,
                duration: Some(42),
                media: Some(Media::Provider {
                    provider,
                    id: id.into(),
                }),
            })
            .collect();
        page
    };
    let spotify = ProviderId::Spotify;
    let source = page(
        spotify,
        "AAAAAAAAAAAAAAAAAAAAAA",
        [
            "BBBBBBBBBBBBBBBBBBBBBB",
            "CCCCCCCCCCCCCCCCCCCCCC",
            "BBBBBBBBBBBBBBBBBBBBBB",
        ],
    );
    let alternative = page(provider, "17", ["102", "103", "104"]);
    let source_binding = CatalogBinding::new(source.reference.clone(), None, None).unwrap();
    let alternative_binding = CatalogBinding::new(
        alternative.reference.clone(),
        Some(account.profile.id.clone()),
        None,
    )
    .unwrap();
    let generation = store.catalog_generation().unwrap();
    store
        .confirm_catalog_bindings(
            &[source_binding.clone(), alternative_binding.clone()],
            generation,
        )
        .unwrap()
        .unwrap();
    assert!(
        store
            .save_music_snapshot(
                spotify,
                None,
                &region,
                &format!("album:{}", source.reference.id),
                &source
            )
            .unwrap()
    );
    let save_alternative = |page: &MusicPage| {
        assert!(
            store
                .save_music_snapshot(
                    provider,
                    Some(&account),
                    &region,
                    &format!("album:{}", page.reference.id),
                    page
                )
                .unwrap()
        );
    };
    save_alternative(&alternative);
    let key = PlaylistKey::Source {
        provider: spotify,
        profile: None,
        id: format!("album:{}", source.reference.id),
    };
    let streams = |track, index| album_streams(&store, &key, track, index).unwrap();
    assert_eq!(streams(&source.tracks[0], 0)[0].id, "102:17");
    assert_eq!(streams(&source.tracks[2], 2)[0].id, "104:17");
    assert!(streams(&source.tracks[2], 1).is_empty());
    let mut changed = source.tracks[2].clone();
    changed.duration = Some(55);
    assert!(streams(&changed, 2).is_empty());
    let mut reordered = alternative.clone();
    reordered.tracks.swap(0, 1);
    save_alternative(&reordered);
    assert!(streams(&source.tracks[2], 2).is_empty());
    save_alternative(&alternative);

    let conflicting = page(provider, "18", ["105", "106", "107"]);
    let conflicting_binding = CatalogBinding::new(
        conflicting.reference.clone(),
        Some(account.profile.id.clone()),
        None,
    )
    .unwrap();
    store
        .confirm_catalog_bindings(&[source_binding, conflicting_binding], generation)
        .unwrap()
        .unwrap();
    save_alternative(&conflicting);
    assert!(streams(&source.tracks[2], 2).is_empty());
    assert!(store.forget_music_account(&account).unwrap());
    assert!(streams(&source.tracks[2], 2).is_empty());
}
