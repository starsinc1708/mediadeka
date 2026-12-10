use std::{
    fs::{self, Metadata},
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};

use rusqlite::{OptionalExtension, Transaction};

use super::{BUNDLED_WORKER_RESERVATION, MAX_FILES, error};

const PREFIX: &str = "native-checkpoint-v1-";
const MAX_ENGINE_OVERHEAD: u64 = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 258;

struct Key {
    id: i64,
    torrent: String,
    index: u32,
    approval: String,
}

impl Key {
    fn parse(name: &str) -> Option<Self> {
        let mut fields = name.strip_prefix(PREFIX)?.split('-');
        let id_text = fields.next()?;
        let id: i64 = id_text.parse().ok()?;
        let torrent = fields.next()?;
        let index_text = fields.next()?;
        let index: u32 = index_text.parse().ok()?;
        let approval = fields.next()?;
        if fields.next().is_some()
            || id <= 0
            || id.to_string() != id_text
            || index.to_string() != index_text
            || index >= 256
            || !is_lower_hex(torrent, 40)
            || !is_lower_hex(approval, 64)
        {
            return None;
        }
        Some(Self {
            id,
            torrent: torrent.to_owned(),
            index,
            approval: approval.to_owned(),
        })
    }

    #[cfg(any(
        feature = "bundled-torrent-worker",
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    fn for_job(job: &super::Job) -> Self {
        Self {
            id: job.id,
            torrent: lower_hex(&job.info_hash),
            index: job.file_index,
            approval: lower_hex(&job.approval_sha256),
        }
    }

    fn name(&self) -> String {
        format!(
            "{PREFIX}{}-{}-{}-{}",
            self.id, self.torrent, self.index, self.approval
        )
    }

    fn allows_leaf(&self, name: &str) -> bool {
        name == "payload.part"
            || name == format!(".{}.parts", self.torrent)
            || name.strip_prefix("stage-").is_some_and(|index| {
                index
                    .parse::<u8>()
                    .is_ok_and(|value| value.to_string() == index)
            })
    }
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn lower_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut value, "{byte:02x}");
    }
    value
}

struct Contents {
    size: u64,
    paths: Vec<PathBuf>,
}

fn private_directory(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if private_owned(&meta) && meta.is_dir() => Ok(true),
        Ok(_) => Err("Unsafe bundled torrent checkpoint directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(cause) => Err(error(cause)),
    }
}

#[cfg(unix)]
fn private_owned(meta: &Metadata) -> bool {
    // SAFETY: geteuid has no pointers or preconditions.
    meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() }
}

#[cfg(windows)]
fn private_owned(meta: &Metadata) -> bool {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn owned_file(_path: &Path, meta: &Metadata) -> bool {
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no pointers or other preconditions.
        meta.nlink() == 1 && meta.uid() == unsafe { libc::geteuid() }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        private_owned(meta)
            && std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(_path)
                .is_ok_and(|file| {
                    file.metadata()
                        .is_ok_and(|metadata| private_owned(&metadata) && metadata.is_file())
                        && super::super::import::native_file_id(&file).is_ok()
                })
    }
}

fn inspect(stage: &Path, key: &Key) -> Result<Option<Contents>, String> {
    let path = stage.join(key.name());
    if !private_directory(&path)? {
        return Ok(None);
    }
    #[cfg(all(windows, target_arch = "x86_64", feature = "windows-torrent-worker"))]
    let (_canonical, _pinned) = super::super::windows_worker_files::pin_checkpoint(&path)?;
    let mut payload = Contents {
        size: 0,
        paths: Vec::new(),
    };
    for leaf in fs::read_dir(&path).map_err(error)? {
        let leaf = leaf.map_err(error)?;
        let name = leaf.file_name();
        let name = name
            .to_str()
            .ok_or("Unexpected bundled torrent checkpoint filename")?;
        if payload.paths.len() == MAX_ENTRIES || !key.allows_leaf(name) {
            return Err("Unexpected bundled torrent checkpoint filename".into());
        }
        let leaf = leaf.path();
        let metadata = fs::symlink_metadata(&leaf).map_err(error)?;
        if !owned_file(&leaf, &metadata) {
            return Err("Unsafe bundled torrent checkpoint content".into());
        }
        payload.size = payload.size.saturating_add(metadata.len());
        payload.paths.push(leaf);
    }
    Ok(Some(payload))
}

fn visit(
    stage: &Path,
    mut visit: impl FnMut(Key, Contents) -> Result<(), String>,
) -> Result<(), String> {
    let mut count = 0;
    for entry in fs::read_dir(stage).map_err(error)? {
        let entry = entry.map_err(error)?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| name.starts_with(PREFIX)) else {
            continue;
        };
        let key = Key::parse(name).ok_or("Invalid bundled torrent checkpoint identity")?;
        count += 1;
        if count > MAX_FILES {
            return Err("Bundled torrent checkpoint count exceeds policy".into());
        }
        if let Some(contents) = inspect(stage, &key)? {
            visit(key, contents)?;
        }
    }
    Ok(())
}

#[cfg(any(
    feature = "bundled-torrent-worker",
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
pub(super) fn prepare(stage: &Path, job: &super::Job) -> Result<PathBuf, String> {
    let key = Key::for_job(job);
    let name = key.name();
    let limit = job.expected_bytes.saturating_add(MAX_ENGINE_OVERHEAD);
    let mut others = 0_u64;
    let mut current = 0_u64;
    visit(stage, |candidate, contents| {
        if candidate.name() == name {
            current = contents.size;
        } else {
            others = others.saturating_add(contents.size);
        }
        Ok(())
    })?;
    if current > limit || others.saturating_add(limit) > BUNDLED_WORKER_RESERVATION {
        return Err("Bundled torrent checkpoint storage quota reached".into());
    }
    let path = stage.join(name);
    if !private_directory(&path)? {
        #[cfg(not(windows))]
        super::files::private_dir(&path)?;
        #[cfg(windows)]
        super::super::windows_worker_files::create_checkpoint(&path)?;
    }
    let complete = path.join("payload.part");
    match fs::symlink_metadata(&complete) {
        Ok(meta) if owned_file(&complete, &meta) && meta.len() == job.expected_bytes => {
            let selected = path.join(format!("stage-{}", key.index));
            if fs::symlink_metadata(&selected).is_ok() {
                return Err(
                    "Both complete and staged files exist for the native checkpoint".into(),
                );
            }
            fs::rename(complete, selected).map_err(error)?;
        }
        Ok(_) => return Err("The native checkpoint has an invalid completed payload".into()),
        Err(cause) if cause.kind() == io::ErrorKind::NotFound => (),
        Err(cause) => return Err(error(cause)),
    }
    Ok(path)
}

#[cfg(any(
    feature = "bundled-torrent-worker",
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
))]
pub(super) fn remove(stage: &Path, job: &super::Job) -> Result<(), String> {
    let key = Key::for_job(job);
    if let Some(contents) = inspect(stage, &key)? {
        remove_known(stage, &key, contents)?;
    }
    Ok(())
}

fn remove_known(stage: &Path, key: &Key, contents: Contents) -> Result<(), String> {
    for leaf in contents.paths {
        fs::remove_file(leaf).map_err(error)?;
    }
    fs::remove_dir(stage.join(key.name())).map_err(error)
}

struct Owner {
    torrent: [u8; 20],
    index: u32,
    approval: [u8; 32],
    bytes: u32,
    state: String,
    discard: bool,
}

impl Owner {
    fn holds(&self, key: &Key) -> bool {
        matches!(
            self.state.as_str(),
            "queued" | "downloading" | "verifying" | "paused"
        ) && !self.discard
            && key.torrent == lower_hex(&self.torrent)
            && key.index == self.index
            && key.approval == lower_hex(&self.approval)
    }
}

pub(super) fn recover(stage: &Path, tx: &Transaction<'_>) -> Result<(), String> {
    let mut total = 0_u64;
    visit(stage, |key, contents| {
        let owner = tx
            .query_row(
                "SELECT j.torrent,j.file_index,g.approval,j.expected,j.state,j.discard_part
             FROM jobs j JOIN grants g ON j.torrent=g.torrent WHERE j.id=?1",
                [key.id],
                |r| {
                    Ok(Owner {
                        torrent: r.get(0)?,
                        index: r.get(1)?,
                        approval: r.get(2)?,
                        bytes: r.get(3)?,
                        state: r.get(4)?,
                        discard: r.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(error)?
            .ok_or("A bundled torrent checkpoint has no journal owner")?;
        if !owner.holds(&key) {
            return remove_known(stage, &key, contents);
        }
        if contents.size > u64::from(owner.bytes) + MAX_ENGINE_OVERHEAD {
            return Err("Bundled torrent checkpoint exceeds its approved size".into());
        }
        total = total.saturating_add(contents.size);
        if total > BUNDLED_WORKER_RESERVATION {
            return Err("Bundled torrent checkpoints exceed the profile storage quota".into());
        }
        Ok(())
    })
}
