use std::{fs, net::TcpListener, thread};

use super::*;
use crate::{
    acquisition::{
        self, ReleaseSelection, preferences::QualityPreference, quality::selection::VersionPolicy,
    },
    model::public_link,
};

fn related_hit(kind: ObjectKind, entity: &str, name: &str) -> CatalogHit {
    let path = match kind {
        ObjectKind::Artist => "artist",
        ObjectKind::Album => "release",
        ObjectKind::Track => "recording",
        _ => unreachable!(),
    };
    CatalogHit::new(
        PublicLink {
            platform: "musicbrainz".into(),
            kind,
            id: entity.into(),
            url: format!("https://musicbrainz.org/{path}/{entity}"),
        },
        name.into(),
    )
}

#[test]
fn public_relation_identity_uses_address_and_disc_slot_not_title_or_order() {
    let first = related_hit(
        ObjectKind::Track,
        "10000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let mut origin = first.clone();
    origin.disc_track = Some((2, 1));
    let mut other = first;
    other.disc_track = Some((1, 1));
    let same_title = related_hit(
        ObjectKind::Track,
        "20000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let mut detail = CatalogDetail {
        item: related_hit(
            ObjectKind::Album,
            "30000000-1111-2222-3333-666666666666",
            "Album",
        ),
        related: vec![same_title, origin.clone(), other],
        partial: true,
    };
    let key = PublicRelation::from_hit(&origin);
    assert_eq!(key.find(&detail), Some(1));
    detail.related.swap(1, 2);
    assert_eq!(key.find(&detail), Some(2));
    detail.related.push(origin);
    assert!(key.find(&detail).is_none());
    detail.related.truncate(2);
    assert!(key.find(&detail).is_none());
}

#[test]
fn public_back_waits_for_exact_related_row_and_does_not_take_external_focus() {
    use crate::{appearance::Appearance, ui::workspace::PageState};
    use gpui::TestAppContext;

    let artist = related_hit(
        ObjectKind::Artist,
        "10000000-1111-2222-3333-666666666666",
        "Artist",
    );
    let selected = related_hit(
        ObjectKind::Album,
        "20000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let other = related_hit(
        ObjectKind::Album,
        "30000000-1111-2222-3333-666666666666",
        "Same title",
    );
    let source = Route::PublicMusic {
        link: artist.link.clone(),
    };
    let destination = Route::PublicMusic {
        link: selected.link.clone(),
    };
    let detail = CatalogDetail {
        item: artist,
        related: vec![other, selected.clone()],
        partial: true,
    };
    let mut context = TestAppContext::single();
    let window = context.add_window(|window, cx| {
        crate::ui::theme::install(cx);
        MainView::new(window, cx, false, Some(true), Appearance::default())
    });
    window
        .update(&mut context, |view, window, cx| {
            let origin = PublicRelation::from_hit(&selected);
            let scroll = px(72.);
            view.workspace.routes.restore(source);
            let PageState::Public(location) = view.workspace.routes.state() else {
                panic!("expected a public-card location");
            };
            let mut location = location.clone();
            location.origin = Some((origin, destination.clone()));
            location.scroll = scroll;
            view.workspace.routes.remember(PageState::Public(location));
            view.workspace.routes.push(destination.clone());
            view.workspace.routes.step(false);
            view.restore_scroll_state();
            view.remember_page_state(cx);
            let PageState::Public(location) = view.workspace.routes.state() else {
                panic!("expected the previous public-card location");
            };
            assert_eq!(location.scroll, scroll);
            view.restore_workspace_focus(true, window, cx);
            window.blur(cx);
            view.restore_public_relation_focus(&Route::Settings);
            assert!(view.take_public_relation_focus(cx).is_none());
            view.restore_public_relation_focus(&destination);
            assert!(view.take_public_relation_focus(cx).is_none());

            view.music.public_detail = Some(Ok(detail.clone()));
            view.restore_workspace_focus(true, window, cx);
            let restored = window.focused(cx).unwrap();
            assert_eq!(restored.tab_index, FIRST_RESULT_TAB_INDEX + 1);
            assert!(restored.tab_stop);
            assert!(view.take_public_relation_focus(cx).is_none());

            view.restore_public_relation_focus(&destination);
            let outside = cx.focus_handle();
            window.focus(&outside, cx);
            view.restore_workspace_focus(true, window, cx);
            assert_eq!(window.focused(cx), Some(outside));
            assert!(view.take_public_relation_focus(cx).is_none());

            view.restore_public_relation_focus(&destination);
            view.music
                .public_detail
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .related
                .pop();
            assert!(view.take_public_relation_focus(cx).is_none());
            view.music.public_detail = Some(Ok(detail));
            assert!(view.take_public_relation_focus(cx).is_none());
        })
        .unwrap();
}

#[test]
fn discogs_relation_does_not_claim_metadata_attribution() {
    let musicbrainz = PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Artist,
        id: "12345678-1234-1234-1234-123456789abc".into(),
        url: "https://musicbrainz.org/artist/12345678-1234-1234-1234-123456789abc".into(),
    };
    let discogs = PublicLink {
        platform: "discogs".into(),
        kind: ObjectKind::Artist,
        id: "artist:42".into(),
        url: "https://www.discogs.com/artist/42".into(),
    };
    let mut artist = CatalogHit::new(musicbrainz, "Fixture artist".into());
    artist.sources.push(discogs.clone());
    assert_eq!(
        public_origin_label(&artist, &artist.sources[0]),
        Some(crate::tr!("independent.discogs-link"))
    );
    let direct = CatalogHit::new(discogs, "Fixture artist".into());
    assert_eq!(
        public_origin_label(&direct, &direct.link),
        Some("Data provided by Discogs.")
    );
}

#[test]
fn public_display_uses_artwork_from_the_same_item_as_the_header() {
    const ID: &str = "12345678-1234-1234-1234-123456789abc";
    let link = public_link(&format!("https://musicbrainz.org/release/{ID}")).unwrap();
    let mut hint = CatalogHit::new(link.clone(), "Search result".into());
    let hint_art = format!("https://coverartarchive.org/release/{ID}/front-250");
    hint.artwork = Some(hint_art.clone());
    fn shown_artwork(display: PublicDisplay<'_>) -> Option<&str> {
        display.hit.and_then(|hit| hit.artwork.as_deref())
    }

    assert_eq!(
        shown_artwork(select_public_display(&link, None, Some(&hint), true)),
        Some(hint_art.as_str())
    );
    let unavailable = Err(CatalogError::Unavailable);
    assert_eq!(
        shown_artwork(select_public_display(
            &link,
            Some(&unavailable),
            Some(&hint),
            true,
        )),
        Some(hint_art.as_str())
    );
    for error in [CatalogError::Missing, CatalogError::CredentialRequired] {
        let detail = Err(error);
        for fresh in [true, false] {
            let rejected = select_public_display(&link, Some(&detail), Some(&hint), fresh);
            assert!(rejected.hit.is_none());
            assert_eq!(rejected.detail, Some(&detail));
        }
    }

    let item = CatalogHit::new(link.clone(), "Release details".into());
    let no_cover = Ok(CatalogDetail {
        item: item.clone(),
        related: Vec::new(),
        partial: false,
    });
    let accepted = select_public_display(&link, Some(&no_cover), Some(&hint), true);
    assert_eq!(accepted.hit, Some(&item));
    assert_eq!(shown_artwork(accepted), None);
    let expired = select_public_display(&link, Some(&no_cover), Some(&hint), false);
    assert!(matches!(
        expired.detail,
        Some(Err(CatalogError::Temporary(_)))
    ));
    assert_eq!(shown_artwork(expired), Some(hint_art.as_str()));

    let mut item_with_cover = item;
    let detail_art = "https://coverartarchive.org/detail-cover-fixture";
    item_with_cover.artwork = Some(detail_art.into());
    let with_cover = Ok(CatalogDetail {
        item: item_with_cover,
        related: Vec::new(),
        partial: false,
    });
    let accepted = select_public_display(&link, Some(&with_cover), Some(&hint), true);
    assert_eq!(shown_artwork(accepted), Some(detail_art));

    let wrong = public_link(&format!("https://musicbrainz.org/release-group/{ID}")).unwrap();
    let wrong_cover = format!("https://coverartarchive.org/release-group/{ID}/front-250");
    let mut unrelated = CatalogHit::new(wrong, "Release group".into());
    unrelated.artwork = Some(wrong_cover);
    assert!(
        select_public_display(&link, None, Some(&unrelated), true)
            .hit
            .is_none()
    );
    let mismatched = Ok(CatalogDetail {
        item: unrelated,
        related: Vec::new(),
        partial: false,
    });
    let rejected = select_public_display(&link, Some(&mismatched), Some(&hint), true);
    assert!(rejected.hit.is_none());
    assert_eq!(rejected.detail, Some(&Err(CatalogError::Missing)));
}

#[test]
fn guest_track_search_uses_owned_originals_registry_and_preserves_consent() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let dir = profile.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();

    let query = fixture_track().query();
    assert_eq!(query.track.as_deref(), Some("Fixture two"));
    assert_eq!(query.artist.as_deref(), Some("Mediadeka fixture"));
    assert_eq!(query.album.as_deref(), Some("Generated tones"));
    assert!(
        acquisition::search_authorized_torrents(dir, &query)
            .unwrap()
            .is_empty()
    );

    let (manifest, pin) = acquisition::fixture_catalog(fixture.path(), &listener);
    let source = acquisition::preview(&manifest).unwrap();
    acquisition::install_catalog(dir, &source, &pin).unwrap();
    let hit = reviewed_track(dir);
    assert_eq!(hit.catalog_pin, pin);
    let preflight = acquisition::preflight_search_hit(
        dir,
        &hit,
        ReleaseSelection::Track,
        VersionPolicy::Any,
        QualityPreference::Ask,
    )
    .unwrap();
    assert!(preflight.recommendation.is_none());
    assert_eq!(preflight.picker.preview.sources[0].files[0].index, 1);
    assert!(acquisition::accept_search_hit(dir, &hit, &[1], false).is_err());
    acquisition::revoke_catalog(dir, &pin).unwrap();
    assert!(acquisition::accept_search_hit(dir, &hit, &[1], true).is_err());
    assert!(!dir.join("torrent-acquisition/journal.sqlite3").exists());
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

fn fixture_track() -> OriginalRequest {
    let mut row = CatalogHit::new(
        public_link("https://music.apple.com/us/song/84").unwrap(),
        "Fixture two".into(),
    );
    row.artists = vec!["Mediadeka fixture".into()];
    row.album = Some("Generated tones".into());
    original(&row).unwrap()
}

fn reviewed_track(dir: &std::path::Path) -> acquisition::TorrentSearchHit {
    let hits = acquisition::search_authorized_torrents(dir, &fixture_track().query()).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("one reviewed fixture recording should be available");
    };
    assert_eq!(hit.file_indices, [1]);
    hit.clone()
}

#[test]
#[ignore = "requires libmpv for verification of the generated loopback FLAC"]
fn guest_track_search_imports_selected_original_after_consent() {
    let profile = tempfile::tempdir().unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let dir = profile.path();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (manifest, pin) = acquisition::fixture_catalog(fixture.path(), &listener);
    acquisition::install_catalog(dir, &acquisition::preview(&manifest).unwrap(), &pin).unwrap();
    let hit = reviewed_track(dir);
    let seed = acquisition::fixture_seed(listener, false);
    let ids = acquisition::accept_search_hit(dir, &hit, &[1], true).unwrap();
    let [id] = ids.as_slice() else {
        panic!("only the requested recording should be queued");
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let jobs = acquisition::snapshot(dir).unwrap();
        let [job] = jobs.as_slice() else {
            panic!("expected exactly one download in the guest profile");
        };
        assert_eq!(job.id, *id);
        if job.state == acquisition::JobState::Imported {
            assert_eq!(job.quality.as_ref().unwrap().codec, "flac");
            break;
        }
        assert!(
            job.state != acquisition::JobState::Failed && Instant::now() < deadline,
            "guest acquisition did not import: {:?}",
            job.error
        );
        thread::sleep(Duration::from_millis(25));
    }
    seed.join().unwrap();
    let entry = acquisition::playable(dir, *id).unwrap();
    assert!(entry.is_playable());
    assert_eq!(
        fs::read(entry.library_file().unwrap()).unwrap(),
        include_bytes!("../../../../tests/torrent_acquisition_chain/two.flac"),
    );
    assert_eq!(
        acquisition::accept_search_hit(dir, &hit, &[1], true).unwrap(),
        ids
    );
}
