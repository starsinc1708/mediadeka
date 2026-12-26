mod endpoints;
mod manifest;
mod network;
pub(super) mod owned_http;
pub(crate) mod preferences;
mod registry;
mod resolve;
mod search;

pub(crate) use endpoints::{
    list_network_catalogs, list_torznab_indexes, remove_network_catalog, remove_torznab_index,
    save_network_catalog, save_torznab_index,
};
#[cfg(test)]
pub(crate) use network::TestNetworkClient;
pub(crate) use network::{
    ArchiveTorrentHit, NetworkCatalogEndpoint, NetworkSearchFailure, NetworkSearchHit,
    NetworkSearchResults, OpenDownload, OpenReleaseHit, PublicIndexHit, TorznabResults,
    approve_network_catalog_hit, list_open_downloads, queue_open_download, queue_open_magnet,
    remove_open_download, resume_open_downloads, retry_open_download, search_archive_torrents,
    search_knaben_index, search_network_catalogs, search_open_releases, search_torrents_csv,
    search_torznab_indexes, set_open_download_paused,
};
pub(crate) use registry::{
    SavedCatalog, check_not_revoked, check_registered, check_registered_receipt, install_catalog,
    list_catalogs, load_catalog, read_registered_metainfo, revoke_catalog,
};
pub(crate) use resolve::{RegisteredLocator, resolve_catalog_source};
pub(crate) use search::{
    TorrentSearchHit, TorrentSearchQuery, search_authorized_torrents, search_authorized_tracks,
};

use std::fs::{File, symlink_metadata};
use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use manifest::{CatalogManifest, valid_sha256};
pub(crate) use manifest::{DeclaredAudioFormat, FileEvidence, SourceCandidate};

const MAX_CATALOG_BYTES: usize = 1024 * 1024;
const MAX_METAINFO_BYTES: usize = 4 * 1024 * 1024;

pub(crate) struct SourceCatalog {
    manifest: CatalogManifest,
    digest: String,
    revoked: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub(crate) struct ApprovedSource {
    candidate: Arc<SourceCandidate>,
    catalog_digest: String,
    revoked: Arc<AtomicBool>,
}

impl SourceCatalog {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_CATALOG_BYTES {
            return Err("The source catalog is empty or exceeds 1 MiB".into());
        }
        Ok(Self {
            manifest: CatalogManifest::decode(bytes)?,
            digest: format!("{:x}", Sha256::digest(bytes)),
            revoked: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn read_local_bytes(path: &Path) -> Result<Vec<u8>, String> {
        read_local_file(path, MAX_CATALOG_BYTES)
    }

    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }

    pub(crate) fn catalog_id(&self) -> &str {
        &self.manifest.catalog_id
    }

    pub(crate) fn entries(&self) -> &[SourceCandidate] {
        &self.manifest.entries
    }

    pub(crate) fn search(&self, query: &str) -> Vec<&SourceCandidate> {
        if query.len() > 512 {
            return Vec::new();
        }
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return self.entries().iter().collect();
        }
        self.entries()
            .iter()
            .filter(|item| {
                let title = item.title.to_lowercase();
                let artist = item.artist.to_lowercase();
                query
                    .split_whitespace()
                    .all(|word| title.contains(word) || artist.contains(word))
            })
            .collect()
    }

    pub(crate) fn approve(
        &self,
        trusted_digest: &str,
        source_id: &str,
        participate: bool,
        allow_upload: bool,
    ) -> Result<ApprovedSource, String> {
        if !valid_sha256(trusted_digest) || !self.digest.eq_ignore_ascii_case(trusted_digest) {
            return Err("The catalog does not match the independently approved SHA-256".into());
        }
        if allow_upload {
            return Err("This transport is receive-only; uploading is not enabled".into());
        }
        if !participate {
            return Err("BitTorrent participation has not been approved".into());
        }
        let entry = self
            .entries()
            .iter()
            .find(|entry| entry.source_id == source_id)
            .ok_or("The selected source is not in this catalog")?;
        let token = ApprovedSource {
            candidate: Arc::new(entry.clone()),
            catalog_digest: self.digest.clone(),
            revoked: Arc::clone(&self.revoked),
        };
        token.check_current()?;
        Ok(token)
    }

    pub(crate) fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
    }
}

impl Drop for SourceCatalog {
    fn drop(&mut self) {
        self.revoke();
    }
}

impl ApprovedSource {
    pub(crate) fn info_hash(&self) -> &str {
        &self.candidate.info_hash
    }
    pub(crate) fn peer(&self) -> SocketAddr {
        self.candidate.peer
    }
    pub(crate) fn metainfo_sha256(&self) -> &str {
        &self.candidate.metainfo_sha256
    }

    pub(crate) fn file(&self, index: usize) -> Option<&FileEvidence> {
        self.candidate.files.iter().find(|file| file.index == index)
    }

    pub(crate) fn check_current(&self) -> Result<(), String> {
        if self.revoked.load(Ordering::Acquire) {
            return Err("Approval for this source catalog was revoked".into());
        }
        self.candidate.rights.check_current()
    }

    pub(crate) fn read_metainfo(&self, manifest_path: &Path) -> Result<Vec<u8>, String> {
        self.check_current()?;
        let parent = manifest_path
            .parent()
            .ok_or("No source catalog directory")?;
        let data = read_local_file(
            &parent.join(&self.candidate.metainfo_file),
            MAX_METAINFO_BYTES,
        )?;
        self.verify_metainfo(data)
    }

    fn verify_metainfo(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        if data.is_empty()
            || data.len() > MAX_METAINFO_BYTES
            || format!("{:x}", Sha256::digest(&data)) != self.metainfo_sha256()
        {
            return Err("The metainfo bytes do not match the approved source".into());
        }
        Ok(data)
    }
}

pub(super) fn read_local_file(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let printable = path.as_os_str().to_string_lossy();
    if printable.starts_with("\\\\") || printable.starts_with("//") {
        return Err("Only a local filesystem path is supported".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let absolute = std::path::absolute(path).map_err(|e| format!("Invalid local path: {e}"))?;
        for part in absolute.ancestors() {
            let segment = symlink_metadata(part)
                .map_err(|e| format!("Cannot inspect local directory: {e}"))?;
            if segment.file_attributes() & 0x400 != 0 {
                return Err("Windows reparse points are not valid source catalog paths".into());
            }
        }
    }
    let metadata =
        symlink_metadata(path).map_err(|e| format!("Cannot inspect local catalog data: {e}"))?;
    if !metadata.file_type().is_file() || metadata.len() > max as u64 {
        return Err("Expected a size-limited regular file, not a link or device".into());
    }
    let file = File::open(path).map_err(|e| format!("Cannot open local catalog data: {e}"))?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= max as u64)
    {
        return Err("Local catalog data changed during open".into());
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read local catalog data: {e}"))?;
    if bytes.is_empty() || bytes.len() > max {
        return Err("Local catalog data is empty or exceeds the size limit".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
