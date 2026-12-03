use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Instant,
};

use tokio::{
    io::{AsyncRead, AsyncWrite, split},
    sync::{oneshot, watch},
    time::{self, Instant as Deadline, MissedTickBehavior, timeout_at},
};

use super::{
    EXCHANGE_TIMEOUT, JOIN_TIMEOUT, PING_INTERVAL, TransportError, network, tick, tls,
    wire::{
        self, GuestFrame, HostFrame, Invitation, JoinRequest, MAX_CONTROL_BYTES, MAX_FRAME_BYTES,
    },
};
use crate::shared_listening::{ClockSample, Follower, LibraryId, Snapshot};

const CLOCK_SAMPLE_WINDOW: usize = 8;
const MAX_PENDING_PINGS: usize = 5;

pub(crate) struct Guest {
    origin: Instant,
    view: watch::Receiver<Option<GuestState>>,
    leave: Option<oneshot::Sender<()>>,
}

#[derive(Clone)]
pub(crate) struct GuestState {
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) clock: Option<Arc<ClockSample>>,
}

impl Guest {
    pub(crate) async fn connect(
        invitation: Invitation,
        library: LibraryId,
    ) -> Result<Self, TransportError> {
        if invitation.library != library {
            return Err(TransportError::LibraryMismatch);
        }
        let origin = Instant::now();
        let (stream, interface, follower) = time::timeout(JOIN_TIMEOUT, async {
            let connector = tls::connector(invitation.ca)?;
            let (stream, interface) = network::connect(invitation.endpoint).await?;
            let mut stream = connector
                .connect(tls::server_name(*invitation.endpoint.ip()), stream)
                .await
                .map_err(|_| TransportError::Security)?;
            if stream.get_ref().1.alpn_protocol() != Some(tls::ALPN) {
                return Err(TransportError::Protocol);
            }
            let frame = JoinRequest::Join {
                invite: invitation.id.0,
                secret: invitation.token,
                library: library.0,
            };
            wire::write_frame(&mut stream, &frame, MAX_CONTROL_BYTES).await?;
            let response = wire::read_frame(&mut stream, MAX_FRAME_BYTES).await?;
            let follower = match response {
                HostFrame::Welcome {
                    library: host_library,
                    snapshot,
                } if host_library == library.0 => {
                    Follower::new(snapshot.try_into()?).map_err(|_| TransportError::Protocol)?
                }
                HostFrame::Denied {} => return Err(TransportError::JoinDenied),
                _ => return Err(TransportError::Protocol),
            };
            Ok((stream, interface, follower))
        })
        .await??;
        let state = GuestState {
            snapshot: Arc::new(follower.snapshot().clone()),
            clock: None,
        };
        let (view, guest_view) = watch::channel(Some(state));
        let (leave, departed) = oneshot::channel();
        tokio::spawn(async move {
            let (mut reader, mut writer) = split(stream);
            let pending = Mutex::new(VecDeque::new());
            tokio::select! {
                _ = interface.until_unavailable() => {}
                _ = read_host(&mut reader, origin, &pending, follower, &view) => {}
                _ = write_host(&mut writer, origin, &pending, departed) => {}
            }
            view.send_replace(None);
        });
        Ok(Self {
            origin,
            view: guest_view,
            leave: Some(leave),
        })
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<GuestState>> {
        self.view.clone()
    }

    pub(crate) fn now_ms(&self) -> u64 {
        tick(self.origin)
    }

    pub(crate) fn leave(&mut self) {
        if let Some(leave) = self.leave.take() {
            let _ = leave.send(());
        }
    }
}

struct PendingPing {
    id: u64,
    sent_ms: u64,
}

async fn write_host(
    writer: &mut (impl AsyncWrite + Unpin),
    origin: Instant,
    pending: &Mutex<VecDeque<PendingPing>>,
    mut departed: oneshot::Receiver<()>,
) -> Result<(), TransportError> {
    let mut timer = time::interval(PING_INTERVAL);
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_id = 0u64;
    loop {
        tokio::select! {
            biased;
            _ = &mut departed => {
                return wire::write_frame(writer, &GuestFrame::Leave {}, MAX_CONTROL_BYTES).await;
            }
            _ = timer.tick() => {}
        }
        last_id = last_id.checked_add(1).ok_or(TransportError::Protocol)?;
        {
            let mut pending = pending.lock().map_err(|_| TransportError::Connection)?;
            if pending.len() == MAX_PENDING_PINGS {
                pending.pop_front();
            }
            pending.push_back(PendingPing {
                id: last_id,
                sent_ms: tick(origin),
            });
        }
        wire::write_frame(writer, &GuestFrame::Ping { id: last_id }, MAX_CONTROL_BYTES).await?;
    }
}

async fn read_host(
    reader: &mut (impl AsyncRead + Unpin),
    origin: Instant,
    pending: &Mutex<VecDeque<PendingPing>>,
    mut follower: Follower,
    view: &watch::Sender<Option<GuestState>>,
) -> Result<(), TransportError> {
    let mut deadline = Deadline::now() + EXCHANGE_TIMEOUT;
    let mut samples = VecDeque::with_capacity(CLOCK_SAMPLE_WINDOW);
    loop {
        let frame = timeout_at(deadline, wire::read_frame(reader, MAX_FRAME_BYTES)).await??;
        match frame {
            HostFrame::Snapshot { snapshot } => {
                if follower
                    .apply(snapshot.try_into()?)
                    .map_err(|_| TransportError::Protocol)?
                {
                    view.send_modify(|current| {
                        if let Some(current) = current {
                            current.snapshot = Arc::new(follower.snapshot().clone());
                        }
                    });
                }
            }
            HostFrame::Pong {
                id,
                received_ms,
                sent_ms,
            } => {
                let local_received_ms = tick(origin);
                let Some(ping) = take_ping(pending, id)? else {
                    continue;
                };
                let Some(sample) =
                    ClockSample::measure(ping.sent_ms, received_ms, sent_ms, local_received_ms)
                else {
                    continue;
                };
                deadline = Deadline::now() + EXCHANGE_TIMEOUT;
                if samples.len() == CLOCK_SAMPLE_WINDOW {
                    samples.pop_front();
                }
                samples.push_back(Arc::new(sample));
                let best = samples
                    .iter()
                    .min_by_key(|sample| sample.round_trip_ms())
                    .cloned();
                view.send_modify(|current| {
                    if let Some(current) = current {
                        current.clock = best;
                    }
                });
            }
            _ => return Err(TransportError::Protocol),
        }
    }
}

fn take_ping(
    pending: &Mutex<VecDeque<PendingPing>>,
    id: u64,
) -> Result<Option<PendingPing>, TransportError> {
    let mut pending = pending.lock().map_err(|_| TransportError::Connection)?;
    let Some(index) = pending.iter().position(|item| item.id == id) else {
        return Ok(None);
    };
    Ok(pending.remove(index))
}
