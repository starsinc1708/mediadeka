use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
};

use librqbit_core::Id20;
use mediadeka_rqbit_offline_pilot::PlannedFile;
use sha2::{Digest, Sha256};

#[allow(dead_code)]
#[path = "../../../app2/src/acquisition/sources/manifest.rs"]
mod manifest;

pub struct ReviewedMagnet<'a> {
    pub catalog: &'a [u8],
    pub trusted_pin: &'a str,
    pub source_id: &'a str,
    pub magnet: &'a str,
    pub files: &'a [usize],
    pub peer: SocketAddr,
    pub consent: bool,
}

pub struct ApprovedExternalPeer {
    authorization: Authorization,
    endpoint: SocketAddrV4,
}

impl ApprovedExternalPeer {
    pub fn endpoint(&self) -> SocketAddrV4 {
        self.endpoint
    }

    pub fn info_hash(&self) -> &str {
        self.authorization.info_hash()
    }

    pub fn envelope_sha256(&self) -> &str {
        self.authorization.envelope_sha256()
    }

    pub fn files(&self) -> &[usize] {
        self.authorization.files()
    }

    pub fn check_current(&self, still_permitted: impl Fn() -> bool) -> Result<(), String> {
        self.authorization.check_current(&still_permitted)
    }
}

pub fn authorize_external(
    request: &ReviewedMagnet<'_>,
    still_permitted: impl Fn() -> bool,
) -> Result<ApprovedExternalPeer, String> {
    let authorization = authorize(request, PeerScope::External, &still_permitted)?;
    let SocketAddr::V4(endpoint) = authorization.peer() else {
        return Err("Only a reviewed IPv4 peer can be authorized externally".into());
    };
    Ok(ApprovedExternalPeer {
        authorization,
        endpoint,
    })
}

pub(super) enum PeerScope {
    Loopback,
    External,
    #[cfg(test)]
    IsolatedFixture,
}

pub(super) struct Authorization {
    source: manifest::SourceCandidate,
    files: Vec<usize>,
}

impl Authorization {
    pub(super) fn peer(&self) -> SocketAddr {
        self.source.peer
    }

    pub(super) fn hash(&self) -> Result<Id20, String> {
        self.info_hash()
            .parse()
            .map_err(|_| "Invalid approved v1 infohash".into())
    }

    pub(super) fn info_hash(&self) -> &str {
        &self.source.info_hash
    }

    pub(super) fn envelope_sha256(&self) -> &str {
        &self.source.metainfo_sha256
    }

    pub(super) fn files(&self) -> &[usize] {
        &self.files
    }

    pub(super) fn file_evidence(&self) -> Vec<PlannedFile> {
        self.source
            .files
            .iter()
            .map(|item| PlannedFile {
                index: item.index,
                bytes: item.bytes,
            })
            .collect()
    }

    pub(super) fn check_current(&self, still_permitted: &impl Fn() -> bool) -> Result<(), String> {
        if !still_permitted() {
            return Err("Metadata permission was cancelled or revoked".into());
        }
        self.source.rights.check_current()
    }
}

pub(super) fn authorize(
    request: &ReviewedMagnet<'_>,
    scope: PeerScope,
    still_permitted: &impl Fn() -> bool,
) -> Result<Authorization, String> {
    if !request.consent {
        return Err("Metadata retrieval requires separate explicit consent".into());
    }
    if request.catalog.is_empty()
        || request.catalog.len() > 1024 * 1024
        || !manifest::valid_sha256(request.trusted_pin)
        || !format!("{:x}", Sha256::digest(request.catalog))
            .eq_ignore_ascii_case(request.trusted_pin)
    {
        return Err("The catalog differs from its independently approved SHA-256".into());
    }
    let catalog = match scope {
        PeerScope::Loopback => manifest::CatalogManifest::decode(request.catalog)?,
        PeerScope::External => {
            manifest::CatalogManifest::decode_with_peer_policy(request.catalog, |endpoint| {
                public_endpoint(endpoint)
                    .then_some(())
                    .ok_or("Only a reviewed public IPv4 peer on an unprivileged port is allowed")
            })?
        }
        #[cfg(test)]
        PeerScope::IsolatedFixture => {
            manifest::CatalogManifest::decode_with_peer_policy(request.catalog, |endpoint| {
                (endpoint.port() >= 1024 && endpoint.ip() == Ipv4Addr::new(192, 0, 2, 21))
                    .then_some(())
                    .ok_or("Only the isolated authored fixture address is allowed")
            })?
        }
    };
    if !matches!(scope, PeerScope::Loopback) && catalog.entries.len() != 1 {
        return Err("External metadata requires one independently reviewed release".into());
    }
    let source = catalog
        .entries
        .into_iter()
        .find(|candidate| candidate.source_id == request.source_id)
        .ok_or("The selected source is not in the approved catalog")?;
    if source.peer != request.peer {
        return Err("The exact peer address and port differ from the approved source".into());
    }
    let canonical = format!("magnet:?xt=urn:btih:{}", source.info_hash);
    if request.magnet != canonical || source.magnet.as_deref() != Some(canonical.as_str()) {
        return Err("The supplied magnet is not the exact reviewed v1 magnet".into());
    }
    let mut selected = BTreeSet::new();
    if request.files.is_empty()
        || request.files.len() > 256
        || request.files.iter().any(|&index| {
            !selected.insert(index) || !source.files.iter().any(|file| file.index == index)
        })
    {
        return Err("Select only files declared by the approved source".into());
    }
    let approved = Authorization {
        source,
        files: request.files.to_vec(),
    };
    approved.check_current(still_permitted)?;
    Ok(approved)
}

fn public_endpoint(endpoint: SocketAddr) -> bool {
    matches!(endpoint, SocketAddr::V4(peer) if peer.port() >= 1024 && public_ipv4(*peer.ip()))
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
            | (192, 31, 196)
            | (192, 52, 193)
            | (192, 88, 99)
            | (192, 168, _)
            | (192, 175, 48)
            | (198, 18 | 19, _)
            | (198, 51, 100)
            | (203, 0, 113)
    )
}
