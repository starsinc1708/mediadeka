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
