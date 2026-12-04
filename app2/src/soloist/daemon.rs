use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};

#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use crate::playback::probe_managed_soloist;

use super::install::{Installed, hidden};
mod key;

pub(crate) const DEVICE_NAME: &str = "Mediadeka Soloist";
const START_TIMEOUT: Duration = Duration::from_secs(18);
const POLL: Duration = Duration::from_millis(120);
const LOCAL_ADDRESS: &str = "127.0.0.1:0";

static RUNNING: LazyLock<Mutex<HashMap<PathBuf, Weak<Running>>>> = LazyLock::new(Mutex::default);

#[derive(Clone)]
pub(crate) struct Daemon(Arc<Running>);

#[derive(Clone)]
pub(crate) struct OwnedPlayback {
    daemon: Weak<Running>,
    exited: Arc<AtomicBool>,
}

struct Running {
    endpoint: SocketAddr,
    owned: Mutex<Option<OwnedDaemon>>,
}

struct OwnedDaemon {
    child: Child,
    exited: Arc<AtomicBool>,
    #[cfg(windows)]
    _job: Job,
    _lease: File,
}

impl Drop for OwnedDaemon {
    fn drop(&mut self) {
        // Terminate only the Child we started, before releasing its profile lease.
        let _ = self.stop_and_wait();
    }
}

impl OwnedDaemon {
    fn observed_exit(&mut self) -> io::Result<bool> {
        if self.exited.load(Ordering::Acquire) || self.child.try_wait()?.is_some() {
            self.exited.store(true, Ordering::Release);
            return Ok(true);
        }
        Ok(false)
    }

    fn stop_and_wait(&mut self) -> io::Result<()> {
        if !self.observed_exit()? {
            if let Err(error) = self.child.kill()
                && !self.observed_exit()?
            {
                return Err(error);
            }
            self.child.wait()?;
            self.exited.store(true, Ordering::Release);
        }
        Ok(())
    }
}

impl OwnedPlayback {
    pub(crate) fn observed_exit(&self) -> bool {
        if self.exited.load(Ordering::Acquire) {
            return true;
        }
        let Some(daemon) = self.daemon.upgrade() else {
            return false;
        };
        let Ok(mut owned) = daemon.owned.lock() else {
            return false;
        };
        owned.as_mut().is_some_and(|runtime| {
            Arc::ptr_eq(&runtime.exited, &self.exited)
                && runtime.observed_exit().is_ok_and(|exited| exited)
        })
    }

    pub(crate) fn stop_and_wait(&self) -> Result<(), String> {
        if !self.observed_exit()
            && let Some(daemon) = self.daemon.upgrade()
        {
            let mut owned = daemon.owned.lock().map_err(failed)?;
            if let Some(runtime) = owned.as_mut()
                && Arc::ptr_eq(&runtime.exited, &self.exited)
            {
                runtime.stop_and_wait().map_err(failed)?;
                owned.take();
            }
        }
        if self.observed_exit() {
            Ok(())
        } else {
            Err(crate::tr!("soloist.playback-connection-lost").into())
        }
    }
}

impl Daemon {
    pub(crate) fn start(
        installed: &Installed,
        data: &Path,
        cache: &Path,
        key: &str,
        cancelled: &AtomicBool,
    ) -> Result<Self, String> {
        check(cancelled)?;
        fs::create_dir_all(data).map_err(failed)?;
        fs::create_dir_all(cache).map_err(failed)?;
        let canonical = fs::canonicalize(data).map_err(failed)?;
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            check(cancelled)?;
            if let Some(existing) = registered(&canonical)? {
                if probe_managed_soloist(existing.endpoint, cancelled) == Ok(true) {
                    return Ok(Self(existing));
                }
                let mut owned = existing.owned.lock().map_err(failed)?;
                if owned
                    .as_mut()
                    .is_some_and(|runtime| runtime.observed_exit().is_ok_and(|exited| exited))
                {
                    owned.take();
                }
            }
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(data.join("mediadeka-daemon.lock"))
                .map_err(failed)?;
            match file.try_lock() {
                Ok(()) => {
                    check(cancelled)?;
                    for file in ["ws.addr", "ws.port"] {
                        match fs::remove_file(data.join(file)) {
                            Ok(()) => {}
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => return Err(failed(error)),
                        }
                    }
                    let _key = key::prepare_key(installed, data, key, cancelled)?;
                    let child = command(installed, data, cache, key)
                        .args([
                            "--cache-size",
                            "256",
                            "--initial-volume",
                            "0",
                            "--ws",
                            LOCAL_ADDRESS,
                        ])
                        .spawn()
                        .map_err(failed)?;
                    #[cfg(windows)]
                    let mut child = child;
                    #[cfg(windows)]
                    let job = match Job::attach(&child) {
                        Ok(job) => job,
                        Err(error) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(failed(error));
                        }
                    };
                    let mut owned = OwnedDaemon {
                        child,
                        exited: Arc::default(),
                        #[cfg(windows)]
                        _job: job,
                        _lease: file,
                    };
                    let endpoint = await_ready(&mut owned.child, data, deadline, cancelled)?;
                    return shared(&canonical, endpoint, Some(owned));
                }
                Err(TryLockError::WouldBlock) => {
                    if let Some(endpoint) = authenticated(data, cancelled) {
                        if let Some(existing) = registered(&canonical)? {
                            return Ok(Self(existing));
                        }
                        return shared(&canonical, endpoint, None);
                    }
                }
                Err(TryLockError::Error(error)) => return Err(failed(error)),
            }
            if Instant::now() >= deadline {
                return Err(crate::tr!("soloist.daemon-sign-in-unconfirmed").into());
            }
            thread::sleep(POLL);
        }
    }

    pub(crate) fn endpoint(&self) -> SocketAddr {
        self.0.endpoint
    }

    pub(crate) fn playback_owner(&self) -> Option<OwnedPlayback> {
        let owned = self.0.owned.lock().ok()?;
        Some(OwnedPlayback {
            daemon: Arc::downgrade(&self.0),
            exited: Arc::clone(&owned.as_ref()?.exited),
        })
    }
}

fn await_ready(
    child: &mut Child,
    data: &Path,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<SocketAddr, String> {
    loop {
        check(cancelled)?;
        if let Some(status) = child.try_wait().map_err(failed)? {
            return Err(if status.code() == Some(10) {
                crate::tr!("soloist.build-expired").into()
            } else {
                crate::trf!(
                    "soloist.daemon-exited-early",
                    code = status.code().unwrap_or_default()
                )
            });
        }
        if let Some(endpoint) = authenticated(data, cancelled) {
            return Ok(endpoint);
        }
        if Instant::now() >= deadline {
            return Err(crate::tr!("soloist.daemon-sign-in-unconfirmed").into());
        }
        thread::sleep(POLL);
    }
}

fn registered(data: &Path) -> Result<Option<Arc<Running>>, String> {
    Ok(RUNNING
        .lock()
        .map_err(failed)?
        .get(data)
        .and_then(Weak::upgrade))
}

fn shared(data: &Path, endpoint: SocketAddr, owner: Option<OwnedDaemon>) -> Result<Daemon, String> {
    let mut registered = RUNNING.lock().map_err(failed)?;
    if owner.is_none()
        && let Some(existing) = registered.get(data).and_then(Weak::upgrade)
        && existing.endpoint == endpoint
    {
        return Ok(Daemon(existing));
    }
    registered.retain(|_, handle| handle.strong_count() > 0);
    let running = Arc::new(Running {
        endpoint,
        owned: Mutex::new(owner),
    });
    registered.insert(data.to_owned(), Arc::downgrade(&running));
    Ok(Daemon(running))
}

fn authenticated(data: &Path, cancelled: &AtomicBool) -> Option<SocketAddr> {
    let endpoint = endpoint(data).ok()?;
    (probe_managed_soloist(endpoint, cancelled) == Ok(true)).then_some(endpoint)
}

fn endpoint(data: &Path) -> Result<SocketAddr, String> {
    let address = fs::read_to_string(data.join("ws.addr")).map_err(failed)?;
    let address = address.trim().parse::<IpAddr>().map_err(failed)?;
    let port = fs::read_to_string(data.join("ws.port")).map_err(failed)?;
    let port = port.trim().parse::<u16>().map_err(failed)?;
    if !address.is_loopback() || port == 0 {
        return Err(crate::tr!("soloist.daemon-address-missing").into());
    }
    Ok(SocketAddr::new(address, port))
}

pub(crate) fn command(installed: &Installed, data: &Path, cache: &Path, _key: &str) -> Command {
    let mut command = hidden(&installed.executable);
    command
        .current_dir(data)
        .args(["--device-name", DEVICE_NAME])
        .arg("--data-dir")
        .arg(data)
        .arg("--cache-dir")
        .arg(cache)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub(super) use key::prepare_key;

#[cfg(windows)]
pub(crate) struct Job {
    handle: OwnedHandle,
}

#[cfg(windows)]
impl Job {
    pub(crate) fn attach(child: &Child) -> io::Result<Self> {
        // Create an unnamed job without security attributes. The returned
        // handle transfers to OwnedHandle before any fallible setup call.
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self {
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // The structure stays live for SetInformationJobObject and child
        // supplies its original process handle, never a reused PID.
        let set = unsafe {
            SetInformationJobObject(
                job.handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                ptr::from_ref(&limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { AssignProcessToJobObject(job.handle.as_raw_handle(), child.as_raw_handle()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

fn check(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        Err(crate::tr!("soloist.daemon-start-cancelled").into())
    } else {
        Ok(())
    }
}

fn failed(error: impl std::fmt::Display) -> String {
    crate::trf!("soloist.daemon-start-failed", error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_endpoint_does_not_authorize_process_termination() {
        let data = tempfile::tempdir().unwrap();
        let daemon = shared(data.path(), "127.0.0.1:1234".parse().unwrap(), None).unwrap();
        assert!(daemon.playback_owner().is_none());
        let unverified = OwnedPlayback {
            daemon: Arc::downgrade(&daemon.0),
            exited: Arc::default(),
        };
        drop(daemon);
        assert!(unverified.stop_and_wait().is_err());
    }

    #[test]
    fn owned_child_exit_stays_verified_after_discarding_the_handle() {
        let test_child = "MEDIADEKA_SOLOIST_OWNERSHIP_TEST_CHILD";
        if std::env::var_os(test_child).is_some() {
            thread::sleep(Duration::from_secs(30));
            return;
        }
        let data = tempfile::tempdir().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let mut command = hidden(&std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                &format!("{module}::owned_child_exit_stays_verified_after_discarding_the_handle"),
            ])
            .env(test_child, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn().unwrap();
        #[cfg(windows)]
        let job = Job::attach(&child).unwrap();
        let daemon = shared(
            data.path(),
            "127.0.0.1:1234".parse().unwrap(),
            Some(OwnedDaemon {
                child,
                exited: Arc::default(),
                #[cfg(windows)]
                _job: job,
                _lease: File::create(data.path().join("test.lock")).unwrap(),
            }),
        )
        .unwrap();
        let owned = daemon.playback_owner().unwrap();
        assert!(!owned.observed_exit());
        owned.stop_and_wait().unwrap();
        drop(daemon);
        assert!(owned.observed_exit());
        owned.stop_and_wait().unwrap();
    }

    #[test]
    fn accepts_only_loopback_endpoint_files() {
        let data = tempfile::tempdir().unwrap();
        fs::write(data.path().join("ws.port"), "1234\n").unwrap();
        fs::write(data.path().join("ws.addr"), "192.0.2.1").unwrap();
        assert!(endpoint(data.path()).is_err());
        fs::write(data.path().join("ws.addr"), "127.0.0.1").unwrap();
        assert_eq!(endpoint(data.path()).unwrap().to_string(), "127.0.0.1:1234");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "runs a genuine Soloist in an empty Windows account directory"]
    fn live_windows_daemon_rejects_unpaired_profile_and_releases_lock() {
        let root = PathBuf::from(std::env::var_os("MEDIADEKA_SOLOIST_TEST_INSTALL_DIR").unwrap());
        let installed = crate::soloist::install::inspect(&root).unwrap().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let data = profile.path().join("data");
        let cache = profile.path().join("cache");
        let cancelled = AtomicBool::new(false);
        let result = Daemon::start(
            &installed,
            &data,
            &cache,
            "mediadeka-diagnostic-no-key",
            &cancelled,
        );
        let error = result.err().expect("empty profile cannot authenticate");
        assert!(error.contains("вход"), "{error}");
        if let Ok(endpoint) = endpoint(&data) {
            assert!(
                std::net::TcpStream::connect_timeout(&endpoint, Duration::from_millis(500))
                    .is_err()
            );
        }
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .open(data.join("mediadeka-daemon.lock"))
            .unwrap();
        lease.try_lock().expect("managed daemon released its lock");
        println!(
            "Unpaired native Soloist {}: {error} Process and profile lease closed.",
            installed.version
        );
    }
}
