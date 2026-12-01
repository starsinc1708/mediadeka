use std::{
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::OnceLock,
    thread,
};

use async_channel::{Sender, bounded};

type Job = Box<dyn FnOnce() + Send + 'static>;

pub(crate) struct Pool {
    queue: Sender<Job>,
}

impl Pool {
    fn new(name: &str, threads: usize, capacity: usize) -> Self {
        let (queue, receiver) = bounded::<Job>(capacity);
        for index in 0..threads {
            let receiver = receiver.clone();
            thread::Builder::new()
                .name(format!("{name}-{index}"))
                .spawn(move || {
                    while let Ok(job) = receiver.recv_blocking() {
                        let _ = catch_unwind(AssertUnwindSafe(job));
                    }
                })
                .expect("blocking pool thread");
        }
        Self { queue }
    }

    pub(crate) fn spawn<T, F>(&self, work: F) -> impl Future<Output = T> + Send + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        #[cfg(test)]
        let inline = std::env::var_os("MEDIADEKA_NATIVE_E2E").is_none();
        #[cfg(not(test))]
        let inline = false;
        let work = if inline {
            Ok(work())
        } else {
            Err(self.dispatch(work))
        };
        async move {
            match work {
                Ok(completed) => completed,
                Err(pending) => pending.await,
            }
        }
    }

    pub(crate) fn try_spawn<F>(&self, work: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let job: Job = Box::new(work);
        self.queue.try_send(job).is_ok()
    }

    fn dispatch<T, F>(&self, work: F) -> impl Future<Output = T> + Send + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let queue = self.queue.clone();
        let (done, finished) = bounded(1);
        async move {
            let job: Job = Box::new(move || {
                let value = catch_unwind(AssertUnwindSafe(work));
                let _ = done.send_blocking(value);
            });
            queue
                .send(job)
                .await
                .expect("blocking pool queue is static");
            match finished.recv().await {
                Ok(Ok(value)) => value,
                Ok(Err(payload)) => resume_unwind(payload),
                Err(_) => panic!("blocking job completes"),
            }
        }
    }
}

pub(crate) fn network() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-network", 4, 32))
}

pub(crate) fn database() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-database", 1, 64))
}

pub(crate) fn disk() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-disk", 1, 32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_pool_runs_work_off_the_calling_thread() {
        let value =
            futures_lite_block_on(Pool::new("test", 2, 4).dispatch(|| std::thread::current().id()));
        assert_ne!(value, std::thread::current().id());

        let order = futures_lite_block_on(Pool::new("test-order", 1, 4).dispatch(|| {
            let mut values = Vec::new();
            for index in 0..8 {
                values.push(index);
            }
            values
        }));
        assert_eq!(order, (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn a_panicking_job_does_not_kill_the_pool() {
        let pool = Pool::new("test-panic", 1, 4);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            futures_lite_block_on(pool.dispatch(|| panic!("job failed")));
        }));
        assert!(panicked.is_err());
        assert_eq!(futures_lite_block_on(pool.dispatch(|| 7)), 7);
    }

    fn futures_lite_block_on<T>(future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut context) {
                std::task::Poll::Ready(value) => return value,
                std::task::Poll::Pending => thread::yield_now(),
            }
        }
    }
}
