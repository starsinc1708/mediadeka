use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::atomic::AtomicBool,
    time::Duration,
};

use ureq::{
    Agent,
    config::Config,
    http::{Uri, header},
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

impl Client {
    pub(super) fn new() -> Self {
        Self {
            agent: Agent::with_parts(config(), DefaultConnector::default(), PublicResolver),
            #[cfg(test)]
            fixture_url: None,
        }
    }

    pub(super) fn fetch(
        &self,
        endpoint: &NetworkCatalogEndpoint,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        check_cancelled(stop)?;
        #[cfg(test)]
        if self.fixture_url.as_ref().is_some_and(|url| url != endpoint) {
            return Err("The test transport is scoped to one exact HTTPS URL".into());
        }
        let mut response = self
            .agent
            .get(endpoint.as_str())
            .header(header::ACCEPT, "application/json")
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
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
        {
            return Err("Network catalog must return application/json".into());
        }
        if headers.contains_key(header::CONTENT_ENCODING) {
            return Err("Compressed network catalog responses are not supported".into());
        }
        if let Some(size) = headers.get(header::CONTENT_LENGTH)
            && !size
                .to_str()
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .is_some_and(|size| (1..=MAX_WIRE_BYTES).contains(&size))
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
            if bytes.len() + n > MAX_WIRE_BYTES {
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
        use ureq::tls::{Certificate, RootCerts, TlsConfig};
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
        let config = config_builder()
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::new_with_certs(&[root]))
                    .build(),
            )
            .build();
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

fn config() -> Config {
    config_builder().build()
}

fn config_builder() -> ureq::config::ConfigBuilder<ureq::config::AgentScope> {
    Agent::config_builder()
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
}

#[derive(Debug)]
struct PublicResolver;

impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        if addresses
            .iter()
            .any(|address| !public_ip(address.ip()) || address.port() != 443)
        {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(addresses)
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

#[cfg(test)]
mod tests {
    use super::*;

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
