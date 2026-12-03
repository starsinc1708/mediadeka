use std::{
    collections::{HashMap, HashSet},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

use roxmltree::{Document, Node};
use url::{Host, Url};

use super::{Renderer, Service, XML_LIMIT, lan_agent};

const DEVICE_TYPE: &str = "urn:schemas-upnp-org:device:MediaRenderer:";
const TRANSPORT_TYPE: &str = "urn:schemas-upnp-org:service:AVTransport:";
const RENDERING_TYPE: &str = "urn:schemas-upnp-org:service:RenderingControl:";
const SSDP_ADDRESS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const MAX_LOCATIONS: usize = 8;

pub(in crate::playback) fn discover() -> Result<Vec<Renderer>, String> {
    discover_on(SSDP_ADDRESS, false, Duration::from_millis(1250))
}

pub(super) fn discover_on(
    destination: SocketAddrV4,
    allow_loopback: bool,
    wait: Duration,
) -> Result<Vec<Renderer>, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|_| "Не удалось открыть поиск DLNA.")?;
    socket
        .set_multicast_ttl_v4(1)
        .map_err(|_| "Не удалось ограничить поиск DLNA локальной сетью.")?;
    let request = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {destination}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {DEVICE_TYPE}1\r\n\r\n"
    );
    socket
        .send_to(request.as_bytes(), destination)
        .map_err(|_| "Не удалось отправить поиск DLNA в локальную сеть.")?;
    let deadline = Instant::now() + wait;
    let mut buffer = [0; 4096];
    let mut locations = HashMap::new();
    while locations.len() < MAX_LOCATIONS {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        socket
            .set_read_timeout(Some(remaining))
            .map_err(|_| "Не удалось ограничить время поиска DLNA.")?;
        match socket.recv_from(&mut buffer) {
            Ok((length, SocketAddr::V4(peer))) if allowed_peer(*peer.ip(), allow_loopback) => {
                if let Some(location) = reply_location(&buffer[..length], *peer.ip()) {
                    locations.insert(location, *peer.ip());
                }
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            Err(_) => return Err("Не удалось прочитать ответы устройств DLNA.".into()),
        }
    }
    let agent = lan_agent(Duration::from_millis(650));
    let mut locations = locations.into_iter().collect::<Vec<_>>();
    locations.sort_unstable_by(|(left, _), (right, _)| left.as_str().cmp(right.as_str()));
    let mut ids = HashSet::new();
    let mut renderers = locations
        .into_iter()
        .filter_map(|(location, peer)| read_renderer(&agent, &location, peer))
        .filter(|renderer| ids.insert(renderer.id.clone()))
        .collect::<Vec<_>>();
    renderers.sort_by(|left, right| left.label.cmp(&right.label).then(left.id.cmp(&right.id)));
    Ok(renderers)
}

fn allowed_peer(peer: Ipv4Addr, allow_loopback: bool) -> bool {
    peer.is_private() || peer.is_link_local() || (allow_loopback && peer.is_loopback())
}

fn reply_location(reply: &[u8], peer: Ipv4Addr) -> Option<Url> {
    let reply = std::str::from_utf8(reply).ok()?;
    let mut lines = reply.lines();
    let mut status = lines.next()?.split_ascii_whitespace();
    if !matches!(status.next(), Some("HTTP/1.0" | "HTTP/1.1")) || status.next() != Some("200") {
        return None;
    }
    let fields = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'));
    let mut location = None;
    let mut renderer = false;
    for (name, value) in fields {
        if name.eq_ignore_ascii_case("st") {
            renderer = is_upnp_type(value.trim(), DEVICE_TYPE);
        } else if name.eq_ignore_ascii_case("location") && location.is_none() {
            location = Url::parse(value.trim()).ok();
        }
    }
    location.filter(|url| renderer && belongs_to_peer(url, peer))
}

fn belongs_to_peer(url: &Url, peer: Ipv4Addr) -> bool {
    url.scheme() == "http"
        && url.host() == Some(Host::Ipv4(peer))
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.port_or_known_default().is_some_and(|port| port != 0)
}

fn read_renderer(agent: &ureq::Agent, location: &Url, peer: Ipv4Addr) -> Option<Renderer> {
    let mut response = agent.get(location.as_str()).call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let xml = response
        .body_mut()
        .with_config()
        .limit(XML_LIMIT)
        .read_to_string()
        .ok()?;
    let document = Document::parse(&xml).ok()?;
    let root = document.root_element();
    let base = match child_value(root, "URLBase") {
        Some(value) => Url::parse(value)
            .ok()
            .filter(|url| belongs_to_peer(url, peer) && url.origin() == location.origin())?,
        None => location.clone(),
    };
    let device = root.descendants().find(|node| {
        node.has_tag_name("device")
            && child_value(*node, "deviceType").is_some_and(|kind| is_upnp_type(kind, DEVICE_TYPE))
    })?;
    let label = child_value(device, "friendlyName")?
        .chars()
        .filter(|character| !character.is_control())
        .take(100)
        .collect::<String>();
    let udn = child_value(device, "UDN")?.strip_prefix("uuid:")?;
    if label.is_empty()
        || udn.is_empty()
        || udn.len() > 80
        || !udn
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    let services = device
        .children()
        .find(|node| node.has_tag_name("serviceList"))?;
    let transport = find_service(services, &base, peer, TRANSPORT_TYPE)?;
    let rendering = find_service(services, &base, peer, RENDERING_TYPE);
    Some(Renderer {
        id: format!("dlna:{}", udn.to_ascii_lowercase()),
        label,
        peer: SocketAddrV4::new(peer, location.port_or_known_default()?),
        transport,
        rendering,
    })
}

fn find_service(
    services: Node<'_, '_>,
    base: &Url,
    peer: Ipv4Addr,
    prefix: &str,
) -> Option<Service> {
    services
        .children()
        .filter(|node| node.has_tag_name("service"))
        .filter_map(|service| {
            let kind = child_value(service, "serviceType")?;
            if !is_upnp_type(kind, prefix) {
                return None;
            }
            let control = base.join(child_value(service, "controlURL")?).ok()?;
            (belongs_to_peer(&control, peer) && control.origin() == base.origin()).then(|| {
                Service {
                    kind: kind.to_owned(),
                    control,
                }
            })
        })
        .next()
}

fn is_upnp_type(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .and_then(|version| version.parse::<u8>().ok())
        .is_some_and(|version| version > 0)
}

fn child_value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|child| child.has_tag_name(name))?
        .text()
        .map(str::trim)
}
