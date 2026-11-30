use std::io;

use security_framework::{
    base::Error,
    passwords::{PasswordOptions, delete_generic_password, generic_password, set_generic_password},
};

pub(super) use super::unix::guard;

pub(super) const BLOB_LIMIT: usize = 2560;
const SERVICE: &str = "io.github.starsinc1708.Mediadeka";
const ITEM_NOT_FOUND: i32 = -25300;
const INTERACTION_NOT_ALLOWED: i32 = -25308;
const AUTH_FAILED: i32 = -25293;

pub(super) fn read(target: &str) -> io::Result<Option<Vec<u8>>> {
    match generic_password(PasswordOptions::new_generic_password(SERVICE, target)) {
        Ok(bytes) if bytes.len() <= BLOB_LIMIT => Ok(Some(bytes)),
        Ok(_) => Err(super::invalid_blob()),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(unavailable(error)),
    }
}

pub(super) fn write(target: &str, value: &[u8]) -> io::Result<()> {
    set_generic_password(SERVICE, target, value).map_err(unavailable)
}

pub(super) fn delete(target: &str) -> io::Result<()> {
    match delete_generic_password(SERVICE, target) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
        Err(error) => Err(unavailable(error)),
    }
}

fn unavailable(error: Error) -> io::Error {
    let kind = match error.code() {
        INTERACTION_NOT_ALLOWED | AUTH_FAILED => io::ErrorKind::PermissionDenied,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("Связка ключей macOS: {error}"))
}
