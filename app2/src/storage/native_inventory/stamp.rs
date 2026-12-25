use std::{fs, io, path::Path};

#[cfg(unix)]
fn stamp(meta: &fs::Metadata) -> (String, bool) {
    use std::os::unix::fs::MetadataExt;
    (
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec()
        ),
        meta.nlink() > 1,
    )
}

#[cfg(windows)]
fn stamp(file: &fs::File, meta: &fs::Metadata) -> io::Result<(String, bool)> {
    use std::{
        mem::{MaybeUninit, size_of},
        os::windows::{fs::MetadataExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };
    let mut identity = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    let mut basic = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    let (identity, basic) = unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), identity.as_mut_ptr()) == 0
            || GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                basic.as_mut_ptr().cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        (identity.assume_init(), basic.assume_init())
    };
    Ok((
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            identity.dwVolumeSerialNumber,
            identity.nFileIndexHigh,
            identity.nFileIndexLow,
            meta.len(),
            meta.creation_time(),
            meta.last_write_time(),
            basic.ChangeTime
        ),
        identity.nNumberOfLinks > 1,
    ))
}

pub(in crate::storage) fn path(path: &Path) -> io::Result<(String, bool)> {
    #[cfg(unix)]
    {
        Ok(stamp(&fs::metadata(path)?))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES;
        let f = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .open(path)?;
        handle(&f)
    }
}

pub(in crate::storage) fn handle(f: &fs::File) -> io::Result<(String, bool)> {
    let meta = f.metadata()?;
    #[cfg(unix)]
    {
        Ok(stamp(&meta))
    }
    #[cfg(windows)]
    {
        stamp(f, &meta)
    }
}
