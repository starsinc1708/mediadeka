mod associations;
mod evidence;
mod legacy;
mod sources;

pub(super) use evidence::is_barcode_proof;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashSet},
    sync::{atomic::AtomicBool, atomic::Ordering, mpsc},
    thread,
};

use crate::{
    providers::{ErrorKind, ProviderError, ProviderId},
    storage::{Account, Store},
    telemetry::{self, CatalogAccess},
};

use super::{
    LoadFailure, ObjectKind, ObjectRef, PageQuery, PageUpdate, ScopedPage, catalog, display_error,
    scoped_cache, source_link,
};
use associations::Association;
use evidence::{Evidence, compatible};
pub(crate) use evidence::{aligned_recording, verified_album_order};
pub(in crate::music) use evidence::{has_address, stable_cached_edition};

#[derive(Clone, Debug)]
pub(crate) struct ReleaseProfile {
    pub sources: Vec<ScopedPage>,
}

struct Request<'a> {
    store: &'a Store,
    region: &'a str,
    cancelled: &'a AtomicBool,
    generation: i64,
}

struct Origin<'a> {
    object: &'a ObjectRef,
    profile: Option<String>,
    account: Option<Account>,
}

#[derive(Clone)]
struct Variant {
    page: ScopedPage,
    evidence: Evidence,
    proof: Option<Association>,
}

enum Update {
    Data(ScopedPage),
    Error(ProviderError),
    Variant(ProviderId, Option<Box<Variant>>),
}

pub(super) fn load(
    store: &Store,
    region: &str,
    object: &ObjectRef,
    profile: Option<&str>,
    cancelled: &AtomicBool,
    emit: &impl Fn(PageUpdate),
    known: &[catalog::Source],
) -> Result<(), LoadFailure> {
    let query = known
        .first()
        .map(|source| Ok(source.query(store, region)))
        .unwrap_or_else(|| PageQuery::resolve(store, object, profile, region));
    let cached = query.as_ref().ok().and_then(|q| q.cached().ok().flatten());
    let fresh = cached
        .as_ref()
        .is_some_and(|page| page.fresh(ObjectKind::Album));
    let public = cached
        .is_none()
        .then(|| {
            known
                .first()
                .and_then(|source| source.public_cache(store, region))
        })
        .flatten();
    telemetry::catalog_open(match (cached.is_some() || public.is_some(), fresh) {
        (_, true) => CatalogAccess::Fresh,
        (true, false) => CatalogAccess::Stale,
        (false, false) => CatalogAccess::Miss,
    });
    if cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut origin = cached
        .zip(query.as_ref().ok())
        .map(|(page, query)| scoped_cache(page, query))
        .or(public)
        .filter(|page| has_address(&page.page, object));
    let mut variants = BTreeMap::new();
    if let Some(page) = &origin {
        emit(PageUpdate::Data(page.clone()));
        publish(origin.as_ref(), &variants, emit);
    }

    let request = Request {
        store,
        region,
        cancelled,
        generation: store.catalog_generation().map_err(display_error)?,
    };
    let scope = Origin {
        object,
        profile: profile.map(str::to_owned).or_else(|| match &query {
            Ok(query) => query.account().map(|account| account.profile.id.clone()),
            Err(_) => store
                .preferred_account(object.provider)
                .ok()
                .flatten()
                .map(|account| account.profile.id),
        }),
        account: query.as_ref().ok().and_then(PageQuery::account).cloned(),
    };
    let accounts: Vec<_> = store
        .accounts()
        .map_err(display_error)?
        .into_iter()
        .filter(|summary| summary.provider != object.provider)
        .filter_map(|summary| {
            store
                .account(summary.provider, &summary.profile.id)
                .ok()
                .flatten()
        })
        .filter(|account| matches!(store.account_revoked(account), Ok(false)))
        .collect();
    variants = legacy::cached_variants(&request, object, &accounts);
    if !variants.is_empty() && !cancelled.load(Ordering::Relaxed) {
        publish(origin.as_ref(), &variants, emit);
    }

    thread::scope(|workers| {
        let (send, updates) = mpsc::channel();
        let request = &request;
        let scope = &scope;
        let query = &query;
        if !fresh || origin.is_none() {
            let origin_result = send.clone();
            telemetry::diagnostics::spawn_with_action(workers, move || {
                let result = match query {
                    Ok(query) => request.refresh(scope.object, query),
                    Err(error) => Err(error.clone()),
                };
                let _ = origin_result.send(match result {
                    Ok(page) => Update::Data(page),
                    Err(error) => Update::Error(error),
                });
            });
        }
        let mut started = HashSet::new();
        for source in known.iter().skip(1) {
            let provider = source.object.provider;
            started.insert(provider);
            let send = send.clone();
            telemetry::diagnostics::spawn_with_action(workers, move || {
                source.read(store, region, cancelled, |result| {
                    let update = match result {
                        Ok(page) => Update::Variant(
                            provider,
                            Some(Box::new(Variant {
                                page,
                                evidence: Evidence::KnownCatalog,
                                proof: None,
                            })),
                        ),
                        Err(error) if error.kind == ErrorKind::Revoked => {
                            Update::Variant(provider, None)
                        }
                        Err(_) => return,
                    };
                    let _ = send.send(update);
                })
            });
        }
        let mut discovery = Some(send);
        let mut start = |origin: Option<&ScopedPage>, send: &mpsc::Sender<Update>| {
            for account in &accounts {
                if started.contains(&account.provider) || cancelled.load(Ordering::Relaxed) {
                    continue;
                }
                let known = request.association(scope, account);
                if origin.is_none() && known.is_none() {
                    continue;
                }
                started.insert(account.provider);
                let origin = origin.cloned();
                let send = send.clone();
                telemetry::diagnostics::spawn_with_action(workers, move || {
                    request.lookup(scope, origin.as_ref(), account, known, &send)
                });
            }
        };
        start(origin.as_ref(), discovery.as_ref().unwrap());
        if origin.is_some() {
            drop(discovery.take());
        }
        consume(updates, cancelled, |update| {
            let reject = |variant: &Variant| {
                if let Some(proof) = &variant.proof
                    && let Some(target) = accounts
                        .iter()
                        .find(|account| account.provider == variant.page.page.reference.provider)
                {
                    request.forget(scope, target, proof);
                }
            };
            match update {
                Update::Data(page) => {
                    emit(PageUpdate::Data(page.clone()));
                    if let Some(send) = discovery.take() {
                        start(Some(&page), &send);
                    }
                    variants.retain(|_, variant| {
                        if compatible(&page.page, &variant.page.page) {
                            return true;
                        }
                        reject(variant);
                        false
                    });
                    origin = Some(page);
                }
                Update::Error(error) => {
                    drop(discovery.take());
                    let hide = error.kind == ErrorKind::Revoked
                        && origin.as_ref().is_none_or(|page| page.profile.is_some());
                    if hide {
                        origin = None;
                    }
                    emit(PageUpdate::Error {
                        hide,
                        needs_sign_in: error.needs_sign_in(),
                        message: error.message,
                    });
                }
                Update::Variant(provider, Some(variant)) => {
                    if origin
                        .as_ref()
                        .is_some_and(|origin| !compatible(&origin.page, &variant.page.page))
                    {
                        reject(&variant);
                        variants.remove(&provider);
                    } else {
                        variants.insert(provider, *variant);
                    }
                }
                Update::Variant(provider, None) => {
                    variants.remove(&provider);
                }
            }
            publish(origin.as_ref(), &variants, emit);
        });
    });
    Ok(())
}

fn consume(updates: mpsc::Receiver<Update>, cancelled: &AtomicBool, mut apply: impl FnMut(Update)) {
    for update in updates {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        apply(update);
    }
}

fn publish(
    origin: Option<&ScopedPage>,
    variants: &BTreeMap<ProviderId, Variant>,
    emit: &impl Fn(PageUpdate),
) {
    let matches: Vec<_> = variants
        .values()
        .filter(|candidate| {
            origin.is_none_or(|origin| compatible(&origin.page, &candidate.page.page))
                && variants.values().all(|other| {
                    candidate.page.page.reference == other.page.page.reference
                        || compatible(&candidate.page.page, &other.page.page)
                })
        })
        .collect();
    let links = origin
        .and_then(|origin| source_link(&origin.page))
        .into_iter()
        .chain(matches.iter().filter_map(|variant| {
            let mut link = source_link(&variant.page.page)?;
            link.evidence = variant.evidence.label().to_owned();
            Some(link)
        }))
        .collect();
    let sources = origin
        .cloned()
        .into_iter()
        .chain(matches.into_iter().map(|variant| variant.page.clone()))
        .collect();
    emit(PageUpdate::Release(ReleaseProfile { sources }));
    emit(PageUpdate::Links(links));
}
