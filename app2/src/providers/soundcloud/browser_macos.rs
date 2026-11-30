mod view;

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use gpui::App;

use crate::providers::{
    ErrorKind, ProviderError,
    transport::{LOGIN_TIMEOUT, check_cancelled},
};

const PROFILE_DIRECTORY: &str = "SoundCloudSignIn";
const STORE_ID_FILE: &str = "macos-website-data-store";
const PENDING_ID_FILE: &str = "macos-website-data-store-pending";
const PROFILE_LOCK_TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);
const STORAGE_TIMEOUT: Duration = Duration::from_secs(20);

type StoreId = [u8; 16];
type Response = Result<Option<String>, ProviderError>;
static DISPATCH: OnceLock<async_channel::Sender<Job>> = OnceLock::new();

enum Action {
    SignIn,
    Renew(String),
    Remove,
}

struct Job {
    id: StoreId,
    action: Action,
    cancelled: Arc<AtomicBool>,
    reply: mpsc::SyncSender<Response>,
    _lock: Arc<File>,
}

pub(crate) fn install(cx: &App) {
    let (dispatch, incoming) = async_channel::bounded::<Job>(8);
    if DISPATCH.set(dispatch).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        while let Ok(job) = incoming.recv().await {
            cx.spawn(async move |cx| {
                let result = view::run(job.id, job.action, &job.cancelled, cx).await;
                let _ = job.reply.send(result);
            })
            .detach();
        }
    })
    .detach();
}

pub(super) fn sign_in<T>(
    profile: &Path,
    _owner: isize,
    cancelled: &AtomicBool,
    confirm: impl FnOnce(String) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    check_cancelled(cancelled)?;
    let directory = profile_directory(profile)?;
    fs::create_dir_all(&directory).map_err(storage)?;
    let lock = profile_lock(&directory, cancelled)?;
    let active = directory.join(STORE_ID_FILE);
    let pending = directory.join(PENDING_ID_FILE);
    let previous = read_id(&active)?;
    clear_pending(&pending, previous, &lock, cancelled)?;
    let next = new_id()?;
    write_id(&pending, next)?;
    let mut browser_finished = false;
    let result = (|| {
        let token = dispatch(next, Action::SignIn, &lock, cancelled)?;
        browser_finished = true;
        let token = token.ok_or_else(|| unavailable("SoundCloud не подтвердил вход."))?;
        check_cancelled(cancelled)?;
        let account = confirm(token)?;
        check_cancelled(cancelled)?;
        write_id(&active, next)?;
        Ok(account)
    })();

    if result.is_ok() {
        let _ = fs::remove_file(pending);
        if let Some(previous) = previous {
            remove_unused(previous, &lock);
        }
    } else if browser_finished && remove_unused(next, &lock) {
        let _ = fs::remove_file(pending);
    }
    // On an aborted browser request the foreground task still owns its WebView. The pending
    // identifier lets the next operation finish cleanup even if the application exited meanwhile.
    result
}

pub(super) fn renew(profile: &Path, expired: &str, cancelled: &AtomicBool) -> Response {
    check_cancelled(cancelled)?;
    let directory = profile_directory(profile)?;
    if !directory.try_exists().map_err(storage)? {
        return Ok(None);
    }
    let lock = profile_lock(&directory, cancelled)?;
    let active = read_id(&directory.join(STORE_ID_FILE))?;
    clear_pending(&directory.join(PENDING_ID_FILE), active, &lock, cancelled)?;
    match active {
        Some(id) => dispatch(id, Action::Renew(expired.to_owned()), &lock, cancelled),
        None => Ok(None),
    }
}

pub(super) fn clear_browser_session(
    profile: &Path,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    check_cancelled(cancelled)?;
    let directory = profile_directory(profile)?;
    if !directory.try_exists().map_err(storage)? {
        return Ok(());
    }
    let lock = profile_lock(&directory, cancelled)?;
    let active_file = directory.join(STORE_ID_FILE);
    let active = read_id(&active_file)?;
    clear_pending(&directory.join(PENDING_ID_FILE), active, &lock, cancelled)?;
    if let Some(id) = active {
        dispatch(id, Action::Remove, &lock, cancelled)?;
        fs::remove_file(active_file).map_err(storage)?;
    }
    Ok(())
}

fn dispatch(id: StoreId, action: Action, lock: &Arc<File>, cancelled: &AtomicBool) -> Response {
    let browser = DISPATCH
        .get()
        .ok_or_else(|| unavailable("Браузер SoundCloud запускается из окна Mediadeka."))?;
    let timeout = if matches!(action, Action::SignIn) {
        LOGIN_TIMEOUT + STORAGE_TIMEOUT
    } else {
        STORAGE_TIMEOUT
    };
    let (reply, result) = mpsc::sync_channel(1);
    let stop = Arc::new(AtomicBool::new(false));
    browser
        .try_send(Job {
            id,
            action,
            cancelled: Arc::clone(&stop),
            reply,
            _lock: Arc::clone(lock),
        })
        .map_err(|_| unavailable("Окно входа SoundCloud занято. Повторите попытку."))?;
    let deadline = Instant::now() + timeout;
    loop {
        match result.recv_timeout(POLL) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(unavailable("Окно входа SoundCloud закрыто."));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancelled.load(Ordering::Acquire) {
            stop.store(true, Ordering::Release);
            return check_cancelled(cancelled).map(|()| None);
        }
        if Instant::now() >= deadline {
            stop.store(true, Ordering::Release);
            return Err(ProviderError::new(
                ErrorKind::Network,
                "SoundCloud не ответил вовремя.",
            ));
        }
    }
}

fn clear_pending(
    marker: &Path,
    active: Option<StoreId>,
    lock: &Arc<File>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if let Some(pending) = read_id(marker)? {
        if Some(pending) != active {
            dispatch(pending, Action::Remove, lock, cancelled)?;
        }
        fs::remove_file(marker).map_err(storage)?;
    }
    Ok(())
}

fn remove_unused(id: StoreId, lock: &Arc<File>) -> bool {
    let removed = dispatch(id, Action::Remove, lock, &AtomicBool::new(false)).is_ok();
    if !removed {
        eprintln!("Не удалось очистить отдельное хранилище браузера SoundCloud.");
    }
    removed
}

fn profile_directory(profile: &Path) -> Result<PathBuf, ProviderError> {
    std::path::absolute(profile.join(PROFILE_DIRECTORY)).map_err(storage)
}

fn profile_lock(directory: &Path, cancelled: &AtomicBool) -> Result<Arc<File>, ProviderError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("login.lock"))
        .map_err(storage)?;
    let deadline = Instant::now() + PROFILE_LOCK_TIMEOUT;
    loop {
        check_cancelled(cancelled)?;
        match file.try_lock() {
            Ok(()) => return Ok(Arc::new(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(POLL),
            Err(TryLockError::WouldBlock) => {
                return Err(unavailable(
                    "Окно входа SoundCloud уже использует этот профиль.",
                ));
            }
            Err(TryLockError::Error(error)) => return Err(storage(error)),
        }
    }
}

fn new_id() -> Result<StoreId, ProviderError> {
    let mut id = [0; 16];
    getrandom::fill(&mut id)
        .map_err(|_| unavailable("Не удалось создать профиль входа SoundCloud."))?;
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    Ok(id)
}

fn read_id(path: &Path) -> Result<Option<StoreId>, ProviderError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage(error)),
    };
    let mut bytes = Vec::new();
    file.take(17).read_to_end(&mut bytes).map_err(storage)?;
    bytes
        .try_into()
        .map(Some)
        .map_err(|_| unavailable("Повреждён идентификатор профиля браузера SoundCloud."))
}

fn write_id(path: &Path, id: StoreId) -> Result<(), ProviderError> {
    let directory = path
        .parent()
        .expect("profile id lives in the SoundCloud directory");
    let mut temp = tempfile::NamedTempFile::new_in(directory).map_err(storage)?;
    temp.write_all(&id).map_err(storage)?;
    temp.as_file().sync_all().map_err(storage)?;
    temp.persist(path).map_err(|error| storage(error.error))?;
    Ok(())
}

fn storage(_: io::Error) -> ProviderError {
    unavailable("Не удалось открыть хранилище входа SoundCloud для профиля Mediadeka.")
}

fn unavailable(message: &'static str) -> ProviderError {
    ProviderError::new(ErrorKind::Unavailable, message)
}
