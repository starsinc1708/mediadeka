use std::{path::Path, sync::atomic::AtomicBool};

use crate::{acquisition::import::original_evidence, playback::QueueEntry, storage::Store};

use super::{Candidate, Resolved, local_selection};

fn managed_location(path: &Path) -> bool {
    crate::profile::directory()
        .is_some_and(|profile| is_managed_under(&profile.join("torrent-acquisition/library"), path))
}

fn acquisition_library_location(path: &Path) -> bool {
    fn has_acquisition_library(path: &Path) -> bool {
        path.ancestors().skip(1).any(|parent| {
            parent
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case("library")
                        && parent
                            .parent()
                            .and_then(Path::file_name)
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.eq_ignore_ascii_case("torrent-acquisition"))
                })
        })
    }

    fn has_digest_name(path: &Path) -> bool {
        path.file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    }

    (has_digest_name(path) && has_acquisition_library(path))
        || path
            .canonicalize()
            .ok()
            .is_some_and(|target| has_digest_name(&target) && has_acquisition_library(&target))
}

fn is_managed_under(root: &Path, path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent == root {
        return true;
    }
    #[cfg(windows)]
    if let Some((parent, root)) = parent.to_str().zip(root.to_str()) {
        fn dos(path: &str) -> std::borrow::Cow<'_, str> {
            if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
                return format!(r"\\{unc}").into();
            }
            path.strip_prefix(r"\\?\").unwrap_or(path).into()
        }
        if dos(parent).eq_ignore_ascii_case(&dos(root)) {
            return true;
        }
    }
    parent
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .is_some_and(|(path, root)| path == root)
        || path
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_some_and(|(path, root)| path.parent() == Some(root.as_path()))
}

fn is_managed_candidate(store: &Store, path: &Path) -> bool {
    store
        .acquired_library_root()
        .is_ok_and(|root| is_managed_under(&root, path))
        || managed_location(path)
}

pub(super) fn requires_current_profile_proof(store: Option<&Store>, path: &Path) -> bool {
    store.map_or_else(
        || managed_location(path),
        |store| is_managed_candidate(store, path),
    ) || acquisition_library_location(path)
}

pub(super) fn select(
    store: &Store,
    entry: &QueueEntry,
    path: &Path,
    candidate: Candidate,
    cancelled: &AtomicBool,
) -> Result<Resolved, String> {
    if !original_evidence(store, path).is_some_and(|proof| proof.verify(cancelled)) {
        return Err(crate::tr!("playback.local-original-unavailable").into());
    }
    let mut resolved = local_selection(entry, path, candidate, Some(store))?;
    resolved.reason = crate::tr!("sound.verified-local-original").into();
    Ok(resolved)
}

#[cfg(test)]
mod tests;
