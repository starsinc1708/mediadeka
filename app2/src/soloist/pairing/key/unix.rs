use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use crate::storage::Store;

const SAVE_ERROR: &str = "Не удалось защитить ключ Spotify Soloist в системном хранилище.";
const READ_ERROR: &str = "Не удалось прочитать ключ Spotify Soloist из системного хранилища.";

pub(in crate::soloist::pairing) fn save(path: &Path, key: &str) -> Result<(), String> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| SAVE_ERROR)?;
    let reference = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Store::write_soloist_key(&reference, key).map_err(|error| error.to_string())?;
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| {
            file.write_all(reference.as_bytes())
                .and_then(|()| file.sync_all())
        });
    if written.is_err() {
        let _ = Store::delete_soloist_key(&reference);
        return Err(SAVE_ERROR.into());
    }
    Ok(())
}

pub(in crate::soloist::pairing) fn load(path: &Path) -> Result<String, String> {
    Store::read_soloist_key(&read_reference(path)?)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| READ_ERROR.into())
}

pub(in crate::soloist::pairing) fn discard(path: &Path) {
    if let Ok(reference) = read_reference(path) {
        let _ = Store::delete_soloist_key(&reference);
    }
}

pub(in crate::soloist::pairing) struct Rollback(Option<String>);

impl Rollback {
    pub(in crate::soloist::pairing) fn new(path: &Path) -> Result<Self, String> {
        Ok(Self(Some(read_reference(path)?)))
    }

    pub(in crate::soloist::pairing) fn persist(mut self) {
        self.0.take();
    }
}

impl Drop for Rollback {
    fn drop(&mut self) {
        if let Some(reference) = &self.0 {
            let _ = Store::delete_soloist_key(reference);
        }
    }
}

fn read_reference(path: &Path) -> Result<String, String> {
    let mut reference = String::new();
    File::open(path)
        .and_then(|file| file.take(33).read_to_string(&mut reference))
        .map_err(|_| READ_ERROR)?;
    if reference.len() != 32 || !reference.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(READ_ERROR.into());
    }
    Ok(reference)
}
