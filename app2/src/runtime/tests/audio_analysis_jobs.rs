use std::{
    fs::{self, File},
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use super::{Pool, Priority};

const WAIT: Duration = Duration::from_secs(3);
const MAX_WAITING: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Queued,
    Running,
    Paused,
    Cancelled,
    Published,
}

struct Intent {
    generation: u64,
    permitted: bool,
    phase: Phase,
}

impl Intent {
    fn cancel(&mut self, phase: Phase, stop: &AtomicBool) {
        self.generation += 1;
        self.phase = phase;
        if phase == Phase::Cancelled {
            self.permitted = false;
        }
        stop.store(true, Ordering::Release);
    }

    fn resume(&mut self, stop: &AtomicBool) -> Option<(u64, AtomicBool)> {
        if !self.permitted || self.phase != Phase::Paused || !stop.load(Ordering::Acquire) {
            return None;
        }
        self.generation += 1;
        self.phase = Phase::Queued;
        Some((self.generation, AtomicBool::new(false)))
    }

    fn publish(&mut self, generation: u64, stopped: bool) -> bool {
        if !self.permitted
            || self.generation != generation
            || self.phase != Phase::Running
            || stopped
        {
            return false;
        }
        self.phase = Phase::Published;
        true
    }
}

#[test]
fn bounded_background_job_does_not_publish_after_pause_or_revocation() {
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("tone.flac");
    let fixture = include_bytes!("../../../tests/torrent_acquisition_chain/two.flac");
    fs::write(&path, fixture).unwrap();
    let pool = Pool::new("analysis-protocol-test", 1, MAX_WAITING);
    let intent = Arc::new(Mutex::new(Intent {
        generation: 1,
        permitted: true,
        phase: Phase::Queued,
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let (observed, observation) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (invalidated, worker_stopped) = mpsc::channel();
    let (finished, order) = mpsc::channel();
    let worker_path = path.clone();
    let worker_intent = Arc::clone(&intent);
    let worker_stop = Arc::clone(&stop);
    assert!(pool.try_spawn_with(Priority::Background, move || {
        let mut state = worker_intent.lock().unwrap();
        let issued = state.generation;
        assert_eq!(state.phase, Phase::Queued);
        state.phase = Phase::Running;
        drop(state);
        let mut signature = [0; 4];
        let read = File::open(worker_path).and_then(|mut source| source.read_exact(&mut signature));
        observed.send(read.map(|_| signature)).unwrap();
        released.recv_timeout(WAIT).unwrap();
        let mut state = worker_intent.lock().unwrap();
        assert!(worker_stop.load(Ordering::Acquire));
        assert!(!state.publish(issued, true));
        assert!(!state.publish(issued, false));
        invalidated.send(()).unwrap();
    }));
    assert_eq!(observation.recv_timeout(WAIT).unwrap().unwrap(), *b"fLaC");
    for _ in 0..MAX_WAITING - 1 {
        let done = finished.clone();
        assert!(pool.try_spawn_with(Priority::Background, move || {
            done.send("background").unwrap()
        }));
    }
    let done = finished.clone();
    assert!(pool.try_spawn_with(Priority::Interactive, move || {
        done.send("interactive").unwrap()
    }));
    assert!(!pool.try_spawn_with(Priority::Background, || panic!(
        "optional work must not pass a full queue"
    )));
    assert!(order.try_recv().is_err());
    assert!(worker_stopped.try_recv().is_err());

    {
        let mut state = intent.lock().unwrap();
        assert_eq!(state.phase, Phase::Running);
        state.cancel(Phase::Paused, &stop);
        assert!(!state.publish(1, false));
        let (resumed, next_stop) = state.resume(&stop).unwrap();
        assert!(stop.load(Ordering::Acquire));
        assert!(!next_stop.load(Ordering::Acquire));
        assert_eq!(state.phase, Phase::Queued);
        state.phase = Phase::Running;
        state.cancel(Phase::Cancelled, &next_stop);
        assert!(next_stop.load(Ordering::Acquire));
        assert!(!state.publish(resumed, false));
        assert!(state.resume(&next_stop).is_none());
        let current = state.generation;
        assert!(!state.publish(current, false));
    }
    release.send(()).unwrap();
    worker_stopped.recv_timeout(WAIT).unwrap();
    assert_eq!(order.recv_timeout(WAIT).unwrap(), "interactive");
    for _ in 0..MAX_WAITING - 1 {
        assert_eq!(order.recv_timeout(WAIT).unwrap(), "background");
    }
    assert_eq!(fs::read(path).unwrap(), fixture);
}
