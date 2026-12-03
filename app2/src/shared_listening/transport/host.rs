use std::{
    collections::{BTreeMap, VecDeque},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::{
    io::{AsyncRead, AsyncWrite, split},
    net::{TcpListener, TcpStream},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant as Deadline, timeout_at},
};
use tokio_rustls::{TlsAcceptor, rustls::pki_types::CertificateDer};

use super::{
    EXCHANGE_TIMEOUT, JOIN_TIMEOUT, TransportError, network, random_bytes, tick, tls,
    wire::{
        self, GuestFrame, HostFrame, Invitation, JoinRequest, MAX_CONTROL_BYTES, MAX_FRAME_BYTES,
    },
};
use crate::shared_listening::{
    InviteDigest, InviteId, IssuedInvite, LibraryId, MemberId, QueueEdit, Room, RoomError,
    Snapshot, Timeline, Welcome,
};

const MAX_PENDING_CONNECTIONS: usize = 8;
const MAX_PINGS_PER_SECOND: usize = 4;

pub(crate) struct Host {
    state: Arc<HostState>,
    endpoint: SocketAddrV4,
    ca: CertificateDer<'static>,
}

#[derive(Clone)]
pub(crate) struct HostView {
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) members: Vec<MemberId>,
}

impl Host {
    pub(crate) async fn bind(
        address: Ipv4Addr,
        library: LibraryId,
    ) -> Result<Self, TransportError> {
        let interface = network::selected(address).await?;
        let (acceptor, ca) = tls::acceptor(address)?;
        let listener = TcpListener::bind(SocketAddrV4::new(address, 0))
            .await
            .map_err(|_| TransportError::AddressUnavailable)?;
        let SocketAddr::V4(endpoint) = listener.local_addr()? else {
            return Err(TransportError::AddressUnavailable);
        };
        let state = Arc::new(HostState::new(library)?);
        tokio::spawn(serve(
            listener,
            interface,
            acceptor,
            Serving(Arc::clone(&state)),
        ));
        Ok(Self {
            state,
            endpoint,
            ca,
        })
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<HostView>> {
        self.state.view.subscribe()
    }

    pub(crate) fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.state
            .view
            .borrow()
            .as_ref()
            .map(|view| Arc::clone(&view.snapshot))
    }

    pub(crate) fn now_ms(&self) -> u64 {
        tick(self.state.origin)
    }

    pub(crate) fn issue_invite(&self) -> Result<(Invitation, IssuedInvite), TransportError> {
        let token = random_bytes()?;
        let issued = self.state.issue_invite(&token)?;
        let invitation = Invitation {
            endpoint: self.endpoint,
            ca: self.ca.clone(),
            id: issued.id,
            token,
            library: self.state.library,
        };
        Ok((invitation, issued))
    }

    pub(crate) fn revoke_invite(&self, id: InviteId) -> bool {
        self.state.lock().room.revoke_invite(id)
    }

    pub(crate) fn invite_pending(&self, id: InviteId) -> bool {
        self.state.lock().room.invites.pending(id, self.now_ms())
    }

    pub(crate) fn remove_member(&self, id: MemberId) -> bool {
        self.state.remove_member(id)
    }

    pub(crate) fn edit_queue(&self, expected: u64, edit: QueueEdit) -> Result<bool, RoomError> {
        self.state.update(|room| room.edit_queue(expected, edit))
    }

    pub(crate) fn set_timeline(
        &self,
        expected: u64,
        timeline: Timeline,
    ) -> Result<bool, RoomError> {
        self.state
            .update(|room| room.set_timeline(expected, timeline))
    }

    pub(crate) fn finish(&self, generation: u64) -> Result<bool, RoomError> {
        self.state.update(|room| room.finish(generation))
    }

    pub(crate) fn close(&self) {
        self.state.close();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.close();
    }
}

type InviteMac = Hmac<Sha256>;

struct HostState {
    library: LibraryId,
    origin: Instant,
    state: Mutex<HostRoom>,
    view: watch::Sender<Option<HostView>>,
}

struct HostRoom {
    room: Room,
    peers: BTreeMap<MemberId, oneshot::Sender<()>>,
    last_member: u64,
    invite_mac: Option<InviteMac>,
}

impl HostState {
    fn new(library: LibraryId) -> Result<Self, TransportError> {
        let key = random_bytes()?;
        let invite_mac = InviteMac::new_from_slice(&key).map_err(|_| TransportError::Security)?;
        let room = Room::new(library);
        let (view, _) = watch::channel(room_view(&room));
        Ok(Self {
            library,
            origin: Instant::now(),
            state: Mutex::new(HostRoom {
                room,
                peers: BTreeMap::new(),
                last_member: 0,
                invite_mac: Some(invite_mac),
            }),
            view,
        })
    }

    fn lock(&self) -> MutexGuard<'_, HostRoom> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn issue_invite(&self, token: &[u8; 32]) -> Result<IssuedInvite, RoomError> {
        let mut state = self.lock();
        let mut mac = state.invite_mac.clone().ok_or(RoomError::Closed)?;
        mac.update(token);
        let digest = InviteDigest(mac.finalize().into_bytes().into());
        state.room.issue_invite(tick(self.origin), digest)
    }

    fn join(self: &Arc<Self>, request: JoinRequest) -> Result<(Welcome, Membership), RoomError> {
        let JoinRequest::Join {
            invite,
            secret,
            library,
        } = request;
        let mut state = self.lock();
        let mut mac = state.invite_mac.clone().ok_or(RoomError::JoinDenied)?;
        mac.update(&secret);
        let id = MemberId(
            state
                .last_member
                .checked_add(1)
                .ok_or(RoomError::JoinDenied)?,
        );
        let welcome = state.room.join(
            id,
            LibraryId(library),
            InviteId(invite),
            tick(self.origin),
            |digest| mac.verify_slice(&digest.0).is_ok(),
        )?;
        let (stop, departed) = oneshot::channel();
        state.last_member = id.0;
        state.peers.insert(id, stop);
        self.view.send_replace(room_view(&state.room));
        Ok((
            welcome,
            Membership {
                id,
                host: Arc::clone(self),
                departed,
            },
        ))
    }

    fn remove_member(&self, id: MemberId) -> bool {
        let mut state = self.lock();
        if !state.room.remove_member(id) {
            return false;
        }
        state.peers.remove(&id);
        self.view.send_replace(room_view(&state.room));
        true
    }

    fn update(
        &self,
        command: impl FnOnce(&mut Room) -> Result<bool, RoomError>,
    ) -> Result<bool, RoomError> {
        let mut state = self.lock();
        let changed = command(&mut state.room)?;
        if changed {
            self.view.send_replace(room_view(&state.room));
        }
        Ok(changed)
    }

    fn close(&self) {
        let mut state = self.lock();
        if state.room.snapshot().is_none() {
            return;
        }
        state.room.close();
        state.peers.clear();
        state.invite_mac = None;
        self.view.send_replace(None);
    }
}

fn room_view(room: &Room) -> Option<HostView> {
    Some(HostView {
        snapshot: Arc::new(room.snapshot()?.clone()),
        members: room.members().collect(),
    })
}

struct Membership {
    id: MemberId,
    host: Arc<HostState>,
    departed: oneshot::Receiver<()>,
}

impl Drop for Membership {
    fn drop(&mut self) {
        self.host.remove_member(self.id);
    }
}

struct Serving(Arc<HostState>);

impl Drop for Serving {
    fn drop(&mut self) {
        self.0.close();
    }
}

async fn serve(
    listener: TcpListener,
    interface: network::Interface,
    acceptor: TlsAcceptor,
    serving: Serving,
) {
    let state = &serving.0;
    let mut peers = JoinSet::new();
    let pending = Arc::new(Semaphore::new(MAX_PENDING_CONNECTIONS));
    let mut view = state.view.subscribe();
    let removed = interface.until_unavailable();
    tokio::pin!(removed);
    loop {
        tokio::select! {
            biased;
            _ = view.wait_for(Option::is_none) => break,
            _ = &mut removed => break,
            _ = peers.join_next(), if !peers.is_empty() => {}
            incoming = listener.accept() => {
                let Ok((stream, address)) = incoming else { break };
                let Ok(permit) = Arc::clone(&pending).try_acquire_owned() else { continue };
                if interface.allows_peer(address) && stream.set_nodelay(true).is_ok() {
                    let deadline = Deadline::now() + JOIN_TIMEOUT;
                    peers.spawn(serve_peer(stream, acceptor.clone(), Arc::clone(state), permit, deadline));
                }
            }
        }
    }
}

async fn serve_peer(
    stream: TcpStream,
    acceptor: TlsAcceptor,
    host: Arc<HostState>,
    pending: OwnedSemaphorePermit,
    deadline: Deadline,
) {
    let negotiation = async {
        let mut stream = acceptor.accept(stream).await?;
        if stream.get_ref().1.alpn_protocol() != Some(tls::ALPN) {
            return Err(TransportError::Protocol);
        }
        let join: JoinRequest = wire::read_frame(&mut stream, MAX_CONTROL_BYTES).await?;
        Ok::<_, TransportError>((stream, join))
    };
    let Ok(Ok((mut stream, request))) = timeout_at(deadline, negotiation).await else {
        return;
    };
    let Ok((welcome, mut membership)) = host.join(request) else {
        let _ = timeout_at(
            deadline,
            wire::write_frame(&mut stream, &HostFrame::Denied {}, MAX_FRAME_BYTES),
        )
        .await;
        return;
    };
    drop(pending);
    let conversation = async {
        let revision = welcome.snapshot.revision;
        let frame = HostFrame::Welcome {
            library: welcome.library.0,
            snapshot: (&welcome.snapshot).into(),
        };
        timeout_at(
            deadline,
            wire::write_frame(&mut stream, &frame, MAX_FRAME_BYTES),
        )
        .await??;
        let (mut reader, mut writer) = split(stream);
        let (pings, incoming) = mpsc::channel(MAX_PINGS_PER_SECOND);
        tokio::select! {
            result = read_guest(&mut reader, host.origin, pings) => result,
            result = write_guest(&mut writer, host.origin, host.view.subscribe(), incoming, revision) => result,
        }
    };
    tokio::select! {
        biased;
        _ = &mut membership.departed => {}
        _ = conversation => {}
    }
}

struct Ping {
    id: u64,
    received_ms: u64,
}

async fn read_guest(
    reader: &mut (impl AsyncRead + Unpin),
    origin: Instant,
    pings: mpsc::Sender<Ping>,
) -> Result<(), TransportError> {
    let mut recent = VecDeque::with_capacity(MAX_PINGS_PER_SECOND);
    loop {
        let frame = tokio::time::timeout(
            EXCHANGE_TIMEOUT,
            wire::read_frame(reader, MAX_CONTROL_BYTES),
        )
        .await??;
        match frame {
            GuestFrame::Leave {} => return Ok(()),
            GuestFrame::Ping { id } => {
                let now = Deadline::now();
                while recent
                    .front()
                    .is_some_and(|time| now - *time >= Duration::from_secs(1))
                {
                    recent.pop_front();
                }
                if recent.len() == MAX_PINGS_PER_SECOND || id == 0 {
                    return Err(TransportError::Protocol);
                }
                recent.push_back(now);
                pings
                    .try_send(Ping {
                        id,
                        received_ms: tick(origin),
                    })
                    .map_err(|_| TransportError::Protocol)?;
            }
        }
    }
}

async fn write_guest(
    writer: &mut (impl AsyncWrite + Unpin),
    origin: Instant,
    mut view: watch::Receiver<Option<HostView>>,
    mut pings: mpsc::Receiver<Ping>,
    mut revision: u64,
) -> Result<(), TransportError> {
    view.mark_changed();
    loop {
        let frame = tokio::select! {
            biased;
            ping = pings.recv() => {
                let Some(ping) = ping else { return Ok(()) };
                HostFrame::Pong { id: ping.id, received_ms: ping.received_ms, sent_ms: tick(origin) }
            }
            change = view.changed() => {
                change.map_err(|_| TransportError::Connection)?;
                let snapshot = view.borrow_and_update().as_ref().map(|view| Arc::clone(&view.snapshot));
                let Some(snapshot) = snapshot else { return Ok(()) };
                if snapshot.revision <= revision {
                    continue;
                }
                revision = snapshot.revision;
                HostFrame::Snapshot { snapshot: snapshot.as_ref().into() }
            }
        };
        wire::write_frame(writer, &frame, MAX_FRAME_BYTES).await?;
    }
}
