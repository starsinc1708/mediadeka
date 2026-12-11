use std::{fs, net::TcpListener, thread};

use super::*;
use crate::{
    acquisition::{
        self, ReleaseSelection, preferences::QualityPreference, quality::selection::VersionPolicy,
    },
    model::public_link,
};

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
fn raw_discogs_tracklist_links_to_its_fresh_exact_parent() {
    for namespace in ["release", "master"] {
        let link = PublicLink {
            platform: "discogs".into(),
            kind: ObjectKind::Album,
            id: format!("{namespace}:42"),
            url: format!("https://www.discogs.com/{namespace}/42"),
        };
        let mut item = CatalogHit::new(link.clone(), "Fixture release".into());
        item.tracklist.push("Fixture track".into());

        let detail = Ok(CatalogDetail {
            item: item.clone(),
            related: vec![],
            partial: false,
        });
        let shown = select_public_display(&link, Some(&detail), None, true);
        assert_eq!(
            shown.discogs_tracklist_origin(),
            Some(("Data provided by Discogs.", link.url.as_str()))
        );
        let expired = select_public_display(&link, Some(&detail), None, false);
        assert!(expired.discogs_tracklist_origin().is_none());
        assert!(
            select_public_display(&link, None, Some(&item), true)
                .discogs_tracklist_origin()
                .is_none()
        );

        let track =
            public_link("https://musicbrainz.org/recording/12345678-1234-1234-1234-123456789abc")
                .unwrap();
        let detailed_tracks = Ok(CatalogDetail {
            item: item.clone(),
            related: vec![CatalogHit::new(track, "Typed track".into())],
            partial: false,
        });
        assert!(
            select_public_display(&link, Some(&detailed_tracks), None, true)
                .discogs_tracklist_origin()
                .is_none()
        );
        item.tracklist.clear();
        let empty = Ok(CatalogDetail {
            item,
            related: vec![],
            partial: false,
        });
        assert!(
            select_public_display(&link, Some(&empty), None, true)
                .discogs_tracklist_origin()
                .is_none()
        );
    }
}

#[test]
fn discogs_relation_does_not_label_a_musicbrainz_tracklist() {
    let musicbrainz =
        public_link("https://musicbrainz.org/release/12345678-1234-1234-1234-123456789abc")
            .unwrap();
    let discogs = PublicLink {
        platform: "discogs".into(),
        kind: ObjectKind::Album,
        id: "release:42".into(),
        url: "https://www.discogs.com/release/42".into(),
    };
    let mut item = CatalogHit::new(musicbrainz.clone(), "Fixture release".into());
    item.sources.push(discogs);
    item.tracklist.push("Fixture track".into());
    let detail = Ok(CatalogDetail {
        item,
        related: vec![],
        partial: false,
    });
    let display = select_public_display(&musicbrainz, Some(&detail), None, true);
    assert!(display.discogs_tracklist_origin().is_none());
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
