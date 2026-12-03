use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use time::{Duration, OffsetDateTime};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        client::Resumption,
        crypto::ring,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
        server::NoServerSessionStorage,
        version::TLS13,
    },
};

use super::TransportError;

pub(super) const ALPN: &[u8] = b"mediadeka-room/1";

pub(super) fn acceptor(
    address: Ipv4Addr,
) -> Result<(TlsAcceptor, CertificateDer<'static>), TransportError> {
    let (ca, leaf, key) = certificates(address).map_err(|_| TransportError::Security)?;
    let mut config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| TransportError::Security)?
        .with_no_client_auth()
        .with_single_cert(vec![leaf], key.into())
        .map_err(|_| TransportError::Security)?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.max_early_data_size = 0;
    config.send_tls13_tickets = 0;
    config.session_storage = Arc::new(NoServerSessionStorage {});
    Ok((TlsAcceptor::from(Arc::new(config)), ca))
}

type CertificatePair = (
    CertificateDer<'static>,
    CertificateDer<'static>,
    PrivatePkcs8KeyDer<'static>,
);

fn certificates(address: Ipv4Addr) -> Result<CertificatePair, rcgen::Error> {
    let now = OffsetDateTime::now_utc();
    let mut ca_params = CertificateParams::new(Vec::new())?;
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "Mediadeka Room CA");
    ca_params.not_before = now - Duration::minutes(10);
    ca_params.not_after = now + Duration::days(1);
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign];

    let ca_key = KeyPair::generate()?;
    let ca = ca_params.self_signed(&ca_key)?;
    let issuer = Issuer::new(ca_params, ca_key);
    let mut leaf_params = CertificateParams::new(vec![address.to_string()])?;
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, "Mediadeka Room");
    leaf_params.not_before = now - Duration::minutes(10);
    leaf_params.not_after = now + Duration::days(1);
    leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate()?;
    let leaf = leaf_params.signed_by(&leaf_key, &issuer)?;
    Ok((
        ca.der().clone(),
        leaf.der().clone(),
        PrivatePkcs8KeyDer::from(leaf_key.serialize_der()),
    ))
}

pub(super) fn connector(ca: CertificateDer<'static>) -> Result<TlsConnector, TransportError> {
    let mut roots = RootCertStore::empty();
    roots
        .add(ca)
        .map_err(|_| TransportError::InvalidInvitation)?;
    let mut config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_protocol_versions(&[&TLS13])
        .map_err(|_| TransportError::Security)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.enable_early_data = false;
    config.resumption = Resumption::disabled();
    Ok(TlsConnector::from(Arc::new(config)))
}

pub(super) fn server_name(address: Ipv4Addr) -> ServerName<'static> {
    ServerName::IpAddress(IpAddr::V4(address).into())
}
