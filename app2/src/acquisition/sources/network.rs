mod torrents_csv;
pub(crate) use torrents_csv::search_torrents_csv;
mod archive_discovery;
pub(crate) use archive_discovery::{ArchiveTorrentHit, search_archive_torrents};
mod http;
pub(super) use http::public_agent;
mod knaben;
#[cfg(test)]
mod loopback_mvp;
mod open_download;
mod open_index;
mod open_sources;
mod public_index;
mod torrent_search;
pub(crate) use knaben::search_knaben_index;
pub(crate) use public_index::PublicIndexHit;
pub(crate) use torrent_search::{
    OpenDownload, OpenReleaseHit, list_open_downloads, queue_open_download, queue_open_magnet,
    remove_open_download, resume_open_downloads, retry_open_download, search_open_releases,
    set_open_download_paused,
};
mod package;
mod torznab;
pub(crate) use torznab::{TorznabResults, search_torznab_indexes};
pub(super) mod receipt;

use std::{
    collections::HashSet,
    net::SocketAddr,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use url::{Host, Url};

use super::{
    SavedCatalog, TorrentSearchQuery,
    manifest::DeclaredAudioFormat,
    search::{PreparedSearch, TorrentSearchHit, rank_network_matches},
};

const MAX_ENDPOINTS: usize = 4;
const MAX_HITS: usize = 64;
const CANCELLED: &str = "Network catalog search was cancelled";

static REQUEST_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct NetworkCatalogEndpoint(Url);

impl NetworkCatalogEndpoint {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim();
        if value.len() > 2048 || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("Supply one exact HTTPS catalog URL".into());
        }
        let url = Url::parse(value).map_err(|_| "Supply one exact HTTPS catalog URL")?;
        let Some(Host::Domain(host)) = url.host() else {
            return Err("A catalog URL must use a public DNS hostname".into());
        };
        let suffix = host.rsplit('.').next().unwrap_or_default();
        if url.scheme() != "https"
            || url.port_or_known_default() != Some(443)
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || value
                .strip_prefix("https://")
                .and_then(|v| v.split('/').next())
                .is_none_or(|authority| authority.contains('@') || authority.contains('\\'))
            || !host.contains('.')
            || host.ends_with('.')
            || matches!(suffix, "localhost" | "local" | "internal" | "lan" | "home")
        {
            return Err("Catalog endpoints must be public HTTPS URLs without credentials, query, redirects or custom ports".into());
        }
        Ok(Self(url))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NetworkSearchHit {
    pub(crate) endpoint: String,
    pub(crate) snapshot_sha256: String,
    pub(crate) catalog_pin: String,
    pub(crate) source_id: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: Option<String>,
    pub(crate) track: Option<String>,
    pub(crate) year: Option<u16>,
    pub(crate) edition: Option<String>,
    pub(crate) authority: String,
    pub(crate) size_bytes: u64,
    pub(crate) file_indices: Vec<u32>,
    pub(crate) declared_formats: Vec<Option<DeclaredAudioFormat>>,
}

impl NetworkSearchHit {
    fn from_match(endpoint: &NetworkCatalogEndpoint, sha: &str, hit: TorrentSearchHit) -> Self {
        Self {
            endpoint: endpoint.as_str().to_owned(),
            snapshot_sha256: sha.to_owned(),
            catalog_pin: hit.catalog_pin,
            source_id: hit.source_id,
            title: hit.title,
            artist: hit.artist,
            album: hit.album,
            track: hit.track,
            year: hit.year,
            edition: hit.edition,
            authority: hit.authority,
            size_bytes: hit.size_bytes,
            file_indices: hit.file_indices,
            declared_formats: hit.declared_formats,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NetworkSearchFailure {
    pub(crate) endpoint: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct NetworkSearchResults {
    pub(crate) hits: Vec<NetworkSearchHit>,
    pub(crate) failures: Vec<NetworkSearchFailure>,
}

pub(crate) fn search_network_catalogs(
    query: &TorrentSearchQuery,
    endpoints: &[NetworkCatalogEndpoint],
    stop: &AtomicBool,
) -> Result<NetworkSearchResults, String> {
    let _active = RequestGuard::acquire()?;
    search_with(&http::Client::new(), query, endpoints, stop)
}

fn search_with(
    client: &http::Client,
    query: &TorrentSearchQuery,
    endpoints: &[NetworkCatalogEndpoint],
    stop: &AtomicBool,
) -> Result<NetworkSearchResults, String> {
    check_cancelled(stop)?;
    if endpoints.len() > MAX_ENDPOINTS {
        return Err("Too many configured network catalog endpoints".into());
    }
    let prepared = PreparedSearch::parse(query)?;
    let mut results = NetworkSearchResults::default();
    if prepared.empty() {
        return Ok(results);
    }
    let mut visited = HashSet::new();
    let mut matches = Vec::new();
    for endpoint in endpoints
        .iter()
        .filter(|endpoint| visited.insert(*endpoint))
    {
        check_cancelled(stop)?;
        let result = client
            .fetch(endpoint, stop)
            .and_then(package::NetworkPackage::read);
        check_cancelled(stop)?;
        match result {
            Ok(package) => {
                let catalog = &package.catalog;
                matches.extend(
                    catalog
                        .entries()
                        .iter()
                        .filter(|entry| package.has_metainfo(&entry.metainfo_file))
                        .filter_map(|entry| {
                            prepared
                                .match_source(entry, catalog.digest(), catalog.catalog_id())
                                .map(|hit| ((endpoint, package.digest.clone()), hit))
                        }),
                );
            }
            Err(reason) => results.failures.push(NetworkSearchFailure {
                endpoint: endpoint.as_str().to_owned(),
                reason,
            }),
        }
    }
    check_cancelled(stop)?;
    results.hits = rank_network_matches(matches, query, MAX_HITS, |left, right| {
        (left.0.as_str(), &left.1).cmp(&(right.0.as_str(), &right.1))
    })
    .into_iter()
    .map(|((endpoint, digest), hit)| NetworkSearchHit::from_match(endpoint, &digest, hit))
    .collect();
    Ok(results)
}

pub(crate) fn approve_network_catalog_hit(
    profile_dir: &Path,
    endpoint: &NetworkCatalogEndpoint,
    hit: &NetworkSearchHit,
    confirmed_peer: SocketAddr,
    user_confirmed: bool,
    stop: &AtomicBool,
) -> Result<SavedCatalog, String> {
    let _active = RequestGuard::acquire()?;
    approve_with(
        &http::Client::new(),
        profile_dir,
        endpoint,
        hit,
        confirmed_peer,
        user_confirmed,
        stop,
    )
}

fn approve_with(
    client: &http::Client,
    profile_dir: &Path,
    endpoint: &NetworkCatalogEndpoint,
    hit: &NetworkSearchHit,
    confirmed_peer: SocketAddr,
    user_confirmed: bool,
    stop: &AtomicBool,
) -> Result<SavedCatalog, String> {
    check_cancelled(stop)?;
    if !user_confirmed || endpoint.as_str() != hit.endpoint {
        return Err("Confirm this exact catalog snapshot before approving it".into());
    }
    if !confirmed_peer.ip().is_loopback() || confirmed_peer.port() == 0 {
        return Err(
            "Supply the independently confirmed local BitTorrent peer address and port".into(),
        );
    }
    super::endpoints::check_network_endpoint_enrolled(profile_dir, endpoint)?;
    let package = package::NetworkPackage::read(client.fetch(endpoint, stop)?)?;
    check_cancelled(stop)?;
    let staged = package.stage_reviewed(hit, confirmed_peer)?;
    check_cancelled(stop)?;
    super::endpoints::check_network_endpoint_enrolled(profile_dir, endpoint)?;
    super::registry::install_network_catalog(
        profile_dir,
        &staged.dir.path().join(package::MANIFEST_FILENAME),
        &staged.pin,
        &staged.receipt,
    )
}

fn check_cancelled(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Acquire) {
        return Err(CANCELLED.into());
    }
    Ok(())
}

struct RequestGuard(&'static AtomicBool);

impl RequestGuard {
    fn acquire() -> Result<Self, String> {
        Self::for_slot(&REQUEST_ACTIVE)
    }
    fn for_slot(slot: &'static AtomicBool) -> Result<Self, String> {
        slot.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self(slot))
            .map_err(|_| "A network catalog operation is already running".into())
    }
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) struct TestNetworkClient(http::Client);

#[cfg(test)]
impl TestNetworkClient {
    pub(crate) fn new(
        endpoint: &NetworkCatalogEndpoint,
        address: SocketAddr,
        root_der: &[u8],
    ) -> Result<Self, String> {
        http::Client::for_fixture(endpoint, address, root_der).map(Self)
    }

    pub(crate) fn search(
        &self,
        query: &TorrentSearchQuery,
        endpoints: &[NetworkCatalogEndpoint],
        stop: &AtomicBool,
    ) -> Result<NetworkSearchResults, String> {
        search_with(&self.0, query, endpoints, stop)
    }

    pub(crate) fn search_torznab(
        &self,
        profile_dir: &Path,
        query: &TorrentSearchQuery,
        endpoints: &[NetworkCatalogEndpoint],
        stop: &AtomicBool,
    ) -> Result<TorznabResults, String> {
        torznab::search_with(&self.0, profile_dir, query, endpoints, stop)
    }

    pub(crate) fn approve(
        &self,
        profile_dir: &Path,
        endpoint: &NetworkCatalogEndpoint,
        hit: &NetworkSearchHit,
        confirmed_peer: SocketAddr,
        user_confirmed: bool,
        stop: &AtomicBool,
    ) -> Result<SavedCatalog, String> {
        approve_with(
            &self.0,
            profile_dir,
            endpoint,
            hit,
            confirmed_peer,
            user_confirmed,
            stop,
        )
    }
}

#[cfg(test)]
mod tests;
