mod associations;
mod editions;
mod sources;
#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use crate::{
    music::{
        ConfirmedLink, ObjectKind, ObjectRef, PageUpdate, ScopedPage,
        page_cache::PageQuery,
        service::{
            LoadFailure, catalog, confirmed_editions, display_error, scoped_cache, source_link,
        },
    },
    providers::{ErrorKind, ProviderError, ProviderId},
    storage::{Account, Store},
    telemetry::{self, CatalogAccess},
};

use super::{ArtistProfile, IdentityEvidence, consistent, has_address};

#[derive(Clone)]
struct Connected {
    page: ScopedPage,
    evidence: IdentityEvidence,
}

enum Update {
    Origin(ScopedPage),
    Failed(ProviderError),
    Connected(Connected),
    Removed(ProviderId),
    Editions(Vec<(ObjectRef, ObjectRef)>),
}

struct Request<'a> {
    store: &'a Store,
    region: &'a str,
    cancelled: &'a AtomicBool,
    generation: i64,
}

pub(in crate::music) fn load(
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
    let cached = query
        .as_ref()
        .ok()
        .and_then(|query| query.cached().ok().flatten());
    let fresh = cached
        .as_ref()
        .is_some_and(|page| page.fresh(ObjectKind::Artist));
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
        .filter(|origin| has_address(&origin.page, object));
    if let Some(origin) = &origin {
        emit(PageUpdate::Data(origin.clone()));
    }
    let generation = store.catalog_generation().map_err(display_error)?;
    let request = Request {
        store,
        region,
        cancelled,
        generation,
    };
    let mut editions = confirmed_editions(store, region).unwrap_or_default();
    let mut sources = BTreeMap::<ProviderId, Connected>::new();
    if origin.is_some() {
        publish(origin.as_ref(), &sources, &editions, emit);
    }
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

    let primary_scope = OriginScope {
        requested: object,
        account: query.as_ref().ok().and_then(PageQuery::account).cloned(),
        profile: profile.map(str::to_owned).or_else(|| match &query {
            Ok(query) => query.account().map(|account| account.profile.id.clone()),
            Err(_) => store
                .preferred_account(object.provider)
                .ok()
                .flatten()
                .map(|account| account.profile.id),
        }),
    };
    thread::scope(|workers| {
        let (send, updates) = mpsc::channel();
        let request = &request;
        let query = &query;
        let primary_scope = &primary_scope;
        // Cached origin and any connected providers can render immediately, even
        // while the primary provider refreshes a stale page or extends its release list.
        let primary = origin.clone();
        let primary_sender = send.clone();
        telemetry::diagnostics::spawn_with_action(workers, move || {
            let query = match query {
                Ok(query) => query,
                Err(error) => {
                    let _ = primary_sender.send(Update::Failed(error.clone()));
                    return;
                }
            };
            let latest = if let Some(primary) = primary.filter(|_| fresh) {
                primary
            } else {
                match query.refresh_cached(request.cancelled) {
                    Ok(page) => {
                        let page = scoped_cache(page, query);
                        if !has_address(&page.page, primary_scope.requested) {
                            let _ = primary_sender.send(Update::Failed(ProviderError {
                                kind: ErrorKind::InvalidResponse,
                                message: "Каталог вернул другого артиста.".into(),
                            }));
                            return;
                        }
                        let _ = primary_sender.send(Update::Origin(page.clone()));
                        page
                    }
                    Err(error) => {
                        let _ = primary_sender.send(Update::Failed(error));
                        return;
                    }
                }
            };
            if let Some(page) = request.extend(primary_scope.requested, query, &latest) {
                let _ = primary_sender.send(Update::Origin(page));
            }
        });

        let mut started = HashSet::new();
        for source in known.iter().skip(1) {
            let provider = source.object.provider;
            started.insert(provider);
            let send = send.clone();
            let canonical_origin = origin.clone();
            telemetry::diagnostics::spawn_with_action(workers, move || {
                let latest = RefCell::new(None);
                let publish = |page| {
                    let _ = send.send(Update::Connected(Connected {
                        page,
                        evidence: IdentityEvidence::KnownCatalog,
                    }));
                };
                source.read(store, region, cancelled, |result| match result {
                    Ok(page) => {
                        publish(page.clone());
                        latest.replace(Some(page));
                    }
                    Err(error) if error.kind == ErrorKind::Revoked => {
                        latest.replace(None);
                        let _ = send.send(Update::Removed(provider));
                    }
                    Err(_) => {}
                });
                if let Some(mut page) = latest.into_inner() {
                    let query = source.query(store, region);
                    if let Some(extended) = request.extend(&source.object, &query, &page) {
                        publish(extended.clone());
                        page = extended;
                    }
                    if let Some(origin) = canonical_origin
                        && let Some(account) = query.account()
                    {
                        let confirmed = editions::confirmed(
                            request,
                            &origin,
                            primary_scope.account.as_ref(),
                            &page,
                            account,
                        );
                        if !confirmed.is_empty() {
                            let _ = send.send(Update::Editions(confirmed));
                        }
                    }
                }
            });
        }
        let mut discovery = Some(send);
        let mut start = |origin: Option<&ScopedPage>, send: &mpsc::Sender<Update>| {
            for account in &accounts {
                if started.contains(&account.provider) {
                    continue;
                }
                let remembered = request.known(primary_scope, origin, account);
                if origin.is_none() && remembered.is_none() {
                    continue;
                }
                started.insert(account.provider);
                let origin = origin.cloned();
                let send = send.clone();
                telemetry::diagnostics::spawn_with_action(workers, move || match origin {
                    Some(origin) => {
                        request.lookup(primary_scope, &origin, account, remembered, &send)
                    }
                    None => {
                        if let Some(remembered) = remembered {
                            request.restore(account, remembered, &send);
                        }
                    }
                });
            }
        };
        start(origin.as_ref(), discovery.as_ref().unwrap());
        if origin.is_some() {
            drop(discovery.take());
        }
        consume_updates(updates, cancelled, |update| {
            match update {
                Update::Origin(page) => {
                    emit(PageUpdate::Data(page.clone()));
                    if let Some(send) = discovery.take() {
                        start(Some(&page), &send);
                    }
                    origin = Some(page);
                }
                Update::Failed(error) => {
                    let revoked = error.kind == ErrorKind::Revoked
                        && origin.as_ref().is_none_or(|page| page.profile.is_some());
                    drop(discovery.take());
                    emit(PageUpdate::Error {
                        needs_sign_in: error.needs_sign_in(),
                        message: error.message,
                        hide: revoked,
                    });
                    if revoked {
                        origin = None;
                    }
                }
                Update::Connected(source) => {
                    sources.insert(source.page.page.reference.provider, source);
                }
                Update::Removed(provider) => {
                    sources.remove(&provider);
                }
                Update::Editions(proofs) => editions.extend(proofs),
            }
            publish(origin.as_ref(), &sources, &editions, emit);
        });
    });
    Ok(())
}

fn consume_updates(
    updates: mpsc::Receiver<Update>,
    cancelled: &AtomicBool,
    mut apply: impl FnMut(Update),
) {
    for update in updates {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        apply(update);
    }
}

struct OriginScope<'a> {
    requested: &'a ObjectRef,
    account: Option<Account>,
    profile: Option<String>,
}

fn publish(
    origin: Option<&ScopedPage>,
    sources: &BTreeMap<ProviderId, Connected>,
    editions: &[(ObjectRef, ObjectRef)],
    emit: &impl Fn(PageUpdate),
) {
    let matches: Vec<_> = sources
        .values()
        .filter(|candidate| {
            origin.is_none_or(|origin| consistent(&origin.page, &candidate.page.page))
                && sources.values().all(|other| {
                    candidate.page.page.reference == other.page.page.reference
                        || consistent(&candidate.page.page, &other.page.page)
                })
        })
        .collect();
    let links: Vec<ConfirmedLink> = origin
        .and_then(|origin| source_link(&origin.page))
        .into_iter()
        .chain(matches.iter().filter_map(|source| {
            let mut link = source_link(&source.page.page)?;
            link.evidence = source.evidence.label().to_owned();
            Some(link)
        }))
        .collect();
    let pages: Vec<_> = origin
        .cloned()
        .into_iter()
        .chain(matches.into_iter().map(|source| source.page.clone()))
        .collect();
    emit(PageUpdate::Artist(ArtistProfile::with_editions(
        pages, editions,
    )));
    emit(PageUpdate::Links(links));
}
