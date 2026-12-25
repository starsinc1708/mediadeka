#[path = "fixture.rs"]
mod fixture;

use crate::{
    model::ObjectKind,
    music::{library::lidarr_sync::sync, links::lidarr_catalog},
    playlist::Media,
    providers::{ErrorKind, lidarr::Client},
    storage::{Store, lidarr::LidarrSession},
};
use fixture::{KEY, MBID, Server};
use std::{fs, sync::atomic::AtomicBool};

#[test]
fn guest_catalog_is_metadata_only_and_repeated_sync_imports_only_existing_mapped_files() {
    let profile = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let library = files.path().join("music");
    fs::create_dir(&library).unwrap();
    let wave = fixture::silence();
    let local = library.join("quiet.wav");
    fs::write(&local, &wave).unwrap();
    fs::write(files.path().join("outside.wav"), &wave).unwrap();
    let store = Store::open(profile.path()).unwrap();
    assert!(store.use_guest(|| Some(())).unwrap());
    assert!(store.accounts().unwrap().is_empty());
    assert!(store.lidarr_session().unwrap().is_none());
    let server = Server::start(wave.len() as u64);
    let stop = AtomicBool::new(false);
    let client = Client::new(&server.url, KEY).unwrap();
    let results = lidarr_catalog::search(&client, ObjectKind::Artist, "Guest", &stop).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].link.url,
        format!("https://musicbrainz.org/artist/{MBID}")
    );
    assert!(results[0].via_lidarr && !results[0].lidarr_managed);
    for (kind, title) in [
        (ObjectKind::Artist, "Guest Managed"),
        (ObjectKind::Album, "Managed Release"),
    ] {
        let hits = lidarr_catalog::search(&client, kind, "Managed", &stop).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].via_lidarr && hits[0].lidarr_managed);
        assert_eq!(hits[0].title, title);
    }
    assert!(store.local_library_tracks().unwrap().is_empty());
    let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    let count = db.execute("UPDATE lidarr_connection SET epoch=1, server=?1, credential_ref='qa-fixture', remote_root='/library',local_root=?2 WHERE singleton=1", rusqlite::params![server.url, library.to_str().unwrap()]).unwrap();
    assert_eq!(count, 1);
    let session = LidarrSession {
        epoch: 1,
        server: server.url.clone(),
        api_key: KEY.into(),
        remote_root: Some("/library".into()),
        local_root: Some(library.clone()),
    };
    let initial = sync(&store, &session, &stop).unwrap();
    assert_eq!(
        (initial.scanned, initial.imported, initial.skipped),
        (4, 1, 3)
    );
    let again = sync(&store, &session, &stop).unwrap();
    assert_eq!((again.existing, again.imported), (1, 0));
    let tracks = store.local_library_tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert!(
        matches!(&tracks[0].1.media, Some(Media::File(path)) if path.canonicalize().is_ok_and(|resolved| resolved == local.canonicalize().unwrap()))
    );
    assert_eq!(fs::read(&local).unwrap(), wave);
    assert!(store.accounts().unwrap().is_empty());
    let requests = server.seen();
    assert!(
        requests
            .iter()
            .all(|route| route.starts_with("GET ") && !route.contains(KEY))
    );
    assert!(sync(&store, &session, &AtomicBool::new(true)).is_err());
    assert_eq!(server.seen(), requests);
    db.execute("UPDATE lidarr_connection SET epoch=2,server=NULL,credential_ref=NULL,remote_root=NULL,local_root=NULL WHERE singleton=1",[]).unwrap();
    assert!(sync(&store, &session, &stop).is_err());
    assert_eq!(server.seen(), requests);
    drop(server);
    let reopened = Store::open(profile.path()).unwrap();
    assert!(reopened.lidarr_session().unwrap().is_none());
    assert!(reopened.accounts().unwrap().is_empty());
    let tracks = reopened.local_library_tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert!(matches!(&tracks[0].1.media, Some(Media::File(path)) if path.is_file()));
}

#[test]
#[ignore = "requires an empty, disposable instance launched by tests/lidarr_guest/disposable.py"]
fn lidarr_disposable_server_contract() {
    let url = std::env::var("MEDIADEKA_LIDARR_QA_URL").unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    let key = std::env::var("MEDIADEKA_LIDARR_QA_KEY").unwrap();
    let client = Client::new(&url, &key).unwrap();
    let stop = AtomicBool::new(false);
    let status = client.status(&stop).unwrap();
    assert_eq!(status.app_name, "Lidarr");
    assert!(!status.version.is_empty());
    assert!(client.root_folders(&stop).unwrap().is_empty());
    assert!(client.managed_albums(&stop).unwrap().is_empty());
    assert!(client.artists(&stop).unwrap().is_empty());
    assert!(client.track_files(1, &stop).is_err());
    let incorrect = Client::new(&url, "incorrect-test-key").unwrap();
    assert_eq!(
        incorrect.artists(&stop).unwrap_err().kind,
        ErrorKind::Rejected
    );
}
