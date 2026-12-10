use super::{JobState, JobStore};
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
    assert_eq!(
        reopened.enqueue([1; 20], [2; 32], &[(0, 8)]).unwrap(),
        vec![id]
    );
    drop(lease);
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
    let lease = s.claim(id2).unwrap();
    let retained = s.already_published(&digest).unwrap().unwrap();
    s.reuse_published(&lease, &digest, &retained).unwrap();
    drop(lease);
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
    let lease = store.claim(ids[1]).unwrap();
    store.check_running(&lease).unwrap();
    assert_eq!(store.get(ids[1]).unwrap().state, JobState::Downloading);
}
