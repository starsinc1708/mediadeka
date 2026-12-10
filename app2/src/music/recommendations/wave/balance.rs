use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
};

use crate::storage::{Store, StoreError};

use super::DiscoveryBalance;

const FILE_NAME: &str = "local-wave-discovery.v1";

pub(crate) fn load() -> Result<DiscoveryBalance, StoreError> {
    let profile = Store::profile_directory()?;
    let file = match File::open(profile.join(FILE_NAME)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(DiscoveryBalance::default()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::with_capacity(2);
    file.take(2).read_to_end(&mut bytes)?;
    match bytes.as_slice() {
        [level] if *level <= DiscoveryBalance::MAX => Ok(DiscoveryBalance::new(*level)),
        _ => Err(StoreError::InvalidData),
    }
}

pub(crate) fn save(balance: DiscoveryBalance) -> Result<(), StoreError> {
    let profile = Store::profile_directory()?;
    fs::create_dir_all(&profile)?;
    let mut temp = tempfile::NamedTempFile::new_in(&profile)?;
    temp.write_all(&[balance.level()])?;
    temp.as_file().sync_all()?;
    temp.persist(profile.join(FILE_NAME))
        .map_err(|error| error.error)?;
    Ok(())
}
