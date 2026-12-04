use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub(crate) const MAX_STAGED_AUDIO_BYTES: u64 = 128 * 1024 * 1024;
const READY_SLOTS: usize = 8;
const PUBLISH_SLOTS: usize = 2;

#[derive(Clone, Copy)]
pub(super) enum AudioStagingKind {
    Ready,
    Publication,
}

impl AudioStagingKind {
    fn definition(self) -> (&'static str, &'static str, usize) {
        match self {
            Self::Ready => ("ready-v1", "ready", READY_SLOTS),
            Self::Publication => ("publish-v1", "publish", PUBLISH_SLOTS),
        }
    }
}

#[derive(Debug)]
pub(crate) struct AudioStaging {
    path: PathBuf,
    _lock: File,
}

impl AudioStaging {
    pub(crate) fn try_ready(partial: &Path) -> io::Result<Option<Self>> {
        Ok(Self::slots(partial, AudioStagingKind::Ready, true)?.next())
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn slots(
        partial: &Path,
        kind: AudioStagingKind,
        create: bool,
    ) -> io::Result<impl Iterator<Item = Self> + use<>> {
        let (directory, extension, count) = kind.definition();
        let directory = partial.join(directory);
        let count = if create {
            fs::create_dir_all(&directory)?;
            count
        } else if directory.try_exists()? {
            count
        } else {
            0
        };
        Ok((0..count).filter_map(move |index| {
            let path = directory.join(index.to_string()).with_extension(extension);
            Self::try_lock(path)
        }))
    }

    fn try_lock(path: PathBuf) -> Option<Self> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .ok()?;
        lock.try_lock().ok()?;
        remove_if_present(&path).ok()?;
        Some(Self { path, _lock: lock })
    }
}

impl Drop for AudioStaging {
    fn drop(&mut self) {
        let _ = remove_if_present(&self.path);
    }
}

pub(in crate::storage) fn remove_if_present(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let result = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
        };

        OpenOptions::new()
            .access_mode(DELETE)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map(drop)
    };
    #[cfg(not(windows))]
    let result = fs::remove_file(path);
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
