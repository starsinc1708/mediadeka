//! Win32 vault calls follow `app/src/credentials.rs` at `0149b55043217b7d3215473c2da0435936507f8a`.

use std::io;

#[cfg(windows)]
mod platform {
    use std::{io, ptr, slice};

    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NOT_FOUND, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
        },
        System::Threading::{CreateMutexW, INFINITE, ReleaseMutex, WaitForSingleObject},
    };

    pub(super) const BLOB_LIMIT: usize = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;

    pub(super) struct Guard(HANDLE);

    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.0);
                CloseHandle(self.0);
            }
        }
    }

    pub(super) fn guard() -> io::Result<Guard> {
        let name: Vec<u16> = r"Local\Mediadeka-app2-vault"
            .encode_utf16()
            .chain([0])
            .collect();
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        match unsafe { WaitForSingleObject(handle, INFINITE) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Guard(handle)),
            _ => {
                let error = io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                Err(error)
            }
        }
    }

    pub(super) fn read(target: &str) -> io::Result<Option<Vec<u8>>> {
        let target = encode(target);
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: Both arguments live through the call. Windows owns the output until CredFree.
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                Ok(None)
            } else {
                Err(error)
            };
        }
        // SAFETY: CredReadW initialized the structure. Its blob lives until CredFree.
        let value = unsafe {
            let record = &*credential;
            let length = record.CredentialBlobSize as usize;
            if length == 0 {
                Ok(Vec::new())
            } else if length <= BLOB_LIMIT && !record.CredentialBlob.is_null() {
                Ok(slice::from_raw_parts(record.CredentialBlob, length).to_vec())
            } else {
                Err(super::invalid_blob())
            }
        };
        // SAFETY: `credential` is the buffer returned by CredReadW. The bytes have been copied.
        unsafe { CredFree(credential.cast()) };
        value.map(Some)
    }

    pub(super) fn write(target: &str, value: &[u8]) -> io::Result<()> {
        let mut target = encode(target);
        let record = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: value.len() as u32,
            CredentialBlob: value.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: CredWriteW copies the blob and target synchronously while they are live.
        if unsafe { CredWriteW(&record, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn delete(target: &str) -> io::Result<()> {
        let target = encode(target);
        // SAFETY: The target is a NUL-terminated buffer that lives through the call.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
                return Err(error);
            }
        }
        Ok(())
    }

    fn encode(target: &str) -> Vec<u16> {
        target.encode_utf16().chain([0]).collect()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;

#[cfg(target_os = "linux")]
#[path = "vault/linux.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "vault/macos.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use std::io;

    pub(super) const BLOB_LIMIT: usize = 2560;

    pub(super) fn guard() -> io::Result<std::fs::File> {
        Err(unsupported())
    }

    pub(super) fn read(_: &str) -> io::Result<Option<Vec<u8>>> {
        Err(unsupported())
    }

    pub(super) fn write(_: &str, _: &[u8]) -> io::Result<()> {
        Err(unsupported())
    }

    pub(super) fn delete(_: &str) -> io::Result<()> {
        Err(unsupported())
    }

    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "На этой платформе недоступно системное хранилище данных входа.",
        )
    }
}

const INLINE: u8 = 1;
const CHUNKED: u8 = 2;
const WRITING_CHUNKS: u8 = 3;
const PAYLOAD_LIMIT: usize = 64 * 1024;
use platform::BLOB_LIMIT;

pub(super) fn register_services() {
    use crate::runtime::services::{OverrideVault, register_vault};
    register_vault(OverrideVault {
        read: |key| String::from_utf8(read(&service_target(key).ok()?).ok()??).ok(),
        set: |key, value| {
            let target = service_target(key)?;
            match value {
                Some(value) => write(&target, value.as_bytes()),
                None => delete(&target),
            }
        },
    });
}

fn service_target(key: &str) -> io::Result<String> {
    use sha2::{Digest, Sha256};

    if !matches!(key, "spotify" | "yandex-music" | "yandex-music-secret") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let directory = crate::profile::directory()
        .ok_or(io::ErrorKind::NotFound)?
        .canonicalize()?;
    let scope = Sha256::digest(directory.as_os_str().as_encoded_bytes());
    Ok(format!("Mediadeka/app2/services/{scope:x}/{key}"))
}

pub(super) fn read(target: &str) -> io::Result<Option<Vec<u8>>> {
    let _guard = platform::guard()?;
    read_locked(target)
}

fn read_locked(target: &str) -> io::Result<Option<Vec<u8>>> {
    let Some(blob) = platform::read(target)? else {
        return Ok(None);
    };
    match blob.split_first() {
        Some((&INLINE, value)) if !value.is_empty() => Ok(Some(value.to_vec())),
        Some((&CHUNKED, size)) => {
            let length = chunked_size(size)?;
            let mut payload = Vec::with_capacity(length);
            for index in 0..length.div_ceil(BLOB_LIMIT) {
                let bytes =
                    platform::read(&chunk_target(target, index))?.ok_or_else(invalid_blob)?;
                if bytes.len() != (length - payload.len()).min(BLOB_LIMIT) {
                    return Err(invalid_blob());
                }
                payload.extend(bytes);
            }
            Ok(Some(payload))
        }
        _ => Err(invalid_blob()),
    }
}

pub(super) fn write(target: &str, value: &[u8]) -> io::Result<()> {
    let length = value.len();
    if length == 0 || length > PAYLOAD_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid credential payload size",
        ));
    }
    let _guard = platform::guard()?;
    let result = (|| {
        if length < BLOB_LIMIT {
            let mut blob = Vec::with_capacity(length + 1);
            blob.push(INLINE);
            blob.extend_from_slice(value);
            platform::write(target, &blob)?;
        } else {
            let mut header = [WRITING_CHUNKS; 5];
            header[1..].copy_from_slice(&(length as u32).to_le_bytes());
            platform::write(target, &header)?;
            for (index, bytes) in value.chunks(BLOB_LIMIT).enumerate() {
                platform::write(&chunk_target(target, index), bytes)?;
            }
            header[0] = CHUNKED;
            platform::write(target, &header)?;
        }
        if read_locked(target)?.as_deref() != Some(value) {
            return Err(io::Error::other(
                "Не удалось проверить сохранённые данные входа.",
            ));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = delete_locked(target);
    }
    result
}

pub(super) fn delete(target: &str) -> io::Result<()> {
    let _guard = platform::guard()?;
    delete_locked(target)
}

fn delete_locked(target: &str) -> io::Result<()> {
    let Some(blob) = platform::read(target)? else {
        return Ok(());
    };
    if let Some((&(CHUNKED | WRITING_CHUNKS), size)) = blob.split_first() {
        for index in 0..chunked_size(size)?.div_ceil(BLOB_LIMIT) {
            platform::delete(&chunk_target(target, index))?;
        }
    }
    platform::delete(target)
}

fn chunk_target(target: &str, index: usize) -> String {
    format!("{target}/{index}")
}

fn chunked_size(size: &[u8]) -> io::Result<usize> {
    let bytes = size.try_into().map_err(|_| invalid_blob())?;
    let length = u32::from_le_bytes(bytes) as usize;
    if !(BLOB_LIMIT..=PAYLOAD_LIMIT).contains(&length) {
        return Err(invalid_blob());
    }
    Ok(length)
}

fn invalid_blob() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid credential payload")
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod desktop_tests {
    use super::*;

    #[test]
    #[ignore = "requires an unlocked disposable desktop keyring"]
    fn desktop_vault_persists_binary_credentials() {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let tag = u128::from_le_bytes(nonce);
        for length in [18, BLOB_LIMIT, 7503] {
            let target = format!("Mediadeka/app2/test/{tag:x}/{length}");
            let payload: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
            assert!(read(&target).unwrap().is_none());
            write(&target, &payload).unwrap();
            let retrieved = read(&target);
            let deleted = delete(&target);
            deleted.expect("delete test keyring record");
            assert_eq!(retrieved.unwrap().as_deref(), Some(payload.as_slice()));
            assert!(read(&target).unwrap().is_none());
            delete(&target).expect("deletion must be idempotent");
            for index in 0..length.div_ceil(BLOB_LIMIT) {
                assert!(
                    platform::read(&chunk_target(&target, index))
                        .unwrap()
                        .is_none()
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn windows_vault_round_trips_inline_and_chunked_credentials() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for length in [18, BLOB_LIMIT, 7503] {
            let target = format!("Mediadeka/app2/test/{}/{now}/{length}", std::process::id());
            let value: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
            write(&target, &value).unwrap();
            let found = read(&target);
            let deleted = delete(&target);
            let found = found
                .unwrap()
                .expect("Windows credential is missing after write");
            assert!(found == value, "Windows credential changed after write");
            deleted.unwrap();
            assert_eq!(read(&target).unwrap(), None);
            for index in 0..length.div_ceil(BLOB_LIMIT) {
                assert_eq!(platform::read(&chunk_target(&target, index)).unwrap(), None);
            }
        }
    }

    #[test]
    fn windows_vault_deletes_chunks_from_an_interrupted_write() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let target = format!("Mediadeka/app2/test/{}/{now}/partial", std::process::id());
        let mut header = [WRITING_CHUNKS; 5];
        header[1..].copy_from_slice(&((BLOB_LIMIT + 1) as u32).to_le_bytes());
        let chunk = chunk_target(&target, 0);
        {
            let _guard = platform::guard().unwrap();
            platform::write(&target, &header).unwrap();
            platform::write(&chunk, &[7; BLOB_LIMIT]).unwrap();
        }

        let incomplete = read(&target);
        let deleted = delete(&target);

        assert_eq!(incomplete.unwrap_err().kind(), io::ErrorKind::InvalidData);
        deleted.unwrap();
        assert!(read(&target).unwrap().is_none());
        assert!(platform::read(&chunk).unwrap().is_none());
    }
}
