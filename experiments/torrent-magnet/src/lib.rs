mod exchange;

use std::{net::SocketAddr, time::Instant};

use librqbit_core::Id20;
use mediadeka_rqbit_offline_pilot::{OfflinePlan, review};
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

#[derive(Debug)]
pub struct ResolvedMetadata {
    pub envelope: Vec<u8>,
    pub plan: OfflinePlan,
}

pub fn resolve(
    request: &ReviewedMagnet<'_>,
    still_permitted: impl Fn() -> bool,
) -> Result<ResolvedMetadata, String> {
    if !request.consent {
        return Err("Metadata retrieval requires separate explicit consent".into());
    }
    if !request.peer.ip().is_loopback() || request.peer.port() == 0 {
        return Err("The pilot requires an exact numeric loopback peer and port".into());
    }
    if request.catalog.is_empty()
        || request.catalog.len() > 1024 * 1024
        || !manifest::valid_sha256(request.trusted_pin)
        || !format!("{:x}", Sha256::digest(request.catalog))
            .eq_ignore_ascii_case(request.trusted_pin)
    {
        return Err("The catalog differs from its independently approved SHA-256".into());
    }
    let catalog = manifest::CatalogManifest::decode(request.catalog)?;
    let source = catalog
        .entries
        .iter()
        .find(|candidate| candidate.source_id == request.source_id)
        .ok_or("The selected source is not in the approved catalog")?;
    if source.peer != request.peer {
        return Err("The exact peer address and port differ from the approved source".into());
    }
    let canonical = format!("magnet:?xt=urn:btih:{}", source.info_hash);
    if request.magnet != canonical || source.magnet.as_deref() != Some(canonical.as_str()) {
        return Err("The supplied magnet is not the exact reviewed v1 magnet".into());
    }
    let mut selected = std::collections::BTreeSet::new();
    if request.files.is_empty()
        || request.files.len() > 256
        || request.files.iter().any(|&index| {
            !selected.insert(index) || !source.files.iter().any(|file| file.index == index)
        })
    {
        return Err("Select only files declared by the approved source".into());
    }
    let start = Instant::now();
    let permitted = || {
        if start.elapsed() >= exchange::DEADLINE {
            return Err("The metadata deadline elapsed".into());
        }
        if !still_permitted() {
            return Err("Metadata permission was cancelled or revoked".into());
        }
        source.rights.check_current()
    };
    permitted()?;
    let hash: Id20 = source
        .info_hash
        .parse()
        .map_err(|_| "Invalid approved v1 infohash")?;
    let info = exchange::fetch(source.peer, hash, &permitted)?;
    let mut envelope = Vec::with_capacity(info.len() + 8);
    envelope.extend_from_slice(b"d4:info");
    envelope.extend_from_slice(&info);
    envelope.push(b'e');
    permitted()?;
    let plan = review(
        request.catalog,
        &envelope,
        request.trusted_pin,
        request.source_id,
        request.files,
        request.peer,
        request.consent,
    )?;
    permitted()?;
    Ok(ResolvedMetadata { envelope, plan })
}
