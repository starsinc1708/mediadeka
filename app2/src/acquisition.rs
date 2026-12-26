pub(crate) mod import;
mod jobs;
mod offline_collection;
pub(crate) mod quality;
mod search_download;
mod sources;
pub(crate) mod target_ids;
pub(crate) use sources::preferences;
mod torrent;
#[cfg(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
mod transport_worker;
#[cfg(all(windows, target_arch = "x86_64", feature = "windows-torrent-worker"))]
mod windows_worker_files;

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{playback::QueueEntry, playlist::PlaylistKey, storage::Store};
use jobs::{Job, JobAdmission, JobStore};
use quality::ContentVersion;
use sources::{ApprovedSource, DeclaredAudioFormat, SourceCatalog, owned_http};
use torrent::TorrentManifest;

pub(crate) use jobs::{
    JobState, StorageQuota, StorageQuotaError, load_storage_quota, save_storage_quota,
};
pub(crate) use offline_collection::{
    OfflineCollectionPlan, OfflineCollectionResult as OfflineCollectionReport,
    confirm_collection_offline, plan_collection_offline,
};
#[cfg(test)]
pub(crate) use search_download::preview_search_hit;
pub(crate) use search_download::{
    DeclaredReleaseQuality, ReleaseAvailability, ReleasePicker, ReleaseSelection,
    accept_search_hit, preflight_search_hit, recommend_release, release_picker,
};
pub(crate) use sources::{
    ArchiveTorrentHit, NetworkCatalogEndpoint, NetworkSearchFailure, NetworkSearchHit,
    NetworkSearchResults, OpenDownload, OpenReleaseHit, PublicIndexHit, TorznabResults,
    approve_network_catalog_hit, list_network_catalogs, list_open_downloads, list_torznab_indexes,
    queue_open_download, queue_open_magnet, remove_network_catalog, remove_open_download,
    remove_torznab_index, resume_open_downloads, retry_open_download, save_network_catalog,
    save_torznab_index, search_archive_torrents, search_knaben_index, search_network_catalogs,
    search_open_releases, search_torrents_csv, search_torznab_indexes, set_open_download_paused,
};
pub(crate) use sources::{RegisteredLocator, SavedCatalog};
pub(crate) use sources::{
    TorrentSearchHit, TorrentSearchQuery, search_authorized_torrents, search_authorized_tracks,
};
pub(crate) use torrent::authoring::{ExportedCatalog, export_owned_catalog};

#[derive(Clone)]
pub(crate) struct Preview {
    origin: PreviewOrigin,
    pub owned_http: Option<OwnedHttpOrigin>,
    pub catalog_digest: String,
    pub sources: Vec<PreviewSource>,
}

impl Preview {
    fn is_owned_http(&self) -> bool {
        self.owned_http.is_some()
    }
}

#[derive(Clone)]
pub(crate) struct OwnedHttpOrigin {
    pub recording: String,
    pub url: String,
}

#[derive(Clone)]
enum PreviewOrigin {
    Local(PathBuf),
    Registered,
}

#[derive(Clone)]
pub(crate) struct PreviewSource {
    pub id: String,
    pub label: String,
    pub artist: String,
    pub album: Option<String>,
    pub edition: Option<String>,
    pub year: Option<u16>,
    pub authority: String,
    pub allows_participation: bool,
    pub files: Vec<PreviewFile>,
}

#[derive(Clone)]
pub(crate) struct PreviewFile {
    pub index: u32,
    pub name: String,
    pub bytes: u64,
    pub version: Option<String>,
    pub declared_format: Option<DeclaredAudioFormat>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct QualityView {
    pub codec: String,
    pub bitrate_bps: Option<u32>,
    pub sample_rate_hz: u32,
    pub bit_depth: Option<u8>,
    pub duration_ms: u64,
    pub version: Option<String>,
    pub suspected_lossy_source: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum JobFailure {
    TransferOrVerification,
    Import,
}

#[derive(Clone)]
pub(crate) struct JobView {
    pub id: i64,
    pub label: String,
    pub received: u64,
    pub bytes: u64,
    pub state: JobState,
    pub failure: Option<JobFailure>,
    pub quality: Option<QualityView>,
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Pause,
    Resume,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TransferBackend {
    #[default]
    LegacyLoopback,
    BundledLoopback,
}

impl TransferBackend {
    fn for_new_admission(registered: bool) -> Self {
        if uses_bundled_torrent_worker() && registered {
            Self::BundledLoopback
        } else {
            Self::LegacyLoopback
        }
    }
}

pub(crate) const fn uses_bundled_torrent_worker() -> bool {
    cfg!(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))
}

struct Admission {
    manifest: Vec<u8>,
    metainfo: Vec<u8>,
    source_id: String,
    registered: bool,
    backend: TransferBackend,
}

enum JobReceipt {
    Torrent(Admission),
    OwnedHttp(Box<owned_http::Reviewed>),
}

struct ProfileWork {
    pending: bool,
    active: Option<(i64, Arc<AtomicBool>)>,
}

static ACTIVE: OnceLock<Mutex<HashMap<PathBuf, ProfileWork>>> = OnceLock::new();
const ADMISSION_LIMIT: usize = 8 * 1024 * 1024;

fn active() -> &'static Mutex<HashMap<PathBuf, ProfileWork>> {
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn preview(path: &Path) -> Result<Preview, String> {
    let manifest = SourceCatalog::read_local_bytes(path)?;
    let origin = PreviewOrigin::Local(path.to_path_buf());
    if owned_http::Reviewed::identify(&manifest) {
        return Ok(owned_http_preview(
            &owned_http::Reviewed::parse(manifest)?,
            origin,
        ));
    }
    let catalog = SourceCatalog::parse(&manifest)?;
    Ok(catalog_preview(&catalog, origin))
}

pub(crate) fn load_catalog(profile_dir: &Path, pin: &str) -> Result<Preview, String> {
    if let Some(reviewed) = owned_http::load(profile_dir, pin)? {
        return Ok(owned_http_preview(&reviewed, PreviewOrigin::Registered));
    }
    let (catalog, _) = sources::load_catalog(profile_dir, pin)?;
    Ok(catalog_preview(&catalog, PreviewOrigin::Registered))
}

pub(crate) fn preview_registered_source(
    profile_dir: &Path,
    locator: RegisteredLocator<'_>,
) -> Result<Option<Preview>, String> {
    let Some(found) = sources::resolve_catalog_source(profile_dir, locator)? else {
        return Ok(None);
    };
    let (catalog, _) = sources::load_catalog(profile_dir, &found.pin)?;
    let source = catalog
        .entries()
        .iter()
        .find(|source| source.source_id == found.source_id)
        .ok_or("The selected source no longer exists")?;
    let approved = catalog.approve(&found.pin, &source.source_id, true, false)?;
    let bytes = sources::read_registered_metainfo(profile_dir, &found.pin, &approved)?;
    let torrent = TorrentManifest::admit(&approved, &bytes, source.magnet.as_deref())?;
    for file in &source.files {
        reviewed_file_size(&torrent, &approved, file.index)?;
    }
    let mut preview = catalog_preview(&catalog, PreviewOrigin::Registered);
    preview
        .sources
        .retain(|source| source.id == found.source_id);
    Ok(Some(preview))
}

fn reviewed_file_size(
    torrent: &TorrentManifest,
    approved: &ApprovedSource,
    index: usize,
) -> Result<u64, &'static str> {
    let file = torrent
        .files()
        .get(index)
        .ok_or("The selected file is not in this torrent")?;
    let evidence = approved
        .file(index)
        .ok_or("The selected file has no reviewed evidence")?;
    if file.index != index || file.length != evidence.bytes {
        return Err("The size differs from the reviewed catalog");
    }
    Ok(evidence.bytes)
}

pub(crate) fn list_catalogs(profile_dir: &Path) -> Result<Vec<SavedCatalog>, String> {
    let mut catalogs = sources::list_catalogs(profile_dir)?;
    catalogs.extend(owned_http::list(profile_dir)?);
    catalogs
        .sort_unstable_by(|left, right| (&left.label, &left.pin).cmp(&(&right.label, &right.pin)));
    Ok(catalogs)
}

pub(crate) fn revoke_catalog(profile_dir: &Path, pin: &str) -> Result<(), String> {
    if owned_http::revoke(profile_dir, pin)? {
        return Ok(());
    }
    sources::revoke_catalog(profile_dir, pin)
}

pub(crate) fn install_catalog(
    profile_dir: &Path,
    preview: &Preview,
    trusted_sha256: &str,
) -> Result<SavedCatalog, String> {
    let PreviewOrigin::Local(path) = &preview.origin else {
        return Err("The catalog is already registered".into());
    };
    if !preview
        .catalog_digest
        .eq_ignore_ascii_case(trusted_sha256.trim())
    {
        return Err("The preview does not match the independently approved SHA-256".into());
    }
    if preview.is_owned_http() {
        return owned_http::Reviewed::read(path)?.register(profile_dir, trusted_sha256);
    }
    sources::install_catalog(profile_dir, path, trusted_sha256.trim())
}

fn owned_http_preview(reviewed: &owned_http::Reviewed, origin: PreviewOrigin) -> Preview {
    let grant = &reviewed.grant;
    Preview {
        origin,
        owned_http: Some(OwnedHttpOrigin {
            recording: grant.recording.clone(),
            url: grant.url.clone(),
        }),
        catalog_digest: reviewed.pin.clone(),
        sources: vec![PreviewSource {
            id: grant.grant_id.clone(),
            label: grant.title.clone(),
            artist: grant.artist.clone(),
            album: grant.album.clone(),
            edition: Some(grant.edition.clone()),
            year: grant.year,
            authority: format!("{} · {}", grant.owner, grant.reference),
            allows_participation: reviewed.check_grant().is_ok(),
            files: vec![PreviewFile {
                index: 0,
                name: grant.title.clone(),
                bytes: grant.bytes,
                version: Some(grant.version.manifest_value().to_owned()),
                declared_format: grant.format,
            }],
        }],
    }
}

fn catalog_preview(catalog: &SourceCatalog, origin: PreviewOrigin) -> Preview {
    let sources = catalog
        .search("")
        .into_iter()
        .map(|source| {
            let label = source.title.clone();
            PreviewSource {
                id: source.source_id.clone(),
                artist: source.artist.clone(),
                album: source.album.clone(),
                edition: source.edition.clone(),
                year: source.year,
                authority: format!(
                    "{} · {} · {}",
                    catalog.catalog_id(),
                    source.rights.holder,
                    source.rights.reference
                ),
                allows_participation: source.rights.check_current().is_ok(),
                files: source
                    .files
                    .iter()
                    .filter_map(|file| {
                        let index = u32::try_from(file.index).ok()?;
                        Some(PreviewFile {
                            index,
                            name: file
                                .title
                                .clone()
                                .unwrap_or_else(|| format!("{label} · {}", index + 1)),
                            bytes: file.bytes,
                            version: file.version.clone(),
                            declared_format: file.audio_format,
                        })
                    })
                    .collect(),
                label,
            }
        })
        .collect();
    Preview {
        origin,
        owned_http: None,
        catalog_digest: catalog.digest().to_owned(),
        sources,
    }
}

pub(crate) fn accept(
    profile_dir: &Path,
    preview: &Preview,
    source_id: &str,
    trusted_sha256: &str,
    files: &[u32],
    consent: bool,
) -> Result<Vec<i64>, String> {
    let accepted = accept_with_receipt(
        profile_dir,
        preview,
        source_id,
        trusted_sha256,
        files,
        consent,
    )?;
    accepted.followup?;
    Ok(accepted.jobs.into_iter().map(|job| job.id).collect())
}

struct AcceptedJobs {
    jobs: Vec<JobAdmission>,
    followup: Result<(), String>,
}

fn accept_with_receipt(
    profile_dir: &Path,
    preview: &Preview,
    source_id: &str,
    trusted_sha256: &str,
    files: &[u32],
    consent: bool,
) -> Result<AcceptedJobs, String> {
    if files.is_empty() || files.len() > 256 {
        return Err("Select between one and 256 files".into());
    }
    if preview.is_owned_http() {
        return accept_owned_http(
            profile_dir,
            preview,
            source_id,
            trusted_sha256,
            files,
            consent,
        );
    }
    let (catalog, manifest) = match &preview.origin {
        PreviewOrigin::Local(path) => {
            let manifest = SourceCatalog::read_local_bytes(path)?;
            (SourceCatalog::parse(&manifest)?, manifest)
        }
        PreviewOrigin::Registered => sources::load_catalog(profile_dir, &preview.catalog_digest)?,
    };
    if catalog.digest() != preview.catalog_digest {
        return Err("The catalog changed after preview".into());
    }
    let approved = catalog.approve(trusted_sha256.trim(), source_id, consent, false)?;
    let registered = matches!(preview.origin, PreviewOrigin::Registered);
    if !registered {
        sources::check_not_revoked(profile_dir, catalog.digest())?;
    }
    let metainfo = match &preview.origin {
        PreviewOrigin::Local(path) => approved.read_metainfo(path)?,
        PreviewOrigin::Registered => {
            sources::read_registered_metainfo(profile_dir, &preview.catalog_digest, &approved)?
        }
    };
    let source = catalog
        .entries()
        .iter()
        .find(|source| source.source_id == source_id)
        .ok_or("The selected source no longer exists")?;
    let torrent = TorrentManifest::admit(&approved, &metainfo, source.magnet.as_deref())?;
    let selection = files
        .iter()
        .map(|&index| {
            reviewed_file_size(&torrent, &approved, index as usize).map(|size| (index, size))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let backend = TransferBackend::for_new_admission(registered);
    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    let native_policy = if backend == TransferBackend::BundledLoopback {
        torrent.check_bundled_policy()
    } else {
        Ok(())
    };
    #[cfg(not(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    )))]
    let native_policy = Ok(());
    let infohash = decode_hash::<20>(approved.info_hash())?;
    let packet = encode_admission(&Admission {
        manifest,
        metainfo,
        source_id: source_id.to_owned(),
        registered,
        backend,
    })?;
    let seal = digest(&packet);
    let presentation = selection
        .iter()
        .map(|&(index, _)| {
            let file = &torrent.files()[index as usize];
            let evidence = approved
                .file(index as usize)
                .expect("selection verified against the grant");
            let name = Path::new(&file.relative_path)
                .file_name()
                .and_then(|part| part.to_str())
                .unwrap_or(&source.title);
            (
                index,
                evidence.title.clone().unwrap_or_else(|| name.to_owned()),
                evidence.version.clone(),
            )
        })
        .collect::<Vec<_>>();
    let store = JobStore::open(profile_dir)?;
    let jobs = store.enqueue_with_native_policy(
        infohash,
        seal,
        &selection,
        &packet,
        &presentation,
        native_policy,
    )?;
    Ok(finish_admissions(profile_dir, &store, jobs))
}

fn accept_owned_http(
    profile_dir: &Path,
    preview: &Preview,
    source_id: &str,
    trusted_sha256: &str,
    files: &[u32],
    consent: bool,
) -> Result<AcceptedJobs, String> {
    if !consent || files != [0] {
        return Err("Confirm permission to download the exact HTTP original".into());
    }
    let reviewed = match &preview.origin {
        PreviewOrigin::Local(path) => owned_http::Reviewed::read(path)?,
        PreviewOrigin::Registered => owned_http::load(profile_dir, &preview.catalog_digest)?
            .ok_or("The HTTP grant is no longer registered")?,
    };
    if reviewed.pin != preview.catalog_digest || reviewed.grant.grant_id != source_id {
        return Err("The HTTP grant changed after preview".into());
    }
    reviewed.register(profile_dir, trusted_sha256)?;
    let packet = reviewed.receipt();
    let grant = &reviewed.grant;
    let store = JobStore::open(profile_dir)?;
    let jobs = store.enqueue_with_native_policy(
        reviewed.delivery_id(),
        digest(&packet),
        &[(0, grant.bytes)],
        &packet,
        &[(
            0,
            grant.title.clone(),
            Some(grant.version.manifest_value().to_owned()),
        )],
        Ok(()),
    )?;
    Ok(finish_admissions(profile_dir, &store, jobs))
}

fn finish_admissions(
    profile_dir: &Path,
    store: &JobStore,
    jobs: Vec<JobAdmission>,
) -> AcceptedJobs {
    let followup =
        requeue_missing_imports(profile_dir, store, &jobs).and_then(|()| kick(profile_dir));
    AcceptedJobs { jobs, followup }
}

fn requeue_missing_imports(
    profile_dir: &Path,
    jobs: &JobStore,
    admissions: &[JobAdmission],
) -> Result<(), String> {
    let mut database = None;
    for &JobAdmission { id, .. } in admissions {
        let job = jobs.get(id)?;
        if job.state != JobState::Imported {
            continue;
        }
        let Some((path, digest)) = job.published else {
            continue;
        };
        let db = match &database {
            Some(db) => db,
            None => database.insert(Store::open(profile_dir).map_err(err)?),
        };
        if db.acquired_playlist_track(&path).map_err(err)?.is_none() {
            jobs.requeue_import(id, &digest)?;
        }
    }
    Ok(())
}

pub(crate) fn snapshot(profile_dir: &Path) -> Result<Vec<JobView>, String> {
    let jobs = JobStore::open_without_recovery(profile_dir)?.list()?;
    if jobs.iter().any(|job| {
        matches!(
            job.state,
            JobState::Queued | JobState::Downloading | JobState::Verifying | JobState::Published
        )
    }) {
        let _ = start_worker(profile_dir, false);
    }
    Ok(jobs.into_iter().map(download_row).collect())
}

fn download_row(job: Job) -> JobView {
    let failure = (job.state == JobState::Failed).then(|| {
        if job.quality.is_some() {
            JobFailure::Import
        } else {
            JobFailure::TransferOrVerification
        }
    });
    let quality = job
        .quality
        .as_deref()
        .and_then(|raw| serde_json::from_slice::<QualityView>(raw).ok())
        .map(|mut quality| {
            quality.version = job.version;
            quality
        });
    JobView {
        id: job.id,
        label: job
            .label
            .unwrap_or_else(|| format!("{} · {}", &hex(&job.info_hash)[..8], job.file_index + 1)),
        received: job.received_bytes,
        bytes: job.expected_bytes,
        state: job.state,
        failure,
        quality,
    }
}

pub(crate) fn command(profile_dir: &Path, id: i64, action: Action) -> Result<(), String> {
    let directory = profile_dir.canonicalize().map_err(err)?;
    let store = JobStore::open(&directory)?;
    match action {
        Action::Pause => store.pause(id)?,
        Action::Resume => {
            let job = store.get(id)?;
            match load_admission(&store, &job)? {
                JobReceipt::Torrent(receipt) => {
                    let catalog = SourceCatalog::parse(&receipt.manifest)?;
                    catalog.approve(catalog.digest(), &receipt.source_id, true, false)?;
                    check_receipt_catalog(&directory, &catalog, &receipt)?;
                }
                JobReceipt::OwnedHttp(reviewed) => {
                    check_http_job(&job, &reviewed)?;
                    reviewed.check_current(&directory)?;
                }
            }
            store.retry(id).map_err(|error| match error {
                jobs::RetryError::ChangedOriginal => {
                    crate::tr!("acq.retry-changed-file").to_owned()
                }
                jobs::RetryError::Journal(message) => message,
            })?;
        }
        Action::Cancel => store.cancel(id)?,
    }
    if matches!(action, Action::Pause | Action::Cancel)
        && let Ok(workers) = active().lock()
        && let Some((running, stopped)) = workers
            .get(&directory)
            .and_then(|worker| worker.active.as_ref())
        && *running == id
    {
        stopped.store(true, Ordering::Release);
    }
    if matches!(action, Action::Resume) {
        kick(&directory)?;
    }
    Ok(())
}

pub(crate) fn playable(profile_dir: &Path, id: i64) -> Result<QueueEntry, String> {
    let jobs = JobStore::open(profile_dir)?;
    let job = jobs.get(id)?;
    if job.state != JobState::Imported {
        return Err("This file has not been imported".into());
    }
    let (path, hash) = job.published.ok_or("This file is not available locally")?;
    let store = Store::open(profile_dir).map_err(err)?;
    let (playlist, index, track) = import::find_playable(&store, &path, &hash).map_err(err)?;
    Ok(QueueEntry {
        playlist: PlaylistKey::Local(playlist),
        playlist_revision: None,
        index,
        track,
        recommendations: Vec::new(),
    })
}

pub(crate) fn kick(profile_dir: &Path) -> Result<(), String> {
    start_worker(profile_dir, true)
}

fn start_worker(profile_dir: &Path, wake_existing: bool) -> Result<(), String> {
    let directory = profile_dir.canonicalize().map_err(err)?;
    if !directory.join("torrent-acquisition").is_dir() {
        return Ok(());
    }
    let mut workers = active().lock().map_err(err)?;
    if let Some(worker) = workers.get_mut(&directory) {
        worker.pending |= wake_existing;
        return Ok(());
    }
    workers.insert(
        directory.clone(),
        ProfileWork {
            pending: false,
            active: None,
        },
    );
    let dispatched = directory.clone();
    if !crate::runtime::network().try_spawn_with(crate::runtime::Priority::Background, move || {
        run_worker(&dispatched)
    }) {
        workers.remove(&directory);
        return Err("The acquisition worker queue is busy; try again".into());
    }
    Ok(())
}

fn run_worker(directory: &Path) {
    loop {
        drain(directory);
        let Ok(mut workers) = active().lock() else {
            return;
        };
        if let Some(worker) = workers.get_mut(directory)
            && std::mem::take(&mut worker.pending)
        {
            continue;
        }
        workers.remove(directory);
        return;
    }
}

fn drain(directory: &Path) {
    let mut claim_attempts = 0;
    while let Ok(store) = JobStore::open(directory) {
        let Ok(rows) = store.list() else {
            break;
        };
        if let Some(job) = rows.iter().find(|job| job.state == JobState::Published) {
            if finish_import(directory, &store, job).is_err() && store.fail_import(job.id).is_err()
            {
                break;
            }
            continue;
        }
        let Some(job) = rows.iter().find(|job| job.state == JobState::Queued) else {
            break;
        };
        let Ok(mut lease) = store.claim(job.id) else {
            claim_attempts += 1;
            if claim_attempts >= 20 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            continue;
        };
        claim_attempts = 0;
        let stopped = Arc::new(AtomicBool::new(false));
        if let Ok(mut workers) = active().lock()
            && let Some(worker) = workers.get_mut(directory)
        {
            worker.active = Some((job.id, Arc::clone(&stopped)));
        }
        let result = store
            .get(job.id)
            .and_then(|current| transfer(directory, &store, &current, &mut lease, &stopped));
        if result.is_err() {
            let _ = store.fail(&lease);
        }
        if let Ok(mut workers) = active().lock()
            && let Some(worker) = workers.get_mut(directory)
        {
            worker.active = None;
        }
    }
}

fn transfer(
    directory: &Path,
    store: &JobStore,
    job: &Job,
    lease: &mut jobs::JobLease,
    stopped: &AtomicBool,
) -> Result<(), String> {
    store.check_running(lease)?;
    let packet = match load_admission(store, job)? {
        JobReceipt::Torrent(packet) => packet,
        JobReceipt::OwnedHttp(reviewed) => {
            return transfer_owned_http(directory, store, job, lease, stopped, &reviewed);
        }
    };
    let catalog = SourceCatalog::parse(&packet.manifest)?;
    let approved = catalog.approve(catalog.digest(), &packet.source_id, true, false)?;
    let check_registration = || {
        approved.check_current()?;
        check_receipt_catalog(directory, &catalog, &packet)
    };
    check_registration()?;
    if decode_hash::<20>(approved.info_hash())? != job.info_hash {
        return Err("Job and reviewed torrent do not match".into());
    }
    let source = catalog
        .entries()
        .iter()
        .find(|source| source.source_id == packet.source_id)
        .ok_or("Reviewed source missing")?;
    let torrent = TorrentManifest::admit(&approved, &packet.metainfo, source.magnet.as_deref())?;
    let index = job.file_index as usize;
    let evidence = approved
        .file(index)
        .ok_or("Selected file has no reviewed hash")?;
    if evidence.bytes != job.expected_bytes {
        return Err("File size changed".into());
    }
    let expected_hash = decode_hash::<32>(&evidence.sha256)?;
    if let Some(path) = store.already_published(&expected_hash)? {
        approved.check_current()?;
        check_registration()?;
        return store.reuse_published_checked(lease, &expected_hash, &path, check_registration);
    }
    let mut staged = lease.data.try_clone().map_err(err)?;
    let checked_at = Cell::new(None::<Instant>);
    let check_lease = || check_transfer_lease(store, lease, &checked_at, &check_registration);
    let on_progress = download_progress(store, lease, stopped, job.expected_bytes);
    match packet.backend {
        TransferBackend::LegacyLoopback => {
            torrent.download_file_checked(
                &approved,
                index,
                &mut staged,
                stopped,
                check_lease,
                on_progress,
            )?;
        }
        TransferBackend::BundledLoopback => {
            #[cfg(any(
                all(target_os = "linux", feature = "bundled-torrent-worker"),
                all(
                    target_os = "windows",
                    target_arch = "x86_64",
                    feature = "windows-torrent-worker"
                )
            ))]
            {
                use transport_worker::{WorkerTransfer, download_selected};

                store.check_running(lease)?;
                check_registration()?;
                if stopped.load(Ordering::Acquire) {
                    return Err(torrent::CANCELLED.into());
                }
                torrent.check_bundled_policy()?;
                let rate = Store::open(directory)
                    .and_then(|store| store.profile_preferences())
                    .map_err(err)?
                    .download_mib_per_second;
                let scratch_dir = store.prepare_worker_scratch(lease, job)?;
                let result = download_selected(
                    WorkerTransfer {
                        torrent: &torrent,
                        source: &approved,
                        raw_metainfo: &packet.metainfo,
                        file_index: index,
                        staged: &mut staged,
                        stopped,
                        scratch_dir: &scratch_dir,
                        runner: lease.worker_lock(),
                        rate,
                    },
                    check_lease,
                    on_progress,
                );
                let cleanup = store.finish_worker_scratch(lease, job, result.is_ok());
                result?;
                cleanup?;
            }
            #[cfg(not(any(
                all(target_os = "linux", feature = "bundled-torrent-worker"),
                all(
                    target_os = "windows",
                    target_arch = "x86_64",
                    feature = "windows-torrent-worker"
                )
            )))]
            return Err("This job requires the bundled torrent worker build".into());
        }
    }
    publish_download(
        store,
        job,
        lease,
        staged,
        DownloadEvidence {
            sha256: &evidence.sha256,
            version: ContentVersion::from_manifest(evidence.version.as_deref()),
            format: None,
        },
        stopped,
        check_registration,
    )
}

fn transfer_owned_http(
    directory: &Path,
    store: &JobStore,
    job: &Job,
    lease: &jobs::JobLease,
    stopped: &AtomicBool,
    reviewed: &owned_http::Reviewed,
) -> Result<(), String> {
    let grant = &reviewed.grant;
    let check_registration = || reviewed.check_current(directory);
    check_http_job(job, reviewed)?;
    check_registration()?;
    let hash = decode_hash::<32>(&grant.sha256)?;
    if let Some(path) = store.already_published(&hash)? {
        check_declared_format(
            grant.format,
            path.extension().and_then(|value| value.to_str()),
        )?;
        return store.reuse_published_checked(lease, &hash, &path, check_registration);
    }
    let rate = Store::open(directory)
        .and_then(|store| store.profile_preferences())
        .map_err(err)?
        .download_mib_per_second;
    let checked_at = Cell::new(None::<Instant>);
    let check_lease = || check_transfer_lease(store, lease, &checked_at, &check_registration);
    let mut report = download_progress(store, lease, stopped, job.expected_bytes);
    let mut initial = true;
    let on_progress = |received| {
        if initial {
            initial = false;
            if store.progress(lease, received).is_err() {
                stopped.store(true, Ordering::Release);
            }
        } else {
            report(received);
        }
    };
    let mut staged = lease.data.try_clone().map_err(err)?;
    reviewed.download(&mut staged, stopped, rate, check_lease, on_progress)?;
    publish_download(
        store,
        job,
        lease,
        staged,
        DownloadEvidence {
            sha256: &grant.sha256,
            version: grant.version,
            format: grant.format,
        },
        stopped,
        check_registration,
    )
}

fn check_http_job(job: &Job, reviewed: &owned_http::Reviewed) -> Result<(), String> {
    if reviewed.delivery_id() != job.info_hash
        || job.file_index != 0
        || reviewed.grant.bytes != job.expected_bytes
        || job.version.as_deref() != Some(reviewed.grant.version.manifest_value())
    {
        return Err("The job does not match the approved HTTP original".into());
    }
    Ok(())
}

fn download_progress<'a>(
    store: &'a JobStore,
    lease: &'a jobs::JobLease,
    stopped: &'a AtomicBool,
    expected: u64,
) -> impl FnMut(u64) + 'a {
    let mut durable_progress = 0;
    move |received| {
        if received == expected || received.saturating_sub(durable_progress) >= 1024 * 1024 {
            durable_progress = received;
            if store.progress(lease, received).is_err() {
                stopped.store(true, Ordering::Release);
            }
        }
    }
}

fn check_transfer_lease(
    store: &JobStore,
    lease: &jobs::JobLease,
    checked_at: &Cell<Option<Instant>>,
    check_registration: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let now = Instant::now();
    if checked_at
        .get()
        .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(200))
    {
        store.check_running(lease)?;
        check_registration()?;
        checked_at.set(Some(now));
    }
    Ok(())
}

struct DownloadEvidence<'a> {
    sha256: &'a str,
    version: ContentVersion,
    format: Option<DeclaredAudioFormat>,
}

fn check_declared_format(
    format: Option<DeclaredAudioFormat>,
    extension: Option<&str>,
) -> Result<(), String> {
    if format.is_some_and(|format| Some(format.extension()) != extension) {
        return Err("The verified format differs from the approved original".into());
    }
    Ok(())
}

fn publish_download(
    store: &JobStore,
    job: &Job,
    lease: &jobs::JobLease,
    staged: std::fs::File,
    evidence: DownloadEvidence<'_>,
    stopped: &AtomicBool,
    check_registration: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    store.check_running(lease)?;
    check_registration()?;
    if stopped.load(Ordering::Acquire) {
        return Err("The acquisition was cancelled".into());
    }
    staged.sync_all().map_err(err)?;
    drop(staged);
    store.verifying(lease)?;
    let checked = quality::verify(
        &lease.staging_path,
        &store.validation_pcm(lease)?,
        job.expected_bytes,
        evidence.sha256,
        evidence.version,
        stopped,
    )?;
    check_registration()?;
    let hash = decode_hash::<32>(&checked.sha256)?;
    if checked.version != evidence.version {
        return Err("The verified version differs from the selected version".into());
    }
    check_declared_format(evidence.format, Some(checked.extension))?;
    let quality = QualityView {
        codec: checked.codec,
        bitrate_bps: checked.bitrate_bps,
        sample_rate_hz: checked.sample_rate_hz,
        bit_depth: checked.bit_depth,
        duration_ms: checked.duration_ms,
        version: None,
        suspected_lossy_source: checked.suspected_lossy_source,
    };
    let quality = serde_json::to_vec(&quality).map_err(err)?;
    store.publish_verified_checked(
        lease,
        &hash,
        checked.extension,
        &quality,
        check_registration,
    )?;
    Ok(())
}

fn finish_import(directory: &Path, store: &JobStore, job: &Job) -> Result<(), String> {
    let (path, expected) = job.published.as_ref().ok_or("No verified published file")?;
    let packet = match load_admission(store, job)? {
        JobReceipt::Torrent(packet) => packet,
        JobReceipt::OwnedHttp(reviewed) => {
            let grant = &reviewed.grant;
            check_http_job(job, &reviewed)?;
            if decode_hash::<32>(&grant.sha256)? != *expected {
                return Err(
                    "The published file no longer matches the approved HTTP original".into(),
                );
            }
            check_declared_format(
                grant.format,
                path.extension().and_then(|value| value.to_str()),
            )?;
            return import_verified_job(directory, store, job, Some(&grant.title), || {
                reviewed.check_current(directory)
            });
        }
    };
    let catalog = SourceCatalog::parse(&packet.manifest)?;
    let approved: ApprovedSource =
        catalog.approve(catalog.digest(), &packet.source_id, true, false)?;
    approved.check_current()?;
    check_receipt_catalog(directory, &catalog, &packet)?;
    let evidence = approved
        .file(job.file_index as usize)
        .ok_or("Selected file has no reviewed hash")?;
    if decode_hash::<20>(approved.info_hash())? != job.info_hash
        || evidence.bytes != job.expected_bytes
        || decode_hash::<32>(&evidence.sha256)? != *expected
    {
        return Err("The published file no longer matches the reviewed choice".into());
    }
    import_verified_job(directory, store, job, evidence.title.as_deref(), || {
        approved
            .check_current()
            .and_then(|_| check_receipt_catalog(directory, &catalog, &packet))
    })
}

fn import_verified_job(
    directory: &Path,
    store: &JobStore,
    job: &Job,
    fallback_title: Option<&str>,
    check_registration: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let (path, expected) = job.published.as_ref().ok_or("No verified published file")?;
    check_registration()?;
    let database = Store::open(directory).map_err(err)?;
    import::import_published_checked(
        &database,
        store.library_root(),
        path,
        expected,
        fallback_title,
        &AtomicBool::new(false),
        || check_registration().map_err(|_| crate::storage::StoreError::LocalChangeRejected),
    )
    .map_err(err)?;
    let preferences = database.profile_preferences().map_err(err)?;
    if let Some(folder) = preferences.download_folder {
        store.copy_verified_download(job.id, &folder, check_registration)?;
    }
    store.mark_imported(job.id)
}

fn check_receipt_catalog(
    directory: &Path,
    catalog: &SourceCatalog,
    packet: &Admission,
) -> Result<(), String> {
    if packet.registered {
        sources::check_registered_receipt(directory, catalog)
    } else {
        sources::check_not_revoked(directory, catalog.digest())
    }
}

fn load_admission(store: &JobStore, job: &Job) -> Result<JobReceipt, String> {
    let bytes = store.approval_packet(job)?;
    if bytes.len() > ADMISSION_LIMIT || digest(&bytes) != job.approval_sha256 {
        return Err("The reviewed catalog receipt was changed".into());
    }
    if let Some(reviewed) = owned_http::Reviewed::from_receipt(&bytes)? {
        return Ok(JobReceipt::OwnedHttp(Box::new(reviewed)));
    }
    decode_admission(&bytes).map(JobReceipt::Torrent)
}

fn decode_admission(bytes: &[u8]) -> Result<Admission, String> {
    let (manifest, rest) = decode_part(bytes)?;
    let (metainfo, selector) = decode_part(rest)?;
    let (registered, backend, source_id) = match selector {
        [0, 1, source_id @ ..] => (true, TransferBackend::BundledLoopback, source_id),
        [0, source_id @ ..] => (true, TransferBackend::LegacyLoopback, source_id),
        source_id => (false, TransferBackend::LegacyLoopback, source_id),
    };
    if !valid_receipt_source_id(source_id) {
        return Err("Invalid acquisition source selector".into());
    }
    let source_id = std::str::from_utf8(source_id).map_err(err)?.to_owned();
    Ok(Admission {
        manifest: manifest.to_vec(),
        metainfo: metainfo.to_vec(),
        source_id,
        registered,
        backend,
    })
}

fn valid_receipt_source_id(value: &[u8]) -> bool {
    (1..=96).contains(&value.len())
        && value
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn encode_admission(admission: &Admission) -> Result<Vec<u8>, String> {
    let mut buffer = Vec::new();
    for value in [&admission.manifest, &admission.metainfo] {
        buffer.extend_from_slice(&u32::try_from(value.len()).map_err(err)?.to_be_bytes());
        buffer.extend_from_slice(value);
    }
    if !valid_receipt_source_id(admission.source_id.as_bytes()) {
        return Err("Invalid acquisition source selector".into());
    }
    match (admission.registered, admission.backend) {
        (true, TransferBackend::BundledLoopback) => buffer.extend_from_slice(&[0, 1]),
        (true, TransferBackend::LegacyLoopback) => buffer.push(0),
        (false, TransferBackend::LegacyLoopback) => (),
        (false, TransferBackend::BundledLoopback) => {
            return Err("The bundled torrent worker requires an approved saved catalog".into());
        }
    }
    buffer.extend_from_slice(admission.source_id.as_bytes());
    if buffer.len() > ADMISSION_LIMIT {
        return Err("The reviewed catalog receipt is too large".into());
    }
    Ok(buffer)
}

fn decode_part(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let (size, rest) = bytes
        .split_first_chunk::<4>()
        .ok_or("Invalid receipt header")?;
    rest.split_at_checked(u32::from_be_bytes(*size) as usize)
        .ok_or_else(|| "Invalid receipt size".into())
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn decode_hash<const N: usize>(value: &str) -> Result<[u8; N], String> {
    if value.len() != N * 2 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid content hash".into());
    }
    let mut decoded = [0; N];
    for (index, item) in decoded.iter_mut().enumerate() {
        *item = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).map_err(err)?;
    }
    Ok(decoded)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
#[path = "../tests/torrent_acquisition_chain/acceptance.rs"]
mod acceptance;
#[cfg(test)]
pub(crate) use acceptance::{catalog as fixture_catalog, seed as fixture_seed};

#[cfg(test)]
#[path = "../tests/torrent_acquisition_chain/journal_replay.rs"]
mod journal_replay;

#[cfg(test)]
#[path = "../tests/torrent_acquisition_chain/registered_catalog.rs"]
mod registered_catalog;

#[cfg(test)]
#[path = "../tests/torrent_acquisition_chain/search_multicatalog.rs"]
mod search_multicatalog;

#[cfg(test)]
mod owned_http_acceptance;
#[cfg(test)]
pub(crate) use owned_http_acceptance::grant as fixture_grant;

#[cfg(test)]
mod transport_receipt_tests {
    use super::*;

    #[test]
    fn exact_receipt_bytes_preserve_legacy_jobs_and_pin_worker_for_new_ones() {
        let mut receipt = Admission {
            manifest: b"manifest".to_vec(),
            metainfo: b"torrent".to_vec(),
            source_id: "approved-source".into(),
            registered: false,
            backend: TransferBackend::LegacyLoopback,
        };
        let old = encode_admission(&receipt).unwrap();
        assert_eq!(old, b"\0\0\0\x08manifest\0\0\0\x07torrentapproved-source");
        let restored = decode_admission(&old).unwrap();
        assert!(!restored.registered);
        assert_eq!(restored.backend, TransferBackend::LegacyLoopback);

        receipt.registered = true;
        let old_registered = encode_admission(&receipt).unwrap();
        assert_eq!(
            old_registered,
            b"\0\0\0\x08manifest\0\0\0\x07torrent\0approved-source"
        );
        let restored = decode_admission(&old_registered).unwrap();
        assert!(restored.registered);
        assert_eq!(restored.backend, TransferBackend::LegacyLoopback);

        receipt.backend = TransferBackend::BundledLoopback;
        let bundled = encode_admission(&receipt).unwrap();
        assert_eq!(
            bundled,
            b"\0\0\0\x08manifest\0\0\0\x07torrent\0\x01approved-source"
        );
        let restored = decode_admission(&bundled).unwrap();
        assert!(restored.registered);
        assert_eq!(restored.backend, TransferBackend::BundledLoopback);
        receipt.registered = false;
        assert!(encode_admission(&receipt).is_err());
        assert!(decode_admission(b"\0\0\0\0\0\0\0\0\0\x02approved-source").is_err());
    }
}
