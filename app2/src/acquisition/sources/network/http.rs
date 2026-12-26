use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use ureq::{
    Agent,
    config::Config,
    http::{Uri, header},
    tls::TlsConfig,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

use super::{NetworkCatalogEndpoint, check_cancelled, package::MAX_WIRE_BYTES};

pub(super) struct Client {
    agent: Agent,
    #[cfg(test)]
    fixture_url: Option<NetworkCatalogEndpoint>,
}

pub(super) enum ResponseKind {
    Package,
    Torznab,
    PublicJson,
}

impl ResponseKind {
    fn accept(&self) -> &'static str {
        match self {
            Self::Package | Self::PublicJson => "application/json",
            Self::Torznab => "application/rss+xml, application/xml, text/xml",
        }
    }
    fn max_bytes(&self) -> usize {
        match self {
            Self::Package => MAX_WIRE_BYTES,
            Self::Torznab | Self::PublicJson => 512 * 1024,
        }
    }
    fn accepts(&self, value: &str) -> bool {
        self.accept()
            .split(", ")
            .any(|ty| value.eq_ignore_ascii_case(ty))
    }
}

impl Client {
    pub(super) fn new() -> Self {
        Self {
            agent: public_agent(config(TlsConfig::default())),
            #[cfg(test)]
            fixture_url: None,
        }
    }

    pub(super) fn fetch(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        self.fetch_request(endpoint, endpoint.as_str(), ResponseKind::Package, stop)
    }

    pub(super) fn fetch_torznab(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        search: &str,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let mut url = endpoint.0.clone();
        url.query_pairs_mut().extend_pairs([
            ("t", "music"),
            ("cat", "3000"),
            ("limit", "64"),
            ("q", search),
        ]);
        self.fetch_request(endpoint, url.as_str(), ResponseKind::Torznab, stop)
    }

    pub(super) fn fetch_archive(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        url: &url::Url,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        if url.origin() != endpoint.0.origin() || endpoint.0.host_str() != Some("archive.org") {
            return Err("Invalid Internet Archive request origin".into());
        }
        self.fetch_request(endpoint, url.as_str(), ResponseKind::PublicJson, stop)
    }

    pub(super) fn fetch_knaben(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        url: &url::Url,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        if url.origin() != endpoint.0.origin()
            || url.host_str() != Some("api.knaben.org")
            || url.path() != "/v2/search"
        {
            return Err("Invalid Knaben search endpoint".into());
        }
        self.fetch_request(endpoint, url.as_str(), ResponseKind::PublicJson, stop)
    }

    pub(super) fn fetch_torrents_csv(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        url: &url::Url,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        if endpoint.as_str() != "https://torrents-csv.com/service/search"
            || url.origin() != endpoint.0.origin()
            || url.path() != endpoint.0.path()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err("Invalid TorrentsCSV request origin or path".into());
        }
        self.fetch_request(endpoint, url.as_str(), ResponseKind::PublicJson, stop)
    }

    fn fetch_request(
        &self,
        _endpoint: &NetworkCatalogEndpoint,
        url: &str,
        kind: ResponseKind,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        check_cancelled(stop)?;
        #[cfg(test)]
        if self
            .fixture_url
            .as_ref()
            .is_some_and(|url| url != _endpoint)
        {
            return Err("The test transport is scoped to one exact HTTPS URL".into());
        }
        let mut response = self
            .agent
            .get(url)
            .header(header::ACCEPT, kind.accept())
            .header(header::ACCEPT_ENCODING, "identity")
            .call()
            .map_err(|error| {
                if matches!(error, ureq::Error::Timeout(_)) {
                    "Network catalog request timed out"
                } else {
                    "Could not reach the public HTTPS catalog"
                }
            })?;
        check_cancelled(stop)?;
        if response.status().as_u16() != 200 {
            return Err(format!(
                "Network catalog responded with HTTP {}",
                response.status().as_u16()
            ));
        }
        let headers = response.headers();
        if !headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| kind.accepts(value.trim()))
        {
            return Err("The network source returned an unsupported content type".into());
        }
        if headers.contains_key(header::CONTENT_ENCODING) {
            return Err("Unsupported network catalog response encoding".into());
        }
        if let Some(size) = headers.get(header::CONTENT_LENGTH)
            && !size
                .to_str()
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .is_some_and(|size| (1..=kind.max_bytes()).contains(&size))
        {
            return Err("Network catalog body exceeds its size limit".into());
        }
        let mut reader = response.body_mut().as_reader();
        let mut bytes = Vec::new();
        let mut buffer = [0; 16 * 1024];
        loop {
            check_cancelled(stop)?;
            let n = reader
                .read(&mut buffer)
                .map_err(|_| "Could not read the HTTPS catalog body")?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > kind.max_bytes() {
                return Err("Network catalog body exceeds its size limit".into());
            }
            bytes.extend_from_slice(&buffer[..n]);
        }
        check_cancelled(stop)?;
        Ok(bytes)
    }

    #[cfg(test)]
    pub(super) fn for_fixture(
        endpoint: &NetworkCatalogEndpoint,
        address: std::net::SocketAddr,
        root_der: &[u8],
    ) -> Result<Self, String> {
        use ureq::tls::{Certificate, RootCerts};
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err("Test catalog server must be local".into());
        }
        let uri: Uri = endpoint
            .as_str()
            .parse()
            .map_err(|_| "Invalid fixture URL")?;
        let authority = uri
            .authority()
            .ok_or("Fixture URL has no authority")?
            .clone();
        let root = Certificate::from_der(root_der).to_owned();
        let config = config(
            TlsConfig::builder()
                .root_certs(RootCerts::new_with_certs(&[root]))
                .build(),
        );
        Ok(Self {
            agent: Agent::with_parts(
                config,
                DefaultConnector::default(),
                FixtureResolver { authority, address },
            ),
            fixture_url: Some(endpoint.clone()),
        })
    }
}

pub(in crate::acquisition::sources) fn public_agent(config: Config) -> Agent {
    Agent::with_parts(config, DefaultConnector::default(), PublicResolver)
}

fn config(tls_config: TlsConfig) -> Config {
    Agent::config_builder()
        .tls_config(tls_config)
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .user_agent("Mediadeka-Acquisition/1")
        .max_idle_connections(0)
        .max_response_header_size(16 * 1024)
        .timeout_global(Some(Duration::from_secs(4)))
        .timeout_resolve(Some(Duration::from_secs(2)))
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_per_read(Some(Duration::from_secs(2)))
        .timeout_recv_body(Some(Duration::from_secs(3)))
        .build()
}

static DNS_ACTIVE: AtomicBool = AtomicBool::new(false);
const MAX_DNS_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug)]
struct PublicResolver;

impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let uri = uri.clone();
        let config = config.clone();
        let wait = if timeout.after.is_not_happening() {
            MAX_DNS_WAIT
        } else {
            (*timeout.after).min(MAX_DNS_WAIT)
        };
        let addresses = resolve_once(&DNS_ACTIVE, wait, timeout.reason, move || {
            DefaultResolver::default().resolve(&uri, &config, NextTimeout::default())
        })?;
        if addresses
            .iter()
            .any(|address| !public_ip(address.ip()) || address.port() != 443)
        {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(addresses)
    }
}

fn resolve_once<T: Send + 'static>(
    busy: &'static AtomicBool,
    wait: Duration,
    timeout: ureq::Timeout,
    resolve: impl FnOnce() -> Result<T, ureq::Error> + Send + 'static,
) -> Result<T, ureq::Error> {
    if wait.is_zero() {
        return Err(ureq::Error::Timeout(timeout));
    }
    resolve_available(std::slice::from_ref(busy), wait, timeout, resolve)
}

fn resolve_available<T: Send + 'static>(
    slots: &'static [AtomicBool],
    wait: Duration,
    timeout: ureq::Timeout,
    resolve: impl FnOnce() -> Result<T, ureq::Error> + Send + 'static,
) -> Result<T, ureq::Error> {
    let busy = slots
        .iter()
        .find(|slot| {
            slot.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        })
        .ok_or(ureq::Error::Timeout(timeout))?;
    let guard = DnsGuard(busy);
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("network-catalog-dns".into())
        .spawn(move || {
            let result = resolve();
            drop(guard);
            let _ = sender.send(result);
        })
        .map_err(ureq::Error::Io)?;
    match receiver.recv_timeout(wait) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ureq::Error::Timeout(timeout)),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(ureq::Error::HostNotFound),
    }
}

struct DnsGuard(&'static AtomicBool);

impl Drop for DnsGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(addr) => public_ipv4(addr),
        IpAddr::V6(addr) => public_ipv6(addr),
    }
}

fn public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !matches!(
        (a, b, c),
        (0 | 10 | 127 | 224..=255, ..)
            | (100, 64..=127, _)
            | (169, 254, _)
            | (172, 16..=31, _)
            | (192, 0, 0 | 2)
            | (192, 88, 99)
            | (192, 168, _)
            | (198, 18 | 19, _)
            | (198, 51, 100)
            | (203, 0, 113)
    )
}

fn public_ipv6(ip: Ipv6Addr) -> bool {
    let [prefix, subnet, ..] = ip.segments();
    prefix & 0xe000 == 0x2000
        && !matches!(
            (prefix, subnet),
            (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _)
        )
}

#[cfg(test)]
#[derive(Debug)]
struct FixtureResolver {
    authority: ureq::http::uri::Authority,
    address: std::net::SocketAddr,
}

#[cfg(test)]
impl Resolver for FixtureResolver {
    fn resolve(
        &self,
        uri: &Uri,
        _: &Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        if uri.authority() != Some(&self.authority) {
            return Err(ureq::Error::HostNotFound);
        }
        let mut resolved = self.empty();
        resolved.push(self.address);
        Ok(resolved)
    }
}

#[derive(Debug)]
struct SearchResolver;

impl Resolver for SearchResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        static SLOTS: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];
        let uri = uri.clone();
        let config = config.clone();
        let wait = if timeout.after.is_not_happening() {
            MAX_DNS_WAIT
        } else {
            (*timeout.after).min(MAX_DNS_WAIT)
        };
        if wait.is_zero() {
            return Err(ureq::Error::Timeout(timeout.reason));
        }
        resolve_available(&SLOTS, wait, timeout.reason, move || {
            DefaultResolver::default().resolve(&uri, &config, NextTimeout::default())
        })
    }
}

static SEARCH_HOSTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct SearchHost(String);

impl SearchHost {
    fn acquire(uri: &Uri) -> Result<Self, ureq::Error> {
        let host = uri
            .host()
            .ok_or(ureq::Error::HostNotFound)?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let mut active = SEARCH_HOSTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.contains(&host) {
            return Err(ureq::Error::Io(std::io::ErrorKind::WouldBlock.into()));
        }
        active.push(host.clone());
        Ok(Self(host))
    }
}

impl Drop for SearchHost {
    fn drop(&mut self) {
        SEARCH_HOSTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|host| host != &self.0);
    }
}

pub(super) struct SearchHttp {
    pub(super) deadline: std::time::Instant,
    pub(super) cancelled: std::sync::Arc<AtomicBool>,
}

impl SearchHttp {
    pub(super) fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || std::time::Instant::now() >= self.deadline
    }

    pub(super) fn agent(&self) -> Option<Agent> {
        if self.stopped() {
            return None;
        }
        let remaining = self
            .deadline
            .checked_duration_since(std::time::Instant::now())?;
        let timeout = remaining.min(Duration::from_secs(2));
        if timeout.is_zero() {
            return None;
        }
        let config = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .max_response_header_size(32 * 1024)
            .timeout_global(Some(timeout))
            .timeout_resolve(Some(timeout))
            .timeout_connect(Some(timeout))
            .timeout_per_read(Some(timeout.min(Duration::from_secs(1))))
            .timeout_recv_body(Some(timeout))
            .user_agent("Mediadeka-Acquisition/1")
            .middleware(
                |request: ureq::http::Request<ureq::SendBody<'_>>,
                 next: ureq::middleware::MiddlewareNext<'_>| {
                    let permit = SearchHost::acquire(request.uri())?;
                    let mut response = crate::providers::http_cooldown_for(request, next, None)?;
                    response
                        .extensions_mut()
                        .insert(std::sync::Arc::new(permit));
                    Ok(response)
                },
            )
            .build();
        Some(Agent::with_parts(
            config,
            DefaultConnector::default(),
            SearchResolver,
        ))
    }

    pub(super) fn bytes(&self, body: &mut ureq::Body) -> Option<Vec<u8>> {
        let mut reader = body.as_reader();
        let mut bytes = Vec::new();
        let mut chunk = [0; 8192];
        while !self.stopped() {
            let count = reader.read(&mut chunk).ok()?;
            if count == 0 {
                return Some(bytes);
            }
            if bytes.len() + count > 2 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk[..count]);
        }
        None
    }

    pub(super) fn json(&self, body: &mut ureq::Body) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.bytes(body)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_index_read_drops_loopback_connection() {
        use std::{io::Write, net::TcpListener, sync::Arc, time::Instant};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n1")
                .unwrap();
            let mut buffer = [0];
            match socket.read(&mut buffer) {
                Ok(0) => (),
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => (),
                result => panic!("search connection did not drain: {result:?}"),
            }
        });
        let http = SearchHttp {
            deadline: Instant::now() + Duration::from_secs(5),
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let mut response = http
            .agent()
            .unwrap()
            .get(format!("http://{address}/"))
            .call()
            .unwrap();
        let uri = format!("http://{address}/").parse::<Uri>().unwrap();
        assert!(SearchHost::acquire(&uri).is_err());
        let flag = http.cancelled.clone();
        let start = Instant::now();
        let cancel = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            flag.store(true, Ordering::Release);
        });
        assert!(http.bytes(response.body_mut()).is_none());
        drop(response);
        cancel.join().unwrap();
        assert!(SearchHost::acquire(&uri).is_ok());
        assert!(http.agent().is_none());
        server.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_timed_out_dns_worker_holds_the_single_lookup_slot_until_it_exits() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let (finish, release) = mpsc::sync_channel(1);
        let reason = NextTimeout::default().reason;
        assert!(matches!(
            resolve_once(&BUSY, Duration::from_millis(10), reason, move || {
                release.recv().unwrap();
                Ok(())
            }),
            Err(ureq::Error::Timeout(_))
        ));
        assert!(BUSY.load(Ordering::Acquire));
        assert!(matches!(
            resolve_once(
                &BUSY,
                Duration::from_secs(1),
                reason,
                || -> Result<(), _> {
                    panic!("a second resolver must not run while the timed-out lookup is alive")
                }
            ),
            Err(ureq::Error::Timeout(_))
        ));
        finish.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while BUSY.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(!BUSY.load(Ordering::Acquire));
        assert_eq!(
            resolve_once(&BUSY, Duration::from_secs(1), reason, || Ok(42)).unwrap(),
            42
        );
    }

    #[test]
    fn production_resolver_fails_closed_for_non_public_addresses() {
        for address in [
            "0.0.0.0",
            "127.0.0.1",
            "10.1.1.1",
            "192.168.3.2",
            "100.64.0.1",
            "169.254.169.254",
            "192.0.2.1",
            "198.18.2.2",
            "::1",
            "fe80::1",
            "fd01::1",
            "::ffff:8.8.8.8",
            "2001:db8::1",
            "2002::1",
        ] {
            assert!(!public_ip(address.parse().unwrap()), "{address}");
        }
        for address in ["8.8.8.8", "1.1.1.1", "2001:4860::1", "2606:4700::1111"] {
            assert!(public_ip(address.parse().unwrap()), "{address}");
        }
    }
}
