use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use if_addrs::{IfAddr, get_if_addrs};
use tokio::{net::TcpSocket, net::TcpStream, task::spawn_blocking, time};

use super::TransportError;

const INTERFACE_CHECK_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Interface {
    address: Ipv4Addr,
    mask: u32,
    name: String,
    index: Option<u32>,
}

impl Interface {
    fn new(address: Ipv4Addr, mask: Ipv4Addr, name: String, index: Option<u32>) -> Option<Self> {
        let mask = u32::from(mask);
        let host = u32::from(address) & !mask;
        if !allowed_address(address)
            || !(1..=30).contains(&mask.leading_ones())
            || mask.count_ones() != mask.leading_ones()
            || host == 0
            || host == !mask
        {
            return None;
        }
        Some(Self {
            address,
            mask,
            name,
            index,
        })
    }

    fn allows(&self, address: Ipv4Addr) -> bool {
        let ip = u32::from(address);
        let host = ip & !self.mask;
        allowed_address(address)
            && address.is_loopback() == self.address.is_loopback()
            && ip & self.mask == u32::from(self.address) & self.mask
            && host != 0
            && host != !self.mask
    }

    pub(super) fn allows_peer(&self, address: SocketAddr) -> bool {
        matches!(address, SocketAddr::V4(address) if self.allows(*address.ip()))
    }

    pub(super) async fn until_unavailable(&self) {
        loop {
            time::sleep(INTERFACE_CHECK_INTERVAL).await;
            if !interfaces()
                .await
                .is_ok_and(|interfaces| interfaces.contains(self))
            {
                return;
            }
        }
    }
}

pub(super) fn allowed_address(address: Ipv4Addr) -> bool {
    address.is_private() || (cfg!(test) && address.is_loopback())
}

async fn interfaces() -> Result<Vec<Interface>, TransportError> {
    spawn_blocking(read_interfaces)
        .await
        .map_err(|_| TransportError::AddressUnavailable)?
        .map_err(|_| TransportError::AddressUnavailable)
}

fn read_interfaces() -> io::Result<Vec<Interface>> {
    let mut interfaces: Vec<_> = get_if_addrs()?
        .into_iter()
        .filter(|interface| interface.is_oper_up() && !interface.is_p2p())
        .filter_map(|interface| match interface.addr {
            IfAddr::V4(address) => {
                Interface::new(address.ip, address.netmask, interface.name, interface.index)
            }
            IfAddr::V6(_) => None,
        })
        .collect();
    interfaces.sort_by(|left, right| {
        (left.address, &left.name, left.index).cmp(&(right.address, &right.name, right.index))
    });
    interfaces.dedup();
    Ok(interfaces)
}

pub(crate) async fn local_addresses() -> Result<Vec<Ipv4Addr>, TransportError> {
    let mut addresses: Vec<_> = interfaces()
        .await?
        .into_iter()
        .map(|item| item.address)
        .collect();
    addresses.dedup();
    Ok(addresses)
}

pub(super) async fn selected(address: Ipv4Addr) -> Result<Interface, TransportError> {
    let mut candidates = interfaces()
        .await?
        .into_iter()
        .filter(|item| item.address == address);
    match (candidates.next(), candidates.next()) {
        (Some(interface), None) => Ok(interface),
        _ => Err(TransportError::AddressUnavailable),
    }
}

pub(super) async fn connect(
    endpoint: SocketAddrV4,
) -> Result<(TcpStream, Interface), TransportError> {
    const LOCAL_PORT: u16 = 0;
    let interface = interfaces()
        .await?
        .into_iter()
        .filter(|item| item.allows(*endpoint.ip()))
        .max_by_key(|item| item.mask.count_ones())
        .ok_or(TransportError::AddressUnavailable)?;
    let socket = TcpSocket::new_v4()?;
    socket
        .bind(SocketAddr::V4(SocketAddrV4::new(
            interface.address,
            LOCAL_PORT,
        )))
        .map_err(|_| TransportError::AddressUnavailable)?;
    let stream = socket.connect(SocketAddr::V4(endpoint)).await?;
    stream.set_nodelay(true)?;
    Ok((stream, interface))
}
