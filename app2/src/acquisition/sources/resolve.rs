use std::path::Path;

use sha2::{Digest, Sha256};

use super::{
    MAX_METAINFO_BYTES, check_registered, list_catalogs, load_catalog, read_local_file,
    read_registered_metainfo,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum RegisteredLocator<'a> {
    TorrentFile(&'a Path),
    Magnet(&'a str),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CatalogMatch {
    pub(crate) pin: String,
    pub(crate) source_id: String,
}

pub(crate) fn resolve_catalog_source(
    profile_dir: &Path,
    locator: RegisteredLocator<'_>,
) -> Result<Option<CatalogMatch>, String> {
    let (meta_hash, info_hash) = match locator {
        RegisteredLocator::TorrentFile(path) => {
            if !path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
            {
                return Err("Select a local .torrent file".into());
            }
            (
                Some(format!(
                    "{:x}",
                    Sha256::digest(read_local_file(path, MAX_METAINFO_BYTES)?)
                )),
                None,
            )
        }
        RegisteredLocator::Magnet(url) => (None, Some(strict_magnet_hash(url)?)),
    };
    let mut matched = None;
    for saved in list_catalogs(profile_dir)? {
        let (catalog, _) = load_catalog(profile_dir, &saved.pin)?;
        for entry in catalog.entries().iter().filter(|entry| {
            meta_hash.as_deref() == Some(entry.metainfo_sha256.as_str())
                || info_hash.as_deref() == Some(entry.info_hash.as_str())
        }) {
            if entry.rights.check_current().is_err() {
                continue;
            }
            let approved = catalog.approve(&saved.pin, &entry.source_id, true, false)?;
            read_registered_metainfo(profile_dir, &saved.pin, &approved)?;
            if matched.is_some() {
                return Err("The source matches more than one saved catalog".into());
            }
            matched = Some(CatalogMatch {
                pin: saved.pin.clone(),
                source_id: entry.source_id.clone(),
            });
        }
    }
    if let Some(found) = &matched {
        check_registered(profile_dir, &found.pin)?;
    }
    Ok(matched)
}

fn strict_magnet_hash(url: &str) -> Result<String, String> {
    let hash = url
        .strip_prefix("magnet:?xt=urn:btih:")
        .filter(|value| value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Only an exact v1 magnet with one hexadecimal infohash is supported")?;
    Ok(hash.to_ascii_lowercase())
}
