use std::{
    fs,
    io::{self, Read, Write},
};

use sha2::{Digest, Sha256};

use super::{
    Result, Store, StoreError, credential_cleanup::CredentialChanges, credential_target, vault,
};

const SERVICE: &str = "discogs-catalog";
const REFERENCE: &str = "discogs-catalog.ref";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum CredentialSource {
    None,
    Vault,
    Environment,
}

pub(crate) fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 256
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl Store {
    fn discogs_reference(&self) -> Result<Option<String>> {
        let path = self.directory().join(REFERENCE);
        let mut file = match fs::File::open(path) {
            Ok(f) => f.take(33),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut value = String::new();
        file.read_to_string(&mut value)?;
        credential_target(SERVICE, &value)?;
        Ok(Some(value))
    }

    fn discogs_target(&self, reference: &str) -> Result<String> {
        let path = self.directory().canonicalize()?;
        let mut hash = Sha256::new();
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(reference.as_bytes());
        let target = hash.finalize();
        let scoped: String = target[..16].iter().map(|b| format!("{b:02x}")).collect();
        credential_target(SERVICE, &scoped)
    }

    fn ensure_discogs_reference(&self) -> Result<String> {
        if let Some(reference) = self.discogs_reference()? {
            return Ok(reference);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| StoreError::InvalidData)?;
        let reference: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut pending = tempfile::NamedTempFile::new_in(self.directory())?;
        pending.write_all(reference.as_bytes())?;
        pending.as_file().sync_all()?;
        pending
            .persist_noclobber(self.directory().join(REFERENCE))
            .map_err(|e| e.error)?;
        Ok(reference)
    }

    pub(crate) fn discogs_credential(&self) -> Result<(CredentialSource, Option<String>)> {
        if let Some(reference) = self.discogs_reference()? {
            return match vault::read(&self.discogs_target(&reference)?)? {
                Some(bytes) => {
                    let token = String::from_utf8(bytes).map_err(|_| StoreError::InvalidData)?;
                    if !valid_token(&token) {
                        return Err(StoreError::InvalidData);
                    }
                    Ok((CredentialSource::Vault, Some(token)))
                }
                None => Ok((CredentialSource::None, None)),
            };
        }
        if std::env::var_os(crate::profile::OVERRIDE).is_none_or(|value| value.is_empty())
            && let Ok(token) = std::env::var("MEDIADEKA_DISCOGS_TOKEN")
            && valid_token(&token)
            && let Some(default) = crate::profile::directory_with(|name| std::env::var_os(name))
                .and_then(|path| path.canonicalize().ok())
            && self.directory().canonicalize()? == default
        {
            return Ok((CredentialSource::Environment, Some(token)));
        }
        Ok((CredentialSource::None, None))
    }

    pub(crate) fn set_discogs_credential(&self, token: Option<&str>) -> Result<()> {
        if token.is_some_and(|s| !valid_token(s)) {
            return Err(StoreError::InvalidData);
        }
        let _guard = CredentialChanges::lock(self)?;
        if token.is_none() && self.discogs_reference()?.is_none() {
            self.ensure_discogs_reference()?;
            return Ok(());
        }
        let target = self.discogs_target(&self.ensure_discogs_reference()?)?;
        match token {
            Some(token) => vault::write(&target, token.as_bytes())?,
            None => vault::delete(&target)?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_have_distinct_profile_targets_and_no_secret_file() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let first = Store::open(a.path()).unwrap();
        let second = Store::open(b.path()).unwrap();
        assert!(first.discogs_reference().unwrap().is_none());
        assert!(first.set_discogs_credential(Some("test\nvalue")).is_err());
        assert!(!a.path().join(REFERENCE).exists());
        let reference = first.ensure_discogs_reference().unwrap();
        assert_eq!(reference.len(), 32);
        assert_ne!(
            first.discogs_target(&reference).unwrap(),
            second.discogs_target(&reference).unwrap()
        );
        assert_eq!(first.ensure_discogs_reference().unwrap(), reference);
        assert_ne!(second.ensure_discogs_reference().unwrap(), reference);
        assert_eq!(
            fs::read_to_string(a.path().join(REFERENCE)).unwrap(),
            reference
        );
        assert!(!valid_token(&"a".repeat(257)));
        assert!(valid_token("fixture-token_123"));
    }
}
