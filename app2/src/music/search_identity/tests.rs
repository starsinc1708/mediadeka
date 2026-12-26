use super::*;
use crate::{
    model::public_link,
    music::{ConfirmedLink, MusicPage},
    providers::ProviderId,
};

const RELEASE: &str = "6044f3d9-11b7-460c-b68d-5e37746fa2ab";
const OTHER: &str = "6044f3d9-11b7-460c-b68d-5e37746fa2ac";

fn album(provider: ProviderId, id: &str, profile: Option<&str>) -> ScopedPage {
    ScopedPage {
        page: Arc::new(MusicPage::new(
            ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap(),
            "Два".into(),
        )),
        profile: profile.map(str::to_owned),
        receipt: None,
    }
}

fn apple(path: &str) -> CatalogHit {
    CatalogHit::new(
        public_link(&format!("https://music.apple.com/us/{path}")).unwrap(),
        "Два".into(),
    )
}

fn alias(hit: &CatalogHit) -> ConfirmedLink {
    ConfirmedLink {
        platform: hit.link.platform.clone(),
        id: hit.link.id.clone(),
        url: hit.link.url.clone(),
        evidence: "fixture".into(),
        checked_at: 2,
    }
}

#[test]
fn existing_alias_and_canonical_bindings_match_only_the_visible_edition_and_scope() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let hit = apple("album/123");
    let primary = album(ProviderId::YandexMusic, "42", Some("profile"));
    let server = album(ProviderId::OpenSubsonic, "shared-id", Some("server-a"));
    let other_server = album(ProviderId::OpenSubsonic, "shared-id", Some("server-b"));
    let binds: Vec<_> = [&primary, &server]
        .into_iter()
        .map(|p| CatalogBinding::new(p.page.reference.clone(), p.profile.clone(), None).unwrap())
        .collect();
    store
        .confirm_catalog_bindings(&binds, store.catalog_generation().unwrap())
        .unwrap()
        .unwrap();
    store
        .remember_music_aliases("RU", &primary.page.reference, &[alias(&hit)])
        .unwrap();
    let evidence =
        PublicEvidence::for_hits_in(Some(&store), std::slice::from_ref(&hit), "RU", &[]).remove(0);
    assert!(evidence.matches_page(&primary));
    assert!(evidence.matches_page(&server));
    assert!(!evidence.matches_page(&other_server));
    assert!(
        !PublicEvidence::for_hits_in(Some(&store), std::slice::from_ref(&hit), "US", &[])[0]
            .matches_page(&primary)
    );

    let mut hit = hit;
    hit.identities
        .push((IdentityScheme::ReleaseMbid, RELEASE.into()));
    let typed = PublicEvidence::for_hits_in(Some(&store), &[hit], "RU", &[]).remove(0);
    let mut wrong = primary.clone();
    Arc::make_mut(&mut wrong.page).release_details = Some(crate::model::ReleaseDetails {
        musicbrainz_release_id: Some(OTHER.into()),
        ..Default::default()
    });
    assert!(!typed.matches_page(&wrong));
    let mut same = album(ProviderId::YandexMusic, "55", None);
    Arc::make_mut(&mut same.page).release_details = Some(crate::model::ReleaseDetails {
        musicbrainz_release_id: Some(RELEASE.into()),
        ..Default::default()
    });
    assert!(typed.matches_page(&same));
    Arc::make_mut(&mut same.page).version = Some("Remastered".into());
    assert!(!typed.matches_page(&same));
}

#[test]
fn same_name_or_isrc_never_turns_a_search_hint_into_a_native_binding() {
    let mut hit = apple("song/456");
    hit.identities
        .push((IdentityScheme::Isrc, "FRABC1601234".into()));
    hit.artists = vec!["Исполнитель".into()];
    hit.album = Some("Альбом".into());
    let mut native = MusicPage::new(
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Track, "55".into()).unwrap(),
        hit.title.clone(),
    );
    native.artists.clone_from(&hit.artists);
    native.album.clone_from(&hit.album);
    native.isrc = Some("FRABC1601234".into());
    let native = ScopedPage {
        page: Arc::new(native),
        profile: None,
        receipt: None,
    };
    let evidence = PublicEvidence::for_hits_in(None, &[hit], "RU", &[]).remove(0);
    assert!(!evidence.matches_page(&native));
}

#[test]
fn public_recording_reuses_only_an_explicitly_linked_local_file_from_a_current_account() {
    use crate::{
        music::library::read_local_library,
        playlist::{Media, PlaylistTrack},
        providers::collections::CollectionKind,
    };

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let db = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    db.execute_batch(
        "INSERT INTO account (provider,profile_id,display_name,capabilities,credential_ref)
        VALUES ('yandex-music','me','Me','{}','fixture');
        INSERT INTO account_source(provider,profile_id) VALUES ('yandex-music','me');",
    )
    .unwrap();
    let local_id = dir.path().join("track.flac").to_str().unwrap().to_owned();
    let track = PlaylistTrack {
        id: local_id.clone(),
        title: "Два".into(),
        artist: "Группа".into(),
        artists: vec![],
        artist_credits: vec![],
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media: Some(Media::File(local_id.clone().into())),
    };
    let source = LikeIdentity {
        provider: None,
        profile: None,
        id: local_id,
    };
    store
        .set_local_like(
            &source,
            &track,
            true,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
    let saved: Vec<_> = read_local_library(&store, CollectionKind::Liked)
        .unwrap()
        .into_iter()
        .map(Arc::new)
        .collect();
    assert_eq!(saved.len(), 1);
    let native =
        ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Track, "100".into()).unwrap();
    let hit = apple("song/456");
    store
        .remember_music_aliases("RU", &native, &[alias(&hit)])
        .unwrap();
    let matches_local = || {
        PublicEvidence::for_hits_in(Some(&store), std::slice::from_ref(&hit), "RU", &saved)[0]
            .matches_entry(&saved[0])
    };
    assert!(!matches_local());
    let target = LikeIdentity {
        provider: Some(ProviderId::YandexMusic),
        profile: Some("me".into()),
        id: native.id,
    };
    db.execute("INSERT INTO confirmed_track_link(source,provider,profile_id,target) VALUES (?1,'yandex-music','me',?2)",rusqlite::params![serde_json::to_string(&source).unwrap(),serde_json::to_string(&target).unwrap()]).unwrap();
    assert!(matches_local());
    db.execute("INSERT INTO music_revoked(provider,profile_id,credential_ref) VALUES ('yandex-music','me','fixture')",[]).unwrap();
    assert!(!matches_local());
}

#[test]
fn search_projects_confirmed_catalog_objects_without_crossing_server_or_playlist_scopes() {
    let first = album(ProviderId::YandexMusic, "42", Some("profile"))
        .page
        .reference
        .clone();
    let other = album(ProviderId::YandexMusic, "55", Some("profile"))
        .page
        .reference
        .clone();
    let server = album(ProviderId::OpenSubsonic, "shared-id", Some("server-a"))
        .page
        .reference
        .clone();
    let links = crate::music::library::MatchLinks {
        native: vec![
            (first.clone(), other.clone()),
            (other.clone(), server.clone()),
        ],
        ..Default::default()
    };
    let groups = SearchGroups::from_links(&links);
    assert!(groups.object(first.clone()).is_some());
    assert_eq!(groups.object(first.clone()), groups.object(other));
    assert_ne!(
        groups.object(first.clone()),
        groups.object(
            album(ProviderId::YandexMusic, "56", None)
                .page
                .reference
                .clone()
        )
    );
    assert_eq!(groups.object(server), None);
    assert_eq!(
        groups.object(ObjectRef {
            kind: ObjectKind::Playlist,
            ..first
        }),
        None
    );
}
