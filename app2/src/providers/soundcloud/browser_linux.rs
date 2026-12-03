mod view;

use std::{
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, BufRead, BufReader, IsTerminal, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::localization::{self, Locale};
use crate::providers::{
    ErrorKind, ProviderError,
    transport::{LOGIN_TIMEOUT, check_cancelled, valid_token},
};

const HELPER: &str = "--soundcloud-browser-helper";
const HELPER_LANGUAGE: &str = "MEDIADEKA_SOUNDCLOUD_HELPER_LANGUAGE";
const BROWSER_DIRECTORY: &str = "SoundCloudSignIn/linux-webkit";
const ACTIVE_PROFILE: &str = "active-profile";
const SESSION_PREFIX: &str = "session-";
const IPC_LIMIT: u64 = 8192;
const POLL: Duration = Duration::from_millis(75);
const STORAGE_TIMEOUT: Duration = Duration::from_secs(10);
const RENEW_TIMEOUT: Duration = Duration::from_secs(25);

type Response = Result<Option<String>, ProviderError>;

#[derive(Deserialize, Serialize)]
enum Action {
    SignIn,
    Renew { expired: String },
}

#[derive(Deserialize, Serialize)]
struct Request {
    session: String,
    action: Action,
}

#[derive(Deserialize, Serialize)]
enum Reply {
    Session(Option<String>),
    Cancelled,
    Network,
    BrowserUnavailable,
}

pub(super) fn sign_in<T>(
    profile: &Path,
    _owner: isize,
    cancelled: &AtomicBool,
    confirm: impl FnOnce(String) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    check_cancelled(cancelled)?;
    let browser = profile_root(profile)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&browser)
        .map_err(storage)?;
    let directory = private_directory(&browser)?;
    let _lock = profile_lock(&directory, cancelled)?;
    let active = active_profile(&directory)?;
    remove_unused(&directory, active.as_deref())?;
    let next = tempfile::Builder::new()
        .prefix(SESSION_PREFIX)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&directory)
        .map_err(storage)?;
    let name = next
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_session_name(name))
        .ok_or_else(bad_profile)?;
    let token = dispatch(profile, name, Action::SignIn, cancelled)?
        .ok_or_else(|| unavailable(crate::tr!("provider.soundcloud.sign-in-unverified")))?;
    check_cancelled(cancelled)?;
    let account = confirm(token)?;
    check_cancelled(cancelled)?;
    let mut marker = tempfile::NamedTempFile::new_in(&directory).map_err(storage)?;
    marker.write_all(name.as_bytes()).map_err(storage)?;
    marker.as_file().sync_all().map_err(storage)?;
    marker
        .persist(directory.join(ACTIVE_PROFILE))
        .map_err(|error| storage(error.error))?;
    let _kept_profile = next.keep();
    if let Some(previous) = active {
        let _ = remove_session(&directory, &previous);
    }
    Ok(account)
}

pub(super) fn renew(profile: &Path, expired: &str, cancelled: &AtomicBool) -> Response {
    check_cancelled(cancelled)?;
    let root = profile_root(profile)?;
    if !root.try_exists().map_err(storage)? {
        return Ok(None);
    }
    let directory = private_directory(&root)?;
    let _lock = profile_lock(&directory, cancelled)?;
    let active = active_profile(&directory)?;
    remove_unused(&directory, active.as_deref())?;
    let Some(active) = active else {
        return Ok(None);
    };
    dispatch(
        profile,
        &active,
        Action::Renew {
            expired: expired.to_owned(),
        },
        cancelled,
    )
}

pub(super) fn clear_browser_session(
    profile: &Path,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    check_cancelled(cancelled)?;
    let root = profile_root(profile)?;
    if !root.try_exists().map_err(storage)? {
        return Ok(());
    }
    let directory = private_directory(&root)?;
    let _lock = profile_lock(&directory, cancelled)?;
    match fs::remove_file(directory.join(ACTIVE_PROFILE)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(storage(error)),
    }
    remove_unused(&directory, None)
}

fn dispatch(profile: &Path, session: &str, action: Action, cancelled: &AtomicBool) -> Response {
    let timeout = match action {
        Action::SignIn => LOGIN_TIMEOUT + STORAGE_TIMEOUT,
        Action::Renew { .. } => RENEW_TIMEOUT,
    };
    let executable = std::env::current_exe().map_err(storage)?;
    let request = Request {
        session: session.to_owned(),
        action,
    };
    let mut child = Command::new(executable)
        .arg(HELPER)
        .env("MEDIADEKA_PROFILE_DIR", profile)
        .env(HELPER_LANGUAGE, localization::active().code())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| browser_unavailable())?;
    let mut input = child.stdin.take().expect("piped browser input");
    let mut output = BufReader::new(child.stdout.take().expect("piped browser output"));
    let result = (|| {
        send_message(&mut input, &request).map_err(|_| browser_unavailable())?;
        let deadline = Instant::now() + timeout;
        loop {
            check_cancelled(cancelled)?;
            match child.try_wait().map_err(|_| browser_unavailable())? {
                Some(status) if status.success() => break,
                Some(_) => return Err(browser_unavailable()),
                None if Instant::now() >= deadline => return Err(network_timeout()),
                None => thread::sleep(POLL),
            }
        }
        match receive_message(&mut output).map_err(|_| browser_unavailable())? {
            Reply::Session(token) => {
                Ok(token.filter(|token| valid_token(token, super::TOKEN_LIMIT)))
            }
            Reply::Cancelled => Err(ProviderError::new(
                ErrorKind::Cancelled,
                crate::tr!("provider.soundcloud.window-closed"),
            )),
            Reply::Network => Err(network_timeout()),
            Reply::BrowserUnavailable => Err(browser_unavailable()),
        }
    })();
    // EOF cancels helper work even when Mediadeka exits without taking this branch.
    drop(input);
    if child.try_wait().ok().flatten().is_none() {
        let grace = Instant::now() + Duration::from_secs(1);
        while child.try_wait().ok().flatten().is_none() && Instant::now() < grace {
            thread::sleep(POLL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub(crate) fn run_helper() -> Result<(), String> {
    let locale = std::env::var(HELPER_LANGUAGE)
        .ok()
        .as_deref()
        .and_then(Locale::from_code)
        .unwrap_or_default();
    localization::activate(locale);
    let mut input = BufReader::new(io::stdin());
    let mut output = io::stdout();
    let ipc_error = || crate::tr!("provider.soundcloud.window-start-failed").to_owned();
    if io::stdin().is_terminal() || output.is_terminal() {
        return Err(ipc_error());
    }
    let request: Request = receive_message(&mut input).map_err(|_| ipc_error())?;
    if !valid_session_name(&request.session) {
        return Err(ipc_error());
    }
    let profile = crate::profile::directory().ok_or_else(ipc_error)?;
    let root = profile_root(&profile)
        .and_then(|root| private_directory(&root))
        .map_err(|_| ipc_error())?;
    let directory = private_directory(&root.join(request.session)).map_err(|_| ipc_error())?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let parent = Arc::clone(&cancelled);
    thread::spawn(move || {
        let _ = input.read(&mut [0]);
        parent.store(true, Ordering::Release);
    });
    let reply = match view::run(&directory, request.action, &cancelled) {
        Ok(token) => Reply::Session(token),
        Err(error) => match error.kind {
            ErrorKind::Cancelled => Reply::Cancelled,
            ErrorKind::Network => Reply::Network,
            _ => Reply::BrowserUnavailable,
        },
    };
    send_message(&mut output, &reply).map_err(|_| ipc_error())
}

fn send_message(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let data = serde_json::to_vec(value)?;
    if data.len() as u64 >= IPC_LIMIT {
        return Err(io::Error::other("browser message too large"));
    }
    output.write_all(&data)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn receive_message<T: DeserializeOwned>(input: &mut impl BufRead) -> io::Result<T> {
    let mut line = Vec::new();
    input.take(IPC_LIMIT).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::Error::other("incomplete browser message"));
    }
    Ok(serde_json::from_slice(&line)?)
}

fn profile_root(profile: &Path) -> Result<PathBuf, ProviderError> {
    std::path::absolute(profile.join(BROWSER_DIRECTORY)).map_err(storage)
}

fn private_directory(path: &Path) -> Result<PathBuf, ProviderError> {
    let metadata = path.symlink_metadata().map_err(storage)?;
    if !metadata.is_dir() {
        return Err(bad_profile());
    }
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(bad_profile());
    }
    path.canonicalize().map_err(storage)
}

fn profile_lock(directory: &Path, cancelled: &AtomicBool) -> Result<File, ProviderError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("login.lock"))
        .map_err(storage)?;
    let deadline = Instant::now() + STORAGE_TIMEOUT;
    loop {
        check_cancelled(cancelled)?;
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(POLL),
            Err(TryLockError::WouldBlock) => {
                return Err(unavailable(crate::tr!(
                    "provider.soundcloud.profile-already-in-use"
                )));
            }
            Err(TryLockError::Error(error)) => return Err(storage(error)),
        }
    }
}

fn active_profile(directory: &Path) -> Result<Option<String>, ProviderError> {
    let marker = match File::open(directory.join(ACTIVE_PROFILE)) {
        Ok(marker) => marker,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage(error)),
    };
    let mut value = String::new();
    marker
        .take(65)
        .read_to_string(&mut value)
        .map_err(storage)?;
    if valid_session_name(&value) {
        Ok(Some(value))
    } else {
        Err(bad_profile())
    }
}

fn valid_session_name(name: &str) -> bool {
    name.strip_prefix(SESSION_PREFIX).is_some_and(|suffix| {
        (6..=32).contains(&suffix.len()) && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

fn remove_unused(directory: &Path, keep: Option<&str>) -> Result<(), ProviderError> {
    for entry in fs::read_dir(directory).map_err(storage)? {
        let entry = entry.map_err(storage)?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && valid_session_name(name)
            && Some(name) != keep
        {
            remove_session(directory, name)?;
        }
    }
    Ok(())
}

fn remove_session(directory: &Path, name: &str) -> Result<(), ProviderError> {
    if !valid_session_name(name) {
        return Err(bad_profile());
    }
    let path = directory.join(name);
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path).map_err(storage),
        Ok(_) => fs::remove_file(path).map_err(storage),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(storage(error)),
    }
}

fn storage(_: io::Error) -> ProviderError {
    bad_profile()
}

fn bad_profile() -> ProviderError {
    unavailable(crate::tr!("provider.soundcloud.profile-store-unavailable"))
}

fn browser_unavailable() -> ProviderError {
    unavailable(crate::tr!("provider.soundcloud.webkitgtk-unavailable"))
}

fn network_timeout() -> ProviderError {
    ProviderError::new(
        ErrorKind::Network,
        crate::tr!("provider.soundcloud.timeout"),
    )
}

fn unavailable(message: &'static str) -> ProviderError {
    ProviderError::new(ErrorKind::Unavailable, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_cleanup_is_scoped_and_preserves_active_session() {
        let profile = tempfile::tempdir().unwrap();
        let other_profile = tempfile::tempdir().unwrap();
        let browser = profile_root(profile.path()).unwrap();
        fs::create_dir_all(&browser).unwrap();
        fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).unwrap();
        let active = "session-G00dp0";
        fs::create_dir(browser.join(active)).unwrap();
        fs::write(browser.join(ACTIVE_PROFILE), active).unwrap();
        fs::create_dir(browser.join("session-Aband0")).unwrap();
        std::os::unix::fs::symlink(other_profile.path(), browser.join("session-Link01")).unwrap();
        fs::write(other_profile.path().join("unrelated"), b"keep").unwrap();

        assert_eq!(active_profile(&browser).unwrap().as_deref(), Some(active));
        remove_unused(&browser, Some(active)).unwrap();
        assert!(browser.join(active).exists());
        assert!(!browser.join("session-Aband0").exists());
        assert!(!browser.join("session-Link01").exists());
        assert!(other_profile.path().join("unrelated").exists());
        assert!(remove_session(&browser, "../outside").is_err());

        clear_browser_session(profile.path(), &AtomicBool::new(false)).unwrap();
        assert!(!browser.join(active).exists());
        assert_eq!(active_profile(&browser).unwrap(), None);
        assert!(other_profile.path().join("unrelated").exists());
    }

    #[test]
    fn helper_messages_are_bounded_and_framed() {
        let mut bytes = Vec::new();
        send_message(&mut bytes, &Reply::Cancelled).unwrap();
        assert!(matches!(
            receive_message(&mut bytes.as_slice()),
            Ok(Reply::Cancelled)
        ));
        bytes.pop();
        assert!(receive_message::<Reply>(&mut bytes.as_slice()).is_err());
        let oversized = Reply::Session(Some("a".repeat(IPC_LIMIT as usize)));
        assert!(send_message(&mut Vec::new(), &oversized).is_err());
    }
}
