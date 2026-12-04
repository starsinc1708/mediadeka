use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use crate::providers::ProviderId;

use super::{Result, Store};

const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(25);

impl Store {
    pub(crate) fn lock_connection(
        &self,
        provider: ProviderId,
        cancelled: &AtomicBool,
    ) -> Result<Option<File>> {
        let file = self.open_connection_lock(provider)?;
        let deadline = Instant::now() + LOCK_WAIT;
        while !cancelled.load(Ordering::Relaxed) {
            match file.try_lock() {
                Ok(()) => return Ok(Some(file)),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(LOCK_POLL)
                }
                Err(TryLockError::WouldBlock) => break,
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(None)
    }

    pub(crate) async fn lock_connection_async(
        &self,
        provider: ProviderId,
        cancelled: &AtomicBool,
    ) -> Result<Option<File>> {
        let handle = crate::runtime::async_handle()
            .ok_or_else(|| io::Error::other("connection scheduler unavailable"))?;
        let deadline = Instant::now() + LOCK_WAIT;
        while !cancelled.load(Ordering::Relaxed) {
            let store = self.clone();
            let lease = crate::runtime::disk()
                .spawn(move || {
                    let file = store.open_connection_lock(provider)?;
                    match file.try_lock() {
                        Ok(()) => Ok(Some(file)),
                        Err(TryLockError::WouldBlock) => Ok(None),
                        Err(TryLockError::Error(error)) => Err(error),
                    }
                })
                .await?;
            if lease.is_some() {
                return Ok(lease);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let timer = {
                let _entered = handle.enter();
                tokio::time::sleep(remaining.min(LOCK_POLL))
            };
            timer.await;
        }
        Ok(None)
    }

    fn open_connection_lock(&self, provider: ProviderId) -> io::Result<File> {
        crate::runtime::assert_not_foreground("connection lock");
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(
                self.database
                    .with_file_name(format!("{}-connection.lock", provider.as_str())),
            )
    }
}
