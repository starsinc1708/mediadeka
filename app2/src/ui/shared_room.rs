mod playback;

#[cfg(all(test, feature = "capture", windows))]
mod native_tests;

pub(super) use playback::RoomQueue;

use std::{
    net::Ipv4Addr,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{ClipboardItem, Context, Task, Window};

use crate::{
    runtime,
    shared_listening::{
        IssuedInvite, MemberId, Snapshot,
        catalog::Catalog,
        executor,
        transport::{self, Guest, GuestState, Host, HostView, Invitation, TransportError},
    },
    storage::Store,
};

use self::playback::RoomPlayback;
use super::MainView;

const TICK: Duration = Duration::from_millis(50);
const BINDING_CHECK_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RoomStatus {
    Idle,
    Starting,
    Joining,
    Host,
    Guest,
}

pub(super) struct RoomPanelState {
    pub(super) status: RoomStatus,
    pub(super) addresses: Vec<Ipv4Addr>,
    pub(super) has_invite: bool,
    pub(super) members: Vec<MemberId>,
    pub(super) error: Option<String>,
}

pub(super) enum RoomAction {
    RefreshAddresses,
    Host {
        profile_id: String,
        address: Ipv4Addr,
    },
    Join {
        profile_id: String,
        code: String,
    },
    IssueInvite,
    RevokeInvite,
    RemoveMember(MemberId),
    Leave,
    Cancel,
}

#[derive(Default)]
pub(super) struct SharedRoom {
    generation: u64,
    active: Option<ActiveRoom>,
    pending: Option<(RoomStatus, Task<()>)>,
    monitor: Option<Task<()>>,
    addresses: Vec<Ipv4Addr>,
    address_task: Option<Task<()>>,
    error: Option<String>,
}

struct ActiveRoom {
    connection: Connection,
    catalog: Arc<Catalog>,
    snapshot: Option<Arc<Snapshot>>,
    members: Vec<MemberId>,
    invite: Option<IssuedInvite>,
    playback: RoomPlayback,
    recheck: Option<Task<()>>,
    checked_at: Instant,
}

enum Connection {
    Host(Host, tokio::sync::watch::Receiver<Option<HostView>>),
    Guest(Guest, tokio::sync::watch::Receiver<Option<GuestState>>),
}

impl Connection {
    fn status(&self) -> RoomStatus {
        match self {
            Self::Host(..) => RoomStatus::Host,
            Self::Guest(..) => RoomStatus::Guest,
        }
    }

    fn host(&self) -> Option<&Host> {
        match self {
            Self::Host(host, _) => Some(host),
            Self::Guest(..) => None,
        }
    }

    fn read(&self) -> Option<(Arc<Snapshot>, Vec<MemberId>, Option<u64>)> {
        match self {
            Self::Host(host, receiver) => receiver.borrow().as_ref().map(|view| {
                (
                    view.snapshot.clone(),
                    view.members.clone(),
                    Some(host.now_ms()),
                )
            }),
            Self::Guest(guest, receiver) => {
                receiver.has_changed().ok()?;
                let GuestState { snapshot, clock } = receiver.borrow().clone()?;
                let host_tick = clock.and_then(|sample| sample.host_tick(guest.now_ms()));
                Some((snapshot, Vec::new(), host_tick))
            }
        }
    }
}

enum Start {
    Host(Ipv4Addr),
    Join(Invitation),
}

impl Start {
    fn status(&self) -> RoomStatus {
        match self {
            Self::Host(_) => RoomStatus::Starting,
            Self::Join(_) => RoomStatus::Joining,
        }
    }

    async fn connect(self, catalog: &Catalog) -> Result<Connection, TransportError> {
        let library = catalog.library_id();
        executor::run(async move {
            match self {
                Self::Host(address) => {
                    let host = Host::bind(address, library).await?;
                    let view = host.subscribe();
                    Ok(Connection::Host(host, view))
                }
                Self::Join(invitation) => {
                    let guest = Guest::connect(invitation, library).await?;
                    let view = guest.subscribe();
                    Ok(Connection::Guest(guest, view))
                }
            }
        })
        .await
    }
}

impl MainView {
    pub(super) fn shared_room_transition_active(&self) -> bool {
        self.shared_room.pending.is_some() || self.shared_room.active.is_some()
    }

    pub(super) fn shared_room_panel_state(&self) -> RoomPanelState {
        let room = &self.shared_room;
        let active = room.active.as_ref();
        RoomPanelState {
            status: active.map_or_else(
                || {
                    room.pending
                        .as_ref()
                        .map_or(RoomStatus::Idle, |(status, _)| *status)
                },
                |room| room.connection.status(),
            ),
            addresses: room.addresses.clone(),
            has_invite: active.is_some_and(|room| room.invite.is_some()),
            members: active.map_or_else(Vec::new, |room| room.members.clone()),
            error: room.error.clone(),
        }
    }

    pub(super) fn dispatch_shared_room_action(
        &mut self,
        action: RoomAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            RoomAction::RefreshAddresses => self.refresh_room_addresses(cx),
            RoomAction::Host {
                profile_id,
                address,
            } => self.start_shared_room(profile_id, Start::Host(address), cx),
            RoomAction::Join { profile_id, code } => match Invitation::parse(code.trim()) {
                Ok(invitation) => self.start_shared_room(profile_id, Start::Join(invitation), cx),
                Err(error) => self.shared_room.error = Some(transport_message(error).into()),
            },
            RoomAction::IssueInvite => self.copy_room_invitation(cx),
            RoomAction::RevokeInvite => {
                if let Some(room) = &mut self.shared_room.active
                    && let Some(host) = room.connection.host()
                    && let Some(invite) = room.invite.take()
                {
                    host.revoke_invite(invite.id);
                    self.shared_room.error = None;
                }
            }
            RoomAction::RemoveMember(member) => {
                if let Some(host) = self
                    .shared_room
                    .active
                    .as_ref()
                    .and_then(|room| room.connection.host())
                {
                    host.remove_member(member);
                }
            }
            RoomAction::Leave | RoomAction::Cancel => self.leave_shared_room(None, cx),
        }
        cx.notify();
    }

    fn refresh_room_addresses(&mut self, cx: &mut Context<Self>) {
        if self.shared_room.address_task.is_some() {
            return;
        }
        self.shared_room.address_task = Some(cx.spawn(async move |view, cx| {
            let result = executor::run(transport::local_addresses()).await;
            let _ = view.update(cx, |view, cx| {
                view.shared_room.address_task = None;
                match result {
                    Ok(addresses) => view.shared_room.addresses = addresses,
                    Err(error) => view.shared_room.error = Some(transport_message(error).into()),
                }
                cx.notify();
            });
        }));
    }

    fn start_shared_room(&mut self, profile: String, start: Start, cx: &mut Context<Self>) {
        if self.shared_room_transition_active() {
            return;
        }
        if !self.player.read(cx).can_start_shared_room() {
            self.shared_room.error =
                Some("Закройте видео и дождитесь восстановления очереди перед входом.".into());
            return;
        }
        self.shared_room.error = None;
        self.shared_room.generation += 1;
        let generation = self.shared_room.generation;
        let status = start.status();
        let task = cx.spawn(async move |view, cx| {
            let catalog = runtime::database()
                .spawn(move || {
                    let store = Store::open_default().ok()?;
                    Catalog::open(&store, &profile).ok()
                })
                .await;
            let started = match catalog {
                Some(catalog) => start
                    .connect(&catalog)
                    .await
                    .map(|connection| (connection, catalog))
                    .map_err(transport_message),
                None => Err("Подключите этот профиль OpenSubsonic заново."),
            };
            let _ = view.update(cx, |view, cx| {
                if view.shared_room.generation == generation {
                    view.shared_room.pending = None;
                    match started {
                        Ok((connection, catalog)) => {
                            view.enter_shared_room(connection, catalog, cx)
                        }
                        Err(error) => view.shared_room.error = Some(error.into()),
                    }
                    cx.notify();
                }
            });
        });
        self.shared_room.pending = Some((status, task));
    }

    fn enter_shared_room(
        &mut self,
        connection: Connection,
        catalog: Catalog,
        cx: &mut Context<Self>,
    ) {
        let host = connection.host().is_some();
        if !self
            .player
            .update(cx, |player, cx| player.begin_shared_room(host, cx))
        {
            self.shared_room.error =
                Some("Закройте видео и дождитесь восстановления очереди перед входом.".into());
            return;
        }
        self.shared_room.active = Some(ActiveRoom {
            connection,
            catalog: Arc::new(catalog),
            snapshot: None,
            members: Vec::new(),
            invite: None,
            playback: RoomPlayback::default(),
            recheck: None,
            checked_at: Instant::now(),
        });
        let generation = self.shared_room.generation;
        self.shared_room.monitor = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let running = view.update(cx, |view, cx| {
                    if view.shared_room.generation != generation {
                        return false;
                    }
                    view.tick_shared_room(cx)
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub(super) fn leave_shared_room(&mut self, error: Option<&str>, cx: &mut Context<Self>) {
        self.shared_room.generation += 1;
        self.shared_room.pending = None;
        self.shared_room.monitor = None;
        if let Some(mut room) = self.shared_room.active.take() {
            let connection = &mut room.connection;
            match connection {
                Connection::Host(host, _) => host.close(),
                Connection::Guest(guest, _) => guest.leave(),
            }
            self.player
                .update(cx, |player, cx| player.end_shared_room(cx));
        }
        self.shared_room.error = error.map(str::to_owned);
        cx.notify();
    }

    fn copy_room_invitation(&mut self, cx: &mut Context<Self>) {
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        let Some(host) = room.connection.host() else {
            return;
        };
        if let Some(previous) = room.invite.take() {
            host.revoke_invite(previous.id);
        }
        match host.issue_invite() {
            Ok((invitation, issued)) => match invitation.encode() {
                Ok(code) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(code));
                    room.invite = Some(issued);
                    self.shared_room.error = None;
                }
                Err(error) => {
                    host.revoke_invite(issued.id);
                    self.shared_room.error = Some(transport_message(error).into());
                }
            },
            Err(error) => self.shared_room.error = Some(transport_message(error).into()),
        }
    }

    fn tick_shared_room(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(room) = self.shared_room.active.as_mut() else {
            return false;
        };
        let Some((snapshot, members, host_tick)) = room.connection.read() else {
            self.leave_shared_room(Some("Связь с комнатой потеряна."), cx);
            return false;
        };
        let changed = room
            .snapshot
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &snapshot));
        let members_changed = room.members != members;
        room.members = members;
        let invite_changed = room
            .invite
            .as_ref()
            .zip(room.connection.host())
            .is_some_and(|(invite, host)| {
                invite.expires_at_ms <= host.now_ms() || !host.invite_pending(invite.id)
            });
        if invite_changed {
            room.invite = None;
        }
        if changed {
            room.snapshot = Some(snapshot.clone());
        }
        self.verify_room_binding(cx);
        self.tick_room_playback(snapshot, host_tick, cx);
        if changed || members_changed || invite_changed {
            cx.notify();
        }
        true
    }

    fn verify_room_binding(&mut self, cx: &mut Context<Self>) {
        let Some(room) = &mut self.shared_room.active else {
            return;
        };
        if room.recheck.is_some() || room.checked_at.elapsed() < BINDING_CHECK_INTERVAL {
            return;
        }
        let generation = self.shared_room.generation;
        let catalog = room.catalog.clone();
        room.recheck = Some(cx.spawn(async move |view, cx| {
            let current = runtime::database()
                .spawn(move || Store::open_default().is_ok_and(|store| catalog.is_current(&store)))
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.shared_room.generation != generation {
                    return;
                }
                if current {
                    if let Some(room) = &mut view.shared_room.active {
                        room.recheck = None;
                        room.checked_at = Instant::now();
                    }
                } else {
                    view.leave_shared_room(Some("Подключение OpenSubsonic изменилось."), cx);
                }
            });
        }));
    }
}

fn transport_message(error: TransportError) -> &'static str {
    match error {
        TransportError::AddressUnavailable => "Комната доступна в общей локальной сети.",
        TransportError::InvalidInvitation => "Проверьте код приглашения.",
        TransportError::LibraryMismatch => "Выберите профиль той же библиотеки OpenSubsonic.",
        TransportError::JoinDenied => "Приглашение недействительно или комната заполнена.",
        TransportError::TimedOut => "Комната не ответила вовремя.",
        TransportError::Security | TransportError::Protocol => {
            "Не удалось подтвердить защищённое подключение."
        }
        TransportError::Connection => "Не удалось связаться с комнатой.",
        TransportError::Room(_) => "Не удалось выполнить действие в комнате.",
    }
}
