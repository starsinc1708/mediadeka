use std::{future, sync::OnceLock, thread};

use tokio::{runtime, task::JoinSet};

use super::transport::TransportError;

pub(crate) async fn run<T: Send + 'static>(
    work: impl Future<Output = Result<T, TransportError>> + Send + 'static,
) -> Result<T, TransportError> {
    let handle = handle().ok_or(TransportError::Connection)?;
    let mut tasks = JoinSet::new();
    tasks.spawn_on(work, handle);
    tasks
        .join_next()
        .await
        .ok_or(TransportError::Connection)?
        .map_err(|_| TransportError::Connection)?
}

fn handle() -> Option<&'static runtime::Handle> {
    static HANDLE: OnceLock<Option<runtime::Handle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let runtime = runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            let handle = runtime.handle().clone();
            thread::Builder::new()
                .name("shared-listening".into())
                .spawn(move || runtime.block_on(future::pending::<()>()))
                .ok()?;
            Some(handle)
        })
        .as_ref()
}
