use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(windows)]
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        ffi::OsStringExt as _,
        fs::{MetadataExt as _, OpenOptionsExt as _},
        io::AsRawHandle as _,
    },
};

use crate::storage::AudioStaging;

#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_NAME_NORMALIZED,
    FILE_SHARE_READ, FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    VOLUME_NAME_GUID,
};

#[derive(Clone, Debug)]
pub(in crate::playback::worker::driver) struct PreparedFileGuard {
    path: PathBuf,
    #[cfg(windows)]
    file: Arc<File>,
    _staged_audio: Option<Arc<AudioStaging>>,
}

impl PreparedFileGuard {
    #[cfg(windows)]
    pub(in crate::playback::worker::driver) fn open(path: &Path) -> io::Result<Self> {
        Self::open_file(path, None)
    }

    #[cfg(windows)]
    pub(super) fn open_cached(path: &Path, byte_count: u64) -> io::Result<Self> {
        Self::open_file(path, Some(byte_count))
    }

    #[cfg(windows)]
    fn open_file(path: &Path, cached_size: Option<u64>) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let mut options = OpenOptions::new();
        options.read(true).share_mode(FILE_SHARE_READ);
        if cached_size.is_some() {
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || cached_size.is_some_and(|size| {
                metadata.len() != size
                    || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            })
        {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let guard = Self {
            path: volume_path(&file)?,
            file: Arc::new(file),
            _staged_audio: None,
        };
        if !guard.matches_path(guard.path())? {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(guard)
    }

    #[cfg(not(windows))]
    pub(in crate::playback::worker::driver) fn open(_: &Path) -> io::Result<Self> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub(in crate::playback::worker::driver) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn retain_staged_audio(mut self, lease: Arc<AudioStaging>) -> Self {
        self._staged_audio = Some(lease);
        self
    }

    #[cfg(windows)]
    pub(in crate::playback::worker::driver) fn matches_path(
        &self,
        path: &Path,
    ) -> io::Result<bool> {
        let other = File::open(path)?;
        Ok(file_id(&self.file)? == file_id(&other)?)
    }

    #[cfg(not(windows))]
    pub(in crate::playback::worker::driver) fn matches_path(&self, _: &Path) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(windows)]
fn volume_path(file: &File) -> io::Result<PathBuf> {
    let raw = file.as_raw_handle();
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_GUID;
    let capacity = unsafe { GetFinalPathNameByHandleW(raw, std::ptr::null_mut(), 0, flags) };
    if capacity == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0; capacity as usize];
    let length = unsafe { GetFinalPathNameByHandleW(raw, buffer.as_mut_ptr(), capacity, flags) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= capacity {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..length as usize]).into())
}

#[cfg(windows)]
fn file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
    let mut id = FILE_ID_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if id.FileId.Identifier == [0; 16] {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok((id.VolumeSerialNumber, id.FileId.Identifier))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn stable_file_identity_and_share_mode_survive_guard_clones_until_release() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original.wav");
        let replacement = directory.path().join("replacement.wav");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(&replacement, b"replacement").unwrap();

        let guard = PreparedFileGuard::open(&original).unwrap();
        assert!(guard.matches_path(&original).unwrap());
        assert!(!guard.matches_path(&replacement).unwrap());
        assert_eq!(std::fs::read(guard.path()).unwrap(), b"original");

        let borrowed = guard.clone();
        drop(guard);
        assert!(OpenOptions::new().write(true).open(&original).is_err());
        assert!(std::fs::rename(&original, directory.path().join("held.wav")).is_err());
        drop(borrowed);
        assert!(OpenOptions::new().write(true).open(&original).is_ok());
        std::fs::rename(&original, directory.path().join("released.wav")).unwrap();
    }
}
