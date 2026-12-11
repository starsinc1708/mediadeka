use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::SocketAddr,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    super::{MAX_CATALOG_BYTES, MAX_METAINFO_BYTES, SourceCatalog},
    NetworkSearchHit,
    receipt::NetworkReceipt,
};

const MAX_ENTRIES: usize = 128;
pub(super) const MAX_WIRE_BYTES: usize = 12 * 1024 * 1024;
pub(super) const MANIFEST_FILENAME: &str = "approved-catalog.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: u16,
    manifest: String,
    metainfo: BTreeMap<String, String>,
}

pub(super) struct StagedPackage {
    pub(super) dir: tempfile::TempDir,
    pub(super) pin: String,
    pub(super) receipt: NetworkReceipt,
}

pub(super) struct NetworkPackage {
    pub(super) catalog: SourceCatalog,
    pub(super) digest: String,
    manifest: Vec<u8>,
    metainfo: BTreeMap<String, String>,
}

impl NetworkPackage {
    pub(super) fn read(body: Vec<u8>) -> Result<Self, String> {
        if body.is_empty() || body.len() > MAX_WIRE_BYTES {
            return Err("Network catalog body is empty or exceeds its size limit".into());
        }
        let digest = format!("{:x}", Sha256::digest(&body));
        let envelope: Envelope = serde_json::from_slice(&body)
            .map_err(|_| "Network catalog response is not a supported package")?;
        if envelope.schema != 1 || envelope.metainfo.len() > MAX_ENTRIES {
            return Err("Unsupported network catalog package version or size".into());
        }
        let manifest = decode(&envelope.manifest, MAX_CATALOG_BYTES)?;
        let catalog = SourceCatalog::parse(&manifest)?;
        if catalog.entries().is_empty() || catalog.entries().len() > MAX_ENTRIES {
            return Err("Network catalog has no entries or exceeds its entry limit".into());
        }
        let declared: BTreeSet<&str> = catalog
            .entries()
            .iter()
            .map(|entry| entry.metainfo_file.as_str())
            .collect();
        if envelope
            .metainfo
            .keys()
            .any(|name| !declared.contains(name.as_str()))
        {
            return Err("The network catalog contains undeclared metainfo".into());
        }
        Ok(Self {
            catalog,
            digest,
            manifest,
            metainfo: envelope.metainfo,
        })
    }

    pub(super) fn has_metainfo(&self, name: &str) -> bool {
        self.metainfo.get(name).is_some_and(|value| {
            !value.is_empty() && value.len() <= MAX_METAINFO_BYTES.div_ceil(3) * 4
        })
    }

    pub(super) fn stage_reviewed(
        self,
        hit: &NetworkSearchHit,
        peer: SocketAddr,
    ) -> Result<StagedPackage, String> {
        if self.digest != hit.snapshot_sha256 || self.catalog.digest() != hit.catalog_pin {
            return Err(
                "The network catalog changed; search again and review the new result".into(),
            );
        }
        let selected = self
            .catalog
            .entries()
            .iter()
            .find(|entry| entry.source_id == hit.source_id)
            .ok_or("The selected source no longer exists")?;
        if hit.file_indices.is_empty()
            || !hit.file_indices.windows(2).all(|pair| pair[0] < pair[1])
            || !hit.file_indices.iter().all(|index| {
                selected
                    .files
                    .iter()
                    .any(|file| file.index == *index as usize)
            })
        {
            return Err("The selected files do not match the reviewed catalog release".into());
        }
        let authority = format!(
            "{} · {} · {}",
            self.catalog.catalog_id(),
            selected.rights.holder,
            selected.rights.reference
        );
        if authority != hit.authority {
            return Err("The catalog rights evidence changed; review the new result".into());
        }
        if selected.peer != peer {
            return Err(
                "The package does not match the independently confirmed local BitTorrent peer"
                    .into(),
            );
        }
        selected.rights.check_current()?;
        let description = self
            .metainfo
            .get(&selected.metainfo_file)
            .ok_or("The reviewed release has no inline metainfo")?;
        let metainfo = decode(description, MAX_METAINFO_BYTES)?;
        let manifest = retain_release(&self.manifest, &selected.source_id)?;
        let pin = format!("{:x}", Sha256::digest(&manifest));
        let dir = tempfile::Builder::new()
            .prefix("mediadeka-catalog-")
            .tempdir()
            .map_err(|_| "Cannot stage the reviewed catalog package")?;
        fs::write(dir.path().join(&selected.metainfo_file), metainfo)
            .map_err(|_| "Cannot stage the reviewed catalog metainfo")?;
        fs::write(dir.path().join(MANIFEST_FILENAME), manifest)
            .map_err(|_| "Cannot stage the reviewed source manifest")?;
        let receipt = NetworkReceipt::from_review(hit, selected, peer, &pin);
        Ok(StagedPackage { dir, pin, receipt })
    }
}

fn retain_release(manifest: &[u8], source_id: &str) -> Result<Vec<u8>, String> {
    let mut document: serde_json::Value = serde_json::from_slice(manifest)
        .map_err(|_| "Cannot stage the reviewed source manifest")?;
    let entries = document
        .get_mut("entries")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("The reviewed catalog has no entries")?;
    entries.retain(|entry| {
        entry.get("source_id").and_then(serde_json::Value::as_str) == Some(source_id)
    });
    if entries.len() != 1 {
        return Err("The selected source no longer exists".into());
    }
    serde_json::to_vec(&document).map_err(|_| "Cannot stage the reviewed source manifest".into())
}

fn decode(input: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if input.is_empty() || input.len() > max_bytes.div_ceil(3) * 4 {
        return Err("Network catalog data is empty or exceeds its size limit".into());
    }
    let bytes = STANDARD
        .decode(input)
        .map_err(|_| "The network catalog contains invalid base64 data")?;
    if bytes.is_empty() || bytes.len() > max_bytes {
        return Err("The decoded network catalog exceeds its size limit".into());
    }
    Ok(bytes)
}
