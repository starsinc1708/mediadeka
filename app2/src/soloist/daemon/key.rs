use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use super::{Installed, POLL, check, failed, hidden};

pub(in crate::soloist) struct LaunchKey(PathBuf);

impl Drop for LaunchKey {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Store the API key through the daemon's stdin helper instead of the command
/// line, which is visible to other processes and diagnostic tools.
pub(in crate::soloist) fn prepare_key(
    installed: &Installed,
    data: &Path,
    key: &str,
    cancelled: &AtomicBool,
) -> Result<LaunchKey, String> {
    check(cancelled)?;
    let credentials = data.join("credentials");
    fs::create_dir_all(&credentials).map_err(failed)?;
    let path = credentials.join("api_key");
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }
    let cleanup = LaunchKey(path);
    let mut child = hidden(&installed.executable)
        .arg("setup-api-key")
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let written = writeln!(child.stdin.take().expect("piped Soloist input"), "{key}");
    let deadline = Instant::now() + Duration::from_secs(8);
    let checked = (|| {
        written.map_err(failed)?;
        loop {
            check(cancelled)?;
            if let Some(status) = child.try_wait().map_err(failed)? {
                if !status.success() {
                    return Err("Spotify Soloist не сохранил ключ для запуска.".into());
                }
                restrict_key(&cleanup.0).map_err(failed)?;
                return Ok(cleanup);
            }
            if Instant::now() >= deadline {
                return Err("Spotify Soloist не подтвердил подготовку ключа вовремя.".into());
            }
            thread::sleep(POLL);
        }
    })();
    if checked.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_file(data.join("credentials/api_key"));
    }
    checked
}

#[cfg(unix)]
fn restrict_key(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict_key(_: &Path) -> io::Result<()> {
    // The profile directory already carries the user's local ACL on Windows.
    Ok(())
}
