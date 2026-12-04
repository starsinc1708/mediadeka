use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use super::{check_cancelled, claim_transfer};

pub(super) const SLOTS: usize = 8;
const KEY_BYTES: u64 = 64;
const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const ADMISSION_WAIT: Duration = Duration::from_secs(2);
const ADMISSION_POLL: Duration = Duration::from_millis(25);

pub(super) struct Slot {
    pub(super) key: String,
    pub(super) part: PathBuf,
    pub(super) state: PathBuf,
    _claim: File,
}

pub(super) struct KeyClaim {
    root: PathBuf,
    key: String,
    path: PathBuf,
    admission: PathBuf,
    file: Option<File>,
}

impl KeyClaim {
    pub(super) fn retained(&self, cancelled: &AtomicBool) -> Result<Option<Slot>, String> {
        self.retained_with_limit(cancelled, SLOTS)
    }

    fn retained_with_limit(
        &self,
        cancelled: &AtomicBool,
        limit: usize,
    ) -> Result<Option<Slot>, String> {
        let _admission = claim_admission(&self.admission, cancelled)?;
        find_slot(&self.root, &self.key, cancelled, limit)
    }
}

impl Drop for KeyClaim {
    fn drop(&mut self) {
        if let Ok(_admission) = claim_transfer(&self.admission) {
            drop(self.file.take());
            let _ = remove_if_present(&self.path);
        }
    }
}

struct Entry {
    path: PathBuf,
    owner: Vec<u8>,
    modified: SystemTime,
}

pub(super) fn claim(
    directory: &Path,
    identity: &str,
    cancelled: &AtomicBool,
) -> Result<KeyClaim, String> {
    check_cancelled(cancelled)?;
    let key = format!("{:x}", Sha256::digest(identity));
    let root = directory.join("checkpoint-v2");
    fs::create_dir_all(&root).map_err(storage_error)?;
    let admission = root.join("admission.lock");
    let _admission = claim_admission(&admission, cancelled)?;
    claim_key(root, key, admission)
}

fn claim_admission(admission: &Path, cancelled: &AtomicBool) -> Result<File, String> {
    let deadline = Instant::now() + ADMISSION_WAIT;
    loop {
        check_cancelled(cancelled)?;
        match claim_transfer(admission) {
            Ok(lock) => return Ok(lock),
            Err(_) if Instant::now() < deadline => thread::sleep(ADMISSION_POLL),
            Err(_) => return Err("Кэш незавершённых загрузок занят.".into()),
        }
    }
}

fn claim_key(root: PathBuf, key: String, admission: PathBuf) -> Result<KeyClaim, String> {
    let directory = root.join("claims");
    fs::create_dir_all(&directory).map_err(storage_error)?;
    let path = directory.join(format!("{key}.lock"));
    let file = claim_transfer(&path)?;
    let owner = KeyClaim {
        root,
        key,
        path,
        admission,
        file: Some(file),
    };
    for entry in fs::read_dir(&directory).map_err(storage_error)?.flatten() {
        let path = entry.path();
        let is_key = path
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.len() as u64 == KEY_BYTES && name.bytes().all(|byte| byte.is_ascii_hexdigit())
            });
        if path != owner.path
            && is_key
            && path
                .extension()
                .is_some_and(|extension| extension == "lock")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && let Ok(idle) = claim_transfer(&path)
        {
            drop(idle);
            let _ = remove_if_present(&path);
        }
    }
    Ok(owner)
}

#[cfg(test)]
pub(super) struct Admission {
    pub(super) slot: Option<Slot>,
    _key: KeyClaim,
}

#[cfg(test)]
pub(super) fn acquire(
    directory: &Path,
    identity: &str,
    cancelled: &AtomicBool,
) -> Result<Admission, String> {
    acquire_with_limit(directory, identity, cancelled, SLOTS)
}

#[cfg(test)]
fn acquire_with_limit(
    directory: &Path,
    identity: &str,
    cancelled: &AtomicBool,
    limit: usize,
) -> Result<Admission, String> {
    let owner = claim(directory, identity, cancelled)?;
    let slot = owner.retained_with_limit(cancelled, limit)?;
    Ok(Admission { slot, _key: owner })
}

fn find_slot(
    root: &Path,
    key: &str,
    cancelled: &AtomicBool,
    limit: usize,
) -> Result<Option<Slot>, String> {
    let entries = (0..limit)
        .map(|index| Entry::read(root.join(index.to_string())))
        .collect::<io::Result<Vec<_>>>()
        .map_err(storage_error)?;
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.owner.as_slice() == key.as_bytes())
    {
        check_cancelled(cancelled)?;
        let claim = claim_transfer(&entry.path.with_extension("lock"))?;
        return entry
            .open(claim, key, entry.retained())
            .map(Some)
            .map_err(storage_error);
    }

    let mut idle = Vec::new();
    for entry in &entries {
        check_cancelled(cancelled)?;
        if let Ok(claim) = claim_transfer(&entry.path.with_extension("lock")) {
            idle.push((entry.retained(), entry, claim));
        }
    }
    idle.sort_by_key(|(retained, entry, _)| (*retained, entry.modified));
    for (_, entry, claim) in idle {
        check_cancelled(cancelled)?;
        if let Ok(slot) = entry.open(claim, key, false) {
            return Ok(Some(slot));
        }
    }
    Ok(None)
}

impl Entry {
    fn read(path: PathBuf) -> io::Result<Self> {
        let (owner, modified) = match File::open(path.join("owner")) {
            Ok(file) => {
                let modified = file.metadata()?.modified().unwrap_or(UNIX_EPOCH);
                let mut owner = Vec::new();
                file.take(KEY_BYTES + 1).read_to_end(&mut owner)?;
                (owner, modified)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Vec::new(), UNIX_EPOCH),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            owner,
            modified,
        })
    }

    fn retained(&self) -> bool {
        self.owner.len() as u64 == KEY_BYTES
            && !self.modified.elapsed().is_ok_and(|age| age >= RETENTION)
            && self.path.join("audio.part").try_exists().unwrap_or(true)
            && self
                .path
                .join("checkpoint.json")
                .try_exists()
                .unwrap_or(true)
    }

    fn open(&self, claim: File, key: &str, retain: bool) -> io::Result<Slot> {
        let part = self.path.join("audio.part");
        let state = self.path.join("checkpoint.json");
        remove_if_present(&state.with_extension("next"))?;
        let owner = self.path.join("owner");
        if retain {
            let file = OpenOptions::new().write(true).open(owner)?;
            let _ = file.set_modified(SystemTime::now());
        } else {
            fs::create_dir_all(&self.path)?;
            remove_if_present(&part)?;
            remove_if_present(&state)?;
            remove_if_present(&owner)?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(owner)?
                .write_all(key.as_bytes())?;
        }
        Ok(Slot {
            key: key.to_owned(),
            part,
            state,
            _claim: claim,
        })
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn storage_error(_: io::Error) -> String {
    "Не удалось подготовить место для незавершённой загрузки.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(admission: &Admission) -> &Slot {
        admission.slot.as_ref().unwrap()
    }

    fn save(admission: &Admission, data: &[u8]) {
        let slot = slot(admission);
        fs::write(&slot.part, data).unwrap();
        fs::write(&slot.state, b"checkpoint").unwrap();
    }

    fn age(admission: &Admission, time: SystemTime) {
        OpenOptions::new()
            .write(true)
            .open(slot(admission).part.with_file_name("owner"))
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn process_death_releases_the_key_and_preserves_its_slot() {
        use std::{
            process::{Child, Command, Stdio},
            sync::atomic::Ordering,
        };

        use crate::storage::AudioStaging;

        const CHILD: &str = "MEDIADEKA_TEST_PARTIAL_PROCESS_ROOT";
        const NONCE: &str = "MEDIADEKA_TEST_PARTIAL_PROCESS_NONCE";
        const TEST: &str = "playback::worker::driver::resolve::download::transfer::slots::tests::process_death_releases_the_key_and_preserves_its_slot";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = fs::canonicalize(PathBuf::from(root)).unwrap();
            let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
            let profile =
                fs::canonicalize(std::env::var_os("MEDIADEKA_PROFILE_DIR").unwrap()).unwrap();
            let nonce = std::env::var(NONCE).unwrap();
            assert_eq!(root.parent(), Some(temp.as_path()));
            assert_eq!(profile, root.join("profile"));
            assert_eq!(
                root.file_name().and_then(|name| name.to_str()),
                Some(nonce.as_str())
            );
            assert_eq!(
                fs::read(root.join("parent-proof")).unwrap(),
                nonce.as_bytes()
            );
            let cancelled = AtomicBool::new(false);
            let held = acquire(&root, "synthetic-owner", &cancelled).unwrap();
            save(&held, b"synthetic partial");
            let ready = AudioStaging::try_ready(&root).unwrap().unwrap();
            fs::write(ready.path(), b"child ready audio").unwrap();
            let file = File::open(ready.path()).unwrap();
            fs::write(root.join("child-ready"), b"held").unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            assert!(!cancelled.load(Ordering::Relaxed));
            drop(file);
            drop(ready);
            drop(held);
            panic!("parent did not terminate fixture child");
        }
        struct ChildGuard {
            child: Child,
            reaped: bool,
        }
        impl ChildGuard {
            fn running(&mut self) -> bool {
                if self.child.try_wait().unwrap().is_some() {
                    self.reaped = true;
                    false
                } else {
                    true
                }
            }
        }
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                if !self.reaped {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                }
            }
        }
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        fs::create_dir(&profile).unwrap();
        let nonce = root.path().file_name().unwrap().to_str().unwrap();
        fs::write(root.path().join("parent-proof"), nonce.as_bytes()).unwrap();
        let mut child = ChildGuard {
            child: Command::new(std::env::current_exe().unwrap())
                .args([TEST, "--exact", "--nocapture"])
                .env(CHILD, root.path())
                .env(NONCE, nonce)
                .env("MEDIADEKA_PROFILE_DIR", &profile)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
            reaped: false,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !root.path().join("child-ready").exists() {
            assert!(child.running(), "fixture child exited before acquiring");
            assert!(Instant::now() < deadline, "fixture child did not acquire");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(child.running());
        let cancelled = AtomicBool::new(false);
        let key = format!("{:x}", Sha256::digest("synthetic-owner"));
        let claim = root
            .path()
            .join("checkpoint-v2")
            .join("claims")
            .join(format!("{key}.lock"));
        let part = root
            .path()
            .join("checkpoint-v2")
            .join("0")
            .join("audio.part");
        assert!(claim.exists());
        assert!(claim_transfer(&claim).is_err());
        assert!(acquire(root.path(), "synthetic-owner", &cancelled).is_err());
        let other = acquire(root.path(), "unrelated-owner", &cancelled).unwrap();
        assert_ne!(slot(&other).part, part);
        let ready_path = root.path().join("ready-v1").join("0.ready");
        let held: Vec<_> = (1..8)
            .map(|_| {
                let ready = AudioStaging::try_ready(root.path()).unwrap().unwrap();
                fs::write(ready.path(), b"parent ready audio").unwrap();
                ready
            })
            .collect();
        assert!(AudioStaging::try_ready(root.path()).unwrap().is_none());
        assert_eq!(fs::read(&ready_path).unwrap(), b"child ready audio");
        assert!(child.running());
        child.child.kill().unwrap();
        let status = child.child.wait().unwrap();
        child.reaped = true;
        assert!(!status.success());
        let reclaimed = AudioStaging::try_ready(root.path()).unwrap().unwrap();
        assert_eq!(reclaimed.path(), ready_path);
        assert!(!ready_path.exists());
        for ready in &held {
            assert_eq!(fs::read(ready.path()).unwrap(), b"parent ready audio");
        }
        assert!(claim.exists());
        let released_claim = claim_transfer(&claim).unwrap();
        drop(released_claim);
        let resumed = acquire(root.path(), "synthetic-owner", &cancelled).unwrap();
        assert_eq!(slot(&resumed).part, part);
        assert_eq!(
            fs::read(&slot(&resumed).part).unwrap(),
            b"synthetic partial"
        );
        assert_eq!(fs::read(&slot(&resumed).state).unwrap(), b"checkpoint");
        assert_eq!(
            fs::read(slot(&resumed).part.with_file_name("owner")).unwrap(),
            key.as_bytes()
        );
        drop(resumed);
        assert!(!claim.exists());
        drop(other);
    }

    #[test]
    fn reopens_a_retained_key_without_reassigning_an_active_slot() {
        let profile = tempfile::tempdir().unwrap();
        let store = crate::storage::Store::open(profile.path()).unwrap();
        let directory = store.sound_partial_directory().unwrap();
        let cancelled = AtomicBool::new(false);
        let held = acquire_with_limit(&directory, "first", &cancelled, 2).unwrap();
        save(&held, b"held");
        age(&held, UNIX_EPOCH);
        let idle = acquire_with_limit(&directory, "second", &cancelled, 2).unwrap();
        save(&idle, b"idle");
        assert!(
            acquire_with_limit(&directory, "third", &cancelled, 2)
                .unwrap()
                .slot
                .is_none()
        );

        let reopened = crate::storage::Store::open(profile.path()).unwrap();
        let reopened = reopened.sound_partial_directory().unwrap();
        assert!(acquire_with_limit(&reopened, "first", &cancelled, 2).is_err());
        let idle_path = slot(&idle).part.clone();
        drop(idle);
        let resumed = acquire_with_limit(&reopened, "second", &cancelled, 2).unwrap();
        assert_eq!(slot(&resumed).part, idle_path);
        assert_eq!(fs::read(&slot(&resumed).part).unwrap(), b"idle");
        drop(resumed);

        let next = acquire_with_limit(&reopened, "third", &cancelled, 2).unwrap();
        assert_eq!(slot(&next).part, idle_path);
        assert!(!slot(&next).part.exists() && !slot(&next).state.exists());
        assert_eq!(fs::read(&slot(&held).part).unwrap(), b"held");
        assert_eq!(fs::read(&slot(&held).state).unwrap(), b"checkpoint");
        let held_path = slot(&held).part.clone();
        drop(held);
        let expired = acquire_with_limit(&reopened, "first", &cancelled, 2).unwrap();
        assert_eq!(slot(&expired).part, held_path);
        assert!(!slot(&expired).part.exists() && !slot(&expired).state.exists());
    }

    #[test]
    fn evicts_only_the_oldest_idle_checkpoint_at_capacity() {
        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let open = |key| acquire_with_limit(directory.path(), key, &cancelled, 2).unwrap();
        let first = open("first");
        let second = open("second");
        save(&first, b"first");
        save(&second, b"second");
        age(&first, SystemTime::now() - Duration::from_secs(60));
        let first_path = slot(&first).part.clone();
        let second_path = slot(&second).part.clone();
        drop(first);
        drop(second);

        let next = open("third");
        assert_eq!(slot(&next).part, first_path);
        assert!(!slot(&next).part.exists() && !slot(&next).state.exists());
        assert_eq!(fs::read(second_path).unwrap(), b"second");
    }

    #[test]
    fn the_next_admission_reaps_a_key_released_while_admission_was_held() {
        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let open = |key| acquire_with_limit(directory.path(), key, &cancelled, 1).unwrap();
        let first = open("first");
        let active = open("active");
        let first_path = first._key.path.clone();
        let active_path = active._key.path.clone();
        let admission = claim_transfer(&first._key.admission).unwrap();
        drop(first);
        assert!(first_path.exists());
        drop(admission);

        let next = open("next");
        assert!(!first_path.exists());
        assert!(active_path.exists());
        drop(next);
        drop(active);
        assert!(!active_path.exists());
        assert_eq!(
            fs::read_dir(active_path.parent().unwrap()).unwrap().count(),
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn failed_windows_unlink_cannot_reassign_the_slot() {
        use std::os::windows::fs::OpenOptionsExt;

        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let open = |key| acquire_with_limit(directory.path(), key, &cancelled, 1);
        let retained = open("first").unwrap();
        save(&retained, b"held");
        let blocking = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&slot(&retained).part)
            .unwrap();
        let state = slot(&retained).state.clone();
        drop(retained);

        assert!(open("second").unwrap().slot.is_none());
        assert_eq!(blocking.metadata().unwrap().len(), 4);
        assert_eq!(fs::read(state).unwrap(), b"checkpoint");
        drop(blocking);
        let next = open("second").unwrap();
        assert!(!slot(&next).part.exists() && !slot(&next).state.exists());
    }
}
