use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::Instant,
};

use super::{tests::entry, *};

#[test]
fn copy_stops_at_the_reserved_size_and_drops_the_failed_copy() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let staging = store.publication_slot().unwrap().unwrap();
    let destination = staging.path().to_owned();
    assert!(matches!(
        copy_to_stage(&b"longer than expected"[..], &destination, 6),
        Err(StoreError::InvalidData)
    ));
    assert_eq!(fs::read(&destination).unwrap(), b"longer");
    drop(staging);
    assert!(!destination.exists());
}

#[test]
fn failed_commit_preserves_retained_audio_and_reclaims_the_moved_copy() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let track = entry("retained", None);
    let fixture = profile.path().join("fixture");
    fs::write(&fixture, b"retained").unwrap();
    let low = AudioQuality::new("mp3".into(), Some(128_000), 44_100);
    assert!(
        store
            .publish_cached_audio(&track, &fixture, &low, None)
            .unwrap()
    );
    let retained = store.cached_audio(&track).unwrap().unwrap().path;
    store
        .connect()
        .unwrap()
        .execute_batch(
            "UPDATE sound_cache SET retained=1;
         CREATE TABLE publish_parent (id INTEGER PRIMARY KEY);
         CREATE TABLE publish_deferred (
           id INTEGER REFERENCES publish_parent(id) DEFERRABLE INITIALLY DEFERRED
         );
         CREATE TRIGGER reject_replacement AFTER UPDATE OF file_name ON sound_cache BEGIN
           INSERT INTO publish_deferred VALUES (1);
         END;",
        )
        .unwrap();

    fs::write(&fixture, b"replacement").unwrap();
    let high = AudioQuality::new("flac".into(), Some(768_000), 48_000);
    assert!(matches!(
        store.publish_cached_audio(&track, &fixture, &high, None),
        Err(StoreError::Sqlite(error)) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
    let publication = store.sound_partial_directory().unwrap().join("publish-v1");
    let marker = publication.join("0.move");
    let saved: [u8; PUBLICATION_TOKEN_BYTES] = fs::read(&marker).unwrap().try_into().unwrap();
    let orphan = store.audio_directory().join(published_name(saved));
    assert_eq!(fs::read(&orphan).unwrap(), b"replacement");
    assert!(!publication.join("0.publish").exists());
    let retained_name = retained.file_name().unwrap().to_str().unwrap();
    let committed_token =
        u128::from_str_radix(retained_name.strip_prefix(STAGED_PREFIX).unwrap(), 16)
            .unwrap()
            .to_be_bytes();
    let committed_marker = publication.join("1.move");
    fs::write(&committed_marker, committed_token).unwrap();

    let reopened = Store::open(profile.path()).unwrap();
    assert!(!orphan.exists());
    assert!(!marker.exists());
    assert!(!committed_marker.exists());
    let cached = reopened.cached_audio(&track).unwrap().unwrap();
    assert_eq!(cached.quality, low);
    assert_eq!(cached.path, retained);
    assert_eq!(fs::read(&retained).unwrap(), b"retained");
}

#[test]
fn truncated_move_marker_is_recovered_before_reusing_a_slot() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let staging = store.publication_slot().unwrap().unwrap();
    let marker = staging.path().with_extension("move");
    fs::write(&marker, [1; PUBLICATION_TOKEN_BYTES - 1]).unwrap();
    let path = staging.path().to_owned();
    drop(staging);

    let reclaimed = store.publication_slot().unwrap().unwrap();
    assert_eq!(reclaimed.path(), path);
    assert!(!marker.exists());
}

#[test]
fn full_budget_under_sqlite_writer_recovers_after_child_death() {
    const CHILD: &str = "MEDIADEKA_TEST_PUBLISH_PROCESS_ROOT";
    const NONCE: &str = "MEDIADEKA_TEST_PUBLISH_PROCESS_NONCE";
    const TOKEN: [u8; PUBLICATION_TOKEN_BYTES] = [19; PUBLICATION_TOKEN_BYTES];
    const TEST: &str = "storage::sound_cache::publish::staging_tests::full_budget_under_sqlite_writer_recovers_after_child_death";
    if let Some(directory) = std::env::var_os(CHILD) {
        let directory = fs::canonicalize(PathBuf::from(directory)).unwrap();
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let nonce = std::env::var(NONCE).unwrap();
        assert_eq!(directory.parent(), Some(temp.as_path()));
        assert_eq!(directory.file_name().unwrap().to_str().unwrap(), nonce);
        assert_eq!(
            fs::read(directory.join("parent-proof")).unwrap(),
            nonce.as_bytes()
        );
        let store = Store::open(&directory).unwrap();
        let staging = store.publication_slot().unwrap().unwrap();
        copy_to_stage(&b"orphan"[..], staging.path(), 6).unwrap();
        let mut connection = store.connect().unwrap();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        move_publication(&staging, &store.audio_directory(), TOKEN).unwrap();
        fs::write(directory.join("child-ready"), b"held").unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        drop(transaction);
        panic!("publication test child was not terminated");
    }

    struct TestChild(Child);
    impl Drop for TestChild {
        fn drop(&mut self) {
            if self.0.try_wait().is_ok_and(|status| status.is_none()) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let nonce = directory.path().file_name().unwrap().to_str().unwrap();
    fs::write(directory.path().join("parent-proof"), nonce).unwrap();
    let mut child = TestChild(
        Command::new(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--nocapture"])
            .env(CHILD, directory.path())
            .env(NONCE, nonce)
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !directory.path().join("child-ready").exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "publication test child exited"
        );
        assert!(
            Instant::now() < deadline,
            "publication test child did not reach the move"
        );
        thread::sleep(Duration::from_millis(10));
    }

    let orphan = store.audio_directory().join(published_name(TOKEN));
    assert_eq!(fs::read(&orphan).unwrap(), b"orphan");
    let fixture = directory.path().join("fixture");
    fs::write(&fixture, b"candidate").unwrap();
    let track = entry("ready", None);
    let quality = AudioQuality::new("mp3".into(), Some(128_000), 44_100);
    let active = store
        .sound_partial_directory()
        .unwrap()
        .join("publish-v1/1.publish");
    thread::scope(|scope| {
        let publisher =
            scope.spawn(|| store.publish_cached_audio(&track, &fixture, &quality, None));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !fs::metadata(&active).is_ok_and(|info| info.len() == 9) {
            assert!(
                Instant::now() < deadline,
                "publisher did not stage before the writer wait"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(&active).unwrap(), b"candidate");
        assert!(
            !store
                .publish_cached_audio(&track, &fixture, &quality, None)
                .unwrap()
        );
        assert!(matches!(
            publisher.join().unwrap(),
            Err(StoreError::Sqlite(error)) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
        ));
    });
    assert!(!active.exists());
    assert_eq!(fs::read(&fixture).unwrap(), b"candidate");

    let staging = store.publication_slot().unwrap().unwrap();
    assert_eq!(staging.path(), active);
    fs::write(staging.path(), b"active").unwrap();

    child.0.kill().unwrap();
    let _ = child.0.wait().unwrap();
    #[cfg(windows)]
    {
        let mut open_orphan = File::open(&orphan).unwrap();
        assert!(
            !store
                .publish_cached_audio(&track, &fixture, &quality, None)
                .unwrap()
        );
        let mut bytes = Vec::new();
        open_orphan.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"orphan");
        assert!(orphan.is_file());
    }
    assert!(
        store
            .publish_cached_audio(&track, &fixture, &quality, None)
            .unwrap()
    );
    assert!(!orphan.exists());
    assert_eq!(fs::read(staging.path()).unwrap(), b"active");
    assert_eq!(
        fs::read(store.cached_audio(&track).unwrap().unwrap().path).unwrap(),
        b"candidate"
    );
}
