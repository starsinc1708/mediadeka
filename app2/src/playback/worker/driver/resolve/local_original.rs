use std::{io::ErrorKind, path::Path, sync::atomic::AtomicBool};

use crate::{
    acquisition::import::{looks_like_managed_library_file, original_evidence},
    playback::QueueEntry,
    storage::Store,
};

use super::{Candidate, PreparedFileGuard, Resolved, local_selection, sound};

fn managed_location(path: &Path) -> bool {
    crate::profile::directory()
        .is_some_and(|profile| is_managed_under(&profile.join("torrent-acquisition/library"), path))
}

fn acquisition_library_location(path: &Path) -> bool {
    looks_like_managed_library_file(path)
        || path
            .canonicalize()
            .ok()
            .is_some_and(|target| looks_like_managed_library_file(&target))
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

pub(super) fn has_matching_edition(store: &Store, entry: &QueueEntry, path: &Path) -> bool {
    store
        .acquired_playlist_track(path)
        .ok()
        .flatten()
        .is_some_and(|(_, _, local)| sound::same_managed_edition(&entry.track, &local))
}

pub(super) fn select(
    store: &Store,
    entry: &QueueEntry,
    path: &Path,
    candidate: Candidate,
    cancelled: &AtomicBool,
) -> Result<Resolved, String> {
    let guard = open_guard(path)?;
    select_guarded(store, entry, path, candidate, cancelled, guard)
}

pub(super) fn open_guard(path: &Path) -> Result<Option<PreparedFileGuard>, String> {
    match PreparedFileGuard::open(path) {
        Ok(guard) => Ok(Some(guard)),
        Err(error) if !cfg!(windows) && error.kind() == ErrorKind::Unsupported => Ok(None),
        Err(_) => Err(crate::tr!("playback.source-file-unavailable").into()),
    }
}

pub(super) fn bound_path<'a>(
    path: &'a Path,
    guard: Option<&'a PreparedFileGuard>,
) -> Result<&'a Path, String> {
    match guard {
        Some(guard) if guard.matches_path(path).unwrap_or(false) => Ok(guard.path()),
        Some(_) => Err(crate::tr!("playback.source-file-unavailable").into()),
        None => Ok(path),
    }
}

pub(super) fn select_guarded(
    store: &Store,
    entry: &QueueEntry,
    path: &Path,
    candidate: Candidate,
    cancelled: &AtomicBool,
    guard: Option<PreparedFileGuard>,
) -> Result<Resolved, String> {
    bound_path(path, guard.as_ref())?;
    let verified = original_evidence(store, path).is_some_and(|proof| {
        #[cfg(windows)]
        if let Some(guard) = &guard {
            return proof.verify_bound(guard.path(), cancelled);
        }
        proof.verify(cancelled)
    });
    if !verified {
        return Err(crate::tr!("playback.local-original-unavailable").into());
    }
    bound_path(path, guard.as_ref())?;
    let mut resolved = local_selection(entry, path, candidate, Some(store))?;
    resolved.reason = crate::tr!("sound.verified-local-original").into();
    stabilize(resolved, guard)
}

pub(super) fn stabilize(
    resolved: Resolved,
    guard: Option<PreparedFileGuard>,
) -> Result<Resolved, String> {
    match guard {
        Some(guard) => resolved.stabilize_file(guard),
        None => Ok(resolved),
    }
}

#[cfg(all(test, windows))]
#[test]
fn managed_guard_matches_the_verified_file_and_releases_after_cancellation() {
    use std::{fs, sync::atomic::Ordering};

    use sha2::{Digest, Sha256};

    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let root = store.acquired_library_root().unwrap();
    fs::create_dir_all(&root).unwrap();
    let bytes = include_bytes!("../../../../../tests/torrent_acquisition_chain/one.flac");
    let digest = Sha256::digest(bytes);
    let path = root.join(format!("{digest:x}.flac"));
    fs::write(&path, bytes).unwrap();
    let cancelled = AtomicBool::new(false);
    crate::acquisition::import::import_published(
        &store,
        &root,
        &path,
        &digest.into(),
        None,
        &cancelled,
    )
    .unwrap();
    let queue = crate::playback::tests::entry(0, None);
    let foreign = profile.path().join("foreign.flac");
    fs::write(&foreign, bytes).unwrap();
    let guard = open_guard(&foreign).unwrap();
    assert!(select_guarded(&store, &queue, &path, Candidate::File, &cancelled, guard).is_err());

    let selected = select(&store, &queue, &path, Candidate::File, &cancelled).unwrap();
    let guarded = selected.clone();
    drop(selected);
    let replacement = root.join("replacement.flac");
    assert!(fs::rename(&path, &replacement).is_err());
    cancelled.store(true, Ordering::Release);
    drop(guarded);
    assert!(select(&store, &queue, &path, Candidate::File, &cancelled).is_err());
    fs::rename(&path, &replacement).unwrap();
}

#[cfg(test)]
mod tests;
