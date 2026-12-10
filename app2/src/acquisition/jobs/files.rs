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

pub(super) fn private_dir(path: &Path) -> Result<PathBuf, String> {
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

pub(super) fn regular_if_present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if plain_file(&m) => Ok(true),
        Ok(_) => Err("Unsafe acquisition file".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

pub(super) fn open_private(path: &Path) -> Result<File, String> {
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

pub(super) fn remove_if_present(path: &Path) -> Result<(), String> {
    if regular_if_present(path)? {
        fs::remove_file(path).map_err(error)?;
    }
    Ok(())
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
