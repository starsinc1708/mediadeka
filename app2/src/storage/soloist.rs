use super::{Result, Store, StoreError, credential_target, vault};

const SERVICE: &str = "soloist";

impl Store {
    pub(crate) fn write_soloist_key(reference: &str, value: &str) -> Result<()> {
        vault::write(&credential_target(SERVICE, reference)?, value.as_bytes())?;
        Ok(())
    }

    pub(crate) fn read_soloist_key(reference: &str) -> Result<Option<String>> {
        vault::read(&credential_target(SERVICE, reference)?)?
            .map(|payload| String::from_utf8(payload).map_err(|_| StoreError::InvalidData))
            .transpose()
    }

    pub(crate) fn delete_soloist_key(reference: &str) -> Result<()> {
        vault::delete(&credential_target(SERVICE, reference)?)?;
        Ok(())
    }
}
