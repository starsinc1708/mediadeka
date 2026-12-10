mod process;
mod wire;

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use std::os::unix::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawFd,
};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

use sha2::{Digest, Sha256};

use super::{sources::ApprovedSource, torrent::TorrentManifest};

#[cfg(target_os = "linux")]
const WORKER_NAME: &str = "mediadeka-torrent-worker";
const BUNDLED_DIGEST: Option<&str> = option_env!("MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256");
#[cfg(target_os = "linux")]
const MAX_EXECUTABLE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const IO_BUFFER: usize = 64 * 1024;

static WORKER_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) struct WorkerTransfer<'a> {
    pub(crate) torrent: &'a TorrentManifest,
    pub(crate) source: &'a ApprovedSource,
    pub(crate) raw_metainfo: &'a [u8],
    pub(crate) file_index: usize,
    pub(crate) staged: &'a mut File,
    pub(crate) stopped: &'a AtomicBool,
    pub(crate) scratch_dir: &'a Path,
    pub(crate) runner: &'a File,
}

pub(crate) fn download_selected(
    transfer: WorkerTransfer<'_>,
    mut check_lease: impl FnMut() -> Result<(), String>,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    let source = transfer.source;
    let check = &mut || {
        if transfer.stopped.load(Ordering::Acquire) {
            return Err("Bundled BitTorrent transfer cancelled".into());
        }
        source.check_current()?;
        check_lease()
    };
    check()?;
    let request = wire::Request::from_transfer(&transfer)?;
    let dir = private_directory(transfer.scratch_dir)?;
    let frame = request.encode(&dir, transfer.raw_metainfo)?;
    let digest = BUNDLED_DIGEST
        .ok_or("The trusted BitTorrent worker is not paired with this Mediadeka build")?;
    let executable = env::current_exe().map_err(|_| "Cannot locate the Mediadeka installation")?;
    let folder = executable
        .parent()
        .ok_or("Cannot locate the Mediadeka installation")?;
    let _slot = WorkerSlot::acquire(check)?;
    let mut reported = 0;
    let monotonic_progress = &mut |bytes| {
        if bytes > reported {
            reported = bytes;
            progress(bytes);
        }
    };
    #[cfg(target_os = "linux")]
    {
        let worker = open_verified_worker(&folder.join(WORKER_NAME), digest, check)?;
        let exact_fd = PathBuf::from(format!("/proc/self/fd/{}", worker.as_raw_fd()));
        let mut command = process::command(exact_fd, &dir, transfer.runner);
        process::download(
            &mut command,
            &frame,
            request.bytes,
            check,
            monotonic_progress,
        )?;
    }
    #[cfg(windows)]
    process::windows::download_windows(
        process::windows::WindowsTransfer {
            executable: &folder.join("mediadeka-torrent-worker.exe"),
            sha256: wire::hex::<32>(digest)?,
            scratch: &dir,
            runner: transfer.runner,
            frame: &frame,
            file_bytes: request.bytes,
        },
        check,
        monotonic_progress,
    )?;
    let mut verified = open_plain(
        &dir.join("payload.part"),
        "The worker returned no regular payload",
    )?;
    copy_verified_payload(
        &mut verified,
        transfer.staged,
        request.bytes,
        request.file_sha256,
        check,
        monotonic_progress,
    )
}

#[cfg(target_os = "linux")]
fn private_directory(path: &Path) -> Result<PathBuf, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|_| "The managed worker staging directory is missing")?;
    if !path.is_absolute()
        || !metadata.is_dir()
        || metadata.mode() & 0o077 != 0
        // SAFETY: geteuid has no pointers or other preconditions.
        || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err("The managed worker staging directory must be private".into());
    }
    let dir = path
        .canonicalize()
        .map_err(|_| "Cannot resolve worker staging directory")?;
    let verified =
        fs::symlink_metadata(&dir).map_err(|_| "Cannot verify worker staging directory")?;
    if verified.dev() != metadata.dev() || verified.ino() != metadata.ino() {
        return Err("The managed worker staging directory changed".into());
    }
    Ok(dir)
}

#[cfg(target_os = "linux")]
fn open_plain(path: &Path, missing: &str) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| missing)?;
    let open = file.metadata().map_err(|_| missing)?;
    let named = fs::symlink_metadata(path).map_err(|_| missing)?;
    if !open.is_file()
        || !named.is_file()
        || open.nlink() != 1
        || open.dev() != named.dev()
        || open.ino() != named.ino()
    {
        return Err(missing.into());
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn open_verified_worker(
    path: &Path,
    expected: &str,
    check: &mut impl FnMut() -> Result<(), String>,
) -> Result<File, String> {
    let expected = wire::hex::<32>(expected)?;
    let mut file = open_plain(path, "The bundled BitTorrent worker is missing or unsafe")?;
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot inspect the bundled BitTorrent worker")?;
    if metadata.mode() & 0o022 != 0
        || metadata.mode() & 0o111 == 0
        || !(4..=MAX_EXECUTABLE_BYTES).contains(&metadata.len())
    {
        return Err("The bundled BitTorrent worker has unsafe file attributes".into());
    }
    let mut magic = [0; 4];
    file.read_exact(&mut magic)
        .map_err(|_| "Cannot read the bundled BitTorrent worker")?;
    if magic != *b"\x7fELF" {
        return Err("The bundled BitTorrent worker is not a native Linux executable".into());
    }
    file.rewind()
        .map_err(|_| "Cannot read the bundled BitTorrent worker")?;
    let (observed, bytes) = hash_bounded(&mut file, MAX_EXECUTABLE_BYTES, check)?;
    if observed != expected || bytes != metadata.len() {
        return Err("The bundled BitTorrent worker does not match this Mediadeka build".into());
    }
    Ok(file)
}

#[cfg(windows)]
fn private_directory(path: &Path) -> Result<PathBuf, String> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let metadata = fs::symlink_metadata(path)
        .map_err(|_| "The managed worker staging directory is missing")?;
    if !path.is_absolute()
        || !metadata.is_dir()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err("The managed worker staging directory must not be redirected".into());
    }
    path.canonicalize()
        .map_err(|_| "Cannot resolve worker staging directory".into())
}

#[cfg(windows)]
fn open_plain(path: &Path, missing: &str) -> Result<File, String> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    };

    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| missing)?;
    let open = file.metadata().map_err(|_| missing)?;
    if !open.is_file()
        || open.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || super::import::native_file_id(&file).is_err()
    {
        return Err(missing.into());
    }
    Ok(file)
}

fn hash_bounded(
    input: &mut File,
    max_bytes: u64,
    check: &mut impl FnMut() -> Result<(), String>,
) -> Result<([u8; 32], u64), String> {
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; IO_BUFFER];
    loop {
        check()?;
        let n = input.read(&mut buffer).map_err(io_error)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > max_bytes {
            return Err("The BitTorrent worker file exceeds its byte limit".into());
        }
        digest.update(&buffer[..n]);
    }
    Ok((digest.finalize().into(), bytes))
}

fn copy_verified_payload(
    input: &mut File,
    staged: &mut File,
    bytes: u64,
    digest: [u8; 32],
    check: &mut impl FnMut() -> Result<(), String>,
    progress: &mut impl FnMut(u64),
) -> Result<(), String> {
    let before = input.metadata().map_err(io_error)?;
    if before.len() != bytes || hash_bounded(input, bytes, check)? != (digest, bytes) {
        return Err("The BitTorrent worker payload does not match the approved file".into());
    }
    check()?;
    input.rewind().map_err(io_error)?;
    staged.rewind().map_err(io_error)?;
    staged.set_len(0).map_err(io_error)?;
    let mut left = bytes;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; IO_BUFFER];
    while left != 0 {
        check()?;
        let capacity = buffer.len().min(left as usize);
        input
            .read_exact(&mut buffer[..capacity])
            .map_err(io_error)?;
        staged.write_all(&buffer[..capacity]).map_err(io_error)?;
        hasher.update(&buffer[..capacity]);
        left -= capacity as u64;
        progress(bytes - left);
    }
    check()?;
    if <[u8; 32]>::from(hasher.finalize()) != digest
        || input.metadata().map_err(io_error)?.len() != bytes
    {
        return Err("The BitTorrent worker payload changed during staging".into());
    }
    staged.sync_data().map_err(io_error)?;
    check()
}

struct WorkerSlot;

impl WorkerSlot {
    fn acquire(check: &mut impl FnMut() -> Result<(), String>) -> Result<Self, String> {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            check()?;
            if WORKER_ACTIVE
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(Self);
            }
            if Instant::now() >= until {
                return Err("The bundled BitTorrent worker is busy".into());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        WORKER_ACTIVE.store(false, Ordering::Release);
    }
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests;
