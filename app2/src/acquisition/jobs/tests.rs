use super::{AdmissionDisposition, JobState, JobStore};
use rusqlite::TransactionBehavior;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Seek, Write},
};

impl JobStore {
    fn enqueue(
        &self,
        hash: [u8; 20],
        packet: [u8; 32],
        selection: &[(u32, u64)],
    ) -> Result<Vec<i64>, String> {
        self.enqueue_approved(hash, Sha256::digest(packet).into(), selection, &packet, &[])
    }
}

#[test]
fn repeated_confirmation_classifies_existing_jobs_without_resuming_them() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let packet = [1; 32];
    let submit = |selection| {
        store.enqueue_with_native_policy(
            [2; 20],
            Sha256::digest(packet).into(),
            selection,
            &packet,
            &[],
            Ok(()),
        )
    };
    let issued = submit(&[(0, 8), (1, 8), (2, 8), (3, 8)]).unwrap();
    assert!(
        issued
            .iter()
            .all(|job| job.disposition == AdmissionDisposition::Queued)
    );
    let paused = issued[0].id;
    let failed = issued[1].id;
    let cancelled = issued[2].id;
    let queued = issued[3].id;
    store.pause(paused).unwrap();
    let lease = store.claim(failed).unwrap();
    store.fail(&lease).unwrap();
    drop(lease);
    store.cancel(cancelled).unwrap();

    let forwarded = submit(&[(0, 8), (1, 8), (2, 8), (3, 8), (4, 8)]).unwrap();
    assert_eq!(
        forwarded[..4]
            .iter()
            .map(|job| (job.id, job.disposition))
            .collect::<Vec<_>>(),
        [
            (paused, AdmissionDisposition::Existing),
            (failed, AdmissionDisposition::Existing),
            (cancelled, AdmissionDisposition::Requeued),
            (queued, AdmissionDisposition::Existing),
        ]
    );
    assert_eq!(forwarded[4].disposition, AdmissionDisposition::Queued);
    assert_eq!(store.get(paused).unwrap().state, JobState::Paused);
    assert_eq!(store.get(failed).unwrap().state, JobState::Failed);
    assert_eq!(store.get(cancelled).unwrap().state, JobState::Queued);
    assert_eq!(store.list().unwrap().len(), 5);
}

#[test]
fn queue_snapshot_reads_committed_progress_while_a_writer_is_active() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let id = store.enqueue([1; 20], [2; 32], &[(0, 8)]).unwrap()[0];
    store.pause(id).unwrap();
    let mut connection = store.connect().unwrap();
    let writer = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    assert_eq!(
        writer
            .execute("UPDATE jobs SET received=4 WHERE id=?1", [id])
            .unwrap(),
        1
    );

    let rows = super::super::snapshot(profile.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].state, JobState::Paused);
    assert_eq!(rows[0].received, 0);

    writer.commit().unwrap();
    let rows = super::super::snapshot(profile.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].received, 4);
}

#[test]
fn restart_pause_cancel_isolation_and_atomic_selection() {
    let profile = tempfile::tempdir().unwrap();
    let foreign = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let other = JobStore::open(foreign.path()).unwrap();
    let ids = store.enqueue([1; 20], [2; 32], &[(0, 8), (1, 8)]).unwrap();
    assert!(store.enqueue([1; 20], [3; 32], &[(2, 8)]).is_err());
    assert!(store.enqueue([1; 20], [2; 32], &[(2, 8), (0, 9)]).is_err());
    let over_budget: Vec<_> = (0..17).map(|i| (i, super::MAX_FILE_BYTES)).collect();
    assert!(store.enqueue([7; 20], [4; 32], &over_budget).is_err());
    assert_eq!(store.list().unwrap().len(), 2);
    let id = ids[0];
    let mut lease = store.claim(id).unwrap();
    lease.data.write_all(b"part").unwrap();
    store.check_running(&lease).unwrap();
    assert_eq!(
        store.approval_packet(&store.get(id).unwrap()).unwrap(),
        [2; 32]
    );
    store.progress(&lease, 4).unwrap();
    assert!(other.progress(&lease, 4).is_err());
    assert!(store.claim(ids[1]).is_err());
    let second = JobStore::open(profile.path()).unwrap();
    assert_eq!(second.get(id).unwrap().state, JobState::Downloading);
    second.pause(id).unwrap();
    assert!(store.check_running(&lease).is_err());
    assert!(store.progress(&lease, 8).is_err());
    drop(lease);
    second.retry(id).unwrap();
    let lease = second.claim(id).unwrap();
    assert_eq!(fs::read(&lease.staging_path).unwrap(), b"part");
    drop(lease);
    let reopened = JobStore::open(profile.path()).unwrap();
    assert_eq!(reopened.get(id).unwrap().state, JobState::Queued);
    let lease = reopened.claim(id).unwrap();
    reopened.cancel(id).unwrap();
    assert!(reopened.verifying(&lease).is_err());
    assert!(reopened.retry(id).is_err());
    assert!(reopened.check_running(&lease).is_err());
    assert!(
        reopened
            .enqueue_approved([1; 20], [0; 32], &[(0, 8)], &[2; 32], &[])
            .is_err()
    );
    assert!(reopened.enqueue([1; 20], [2; 32], &[(0, 8)]).is_err());
    drop(lease);
    reopened.recover_interrupted().unwrap();
    assert_eq!(
        reopened.enqueue([1; 20], [2; 32], &[(0, 8)]).unwrap(),
        vec![id]
    );
    let fresh = reopened.claim(id).unwrap();
    assert_eq!(fresh.data.metadata().unwrap().len(), 0);
    assert!(other.list().unwrap().is_empty());
}

#[test]
fn no_clobber_duplicate_and_crash_recovery() {
    let p = tempfile::tempdir().unwrap();
    let s = JobStore::open(p.path()).unwrap();
    let bytes = b"owned audio fixture";
    let size = bytes.len() as u64;
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    let id = s.enqueue([1; 20], [3; 32], &[(0, size)]).unwrap()[0];
    let mut lease = s.claim(id).unwrap();
    lease.data.write_all(bytes).unwrap();
    s.verifying(&lease).unwrap();
    let dest = super::files::destination(s.library_root(), &digest, "flac").unwrap();
    fs::write(&dest, b"user file").unwrap();
    assert!(
        s.publish_verified(&lease, &digest, "flac", b"verified metadata")
            .is_err()
    );
    assert_eq!(fs::read(&dest).unwrap(), b"user file");
    fs::remove_file(&dest).unwrap();
    lease.data.rewind().unwrap();
    lease.data.write_all(b"wrong").unwrap();
    assert!(
        s.publish_verified(&lease, &digest, "flac", b"verified metadata")
            .is_err()
    );
    assert!(!dest.exists());
    lease.data.rewind().unwrap();
    lease.data.write_all(bytes).unwrap();
    assert_eq!(
        s.publish_verified(&lease, &digest, "flac", b"verified metadata")
            .unwrap(),
        dest
    );
    lease.data.rewind().unwrap();
    lease.data.write_all(b"stale").unwrap();
    assert_eq!(fs::read(&dest).unwrap(), bytes);
    drop(lease);
    let downloads = tempfile::tempdir().unwrap();
    let folder = downloads.path().canonicalize().unwrap();
    let target = folder.join(dest.file_name().unwrap());
    s.copy_verified_download(id, &folder, || Ok(())).unwrap();
    s.copy_verified_download(id, &folder, || Ok(())).unwrap();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(fs::read(&target).unwrap(), bytes);
    fs::write(&target, b"user file").unwrap();
    assert!(s.copy_verified_download(id, &folder, || Ok(())).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"user file");
    s.mark_imported(id).unwrap();
    let packet = [3_u8; 32];
    let id2 = s
        .enqueue_approved(
            [2; 20],
            Sha256::digest(packet).into(),
            &[(4, size)],
            &packet,
            &[(4, "Reviewed title".into(), Some("clean".into()))],
        )
        .unwrap()[0];
    let lease = s.claim(id2).unwrap();
    let reuse = s.already_published(&digest).unwrap().unwrap();
    s.reuse_published(&lease, &digest, &reuse).unwrap();
    drop(lease);
    let reused = s.get(id2).unwrap();
    assert_eq!(reused.published, Some((dest.clone(), digest)));
    assert_eq!(reused.label.as_deref(), Some("Reviewed title"));
    assert_eq!(reused.version.as_deref(), Some("clean"));
    assert_eq!(
        reused.quality.as_deref(),
        Some(b"verified metadata".as_slice())
    );
    s.fail_import(id2).unwrap();
    s.retry(id2).unwrap();
    assert_eq!(s.get(id2).unwrap().published, Some((dest.clone(), digest)));
    assert!(s.claim(id2).is_err());
    assert_eq!(fs::read_dir(s.library_root()).unwrap().count(), 1);
    let conn = s.connect().unwrap();
    conn.execute("DELETE FROM assets", []).unwrap();
    conn.execute(
        "UPDATE jobs SET state='verifying',discard_part=0,pending_quality=?1 WHERE id=?2",
        rusqlite::params![b"verified metadata", id],
    )
    .unwrap();
    drop(conn);
    let recovered = JobStore::open(p.path()).unwrap();
    assert_eq!(recovered.get(id).unwrap().state, JobState::Published);
    assert_eq!(
        recovered.get(id).unwrap().quality.as_deref(),
        Some(b"verified metadata".as_slice())
    );
}

#[test]
fn unreadable_publication_fails_only_the_interrupted_job() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let flac = include_bytes!("../../../tests/torrent_acquisition_chain/one.flac");
    let digest: [u8; 32] = Sha256::digest(flac).into();
    let size = flac.len() as u64;
    let ids = store
        .enqueue([9; 20], [7; 32], &[(0, size), (1, size)])
        .unwrap();
    let mut lease = store.claim(ids[0]).unwrap();
    lease.data.write_all(flac).unwrap();
    store.verifying(&lease).unwrap();
    let destination = super::files::destination(store.library_root(), &digest, "flac").unwrap();
    fs::create_dir(&destination).unwrap();
    let marker = destination.join("owned.txt");
    fs::write(&marker, b"preserve").unwrap();
    assert!(
        store
            .publish_verified(&lease, &digest, "flac", b"fixture")
            .is_err()
    );
    assert_eq!(store.get(ids[0]).unwrap().state, JobState::Verifying);
    drop(lease);

    let recovered = JobStore::open(profile.path()).unwrap();
    assert_eq!(recovered.get(ids[0]).unwrap().state, JobState::Failed);
    assert_eq!(fs::read(&marker).unwrap(), b"preserve");
    let next = recovered.claim(ids[1]).unwrap();
    recovered.check_running(&next).unwrap();
}

#[test]
fn changed_published_original_keeps_failed_import_until_owner_restores_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = JobStore::open(dir.path()).unwrap();
    let flac = include_bytes!("../../../tests/torrent_acquisition_chain/one.flac");
    let digest: [u8; 32] = Sha256::digest(flac).into();
    let id = store
        .enqueue([9; 20], [3; 32], &[(0, flac.len() as u64)])
        .unwrap()[0];
    let mut lease = store.claim(id).unwrap();
    lease.data.write_all(flac).unwrap();
    store.verifying(&lease).unwrap();
    let path = store
        .publish_verified(&lease, &digest, "flac", b"fixture")
        .unwrap();
    drop(lease);
    store.fail_import(id).unwrap();
    let mut changed = flac.to_vec();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&path, &changed).unwrap();
    let store = JobStore::open(dir.path()).unwrap();
    for _ in 0..2 {
        assert_eq!(store.retry(id), Err(super::RetryError::ChangedOriginal));
        let job = store.get(id).unwrap();
        assert_eq!(job.state, JobState::Failed);
        assert_eq!(job.quality.as_deref(), Some(b"fixture".as_slice()));
        assert!(job.published.is_none());
        assert!(store.claim(id).is_err());
        assert_eq!(fs::read(&path).unwrap(), changed);
    }
    fs::write(&path, flac).unwrap();
    store.retry(id).unwrap();
    assert_eq!(store.get(id).unwrap().published, Some((path, digest)));
    assert!(store.claim(id).is_err());
}

#[cfg(unix)]
#[test]
fn refuses_redirected_stage() {
    let p = tempfile::tempdir().unwrap();
    let s = JobStore::open(p.path()).unwrap();
    let id = s.enqueue([1; 20], [3; 32], &[(0, 16)]).unwrap()[0];
    let marker = p.path().join("owned.txt");
    fs::write(&marker, b"mine").unwrap();
    std::os::unix::fs::symlink(&marker, s.part(id)).unwrap();
    assert!(s.claim(id).is_err());
    assert_eq!(fs::read(&marker).unwrap(), b"mine");
}

#[test]
fn invalid_staging_fails_only_the_affected_job() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let ids = store.enqueue([9; 20], [7; 32], &[(0, 8), (1, 8)]).unwrap();
    fs::create_dir(store.part(ids[0])).unwrap();
    assert!(store.claim(ids[0]).is_err());
    assert_eq!(store.get(ids[0]).unwrap().state, JobState::Failed);
    store.cancel(ids[0]).unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    assert!(store.part(ids[0]).is_dir());
    assert!(store.enqueue([9; 20], [7; 32], &[(0, 8)]).is_err());
    let lease = store.claim(ids[1]).unwrap();
    store.check_running(&lease).unwrap();
    assert_eq!(store.get(ids[1]).unwrap().state, JobState::Downloading);
}

#[test]
fn abrupt_exit_releases_runner_and_reclaims_only_owned_pcm() {
    const CHILD: &str = "MEDIADEKA_ACQUISITION_PCM_TEST_CHILD";
    if let Some(directory) = std::env::var_os(CHILD) {
        let directory = fs::canonicalize(directory).unwrap();
        assert_eq!(
            directory.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            directory
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("mediadeka-pcm-")
        );
        assert_eq!(
            fs::read(directory.join("fixture-marker")).unwrap(),
            b"pcm lease"
        );
        let s = JobStore::open(&directory).unwrap();
        let mut lease = s.claim(1).unwrap();
        lease.data.write_all(&[0; 40]).unwrap();
        s.verifying(&lease).unwrap();
        let pcm = s.validation_pcm(&lease).unwrap();
        fs::File::create_new(&pcm)
            .unwrap()
            .write_all(b"private decoded samples")
            .unwrap();
        let observed = JobStore::open(&directory).unwrap();
        assert_eq!(observed.get(1).unwrap().state, JobState::Verifying);
        assert!(pcm.is_file());
        std::process::exit(19);
    }

    let profile = tempfile::Builder::new()
        .prefix("mediadeka-pcm-")
        .tempdir()
        .unwrap();
    let marker = profile.path().join("fixture-marker");
    fs::write(&marker, b"pcm lease").unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    assert_eq!(store.enqueue([1; 20], [2; 32], &[(0, 40)]).unwrap(), [1]);
    let name = std::thread::current().name().unwrap().to_owned();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name])
        .env(CHILD, profile.path())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(19));
    let scratch = store.stage.join(super::PCM_SCRATCH);
    assert_eq!(fs::read(&scratch).unwrap(), b"private decoded samples");
    let other = store.stage.join("my.pcm");
    fs::write(&other, b"unrelated").unwrap();
    let reopened = JobStore::open(profile.path()).unwrap();
    assert!(!scratch.exists());
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
    assert_eq!(fs::read(marker).unwrap(), b"pcm lease");
    assert_eq!(reopened.get(1).unwrap().state, JobState::Queued);
    assert!(reopened.claim(1).is_ok());
}

#[test]
fn scratch_reservation_counts_towards_quota_without_allocating_file_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = JobStore::open(dir.path()).unwrap();
    let max = super::MAX_FILE_BYTES;
    let budget = super::MAX_RESERVED_BYTES - super::STORAGE_RESERVATION;
    let mut batch = (0..budget / (2 * max))
        .map(|i| (i as u32, max))
        .collect::<Vec<_>>();
    let remaining = (budget % (2 * max)) / 2;
    batch.push((batch.len() as u32, remaining));
    let ids = jobs.enqueue([1; 20], [2; 32], &batch).unwrap();
    assert!(jobs.enqueue([2; 20], [3; 32], &[(0, 1)]).is_err());
    assert_eq!(jobs.list().unwrap().len(), ids.len());
    jobs.cancel(ids[0]).unwrap();
    assert!(jobs.enqueue([2; 20], [3; 32], &[(0, max)]).is_ok());
}

#[test]
fn revoked_before_commit_preserves_existing_asset_and_discards_new_publication() {
    use std::cell::Cell;

    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let bytes = b"owned verification bytes";
    let size = bytes.len() as u64;
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    let first = store.enqueue([1; 20], [3; 32], &[(0, size)]).unwrap()[0];
    let mut lease = store.claim(first).unwrap();
    lease.data.write_all(bytes).unwrap();
    store.verifying(&lease).unwrap();

    let mut checks = 0;
    for deny_after_link in [false, true] {
        let steps = Cell::new(0);
        let stage = store.stage.join("publishing.tmp");
        let dest = super::files::destination(store.library_root(), &digest, "flac").unwrap();
        let result = store.publish_verified_checked(&lease, &digest, "flac", b"fixture", || {
            let at = steps.get();
            if at == 0 {
                assert_eq!(fs::read(&stage).unwrap(), bytes);
                assert!(!dest.exists());
            } else {
                assert_eq!(fs::read(&dest).unwrap(), bytes);
                assert!(!stage.exists());
            }
            steps.set(at + 1);
            if at == 0 && deny_after_link {
                Ok(())
            } else {
                Err("withdrawn at the boundary".into())
            }
        });
        checks += steps.get();
        assert_eq!(result.unwrap_err(), "withdrawn at the boundary");
        assert!(!stage.exists() && !dest.exists());
        assert_eq!(store.get(first).unwrap().state, JobState::Verifying);
        assert!(store.already_published(&digest).unwrap().is_none());
    }
    assert_eq!(checks, 3);

    let dest = store
        .publish_verified(&lease, &digest, "flac", b"fixture")
        .unwrap();
    drop(lease);
    store.mark_imported(first).unwrap();
    let second = store.enqueue([2; 20], [4; 32], &[(0, size)]).unwrap()[0];
    let other = store.claim(second).unwrap();
    let result = store.reuse_published_checked(&other, &digest, &dest, || {
        Err("withdrawn for this job only".into())
    });
    assert_eq!(result.unwrap_err(), "withdrawn for this job only");
    assert_eq!(store.get(second).unwrap().state, JobState::Downloading);
    assert_eq!(store.get(first).unwrap().state, JobState::Imported);
    assert_eq!(
        store.already_published(&digest).unwrap(),
        Some(dest.clone())
    );
    assert_eq!(fs::read(dest).unwrap(), bytes);
}

#[cfg(target_os = "linux")]
#[test]
fn runner_keeps_native_scratch_private_and_recovers_known_files_only() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let [id] = store.enqueue([2; 20], [3; 32], &[(0, 40)]).unwrap()[..] else {
        panic!("one private fixture job");
    };
    let lease = store.claim(id).unwrap();
    let work = store.stage.join("native-transfer");
    fs::create_dir(&work).unwrap();
    fs::write(work.join("payload.part"), b"owned").unwrap();
    fs::write(work.join("stage-31"), b"in progress").unwrap();
    let parts = format!(".{}.parts", "1a".repeat(20));
    fs::write(work.join(parts), b"engine index").unwrap();
    let user = store.stage.join("unrelated-user-file");
    fs::write(&user, b"outside scratch").unwrap();
    assert!(JobStore::open(profile.path()).is_ok());
    assert!(work.is_dir());
    drop(lease);
    let reopened = JobStore::open(profile.path()).unwrap();
    assert!(!work.exists());
    assert_eq!(fs::read(&user).unwrap(), b"outside scratch");
    assert_eq!(reopened.get(id).unwrap().state, JobState::Queued);

    fs::create_dir(&work).unwrap();
    fs::write(
        work.join("payload.part"),
        b"leave it untouched on unexpected path",
    )
    .unwrap();
    fs::write(work.join("not-owned"), b"user owned").unwrap();
    assert!(JobStore::open(profile.path()).is_err());
    assert_eq!(fs::read(work.join("not-owned")).unwrap(), b"user owned");
    assert!(work.join("payload.part").is_file());
}

#[cfg(all(target_os = "linux", feature = "bundled-torrent-worker"))]
#[test]
fn bundled_restart_preserves_only_the_owned_checkpoint() {
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let id = store.enqueue([8; 20], [9; 32], &[(0, 40)]).unwrap()[0];
    let mut lease = store.claim(id).unwrap();
    let job = store.get(id).unwrap();
    lease.data.write_all(b"old staging bytes").unwrap();
    store.progress(&lease, 17).unwrap();
    let path = store.prepare_worker_scratch(&lease, &job).unwrap();
    assert_eq!(store.get(id).unwrap().received_bytes, 0);
    assert_eq!(lease.data.metadata().unwrap().len(), 0);
    assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    fs::write(path.join("stage-0"), b"checkpoint, not yet checked").unwrap();
    store.pause(id).unwrap();
    store.finish_worker_scratch(&lease, &job, false).unwrap();
    drop(lease);

    let reopened = JobStore::open(profile.path()).unwrap();
    reopened.retry(id).unwrap();
    let lease = reopened.claim(id).unwrap();
    let job = reopened.get(id).unwrap();
    let resumed = reopened.prepare_worker_scratch(&lease, &job).unwrap();
    assert_eq!(resumed, path);
    assert_eq!(
        fs::read(resumed.join("stage-0")).unwrap(),
        b"checkpoint, not yet checked"
    );
    assert_eq!(reopened.get(id).unwrap().received_bytes, 0);
    reopened.cancel(id).unwrap();
    reopened.finish_worker_scratch(&lease, &job, false).unwrap();
    assert!(!path.exists());
}

#[test]
fn existing_registered_receipt_authorizes_new_tracks_without_switching_backend() {
    fn encode(manifest: &[u8], selector: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for field in [manifest, b"fixture metainfo"] {
            bytes.extend_from_slice(&(field.len() as u32).to_be_bytes());
            bytes.extend_from_slice(field);
        }
        bytes.extend_from_slice(selector);
        bytes
    }
    let old = encode(b"fixture manifest", b"\0approved");
    let new = encode(b"fixture manifest", b"\0\x01approved");
    let manifest_changed = encode(b"other manifest", b"\0\x01approved");
    let legacy_unregistered = encode(b"fixture manifest", b"approved");
    let profile = tempfile::tempdir().unwrap();
    let store = JobStore::open(profile.path()).unwrap();
    let denial = || Err("outside the closed native policy".to_string());
    let add = |torrent, file, packet: &[u8], strict| {
        store
            .enqueue_with_native_policy(
                torrent,
                Sha256::digest(packet).into(),
                &[(file, 8)],
                packet,
                &[],
                strict,
            )
            .map(|jobs| jobs.into_iter().map(|job| job.id).collect::<Vec<_>>())
    };
    assert_eq!(
        add([7; 20], 0, &new, denial()).unwrap_err(),
        "outside the closed native policy"
    );
    assert!(store.list().unwrap().is_empty());
    let first = add([7; 20], 0, &old, Ok(())).unwrap()[0];
    let running = store.claim(first).unwrap();
    let second = add([7; 20], 1, &new, denial()).unwrap()[0];
    let third = add([7; 20], 2, &new, Ok(())).unwrap()[0];
    assert!(store.check_running(&running).is_ok());
    assert!(add([7; 20], 3, &manifest_changed, Ok(())).is_err());
    assert!(add([7; 20], 3, &manifest_changed, denial()).is_err());
    for id in [first, second, third] {
        assert_eq!(store.approval_packet(&store.get(id).unwrap()).unwrap(), old);
    }
    drop(running);
    let unregistered_id = add([8; 20], 0, &legacy_unregistered, Ok(())).unwrap()[0];
    let running = store.claim(unregistered_id).unwrap();
    assert!(add([8; 20], 1, &new, Ok(())).is_err());
    assert_eq!(
        store
            .approval_packet(&store.get(unregistered_id).unwrap())
            .unwrap(),
        legacy_unregistered,
    );
    drop(running);
    store.recover_interrupted().unwrap();
    let upgraded = add([8; 20], 1, &new, denial()).unwrap()[0];
    for id in [unregistered_id, upgraded] {
        assert_eq!(store.approval_packet(&store.get(id).unwrap()).unwrap(), old);
    }
    let fresh = add([9; 20], 0, &new, Ok(())).unwrap()[0];
    assert_eq!(
        store.approval_packet(&store.get(fresh).unwrap()).unwrap(),
        new
    );
}
