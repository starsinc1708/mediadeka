use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::fs::OpenOptionsExt,
    thread,
    time::{Duration, Instant},
};

use crate::profile;

const LOCK_TIMEOUT: Duration = Duration::from_secs(3);
const LOCK_RETRY_DELAY: Duration = Duration::from_millis(10);

pub(super) fn guard() -> io::Result<File> {
    let standard_profile = profile::directory_with(|name| {
        if name == profile::OVERRIDE {
            None
        } else {
            env::var_os(name)
        }
    })
    .ok_or_else(|| io::Error::other("Недоступна папка профиля Mediadeka."))?;
    let directory = standard_profile.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Недоступна папка профиля Mediadeka.",
        )
    })?;
    // The system keyring is shared across isolated SQLite profiles.
    fs::create_dir_all(directory)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("app2-vault.lock"))?;
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Хранилище данных входа занято.",
                ));
            }
            Err(TryLockError::WouldBlock) => thread::sleep(LOCK_RETRY_DELAY),
        }
    }
}
