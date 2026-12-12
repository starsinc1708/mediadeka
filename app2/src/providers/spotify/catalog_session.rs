mod flight;

use super::librespot::{ApSession, connect_ap, interruptible};
use crate::{
    providers::{ErrorKind, ProviderError, SpotifySessionCredentials, transport::check_cancelled},
    telemetry::diagnostics::{self, SpotifyPhase, SpotifyPhases},
};
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, PoisonError, atomic::AtomicBool},
    time::Duration,
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::{Semaphore, watch},
};

const MAX_BINDINGS: usize = 4;
const MAX_READS: usize = 4;
const MAX_PREFETCH: usize = 1;

pub(crate) struct Binding {
    directory: PathBuf,
    profile: String,
    revision: [u8; 32],
    validate: Box<dyn Fn() -> Option<bool> + Send + Sync>,
}

impl Binding {
    pub(crate) fn new(
        directory: PathBuf,
        profile: String,
        revision: [u8; 32],
        validate: impl Fn() -> Option<bool> + Send + Sync + 'static,
    ) -> Self {
        Self {
            directory,
            profile,
            revision,
            validate: Box::new(validate),
        }
    }

    pub(super) fn collection_key(&self) -> Result<(PathBuf, [u8; 32]), ProviderError> {
        self.current()?;
        Ok((self.directory.clone(), self.revision))
    }

    fn current(&self) -> Result<(), ProviderError> {
        match (self.validate)() {
            Some(true) => Ok(()),
            Some(false) => Err(obsolete()),
            None => Err(unavailable()),
        }
    }

    fn matches(&self, other: &Self) -> bool {
        self.directory == other.directory
            && self.profile == other.profile
            && self.revision == other.revision
    }
}

pub(crate) fn refresh_bindings(directory: &Path) {
    let engine = REGISTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .engine
        .clone();
    if let Some(engine) = engine {
        let entries = engine
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|entry| entry.binding.directory.as_path() == directory)
            .cloned()
            .collect::<Vec<_>>();
        for entry in entries {
            if entry.binding.current().is_err() {
                engine.retire(&entry);
            }
        }
    }
}

struct Registry {
    stopped: bool,
    engine: Option<Arc<Engine>>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    stopped: false,
    engine: None,
});

struct Engine {
    runtime: Runtime,
    entries: Mutex<Vec<Arc<flight::Slot>>>,
    all: Semaphore,
    prefetch: Semaphore,
    validations: Arc<Semaphore>,
    running: Mutex<usize>,
    idle: Condvar,
    stopped: watch::Sender<bool>,
}

fn engine(parent: Option<SpotifyPhases>) -> Result<Arc<Engine>, ProviderError> {
    let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    if registry.stopped {
        return Err(unavailable());
    }
    if let Some(engine) = &registry.engine {
        return Ok(engine.clone());
    }
    let phase = SpotifyPhase::start(parent, "runtime_init");
    let runtime = Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("mediadeka-spotify-ap")
        .enable_all()
        .build()
        .map_err(|_| unavailable());
    phase.finish(category(&runtime));
    let engine = Arc::new(Engine {
        runtime: runtime?,
        entries: Mutex::new(Vec::new()),
        all: Semaphore::new(MAX_READS),
        prefetch: Semaphore::new(MAX_PREFETCH),
        validations: Arc::new(Semaphore::new(MAX_READS)),
        running: Mutex::new(0),
        idle: Condvar::new(),
        stopped: watch::channel(false).0,
    });
    registry.engine = Some(engine.clone());
    Ok(engine)
}

struct Admission<'a>(&'a Engine);

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        let mut running = self
            .0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running -= 1;
        if *running == 0 {
            self.0.idle.notify_all();
        }
    }
}

impl Engine {
    fn admit(&self) -> Result<Admission<'_>, ProviderError> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if *self.stopped.borrow() {
            return Err(unavailable());
        }
        *running += 1;
        Ok(Admission(self))
    }

    fn slot(
        &self,
        binding: &Arc<Binding>,
        client_id: &str,
    ) -> Result<Arc<flight::Slot>, ProviderError> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if self.all.is_closed() {
            return Err(unavailable());
        }
        if let Some(e) = entries
            .iter()
            .find(|e| e.client_id == client_id && e.binding.matches(binding))
        {
            return Ok(e.clone());
        }
        if entries.len() == MAX_BINDINGS {
            let i = entries
                .iter()
                .position(|e| Arc::strong_count(e) == 1)
                .ok_or_else(unavailable)?;
            entries.remove(i).close();
        }
        let e = Arc::new(flight::Slot::new(
            binding.clone(),
            client_id,
            self.validations.clone(),
        ));
        entries.push(e.clone());
        Ok(e)
    }

    fn retire(&self, slot: &Arc<flight::Slot>) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|e| !Arc::ptr_eq(e, slot));
        slot.close();
    }
}

pub(crate) fn shutdown() {
    let engine = {
        let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
        registry.stopped = true;
        registry.engine.take()
    };
    if let Some(engine) = engine {
        let trace = diagnostics::transport_operation("spotify", "librespot", "catalog_shutdown");
        let p = SpotifyPhase::start(
            trace.as_ref().map(diagnostics::Trace::spotify_phases),
            "shutdown",
        );
        engine.stopped.send_replace(true);
        engine.prefetch.close();
        engine.all.close();
        engine.validations.close();
        for entry in engine
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            entry.close();
        }
        let running = engine
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        drop(
            engine
                .idle
                .wait_while(running, |n| *n != 0)
                .unwrap_or_else(PoisonError::into_inner),
        );
        drop(engine);
        p.finish(None);
    }
}

tokio::task_local! { static PHASES: Option<SpotifyPhases>; }

pub(super) async fn detail<T>(name: &'static str, work: impl Future<Output = T>) -> T {
    let phase = SpotifyPhase::start(PHASES.try_with(|v| *v).ok().flatten(), name);
    let value = work.await;
    phase.finish(None);
    value
}

pub(super) fn run<T>(
    operation: &'static str,
    client_id: &str,
    saved: &SpotifySessionCredentials,
    cancelled: &AtomicBool,
    read: impl AsyncFnOnce(&librespot_core::Session) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let trace = diagnostics::transport_operation("spotify", "librespot", operation);
    let parent = trace.as_ref().map(diagnostics::Trace::spotify_phases);
    let result = (|| {
        check_cancelled(cancelled).inspect_err(|_| {
            SpotifyPhase::start(parent, "before_connect").finish(Some("cancelled"))
        })?;
        crate::providers::yield_to_playback(cancelled)?;
        let engine = engine(parent)?;
        let _running = engine.admit()?;
        let background = crate::providers::transport::current_priority()
            == crate::providers::transport::Priority::Background;
        let mut stopping = engine.stopped.subscribe();
        engine.runtime.block_on(async {
            tokio::select! {
                biased;
                _ = stopping.wait_for(|v| *v) => Err(unavailable()),
                result = PHASES.scope(parent, async {
            let queue = SpotifyPhase::start(parent, "acquire_read");
            let permits = interruptible(
                async {
                    let bg = if background {
                        Some(engine.prefetch.acquire().await.map_err(|_| unavailable())?)
                    } else {
                        None
                    };
                    let read = engine.all.acquire().await.map_err(|_| unavailable())?;
                    Ok((bg, read))
                },
                Some(cancelled),
            )
            .await
            .and_then(|r| r);
            queue.finish(category(&permits));
            let _permits = permits?;
            let slot = if let Some(binding) = &saved.binding {
                if binding.profile != saved.username {
                    return Err(obsolete());
                }
                let slot = engine.slot(binding, client_id)?;
                check_slot_current(&engine, &slot, cancelled).await?;
                Some(slot)
            } else {
                None
            };
            let session = if let Some(slot) = &slot {
                slot.acquire(saved, cancelled, parent).await?
            } else {
                Arc::new(connect_ap(client_id, None, Some(saved), Some(cancelled), parent).await?)
            };
            check_cancelled(cancelled)?;
            let read_phase = SpotifyPhase::start(parent, "catalog_read");
            let read = async {
                if let Some(slot) = &slot {
                    let mut closed = slot.closed.subscribe();
                    tokio::select! {
                        biased;
                        _ = closed.wait_for(|v| *v) => Err(obsolete()),
                        value = read(&session.0) => value,
                    }
                } else {
                    read(&session.0).await
                }
            };
            let result = super::librespot::interruptible_read(read, cancelled).await.and_then(|r| r);
            read_phase.finish(category(&result));
            if let Some(slot) = &slot {
                check_slot_current(&engine, slot, cancelled).await?;
            }
            check_cancelled(cancelled).inspect_err(|_| {
                if result.is_ok() {
                    SpotifyPhase::start(parent, "after_response").finish(Some("cancelled"));
                }
            })?;
            result
                }) => result,
            }
        })
    })();
    if let Some(trace) = trace {
        trace.operation_result(0, category(&result));
    }
    result
}

async fn check_slot_current(
    engine: &Engine,
    slot: &Arc<flight::Slot>,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    let current = interruptible(slot.validate_binding(), Some(cancelled)).await?;
    if current.is_err() {
        engine.retire(slot);
    }
    current
}

fn category<T>(result: &Result<T, ProviderError>) -> Option<&'static str> {
    result
        .as_ref()
        .err()
        .map(|e| diagnostics::provider_error(e.kind))
}

fn unavailable() -> ProviderError {
    ProviderError::new(
        ErrorKind::Unavailable,
        crate::tr!("provider.spotify.start-failed"),
    )
}

fn obsolete() -> ProviderError {
    ProviderError::new(
        ErrorKind::InvalidInput,
        crate::tr!("provider.spotify.different-profile"),
    )
}
