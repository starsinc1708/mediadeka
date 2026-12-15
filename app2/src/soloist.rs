//! Installation, verified pairing and lifetime of the Soloist process owned by Mediadeka.

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod daemon;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod install;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) mod pairing;

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use std::{path::Path, sync::Mutex};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use crate::storage::Store;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Readiness {
    Missing,
    Installed {
        version: String,
        detail: Option<String>,
    },
    Ready {
        version: String,
    },
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) use pairing::PairProgress;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) enum PairProgress {
    Starting,
    Waiting { port: u16 },
    Verifying,
}

fn setup_cancelled() -> &'static str {
    crate::tr!("soloist.setup-cancelled")
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
static RUNNING: Mutex<ManagedProcess> = Mutex::new(ManagedProcess {
    running: None,
    stopping: false,
});

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
struct ManagedProcess {
    running: Option<Running>,
    stopping: bool,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
struct Running {
    data: PathBuf,
    daemon: daemon::Daemon,
}

#[derive(Clone)]
pub(crate) struct PlaybackSession {
    pub endpoint: SocketAddr,
    pub data: PathBuf,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    owner: Option<daemon::OwnedPlayback>,
}

impl PlaybackSession {
    #[cfg(all(test, windows, feature = "capture"))]
    pub(crate) fn owned_by_current_process(&self) -> bool {
        self.owner.is_some() && !self.owned_exited()
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    fn managed(data: PathBuf, daemon: &daemon::Daemon) -> Self {
        Self {
            endpoint: daemon.endpoint(),
            data,
            owner: daemon.playback_owner(),
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn unowned(endpoint: SocketAddr, data: PathBuf) -> Self {
        Self {
            endpoint,
            data,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            owner: None,
        }
    }

    pub(crate) fn owned_exited(&self) -> bool {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let Some(owner) = &self.owner {
            return owner.observed_exit();
        }
        false
    }

    pub(crate) fn stop_owned(&self) -> Result<bool, String> {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let Some(owner) = &self.owner {
            owner.stop_and_wait()?;
            return Ok(true);
        }
        Ok(false)
    }
}

pub(crate) struct Lifetime;

impl Drop for Lifetime {
    fn drop(&mut self) {
        shutdown();
    }
}

pub(crate) fn shutdown() {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let daemon = {
            let mut process = RUNNING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            process.stopping = true;
            process.running.take()
        };
        drop(daemon);
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn root() -> Result<PathBuf, String> {
    let base = Store::profile_directory().map_err(|error| error.to_string())?;
    std::path::absolute(base.join("soloist")).map_err(|error| error.to_string())
}

#[cfg(all(windows, feature = "capture"))]
pub(crate) fn seed_soloist_startup_capture(profile: &Path) -> std::io::Result<()> {
    let installed = profile.join("soloist");
    install::inspect(&installed)
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(crate::tr!("soloist.fixture-installation-missing")))?;
    let account = Store::open(profile)
        .and_then(|store| store.preferred_account(crate::providers::ProviderId::Spotify))
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(crate::tr!("soloist.fixture-account-missing")))?;
    pairing::seed_stale_pairing(&installed, &account.profile.id).map_err(std::io::Error::other)?;
    Ok(())
}

pub(crate) fn refresh(account: Option<&str>, cancelled: &AtomicBool) -> Result<Readiness, String> {
    check_cancelled(cancelled)?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let root = root()?;
        if !root.is_dir() {
            return Ok(Readiness::Missing);
        }
        let account = match account {
            Some(account) => Some(account.to_owned()),
            None => Store::open_default()
                .and_then(|store| store.preferred_account(crate::providers::ProviderId::Spotify))
                .map_err(|error| error.to_string())?
                .map(|account| account.profile.id),
        };
        readiness_at(&root, account.as_deref(), cancelled)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = account;
        Ok(Readiness::Missing)
    }
}

pub(crate) fn install_for_profile(
    account: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Readiness, String> {
    check_cancelled(cancelled)?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let root = root()?;
        install::install(&root, cancelled)?;
        readiness_at(&root, account, cancelled)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = account;
        Err(crate::tr!("soloist.system-unavailable").into())
    }
}

pub(crate) fn pair_for_profile(
    account: &str,
    key: String,
    cancelled: &AtomicBool,
    progress: impl Fn(PairProgress),
) -> Result<Readiness, String> {
    check_cancelled(cancelled)?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let root = root()?;
        let installed =
            install::inspect(&root)?.ok_or(crate::tr!("soloist.installation-required"))?;
        let (pairing, runtime) =
            pairing::pair(&root, &installed, account, key, cancelled, progress)?;
        keep(pairing.data, runtime)?;
        Ok(Readiness::Ready {
            version: installed.version,
        })
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (account, key, progress);
        Err(crate::tr!("soloist.system-unavailable").into())
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn readiness_at(
    root: &Path,
    account: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Readiness, String> {
    let Some(installed) = install::inspect(root)? else {
        return Ok(Readiness::Missing);
    };
    let pairing = pairing::Pairing::configured(root);
    let detail = match (account, pairing) {
        (Some(account), Ok(Some(paired))) => {
            match connect(&installed, paired, account, cancelled) {
                Ok(_) => {
                    return Ok(Readiness::Ready {
                        version: installed.version,
                    });
                }
                Err(error) => Some(error),
            }
        }
        (_, Err(error)) => Some(error),
        _ => None,
    };
    check_cancelled(cancelled)?;
    Ok(Readiness::Installed {
        version: installed.version,
        detail,
    })
}

pub(crate) fn playback_session(
    account: &str,
    cancelled: &AtomicBool,
) -> Result<Option<PlaybackSession>, String> {
    use crate::telemetry::diagnostics;

    let trace = diagnostics::transport_operation("spotify", "soloist", "playback_session");
    let result = resolve_playback_session(account, cancelled);
    if let Some(trace) = trace {
        let error = match &result {
            Ok(Some(_)) => None,
            _ if cancelled.load(Ordering::Relaxed) => Some("cancelled"),
            _ => Some("unavailable"),
        };
        trace.operation_result(0, error);
    }
    result
}

fn resolve_playback_session(
    account: &str,
    cancelled: &AtomicBool,
) -> Result<Option<PlaybackSession>, String> {
    check_cancelled(cancelled)?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let root = root()?;
        let pairing = pairing::Pairing::configured(&root);
        if let Ok(Some(pair)) = &pairing
            && let Some(session) = reuse(pair, account, cancelled, true)?
        {
            return Ok(Some(session));
        }
        let Some(installed) = install::inspect(&root)? else {
            return Ok(None);
        };
        let pair = pairing?.ok_or(crate::tr!("soloist.pairing-required"))?;
        connect(&installed, pair, account, cancelled).map(Some)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = account;
        Ok(None)
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) fn warm_playback_session(
    account: &str,
    cancelled: &AtomicBool,
) -> Result<Option<PlaybackSession>, String> {
    check_cancelled(cancelled)?;
    let Some(pair) = pairing::Pairing::configured(&root()?)? else {
        return Ok(None);
    };
    reuse(&pair, account, cancelled, false)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn connect(
    installed: &install::Installed,
    pair: pairing::Pairing,
    account: &str,
    cancelled: &AtomicBool,
) -> Result<PlaybackSession, String> {
    validate_account(&pair, account)?;
    let key = pair.key()?;
    let daemon = daemon::Daemon::start(installed, &pair.data, &pair.cache, &key, cancelled)?;
    let session = PlaybackSession::managed(pair.data.clone(), &daemon);
    check_cancelled(cancelled)?;
    keep(pair.data, daemon)?;
    Ok(session)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn validate_account(pair: &pairing::Pairing, account: &str) -> Result<(), String> {
    if pair.account.to_lowercase() != account.to_lowercase() {
        return Err(crate::tr!("soloist.wrong-account").into());
    }
    pairing::check_paired_account(&pair.data, account).map_err(|error| error.message().to_owned())
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn reuse(
    pair: &pairing::Pairing,
    account: &str,
    cancelled: &AtomicBool,
    remove_stale: bool,
) -> Result<Option<PlaybackSession>, String> {
    let existing = RUNNING
        .lock()
        .map_err(|_| connection_save_failed())?
        .running
        .as_ref()
        .filter(|running| running.data == pair.data)
        .map(|running| running.daemon.clone());
    let Some(existing) = existing else {
        return Ok(None);
    };
    validate_account(pair, account)?;
    let endpoint = existing.endpoint();
    if crate::playback::probe_managed_soloist(endpoint, cancelled) == Ok(true) {
        return Ok(Some(PlaybackSession::managed(pair.data.clone(), &existing)));
    }
    check_cancelled(cancelled)?;
    if !remove_stale {
        return Ok(None);
    }
    let stale = {
        let mut process = RUNNING.lock().map_err(|_| connection_save_failed())?;
        if process.running.as_ref().is_some_and(|running| {
            running.data == pair.data && running.daemon.endpoint() == endpoint
        }) {
            process.running.take()
        } else {
            None
        }
    };
    drop(stale);
    Ok(None)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn connection_save_failed() -> &'static str {
    crate::tr!("soloist.connection-save-failed")
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn keep(data: PathBuf, daemon: daemon::Daemon) -> Result<(), String> {
    let previous = {
        let mut process = RUNNING.lock().map_err(|_| connection_save_failed())?;
        if process.stopping {
            return Err(setup_cancelled().into());
        }
        process.running.replace(Running { data, daemon })
    };
    drop(previous);
    Ok(())
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Relaxed) {
        Err(setup_cancelled().into())
    } else {
        Ok(())
    }
}
