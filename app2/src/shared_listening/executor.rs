use tokio::task::JoinSet;

use super::transport::TransportError;

pub(crate) async fn run<T: Send + 'static>(
    work: impl Future<Output = Result<T, TransportError>> + Send + 'static,
) -> Result<T, TransportError> {
    let handle = crate::runtime::async_handle().ok_or(TransportError::Connection)?;
    let mut tasks = JoinSet::new();
    tasks.spawn_on(work, handle);
    tasks
        .join_next()
        .await
        .ok_or(TransportError::Connection)?
        .map_err(|_| TransportError::Connection)?
}
