use std::net::{Ipv4Addr, SocketAddrV4};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};
use tokio_rustls::rustls::pki_types::CertificateDer;

use super::{FRAME_TIMEOUT, TransportError, network};
use crate::shared_listening::{
    EntryId, InviteId, LibraryId, QueueItem, Snapshot, SongId, Timeline,
};

const INVITATION_PREFIX: &str = "mr1.";
const MAX_INVITATION_BYTES: usize = 2 * 1024;
const INVITATION_HEADER_BYTES: usize = 4 + 2 + 32 + 8 + 32;
pub(super) const MAX_FRAME_BYTES: usize = 64 * 1024;
pub(super) const MAX_CONTROL_BYTES: usize = 512;

pub(crate) struct Invitation {
    pub(super) endpoint: SocketAddrV4,
    pub(super) ca: CertificateDer<'static>,
    pub(super) id: InviteId,
    pub(super) token: [u8; 32],
    pub(super) library: LibraryId,
}

impl Invitation {
    pub(crate) fn parse(text: &str) -> Result<Self, TransportError> {
        if text.len() > MAX_INVITATION_BYTES {
            return Err(TransportError::InvalidInvitation);
        }
        let payload = text
            .trim()
            .strip_prefix(INVITATION_PREFIX)
            .ok_or(TransportError::InvalidInvitation)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| TransportError::InvalidInvitation)?;
        let (header, ca) = bytes
            .split_at_checked(INVITATION_HEADER_BYTES)
            .ok_or(TransportError::InvalidInvitation)?;
        let mut header = header.iter().copied();
        let address = Ipv4Addr::from(take(&mut header));
        let port = u16::from_be_bytes(take(&mut header));
        let library = LibraryId(take(&mut header));
        let id = InviteId(u64::from_be_bytes(take(&mut header)));
        let token = take(&mut header);
        if ca.is_empty() || port == 0 || id.0 == 0 || !network::allowed_address(address) {
            return Err(TransportError::InvalidInvitation);
        }
        Ok(Self {
            endpoint: SocketAddrV4::new(address, port),
            ca: CertificateDer::from(ca.to_vec()),
            id,
            token,
            library,
        })
    }

    pub(crate) fn encode(&self) -> Result<String, TransportError> {
        let mut payload = Vec::with_capacity(INVITATION_HEADER_BYTES + self.ca.len());
        payload.extend(self.endpoint.ip().octets());
        payload.extend(self.endpoint.port().to_be_bytes());
        payload.extend(self.library.0);
        payload.extend(self.id.0.to_be_bytes());
        payload.extend(self.token);
        payload.extend_from_slice(&self.ca);
        let mut text = String::from(INVITATION_PREFIX);
        URL_SAFE_NO_PAD.encode_string(payload, &mut text);
        if text.len() > MAX_INVITATION_BYTES {
            return Err(TransportError::InvalidInvitation);
        }
        Ok(text)
    }
}

fn take<const N: usize>(bytes: &mut impl Iterator<Item = u8>) -> [u8; N] {
    std::array::from_fn(|_| bytes.next().expect("fixed invitation header"))
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum JoinRequest {
    Join {
        invite: u64,
        secret: [u8; 32],
        library: [u8; 32],
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum GuestFrame {
    Ping { id: u64 },
    Leave {},
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum HostFrame {
    Welcome {
        library: [u8; 32],
        snapshot: WireSnapshot,
    },
    Denied {},
    Snapshot {
        snapshot: WireSnapshot,
    },
    Pong {
        id: u64,
        received_ms: u64,
        sent_ms: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WireSnapshot {
    revision: u64,
    generation: u64,
    queue: Vec<WireEntry>,
    timeline: WireTimeline,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireEntry {
    id: u64,
    song: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum WireTimeline {
    Idle,
    Paused {
        entry: u64,
        position_ms: u64,
    },
    Playing {
        entry: u64,
        position_ms: u64,
        effective_at_ms: u64,
    },
}

impl From<&Snapshot> for WireSnapshot {
    fn from(snapshot: &Snapshot) -> Self {
        let queue = snapshot
            .queue
            .iter()
            .map(|item| WireEntry {
                id: item.id.0,
                song: item.song.as_str().to_owned(),
            })
            .collect();
        let timeline = match snapshot.timeline {
            Timeline::Idle => WireTimeline::Idle,
            Timeline::Paused { entry, position_ms } => WireTimeline::Paused {
                entry: entry.0,
                position_ms,
            },
            Timeline::Playing {
                entry,
                position_ms,
                effective_at_ms,
            } => WireTimeline::Playing {
                entry: entry.0,
                position_ms,
                effective_at_ms,
            },
        };
        Self {
            revision: snapshot.revision,
            generation: snapshot.generation,
            queue,
            timeline,
        }
    }
}

impl TryFrom<WireSnapshot> for Snapshot {
    type Error = TransportError;

    fn try_from(wire: WireSnapshot) -> Result<Self, Self::Error> {
        let queue = wire
            .queue
            .into_iter()
            .map(|item| {
                Ok(QueueItem {
                    id: EntryId(item.id),
                    song: SongId::new(item.song).map_err(|_| TransportError::Protocol)?,
                })
            })
            .collect::<Result<_, TransportError>>()?;
        let timeline = match wire.timeline {
            WireTimeline::Idle => Timeline::Idle,
            WireTimeline::Paused { entry, position_ms } => Timeline::Paused {
                entry: EntryId(entry),
                position_ms,
            },
            WireTimeline::Playing {
                entry,
                position_ms,
                effective_at_ms,
            } => Timeline::Playing {
                entry: EntryId(entry),
                position_ms,
                effective_at_ms,
            },
        };
        let snapshot = Self {
            revision: wire.revision,
            generation: wire.generation,
            queue,
            timeline,
        };
        snapshot.validate().map_err(|_| TransportError::Protocol)?;
        Ok(snapshot)
    }
}

pub(super) async fn read_frame<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> Result<T, TransportError> {
    let first = stream.read_u8().await?;
    timeout(FRAME_TIMEOUT, async {
        let mut header = [first, 0, 0, 0];
        stream.read_exact(&mut header[1..]).await?;
        let length = u32::from_be_bytes(header) as usize;
        if length == 0 || length > limit {
            return Err(TransportError::Protocol);
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await?;
        serde_json::from_slice(&body).map_err(|_| TransportError::Protocol)
    })
    .await?
}

pub(super) async fn write_frame(
    stream: &mut (impl AsyncWrite + Unpin),
    frame: &impl Serialize,
    limit: usize,
) -> Result<(), TransportError> {
    let body = serde_json::to_vec(frame).map_err(|_| TransportError::Protocol)?;
    if body.len() > limit {
        return Err(TransportError::Protocol);
    }
    timeout(FRAME_TIMEOUT, async {
        stream.write_u32(body.len() as u32).await?;
        stream.write_all(&body).await?;
        stream.flush().await?;
        Ok(())
    })
    .await?
}
