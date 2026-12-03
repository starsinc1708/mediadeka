use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::{
    music::{ScopedPage, artist_names, normalized},
    storage::{Account, Store},
};

pub(in crate::music) struct Discovery<'a> {
    pub store: &'a Store,
    pub region: &'a str,
    pub generation: i64,
    pub cancelled: &'a AtomicBool,
}

#[cfg(test)]
mod tests;

pub(in crate::music) fn discover<T>(
    scope: Discovery<'_>,
    origin: &ScopedPage,
    origin_account: Option<&Account>,
    target: &Account,
    load: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if scope.cancelled.load(Ordering::Relaxed)
        || origin.page.reference.provider == crate::model::ProviderId::OpenSubsonic
        || target.provider == crate::model::ProviderId::OpenSubsonic
    {
        return None;
    }
    let title = normalized(&origin.page.title);
    if title.is_empty() {
        return None;
    }
    let key = serde_json::to_vec(&(
        &origin.page.reference,
        &origin.profile,
        origin_account.map(Account::catalog_access_digest),
        target.catalog_access_digest(),
        title,
        artist_names(&origin.page.artists),
    ))
    .ok()?;
    let slot = format!("catalog-discovery:{:x}", Sha256::digest(key));
    let mut attempt = [0; 16];
    getrandom::fill(&mut attempt).ok()?;
    if !scope
        .store
        .claim_catalog_discovery(target, scope.region, &slot, &attempt, scope.generation)
        .ok()?
    {
        return None;
    }
    let result = load();
    if scope.cancelled.load(Ordering::Relaxed) {
        let _ = scope.store.remove_catalog_snapshot_if(
            target,
            scope.region,
            &slot,
            &attempt,
            scope.generation,
        );
        return None;
    }
    result
}
