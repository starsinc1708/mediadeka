use std::{net::Ipv4Addr, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, duplex},
    net::TcpStream,
    time::timeout,
};

use super::{
    Guest, Host, Invitation, TransportError, tls,
    wire::{self, GuestFrame, HostFrame, JoinRequest, MAX_CONTROL_BYTES, MAX_FRAME_BYTES},
};
use crate::shared_listening::{LibraryId, QueueEdit, SongId, Timeline};

const LIBRARY: LibraryId = LibraryId([42; 32]);
const OTHER_LIBRARY: LibraryId = LibraryId([21; 32]);
const TEST_TIMEOUT: Duration = Duration::from_secs(3);

async fn room() -> Host {
    Host::bind(Ipv4Addr::LOCALHOST, LIBRARY).await.unwrap()
}

fn invite(host: &Host) -> (String, Invitation) {
    let (invitation, _) = host.issue_invite().unwrap();
    let code = invitation.encode().unwrap();
    (code, invitation)
}

#[tokio::test]
async fn pinned_room_sends_the_timeline_until_host_removes_the_member() {
    let host = room().await;
    let mut host_view = host.subscribe();
    let (_, invitation) = invite(&host);
    let invite_id = invitation.id;
    assert!(host.invite_pending(invite_id));
    let guest = Guest::connect(invitation, LIBRARY).await.unwrap();
    assert!(!host.invite_pending(invite_id));
    let (_, replacement) = invite(&host);
    assert!(host.invite_pending(replacement.id));
    let mut guest_view = guest.subscribe();
    let member = timeout(
        TEST_TIMEOUT,
        host_view.wait_for(|view| view.as_ref().is_some_and(|view| !view.members.is_empty())),
    )
    .await
    .unwrap()
    .unwrap()
    .as_ref()
    .unwrap()
    .members[0];
    assert!(
        host.edit_queue(
            0,
            QueueEdit::Append(vec![SongId::new(String::from("room-track")).unwrap()])
        )
        .unwrap()
    );
    let entry = host.snapshot().unwrap().queue[0].id;
    let timeline = Timeline::Playing {
        entry,
        position_ms: 100,
        effective_at_ms: host.now_ms() + 500,
    };
    assert!(host.set_timeline(1, timeline).unwrap());
    let latest = timeout(
        TEST_TIMEOUT,
        guest_view.wait_for(|view| {
            view.as_ref()
                .is_some_and(|state| state.snapshot.revision == 2 && state.clock.is_some())
        }),
    )
    .await
    .unwrap()
    .unwrap()
    .clone()
    .unwrap();
    assert_eq!(latest.snapshot.timeline, timeline);
    assert_eq!(latest.snapshot.queue[0].song.as_str(), "room-track");
    assert!(latest.clock.unwrap().host_tick(guest.now_ms()).is_some());

    assert!(host.remove_member(member));
    assert!(host.invite_pending(replacement.id));
    timeout(TEST_TIMEOUT, guest_view.wait_for(Option::is_none))
        .await
        .unwrap()
        .unwrap();
    assert!(guest_view.borrow().is_none());
    assert!(host_view.borrow().as_ref().unwrap().members.is_empty());
}

#[tokio::test]
async fn simultaneous_join_consumes_a_code_once_and_rejects_reuse() {
    let host = room().await;
    let (code, invitation) = invite(&host);
    let duplicate = Invitation::parse(&code).unwrap();
    let (first, second) = tokio::join!(
        Guest::connect(invitation, LIBRARY),
        Guest::connect(duplicate, LIBRARY)
    );
    let mut guest = match (first, second) {
        (Ok(guest), Err(TransportError::JoinDenied))
        | (Err(TransportError::JoinDenied), Ok(guest)) => guest,
        _ => panic!("expected one admitted guest"),
    };
    let mut host_view = host.subscribe();
    guest.leave();
    timeout(
        TEST_TIMEOUT,
        host_view.wait_for(|view| view.as_ref().is_some_and(|view| view.members.is_empty())),
    )
    .await
    .unwrap()
    .unwrap();
    let repeated = Guest::connect(Invitation::parse(&code).unwrap(), LIBRARY).await;
    assert!(matches!(repeated, Err(TransportError::JoinDenied)));
}

#[tokio::test]
async fn invalid_room_authority_or_library_cannot_consume_an_invitation() {
    let host = room().await;
    let (code, invitation) = invite(&host);
    assert!(matches!(
        Guest::connect(invitation, OTHER_LIBRARY).await,
        Err(TransportError::LibraryMismatch)
    ));
    let mut wrong_ca = Invitation::parse(&code).unwrap();
    wrong_ca.ca = tls::acceptor(Ipv4Addr::LOCALHOST).unwrap().1;
    assert!(matches!(
        Guest::connect(wrong_ca, LIBRARY).await,
        Err(TransportError::Security)
    ));

    let invitation = Invitation::parse(&code).unwrap();
    let connector = tls::connector(invitation.ca.clone()).unwrap();
    let stream = TcpStream::connect(invitation.endpoint).await.unwrap();
    assert!(
        connector
            .connect(tls::server_name(Ipv4Addr::new(127, 0, 0, 2)), stream)
            .await
            .is_err()
    );

    let stream = TcpStream::connect(invitation.endpoint).await.unwrap();
    let mut stream = connector
        .connect(tls::server_name(*invitation.endpoint.ip()), stream)
        .await
        .unwrap();
    let invalid = JoinRequest::Join {
        invite: invitation.id.0,
        secret: invitation.token,
        library: OTHER_LIBRARY.0,
    };
    wire::write_frame(&mut stream, &invalid, MAX_CONTROL_BYTES)
        .await
        .unwrap();
    assert!(matches!(
        wire::read_frame::<HostFrame>(&mut stream, MAX_CONTROL_BYTES)
            .await
            .unwrap(),
        HostFrame::Denied {}
    ));
    let guest = Guest::connect(invitation, LIBRARY).await.unwrap();
    let mut guest_view = guest.subscribe();
    host.close();
    timeout(TEST_TIMEOUT, guest_view.wait_for(Option::is_none))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn revoked_and_malformed_requests_do_not_receive_room_data() {
    let host = room().await;
    let (_, invitation) = invite(&host);
    let (unused_code, unused) = invite(&host);
    assert!(host.revoke_invite(invitation.id));
    assert!(matches!(
        Guest::connect(invitation, LIBRARY).await,
        Err(TransportError::JoinDenied)
    ));

    let mut invalid = Invitation::parse(&unused_code).unwrap();
    invalid.token[0] ^= 1;
    assert!(matches!(
        Guest::connect(invalid, LIBRARY).await,
        Err(TransportError::JoinDenied)
    ));
    let connector = tls::connector(unused.ca.clone()).unwrap();
    let stream = TcpStream::connect(unused.endpoint).await.unwrap();
    let mut stream = connector
        .connect(tls::server_name(*unused.endpoint.ip()), stream)
        .await
        .unwrap();
    stream
        .write_u32(MAX_CONTROL_BYTES as u32 + 1)
        .await
        .unwrap();
    stream.flush().await.unwrap();
    let closed = timeout(TEST_TIMEOUT, stream.read_u8()).await.unwrap();
    assert!(closed.is_err());
    assert!(Guest::connect(unused, LIBRARY).await.is_ok());
}

#[tokio::test]
async fn frame_deadline_starts_with_the_first_byte() {
    let (mut writer, mut reader) = duplex(16);
    writer.write_u8(0).await.unwrap();
    let error = timeout(
        TEST_TIMEOUT,
        wire::read_frame::<GuestFrame>(&mut reader, MAX_CONTROL_BYTES),
    )
    .await
    .unwrap()
    .err();
    assert_eq!(error, Some(TransportError::TimedOut));
}

#[tokio::test]
async fn join_deadline_releases_a_socket_that_sends_nothing() {
    let host = room().await;
    let (_, invitation) = invite(&host);
    let mut stream = TcpStream::connect(invitation.endpoint).await.unwrap();
    let result = timeout(Duration::from_secs(7), stream.read_u8())
        .await
        .unwrap();
    assert!(result.is_err());
    assert!(Guest::connect(invitation, LIBRARY).await.is_ok());
}

#[tokio::test]
async fn admitted_peer_is_disconnected_after_exceeding_the_ping_budget() {
    let host = room().await;
    let mut host_view = host.subscribe();
    let (_, invitation) = invite(&host);
    let connector = tls::connector(invitation.ca).unwrap();
    let stream = TcpStream::connect(invitation.endpoint).await.unwrap();
    let mut stream = connector
        .connect(tls::server_name(*invitation.endpoint.ip()), stream)
        .await
        .unwrap();
    let join = JoinRequest::Join {
        invite: invitation.id.0,
        secret: invitation.token,
        library: LIBRARY.0,
    };
    wire::write_frame(&mut stream, &join, MAX_CONTROL_BYTES)
        .await
        .unwrap();
    assert!(matches!(
        wire::read_frame::<HostFrame>(&mut stream, MAX_FRAME_BYTES)
            .await
            .unwrap(),
        HostFrame::Welcome { .. }
    ));
    for id in 1..=5 {
        wire::write_frame(&mut stream, &GuestFrame::Ping { id }, MAX_CONTROL_BYTES)
            .await
            .unwrap();
    }
    timeout(
        TEST_TIMEOUT,
        host_view.wait_for(|view| view.as_ref().is_some_and(|view| view.members.is_empty())),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test]
async fn invitation_limits_and_numeric_private_endpoint_are_checked() {
    let host = room().await;
    let (code, mut invitation) = invite(&host);
    assert!(Invitation::parse(&code).unwrap().library == LIBRARY);
    assert!(matches!(
        Invitation::parse(&code.replace("mr1.", "mr2.")),
        Err(TransportError::InvalidInvitation)
    ));
    assert!(matches!(
        Invitation::parse(&code.repeat(16)),
        Err(TransportError::InvalidInvitation)
    ));
    invitation.endpoint.set_ip(Ipv4Addr::new(192, 0, 2, 1));
    assert!(matches!(
        Invitation::parse(&invitation.encode().unwrap()),
        Err(TransportError::InvalidInvitation)
    ));
    assert!(matches!(
        Host::bind(Ipv4Addr::UNSPECIFIED, LIBRARY).await,
        Err(TransportError::AddressUnavailable)
    ));
}
