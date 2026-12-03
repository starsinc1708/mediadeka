mod guest;
mod host;
mod network;
mod tls;
mod wire;

#[cfg(test)]
mod tests;

use std::{
    io,
    time::{Duration, Instant},
};

pub(crate) use guest::{Guest, GuestState};
pub(crate) use host::{Host, HostView};
pub(crate) use network::local_addresses;
pub(crate) use wire::Invitation;

const JOIN_TIMEOUT: Duration = Duration::from_secs(5);
const FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(8);
const PING_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransportError {
    AddressUnavailable,
    InvalidInvitation,
    LibraryMismatch,
    Security,
    TimedOut,
    Connection,
    Protocol,
    JoinDenied,
    Room(super::RoomError),
}

impl From<super::RoomError> for TransportError {
    fn from(error: super::RoomError) -> Self {
        Self::Room(error)
    }
}

impl From<io::Error> for TransportError {
    fn from(_: io::Error) -> Self {
        Self::Connection
    }
}

impl From<tokio::time::error::Elapsed> for TransportError {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::TimedOut
    }
}

fn tick(origin: Instant) -> u64 {
    u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn random_bytes() -> Result<[u8; 32], TransportError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| TransportError::Security)?;
    Ok(bytes)
}
