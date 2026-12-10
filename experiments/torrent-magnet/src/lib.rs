mod authorization;
mod exchange;

pub use authorization::{ApprovedExternalPeer, ReviewedMagnet, authorize_external};
use authorization::{Authorization, PeerScope, authorize};

use std::time::Instant;

use mediadeka_rqbit_offline_pilot::{OfflinePlan, review_pinned_layout};

#[derive(Debug)]
pub struct ResolvedMetadata {
    pub envelope: Vec<u8>,
    pub plan: OfflinePlan,
}

pub fn resolve(
    request: &ReviewedMagnet<'_>,
    still_permitted: impl Fn() -> bool,
) -> Result<ResolvedMetadata, String> {
    let authorization = authorize(request, PeerScope::Loopback, &still_permitted)?;
    resolve_one_peer(authorization, still_permitted)
}

fn resolve_one_peer(
    authorization: Authorization,
    still_permitted: impl Fn() -> bool,
) -> Result<ResolvedMetadata, String> {
    let start = Instant::now();
    let permitted = || {
        if start.elapsed() >= exchange::DEADLINE {
            return Err("The metadata deadline elapsed".into());
        }
        authorization.check_current(&still_permitted)
    };
    permitted()?;
    let info = exchange::fetch(authorization.peer(), authorization.hash()?, &permitted)?;
    let mut envelope = Vec::with_capacity(info.len() + 8);
    envelope.extend_from_slice(b"d4:info");
    envelope.extend_from_slice(&info);
    envelope.push(b'e');
    permitted()?;
    let plan = review_pinned_layout(
        &envelope,
        authorization.envelope_sha256(),
        authorization.info_hash(),
        &authorization.file_evidence(),
        authorization.files(),
        authorization.peer(),
    )?;
    permitted()?;
    Ok(ResolvedMetadata { envelope, plan })
}

#[cfg(test)]
mod tests;
