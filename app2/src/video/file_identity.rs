use std::{fs::Metadata, path::Path, time::UNIX_EPOCH};

use super::{SourceId, VideoId};

pub(super) fn catalog_identity(
    source: &SourceId,
    path: &Path,
    metadata: &Metadata,
    locator: &str,
) -> (VideoId, bool) {
    let Some((native, has_multiple_links)) = native_key(path, metadata) else {
        return (VideoId::for_video(source, locator), false);
    };
    let generation = metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_nanos().to_string())
        .or_else(|| {
            metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|time| format!("{}:{}", metadata.len(), time.as_nanos()))
        });
    match generation {
        Some(generation) => (
            VideoId::stable(&["local-object-v1", source.as_str(), &native, &generation]),
            has_multiple_links,
        ),
        None => (VideoId::for_video(source, locator), false),
    }
}

#[cfg(unix)]
fn native_key(_: &Path, metadata: &Metadata) -> Option<(String, bool)> {
    use std::os::unix::fs::MetadataExt;
    (metadata.ino() != 0).then(|| {
        (
            format!("{}:{}", metadata.dev(), metadata.ino()),
            metadata.nlink() > 1,
        )
    })
}

#[cfg(windows)]
fn native_key(path: &Path, _: &Metadata) -> Option<(String, bool)> {
    use std::{
        fs::OpenOptions,
        mem::MaybeUninit,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
    };
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .open(path)
        .ok()?;
    let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (index != 0).then(|| {
        (
            format!("{}:{index}", info.dwVolumeSerialNumber),
            info.nNumberOfLinks > 1,
        )
    })
}

#[cfg(not(any(unix, windows)))]
fn native_key(_: &Path, _: &Metadata) -> Option<(String, bool)> {
    None
}
