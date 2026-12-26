use std::{
    fs::{self, File, Metadata, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use super::error;

fn redirected(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn plain_file(metadata: &Metadata) -> bool {
    !redirected(metadata) && metadata.is_file()
}

pub(in crate::acquisition) fn private_dir(path: &Path) -> Result<PathBuf, String> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    if let Err(e) = builder.create(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error(e));
    }
    check_dir(path)?;
    Ok(path.to_owned())
}

fn check_dir(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if redirected(&meta) || !meta.is_dir() {
        return Err("Unsafe acquisition directory".into());
    }
    Ok(())
}

pub(super) fn check_dirs(root: &Path, stage: &Path, library: &Path) -> Result<(), String> {
    for path in [root, stage, library] {
        check_dir(path)?;
    }
    Ok(())
}

pub(in crate::acquisition) fn regular_if_present(path: &Path) -> Result<bool, String> {
    regular_metadata(fs::symlink_metadata(path))
}

pub(super) fn check_sidecars(root: &Path) -> Result<(), String> {
    for name in [
        "journal.sqlite3-wal",
        "journal.sqlite3-shm",
        "journal.sqlite3-journal",
    ] {
        let path = root.join(name);
        let metadata = fs::symlink_metadata(&path);
        #[cfg(windows)]
        let metadata = match metadata {
            Err(e) if e.raw_os_error() == Some(5) => {
                std::thread::sleep(std::time::Duration::from_millis(2));
                fs::symlink_metadata(&path)
            }
            other => other,
        };
        regular_metadata(metadata).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

fn regular_metadata(metadata: io::Result<Metadata>) -> Result<bool, String> {
    match metadata {
        Ok(m) if plain_file(&m) => Ok(true),
        Ok(_) => Err("Unsafe acquisition file".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

pub(in crate::acquisition) fn open_private(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = if regular_if_present(path)? {
        options.open(path)
    } else {
        match options.create_new(true).open(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && regular_if_present(path)? => {
                options.create_new(false).open(path)
            }
            other => other,
        }
    }
    .map_err(error)?;
    if !regular_if_present(path)? || !plain_file(&file.metadata().map_err(error)?) {
        return Err("Unsafe acquisition file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let open = file.metadata().map_err(error)?;
        let named = fs::symlink_metadata(path).map_err(error)?;
        if open.nlink() != 1 || open.dev() != named.dev() || open.ino() != named.ino() {
            return Err("Unexpected acquisition file link".into());
        }
    }
    #[cfg(windows)]
    {
        super::super::import::native_file_id(&file).map_err(error)?;
    }
    Ok(file)
}

#[cfg(windows)]
pub(super) fn try_open_runner(path: &Path) -> Result<Option<File>, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::{
        Foundation::ERROR_SHARING_VIOLATION, Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
    };

    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    match options.open(path) {
        Ok(file) => {
            if !plain_file(&file.metadata().map_err(error)?) {
                return Err("Unsafe acquisition runner".into());
            }
            super::super::import::native_file_id(&file).map_err(error)?;
            Ok(Some(file))
        }
        Err(cause) if cause.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Ok(None),
        Err(cause) => Err(error(cause)),
    }
}

pub(super) fn remove_if_present(path: &Path) -> Result<(), String> {
    if regular_if_present(path)? {
        fs::remove_file(path).map_err(error)?;
    }
    Ok(())
}

#[cfg(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
))]
const NATIVE_WORKER_SCRATCH: &str = "native-transfer";

#[cfg(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
))]
pub(super) fn clean_worker_scratch(stage: &Path) -> Result<(), String> {
    let path = stage.join(NATIVE_WORKER_SCRATCH);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() && !redirected(&meta) => (),
        Ok(_) => return Err("Unsafe bundled torrent worker scratch directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(cause) => return Err(error(cause)),
    }
    let mut owned = Vec::new();
    for entry in fs::read_dir(&path).map_err(error)? {
        let entry = entry.map_err(error)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or("Unexpected bundled torrent scratch filename")?;
        if !worker_scratch_name(name) {
            return Err("Unexpected bundled torrent scratch filename".into());
        }
        let leaf = entry.path();
        if regular_if_present(&leaf)? {
            owned.push(leaf);
        }
    }
    for leaf in owned {
        remove_if_present(&leaf)?;
    }
    fs::remove_dir(path).map_err(error)
}

#[cfg(any(
    target_os = "linux",
    all(target_os = "windows", target_arch = "x86_64")
))]
fn worker_scratch_name(name: &str) -> bool {
    name == "payload.part"
        || name.strip_prefix("stage-").is_some_and(|index| {
            index
                .parse::<u8>()
                .is_ok_and(|value| value.to_string() == index)
        })
        || name
            .strip_prefix('.')
            .and_then(|stem| stem.strip_suffix(".parts"))
            .is_some_and(|hash| {
                hash.len() == 40
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
}

pub(super) fn destination(
    library: &Path,
    digest: &[u8; 32],
    extension: &str,
) -> Result<PathBuf, String> {
    if !matches!(
        extension,
        "flac"
            | "wav"
            | "mp3"
            | "aac"
            | "m4a"
            | "ogg"
            | "opus"
            | "aif"
            | "aiff"
            | "wv"
            | "ape"
            | "alac"
            | "caf"
            | "mka"
    ) {
        return Err("Unsupported verified audio format".into());
    }
    let mut filename = String::with_capacity(70);
    for b in digest {
        use std::fmt::Write;
        write!(filename, "{b:02x}").map_err(error)?;
    }
    filename.push('.');
    filename.push_str(extension);
    Ok(library.join(filename))
}

pub(super) fn sync_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        File::open(path).and_then(|f| f.sync_all()).map_err(error)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
