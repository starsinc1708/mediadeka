use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};

use super::{Message, dlna};

const ACTION_CAPACITY: usize = 8;
const POLL_INTERVAL: Duration = Duration::from_millis(750);
const START_CONFIRM_TIMEOUT: Duration = Duration::from_secs(8);
const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(8);

pub(in crate::playback::worker) enum CastEvent {
    Snapshot(dlna::Snapshot),
    Paused(bool),
    Seeked,
    Volume(u32),
    Lost { error: String, released: bool },
    CommandFailed(String),
    Stopped(Result<(), String>),
}

pub(super) enum Action {
    Pause(bool),
    Seek(f64),
    Volume(u32),
}

enum Lifecycle {
    Start {
        renderer: Box<dlna::Renderer>,
        path: PathBuf,
        title: String,
        position: f64,
        paused: bool,
    },
    Stop(StopRequest),
}

type VideoStopReply = async_channel::Sender<Result<Option<f64>, String>>;

struct StopRequest {
    receipt: Arc<StopReceipt>,
    notify_driver: bool,
}

impl Drop for StopRequest {
    fn drop(&mut self) {
        self.receipt
            .complete(Err(crate::tr!("dlna.stop-unconfirmed").into()));
    }
}

#[derive(Default)]
pub(super) struct StopReceipt {
    state: Mutex<StopOutcome>,
    settled: Condvar,
}

#[derive(Default)]
struct StopOutcome {
    result: Option<Result<(), String>>,
    video: Option<(VideoStopReply, Option<f64>)>,
}

impl StopReceipt {
    pub(super) fn pending(&self) -> bool {
        self.state.lock().unwrap().result.is_none()
    }

    pub(super) fn failed(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .result
            .as_ref()
            .is_some_and(Result::is_err)
    }

    pub(super) fn wait(&self) -> Result<(), String> {
        let state = self.state.lock().unwrap();
        let (settled, _) = self
            .settled
            .wait_timeout_while(state, STOP_CONFIRM_TIMEOUT, |state| state.result.is_none())
            .unwrap();
        settled
            .result
            .clone()
            .unwrap_or_else(|| Err(crate::tr!("dlna.stop-timeout").into()))
    }

    pub(super) fn for_video(&self, reply: VideoStopReply, position: Option<f64>) {
        let mut state = self.state.lock().unwrap();
        if let Some(result) = &state.result {
            let _ = reply.try_send(result.clone().map(|()| position));
        } else {
            state.video = Some((reply, position));
        }
    }

    fn complete(&self, result: Result<(), String>) {
        let mut state = self.state.lock().unwrap();
        if state.result.is_some() {
            return;
        }
        if let Some((reply, position)) = state.video.take() {
            let _ = reply.try_send(result.clone().map(|()| position));
        }
        state.result = Some(result);
        self.settled.notify_all();
    }
}

enum Work {
    Lifecycle(u64, Lifecycle),
    Control(u64, Action),
    Poll,
}

#[derive(Default)]
struct Inbox {
    epoch: u64,
    lifecycle: Option<Lifecycle>,
    controls: VecDeque<(u64, Action)>,
    closed: bool,
}

#[derive(Default)]
struct Mailbox {
    inbox: Mutex<Inbox>,
    available: Condvar,
}

impl Mailbox {
    fn lifecycle(&self, command: Lifecycle) -> u64 {
        let mut inbox = self.inbox.lock().unwrap();
        inbox.epoch = inbox.epoch.wrapping_add(1);
        inbox.lifecycle = Some(command);
        inbox.controls.clear();
        self.available.notify_one();
        inbox.epoch
    }

    fn action(&self, epoch: u64, action: Action) -> Result<(), String> {
        let mut inbox = self.inbox.lock().unwrap();
        if inbox.closed || inbox.epoch != epoch || inbox.controls.len() >= ACTION_CAPACITY {
            return Err(crate::tr!("dlna.device-busy").into());
        }
        inbox.controls.push_back((epoch, action));
        self.available.notify_one();
        Ok(())
    }

    fn is_current(&self, epoch: u64) -> bool {
        let inbox = self.inbox.lock().unwrap();
        !inbox.closed && inbox.epoch == epoch
    }

    fn work(&self, deadline: Option<Instant>) -> Option<Work> {
        let mut inbox = self.inbox.lock().unwrap();
        loop {
            if inbox.closed {
                return None;
            }
            if let Some(command) = inbox.lifecycle.take() {
                return Some(Work::Lifecycle(inbox.epoch, command));
            }
            let remaining =
                deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            if remaining.is_some_and(|remaining| remaining.is_zero()) {
                return Some(Work::Poll);
            }
            if let Some((epoch, action)) = inbox.controls.pop_front() {
                return Some(Work::Control(epoch, action));
            }
            if let Some(remaining) = remaining {
                (inbox, _) = self.available.wait_timeout(inbox, remaining).unwrap();
            } else {
                inbox = self.available.wait(inbox).unwrap();
            }
        }
    }

    fn close(&self) {
        let mut inbox = self.inbox.lock().unwrap();
        inbox.closed = true;
        inbox.lifecycle = None;
        inbox.controls.clear();
        self.available.notify_one();
    }
}

pub(super) struct CastWorker(Arc<Mailbox>);

impl CastWorker {
    pub(super) fn spawn(events: mpsc::Sender<Message>) -> Result<Self, String> {
        let mailbox = Arc::new(Mailbox::default());
        let receiver = Arc::clone(&mailbox);
        std::thread::Builder::new()
            .name("mediadeka-dlna-control".into())
            .spawn(move || run(&receiver, &events))
            .map_err(|error| error.to_string())?;
        Ok(Self(mailbox))
    }

    pub(super) fn start(
        &self,
        renderer: dlna::Renderer,
        path: PathBuf,
        title: String,
        position: f64,
        paused: bool,
    ) -> u64 {
        self.0.lifecycle(Lifecycle::Start {
            renderer: Box::new(renderer),
            path,
            title,
            position,
            paused,
        })
    }

    pub(super) fn action(&self, epoch: u64, action: Action) -> Result<(), String> {
        self.0.action(epoch, action)
    }

    pub(super) fn stop(&self) -> (u64, Arc<StopReceipt>) {
        self.request_stop(true)
    }

    pub(super) fn stop_detached(&self) -> Arc<StopReceipt> {
        self.request_stop(false).1
    }

    fn request_stop(&self, notify_driver: bool) -> (u64, Arc<StopReceipt>) {
        let receipt = Arc::new(StopReceipt::default());
        let epoch = self.0.lifecycle(Lifecycle::Stop(StopRequest {
            receipt: Arc::clone(&receipt),
            notify_driver,
        }));
        (epoch, receipt)
    }
}

impl Drop for CastWorker {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct Active {
    epoch: u64,
    session: dlna::Session,
    next_poll: Instant,
    confirmation: Option<(Instant, bool)>,
    failed_poll: bool,
    waiting_for_stop: bool,
}

impl Active {
    fn new(epoch: u64, session: dlna::Session, paused: bool) -> Self {
        let now = Instant::now();
        Self {
            epoch,
            session,
            next_poll: now,
            confirmation: Some((now + START_CONFIRM_TIMEOUT, paused)),
            failed_poll: false,
            waiting_for_stop: false,
        }
    }
}

fn run(mailbox: &Mailbox, events: &mpsc::Sender<Message>) {
    let mut active: Option<Active> = None;
    while let Some(work) = mailbox.work(
        active
            .as_ref()
            .filter(|session| !session.waiting_for_stop)
            .map(|session| session.next_poll),
    ) {
        match work {
            Work::Lifecycle(epoch, command) => match command {
                Lifecycle::Start {
                    renderer,
                    path,
                    title,
                    position,
                    paused,
                } if mailbox.is_current(epoch) => {
                    if let Err(error) = stop(&mut active) {
                        emit(
                            events,
                            epoch,
                            CastEvent::Lost {
                                error,
                                released: false,
                            },
                        );
                        continue;
                    }
                    match renderer.start(&path, &title, position, paused) {
                        Ok(session) => {
                            active = Some(Active::new(epoch, session, paused));
                        }
                        Err(failure) => {
                            active = failure
                                .session
                                .map(|session| Active::new(epoch, *session, paused));
                            let event = lost(&mut active, failure.error);
                            emit(events, epoch, event);
                        }
                    }
                }
                Lifecycle::Start { .. } => {}
                Lifecycle::Stop(request) => {
                    let stopped = stop(&mut active);
                    request.receipt.complete(stopped.clone());
                    if request.notify_driver {
                        emit(events, epoch, CastEvent::Stopped(stopped));
                    }
                }
            },
            Work::Control(epoch, action) => {
                if let Some(session) = active.as_mut().filter(|session| session.epoch == epoch) {
                    let event = match apply(&session.session, action) {
                        Ok(event) => {
                            session.next_poll = Instant::now();
                            event
                        }
                        Err(error) => CastEvent::CommandFailed(error),
                    };
                    emit(events, epoch, event);
                }
            }
            Work::Poll => poll(&mut active, events),
        }
    }
    let _ = stop(&mut active);
}

fn poll(active: &mut Option<Active>, events: &mpsc::Sender<Message>) {
    let Some(session) = active else { return };
    let epoch = session.epoch;
    let snapshot = session.session.poll();
    let now = Instant::now();
    session.next_poll = now + POLL_INTERVAL;
    let event = match snapshot {
        Ok(snapshot)
            if snapshot.state == dlna::RemoteState::Stopped && session.confirmation.is_none() =>
        {
            *active = None;
            CastEvent::Snapshot(snapshot)
        }
        Ok(snapshot)
            if session.confirmation.is_none_or(|(_, paused)| {
                snapshot.state
                    == if paused {
                        dlna::RemoteState::Paused
                    } else {
                        dlna::RemoteState::Playing
                    }
            }) =>
        {
            session.confirmation = None;
            session.failed_poll = false;
            CastEvent::Snapshot(snapshot)
        }
        _ if session
            .confirmation
            .is_some_and(|(deadline, _)| now >= deadline) =>
        {
            lost(active, crate::tr!("dlna.start-unconfirmed").into())
        }
        Ok(_) => {
            session.failed_poll = false;
            return;
        }
        Err(_) if !session.failed_poll => {
            session.failed_poll = true;
            return;
        }
        Err(error) => lost(active, error),
    };
    emit(events, epoch, event);
}

fn lost(active: &mut Option<Active>, error: String) -> CastEvent {
    let released = stop(active).is_ok();
    CastEvent::Lost { error, released }
}

fn stop(active: &mut Option<Active>) -> Result<(), String> {
    if let Some(session) = active {
        session.waiting_for_stop = true;
        if let Err(error) = session.session.stop() {
            session.session.revoke_relay();
            return Err(error);
        }
        *active = None;
    }
    Ok(())
}

fn apply(session: &dlna::Session, action: Action) -> Result<CastEvent, String> {
    match action {
        Action::Pause(paused) => session.pause(paused).map(|()| CastEvent::Paused(paused)),
        Action::Seek(seconds) => session.seek(seconds).map(|()| CastEvent::Seeked),
        Action::Volume(volume) => session
            .set_volume(volume)
            .map(|()| CastEvent::Volume(volume)),
    }
}

fn emit(events: &mpsc::Sender<Message>, epoch: u64, event: CastEvent) {
    let _ = events.send(Message::Cast { epoch, event });
}

#[cfg(test)]
#[test]
fn stop_supersedes_a_saturated_control_queue() {
    let worker = CastWorker(Arc::new(Mailbox::default()));
    let mailbox = &worker.0;
    for _ in 0..ACTION_CAPACITY {
        mailbox.action(0, Action::Pause(true)).unwrap();
    }
    assert!(mailbox.action(0, Action::Pause(false)).is_err());
    assert!(mailbox.is_current(0));

    let (replaced, replaced_stop) = worker.stop();
    let (latest, _) = worker.stop();
    assert!(!mailbox.is_current(replaced));
    assert!(mailbox.action(replaced, Action::Pause(false)).is_err());
    assert!(replaced_stop.wait().is_err());
    assert!(
        matches!(mailbox.work(None), Some(Work::Lifecycle(epoch, Lifecycle::Stop(_))) if epoch == latest)
    );
    assert!(matches!(
        mailbox.work(Some(Instant::now())),
        Some(Work::Poll)
    ));
}

#[cfg(test)]
#[test]
fn unconfirmed_dlna_stop_blocks_another_renderer_until_retry() {
    use std::{fs, net::TcpStream};

    use dlna::tests::{Receiver, assert_relay_closed};

    let remote = Receiver::start();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("track.wav");
    fs::write(&file, b"RIFF data").unwrap();
    let (sender, events) = mpsc::channel();
    let worker = CastWorker::spawn(sender).unwrap();
    let first = worker.start(remote.renderer(), file.clone(), "Первый".into(), 0., false);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(2)).unwrap(),
        Message::Cast { epoch, event: CastEvent::Snapshot(_) } if epoch == first
    ));
    let address = remote.relay_address();
    let connect_timeout = Duration::from_millis(100);
    assert!(TcpStream::connect_timeout(&address, connect_timeout).is_ok());

    remote.set_soap_available(false);
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if matches!(event, Message::Cast { epoch, event: CastEvent::Lost { released: false, .. } } if epoch == first)
        {
            break;
        }
    }
    assert_relay_closed(address);

    let other = Receiver::start();
    let blocked = worker.start(other.renderer(), file.clone(), "Второй".into(), 0., false);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(2)).unwrap(),
        Message::Cast { epoch, event: CastEvent::Lost { released: false, .. } } if epoch == blocked
    ));
    remote.set_soap_available(true);
    worker.stop_detached().wait().unwrap();
    assert_eq!(remote.stops(), 1);
    let next = worker.start(other.renderer(), file, "Второй".into(), 0., false);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(2)).unwrap(),
        Message::Cast { epoch, event: CastEvent::Snapshot(_) } if epoch == next
    ));
    worker.stop_detached().wait().unwrap();
    assert_eq!(other.stops(), 1);
}
