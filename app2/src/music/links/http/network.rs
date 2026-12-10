use std::env;

use ureq::{
    Proxy,
    tls::{Certificate, RootCerts, TlsConfig},
};

fn variable(first: &str, second: &str) -> Option<String> {
    env::var(first)
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| env::var(second).ok().filter(|value| !value.is_empty()))
}

pub(super) fn https_proxy() -> Result<Option<Proxy>, ureq::Error> {
    let configured = variable("https_proxy", "HTTPS_PROXY")
        .or_else(|| variable("all_proxy", "ALL_PROXY"))
        .or_else(|| variable("http_proxy", "HTTP_PROXY"));
    let Some(value) = configured else {
        return Ok(Proxy::try_from_env());
    };
    proxy_with_exclusions(&value, variable("NO_PROXY", "no_proxy").as_deref()).map(Some)
}

fn proxy_with_exclusions(value: &str, exclusions: Option<&str>) -> Result<Proxy, ureq::Error> {
    let proxy = Proxy::new(value)?;
    let mut builder = Proxy::builder(proxy.protocol())
        .host(proxy.host())
        .port(proxy.port())
        .resolve_target(proxy.resolve_target());
    if let Some(user) = proxy.username() {
        builder = builder.username(user);
    }
    if let Some(password) = proxy.password() {
        builder = builder.password(password);
    }
    for host in exclusions.into_iter().flat_map(|list| list.split(',')) {
        builder = builder.no_proxy(host.trim());
    }
    builder.build()
}

pub(super) fn tls() -> TlsConfig {
    let mut builder = TlsConfig::builder();
    if ["SSL_CERT_FILE", "SSL_CERT_DIR"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|path| !path.is_empty()))
    {
        let certs = rustls_native_certs::load_native_certs().certs;
        let roots: RootCerts = certs
            .iter()
            .map(|cert| Certificate::from_der(cert.as_ref()).to_owned())
            .collect::<Vec<_>>()
            .into();
        builder = builder.root_certs(roots);
    }
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_proxy_preserves_credentials_and_no_proxy_without_global_env_changes() {
        let p = proxy_with_exclusions(
            "http://test%40user:fake%2Bpassword@[::1]:8080",
            Some("localhost, .internal.invalid"),
        )
        .unwrap();
        assert_eq!(p.username(), Some("test@user"));
        assert_eq!(p.password(), Some("fake+password"));
        assert_eq!(p.port(), 8080);
        assert!(p.is_no_proxy(&"https://catalog.internal.invalid/".parse().unwrap()));
        assert!(!p.is_no_proxy(&"https://itunes.apple.com/search".parse().unwrap()));
        assert!(proxy_with_exclusions("://bad proxy", None).is_err());
    }
}
