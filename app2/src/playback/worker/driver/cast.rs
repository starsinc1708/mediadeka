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

pub(in crate::playback::worker) enum CastEvent {
    Snapshot(dlna::Snapshot),
    Paused(bool),
    Seeked,
    Volume(u32),
    Lost(String),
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
    Stop,
    StopForVideo(
        async_channel::Sender<Result<Option<f64>, String>>,
        Option<f64>,
    ),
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
            return Err("Устройство DLNA занято или недоступно.".into());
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

    pub(super) fn stop(&self) -> u64 {
        self.0.lifecycle(Lifecycle::Stop)
    }

    pub(super) fn stop_for_video(
        &self,
        reply: async_channel::Sender<Result<Option<f64>, String>>,
        position: Option<f64>,
    ) {
        self.0.lifecycle(Lifecycle::StopForVideo(reply, position));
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
}

fn run(mailbox: &Mailbox, events: &mpsc::Sender<Message>) {
    let mut active: Option<Active> = None;
    while let Some(work) = mailbox.work(active.as_ref().map(|session| session.next_poll)) {
        match work {
            Work::Lifecycle(epoch, command) => {
                let stopped = stop(&mut active);
                match command {
                    Lifecycle::Start {
                        renderer,
                        path,
                        title,
                        position,
                        paused,
                    } if mailbox.is_current(epoch) => {
                        match renderer.start(&path, &title, position, paused) {
                            Ok(session) if mailbox.is_current(epoch) => {
                                let now = Instant::now();
                                active = Some(Active {
                                    epoch,
                                    session,
                                    next_poll: now,
                                    confirmation: Some((now + START_CONFIRM_TIMEOUT, paused)),
                                    failed_poll: false,
                                });
                            }
                            Ok(session) => {
                                let _ = session.stop();
                            }
                            Err(error) => emit(events, epoch, CastEvent::Lost(error)),
                        }
                    }
                    Lifecycle::Start { .. } => {}
                    Lifecycle::Stop => emit(events, epoch, CastEvent::Stopped(stopped)),
                    Lifecycle::StopForVideo(reply, position) => {
                        let _ = reply.try_send(stopped.map(|()| position));
                    }
                }
            }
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
            let _ = stop(active);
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
            let _ = stop(active);
            CastEvent::Lost("Устройство DLNA не подтвердило запуск воспроизведения.".into())
        }
        Ok(_) => {
            session.failed_poll = false;
            return;
        }
        Err(_) if !session.failed_poll => {
            session.failed_poll = true;
            return;
        }
        Err(error) => {
            let _ = stop(active);
            CastEvent::Lost(error)
        }
    };
    emit(events, epoch, event);
}

fn stop(active: &mut Option<Active>) -> Result<(), String> {
    active.take().map_or(Ok(()), |active| active.session.stop())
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
    let mailbox = Mailbox::default();
    for _ in 0..ACTION_CAPACITY {
        mailbox.action(0, Action::Pause(true)).unwrap();
    }
    assert!(mailbox.action(0, Action::Pause(false)).is_err());
    assert!(mailbox.is_current(0));

    let replaced = mailbox.lifecycle(Lifecycle::Stop);
    let latest = mailbox.lifecycle(Lifecycle::Stop);
    assert!(!mailbox.is_current(replaced));
    assert!(mailbox.action(replaced, Action::Pause(false)).is_err());
    assert!(
        matches!(mailbox.work(None), Some(Work::Lifecycle(epoch, Lifecycle::Stop)) if epoch == latest)
    );
    assert!(matches!(
        mailbox.work(Some(Instant::now())),
        Some(Work::Poll)
    ));
}
