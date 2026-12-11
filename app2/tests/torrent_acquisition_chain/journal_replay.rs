use super::{
    Admission, JobState, acceptance::catalog, decode_hash, digest, encode_admission, finish_import,
    import, jobs::JobStore, playable,
};
use crate::storage::Store;
use rusqlite::Connection;
use std::{
    fs, io::Write, net::TcpListener, path::Path, process::Command, sync::atomic::AtomicBool,
};

const AUDIO: &[u8] = include_bytes!("one.flac");
const ORIGINAL: &[u8] = include_bytes!("two.flac");

fn integrity(path: &Path) -> i64 {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    crate::storage::register_functions(&c).unwrap();
    assert_eq!(
        c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert!(
        !c.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    c.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

#[test]
fn crash_after_catalog_commit_replays_without_duplication_or_user_data_loss() {
    const CHILD: &str = "MEDIADEKA_TEST_ACQUIRED_CATALOG_COMMIT";
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(
            dir.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            dir.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("mediadeka-catalog-replay-")
        );
        assert_eq!(
            fs::read(dir.join("fixture-marker")).unwrap(),
            b"library replay"
        );
        let jobs = JobStore::open(&dir).unwrap();
        let mut lease = jobs.claim(1).unwrap();
        lease.data.write_all(AUDIO).unwrap();
        jobs.verifying(&lease).unwrap();
        let hash = digest(AUDIO);
        let path = jobs
            .publish_verified(&lease, &hash, "flac", b"fixture-quality")
            .unwrap();
        let db = Store::open(&dir).unwrap();
        import::import_published(
            &db,
            jobs.library_root(),
            &path,
            &hash,
            Some("Fixture one"),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(jobs.get(1).unwrap().state, JobState::Published);
        std::process::exit(23);
    }

    let profile = tempfile::Builder::new()
        .prefix("mediadeka-catalog-replay-")
        .tempdir()
        .unwrap();
    let dir = profile.path().canonicalize().unwrap();
    let sources = tempfile::tempdir().unwrap();
    fs::write(dir.join("fixture-marker"), b"library replay").unwrap();
    let user_file = dir.join("preexisting-user-file.flac");
    fs::write(&user_file, ORIGINAL).unwrap();
    let db = Store::open(&dir).unwrap();
    let user_id = db
        .create_local_playlist("Existing user collection", std::slice::from_ref(&user_file))
        .unwrap();
    let before = db.local_playlist_snapshot(user_id).unwrap().unwrap();
    let db_path = dir.join("mediadeka.sqlite3");
    let version = integrity(&db_path);

    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    let (manifest, _) = catalog(sources.path(), &peer);
    drop(peer);
    let admission = encode_admission(&Admission {
        manifest: fs::read(manifest).unwrap(),
        metainfo: fs::read(sources.path().join("tones.torrent")).unwrap(),
        source_id: "tones".into(),
        registered: false,
        backend: super::TransferBackend::LegacyLoopback,
    })
    .unwrap();
    let jobs = JobStore::open(&dir).unwrap();
    let id = jobs
        .enqueue_approved(
            decode_hash("d72db533f818e9c6a6e689f69430d453344342d0").unwrap(),
            digest(&admission),
            &[(0, AUDIO.len() as u64)],
            &admission,
            &[],
        )
        .unwrap()[0];
    assert_eq!(id, 1);
    let name = std::thread::current().name().unwrap().to_owned();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name])
        .env(CHILD, "1")
        .current_dir(&dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(23));

    let db = Store::open(&dir).unwrap();
    let jobs = JobStore::open(&dir).unwrap();
    let published = jobs.get(id).unwrap();
    assert_eq!(published.state, JobState::Published);
    let (path, hash) = published.published.as_ref().unwrap();
    let (playlist, _, _) = import::find_playable(&db, path, hash).unwrap();
    let indexed = db.local_playlist_snapshot(playlist).unwrap().unwrap();
    assert_eq!(indexed.playlist.tracks.len(), 1);
    assert!(playable(&dir, id).is_err());
    finish_import(&dir, &jobs, &published).unwrap();
    finish_import(&dir, &jobs, &published).unwrap();
    assert_eq!(jobs.get(id).unwrap().state, JobState::Imported);
    assert!(playable(&dir, id).unwrap().is_playable());
    let after = db.local_playlist_snapshot(playlist).unwrap().unwrap();
    assert_eq!(
        (after.playlist, after.revision),
        (indexed.playlist, indexed.revision)
    );
    let user = db.local_playlist_snapshot(user_id).unwrap().unwrap();
    assert_eq!(
        (user.playlist, user.revision),
        (before.playlist, before.revision)
    );
    assert_eq!(fs::read(user_file).unwrap(), ORIGINAL);
    assert_eq!(fs::read(path).unwrap(), AUDIO);
    assert_eq!(db.local_library_tracks().unwrap().len(), 2);
    assert_eq!(fs::read_dir(jobs.library_root()).unwrap().count(), 1);
    assert_eq!(integrity(&db_path), version);
    assert_eq!(
        integrity(&dir.join("torrent-acquisition/journal.sqlite3")),
        1
    );
}

#[test]
fn mixed_download_rows_preserve_verified_quality_when_only_import_fails() {
    use super::{JobFailure, QualityView, download_row};

    let profile = tempfile::tempdir().unwrap();
    let jobs = JobStore::open(profile.path()).unwrap();
    let packet = b"owned download-row fixture";
    let selection = [
        (0, AUDIO.len() as u64),
        (1, ORIGINAL.len() as u64),
        (2, ORIGINAL.len() as u64),
        (3, ORIGINAL.len() as u64),
    ];
    let ids = jobs
        .enqueue_approved([9; 20], digest(packet), &selection, packet, &[])
        .unwrap();
    let quality = serde_json::to_vec(&QualityView {
        codec: "flac".into(),
        bitrate_bps: None,
        sample_rate_hz: 44_100,
        bit_depth: Some(16),
        duration_ms: 390,
        version: None,
        suspected_lossy_source: false,
    })
    .unwrap();
    let publish = |id, bytes: &[u8]| {
        let mut lease = jobs.claim(id).unwrap();
        lease.data.write_all(bytes).unwrap();
        jobs.verifying(&lease).unwrap();
        jobs.publish_verified(&lease, &digest(bytes), "flac", &quality)
            .unwrap()
    };
    let imported = publish(ids[0], AUDIO);
    jobs.mark_imported(ids[0]).unwrap();
    let pending = publish(ids[1], ORIGINAL);
    jobs.fail_import(ids[1]).unwrap();
    for (id, cancel) in [(ids[2], true), (ids[3], false)] {
        let mut lease = jobs.claim(id).unwrap();
        lease.data.write_all(&ORIGINAL[..1024]).unwrap();
        jobs.progress(&lease, 1024).unwrap();
        if cancel {
            jobs.cancel(id).unwrap();
        } else {
            jobs.fail(&lease).unwrap();
        }
    }

    let rows = jobs
        .list()
        .unwrap()
        .into_iter()
        .map(download_row)
        .collect::<Vec<_>>();
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), ids);
    assert_eq!((rows[0].state, rows[0].failure), (JobState::Imported, None));
    assert_eq!(
        (rows[1].state, rows[1].failure),
        (JobState::Failed, Some(JobFailure::Import))
    );
    assert_eq!(rows[1].quality.as_ref().unwrap().codec, "flac");
    assert_eq!(
        (rows[2].state, rows[2].failure, rows[2].received),
        (JobState::Cancelled, None, 0)
    );
    assert_eq!(rows[3].failure, Some(JobFailure::TransferOrVerification));
    assert!(rows[2].quality.is_none() && rows[3].quality.is_none());

    jobs.retry(ids[1]).unwrap();
    assert_eq!(jobs.get(ids[1]).unwrap().state, JobState::Published);
    assert_eq!(fs::read(imported).unwrap(), AUDIO);
    assert_eq!(fs::read(pending).unwrap(), ORIGINAL);
}
