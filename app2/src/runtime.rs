pub(crate) use crate::providers::services;

use std::{
    collections::VecDeque,
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use async_channel::{Receiver, Sender, bounded};

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Priority {
    Interactive,
    Background,
}

struct Entry {
    priority: Priority,
    abandoned: Arc<AtomicBool>,
    job: Job,
}

struct Shared {
    queue: Mutex<VecDeque<Entry>>,
    ready: Condvar,
    slots: Sender<()>,
    slots_receiver: Receiver<()>,
}

#[derive(Clone)]
pub(crate) struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    fn new(name: &str, threads: usize, capacity: usize) -> Self {
        let (slots, slots_receiver) = bounded(capacity);
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            slots,
            slots_receiver,
        });
        for index in 0..threads {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name(format!("{name}-{index}"))
                .spawn(move || worker(&shared))
                .expect("blocking pool thread");
        }
        Self { shared }
    }

    fn inline() -> bool {
        #[cfg(test)]
        {
            std::env::var_os("MEDIADEKA_NATIVE_E2E").is_none()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    pub(crate) fn spawn<T, F>(&self, work: F) -> impl Future<Output = T> + Send + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        self.spawn_with(Priority::Interactive, work)
    }

    pub(crate) fn spawn_with<T, F>(
        &self,
        priority: Priority,
        work: F,
    ) -> impl Future<Output = T> + Send + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let work = if Self::inline() {
            Ok(work())
        } else {
            Err(self.dispatch(priority, work))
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
        self.try_spawn_with(Priority::Interactive, work)
    }

    pub(crate) fn try_spawn_with<F>(&self, priority: Priority, work: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        if self.shared.slots.try_send(()).is_err() {
            return false;
        }
        self.shared.push(Entry {
            priority,
            abandoned: Arc::new(AtomicBool::new(false)),
            job: Box::new(work),
        });
        true
    }

    fn dispatch<T, F>(
        &self,
        priority: Priority,
        work: F,
    ) -> impl Future<Output = T> + Send + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let shared = Arc::clone(&self.shared);
        let (done, finished) = bounded(1);
        async move {
            shared
                .slots
                .send(())
                .await
                .expect("blocking pool queue is static");
            let abandoned = Arc::new(AtomicBool::new(false));
            let _guard = Abandon {
                shared: Arc::clone(&shared),
                abandoned: Arc::clone(&abandoned),
            };
            let job: Job = Box::new(move || {
                let value = catch_unwind(AssertUnwindSafe(work));
                let _ = done.send_blocking(value);
            });
            shared.push(Entry {
                priority,
                abandoned,
                job,
            });
            match finished.recv().await {
                Ok(Ok(value)) => value,
                Ok(Err(payload)) => resume_unwind(payload),
                Err(_) => panic!("blocking job completes"),
            }
        }
    }
}

impl Shared {
    fn push(&self, entry: Entry) {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.push_back(entry);
        drop(queue);
        self.ready.notify_one();
    }

    fn take(&self) -> Entry {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(index) = queue
                .iter()
                .position(|entry| entry.priority == Priority::Interactive)
            {
                let entry = queue
                    .remove(index)
                    .expect("the interactive entry exists in the queue");
                drop(queue);
                let _ = self.slots_receiver.try_recv();
                return entry;
            }
            if let Some(entry) = queue.pop_front() {
                drop(queue);
                let _ = self.slots_receiver.try_recv();
                return entry;
            }
            queue = self
                .ready
                .wait(queue)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

struct Abandon {
    shared: Arc<Shared>,
    abandoned: Arc<AtomicBool>,
}

impl Drop for Abandon {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Release);
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = queue
            .iter()
            .position(|entry| Arc::ptr_eq(&entry.abandoned, &self.abandoned))
            .and_then(|index| queue.remove(index));
        drop(queue);
        if entry.is_some() {
            let _ = self.shared.slots_receiver.try_recv();
        }
    }
}

fn worker(shared: &Shared) {
    loop {
        let entry = shared.take();
        if !entry.abandoned.load(Ordering::Acquire) {
            let _ = catch_unwind(AssertUnwindSafe(entry.job));
        }
    }
}

pub(crate) fn network() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-network", 4, 32))
}

pub(crate) fn session() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-session", 2, 8))
}

static FOREGROUND_THREAD: OnceLock<thread::ThreadId> = OnceLock::new();

pub(crate) fn mark_foreground_thread() {
    let _ = FOREGROUND_THREAD.set(thread::current().id());
}

pub(crate) fn assert_not_foreground(operation: &str) {
    if std::env::var_os("MEDIADEKA_STRICT_EXECUTORS").is_some()
        && FOREGROUND_THREAD
            .get()
            .is_some_and(|owner| *owner == thread::current().id())
    {
        panic!("{operation} blocked the GPUI foreground thread");
    }
}

pub(crate) fn database() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-database", 1, 64))
}

pub(crate) fn disk() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new("mediadeka-disk", 1, 32))
}

pub(crate) fn compute() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = thread::available_parallelism()
            .map_or(2, |count| count.get())
            .saturating_sub(2)
            .clamp(1, 4);
        Pool::new("mediadeka-compute", threads, 32)
    })
}

pub(crate) fn async_handle() -> Option<&'static tokio::runtime::Handle> {
    static HANDLE: OnceLock<Option<tokio::runtime::Handle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            let handle = runtime.handle().clone();
            thread::Builder::new()
                .name("mediadeka-async".into())
                .spawn(move || runtime.block_on(std::future::pending::<()>()))
                .ok()?;
            Some(handle)
        })
        .as_ref()
}

pub(crate) fn wait<T>(future: impl Future<Output = T>) -> T {
    struct ThreadWake(thread::Thread);

    impl std::task::Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = std::task::Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    #[test]
    fn bounded_pool_runs_work_off_the_calling_thread() {
        let value = block_on(
            Pool::new("test", 2, 4).dispatch(Priority::Interactive, || thread::current().id()),
        );
        assert_ne!(value, thread::current().id());

        let order = block_on(
            Pool::new("test-order", 1, 4).dispatch(Priority::Interactive, || {
                let mut values = Vec::new();
                for index in 0..8 {
                    values.push(index);
                }
                values
            }),
        );
        assert_eq!(order, (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn a_panicking_job_does_not_kill_the_pool() {
        let pool = Pool::new("test-panic", 1, 4);
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            block_on(pool.dispatch(Priority::Interactive, || panic!("job failed")));
        }));
        assert!(panicked.is_err());
        assert_eq!(block_on(pool.dispatch(Priority::Interactive, || 7)), 7);
    }

    #[test]
    fn interactive_work_overtakes_queued_background_work() {
        let pool = Pool::new("test-priority", 1, 8);
        let (release, released) = std::sync::mpsc::channel();
        let started = Arc::new(Barrier::new(2));
        let running = Arc::clone(&started);
        let worker_pool = pool.clone();
        let first = thread::spawn(move || {
            block_on(worker_pool.dispatch(Priority::Interactive, move || {
                running.wait();
                let _ = released.recv();
            }));
        });
        started.wait();
        let (finished, order) = std::sync::mpsc::channel();
        let background = finished.clone();
        assert!(pool.try_spawn_with(Priority::Background, move || {
            let _ = background.send("background");
        }));
        let interactive = finished.clone();
        assert!(pool.try_spawn_with(Priority::Interactive, move || {
            let _ = interactive.send("interactive");
        }));
        release.send(()).unwrap();
        let collected = [order.recv().unwrap(), order.recv().unwrap()];
        first.join().unwrap();
        assert_eq!(collected, ["interactive", "background"]);
    }

    #[test]
    fn dropping_a_queued_job_skips_it_and_releases_capacity() {
        let pool = Pool::new("test-abandon", 1, 1);
        let (release, released) = std::sync::mpsc::channel();
        let started = Arc::new(Barrier::new(2));
        let running = Arc::clone(&started);
        let worker_pool = pool.clone();
        let first = thread::spawn(move || {
            block_on(worker_pool.dispatch(Priority::Interactive, move || {
                running.wait();
                let _ = released.recv();
            }));
        });
        started.wait();
        let executed = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&executed);
        let mut queued = Box::pin(pool.dispatch(Priority::Interactive, move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        assert!(queued.as_mut().poll(&mut context).is_pending());
        assert!(!pool.try_spawn(|| {}));
        drop(queued);
        let (finished, result) = std::sync::mpsc::channel();
        assert!(pool.try_spawn(move || finished.send(1).unwrap()));
        assert!(result.try_recv().is_err());
        release.send(()).unwrap();
        first.join().unwrap();
        assert_eq!(result.recv().unwrap(), 1);
        assert_eq!(executed.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_full_queue_rejects_optional_work() {
        let pool = Pool::new("test-full", 1, 1);
        let (release, released) = std::sync::mpsc::channel();
        let started = Arc::new(Barrier::new(2));
        let running = Arc::clone(&started);
        let worker_pool = pool.clone();
        let first = thread::spawn(move || {
            block_on(worker_pool.dispatch(Priority::Interactive, move || {
                running.wait();
                let _ = released.recv();
            }));
        });
        started.wait();
        assert!(pool.try_spawn(|| {}));
        let rejected = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&rejected);
        assert!(!pool.try_spawn(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        release.send(()).unwrap();
        first.join().unwrap();
        assert_eq!(rejected.load(Ordering::Relaxed), 0);
    }

    #[path = "audio_analysis_jobs.rs"]
    mod audio_analysis_jobs;

    fn block_on<T>(future: impl Future<Output = T>) -> T {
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
