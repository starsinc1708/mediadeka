use std::{
    collections::HashSet,
    sync::{atomic::Ordering, mpsc},
};

use crate::{
    music::{MusicPage, ObjectKind, ObjectRef, ScopedPage, normalized},
    providers::{ErrorKind, ProviderError, catalog},
    storage::Account,
};

use super::{
    Origin, PageQuery, Request, Update, Variant,
    associations::Association,
    catalog::{Discovery, discover},
    evidence::{catalogue_links, compatible, has_address, is_release, verify},
    scoped_cache,
};

const CANDIDATE_LIMIT: usize = 4;

impl Request<'_> {
    pub(super) fn refresh(
        &self,
        object: &ObjectRef,
        query: &PageQuery<'_>,
    ) -> Result<ScopedPage, ProviderError> {
        let page = scoped_cache(query.refresh_cached(self.cancelled)?, query);
        if !has_address(&page.page, object) {
            return Err(ProviderError {
                kind: ErrorKind::InvalidResponse,
                message: "Каталог вернул другое издание.".into(),
            });
        }
        Ok(page)
    }

    pub(super) fn lookup(
        &self,
        origin: &Origin<'_>,
        current: Option<&ScopedPage>,
        target: &Account,
        known: Option<Association>,
        send: &mpsc::Sender<Update>,
    ) {
        let _cause = crate::telemetry::diagnostics::reason("cross_service_match");
        let provider = target.provider;
        let mut addresses = current
            .into_iter()
            .flat_map(|source| catalogue_links(&source.page, provider));
        let direct = addresses.next();
        if direct.is_some_and(|first| addresses.any(|other| first != other)) {
            if let Some(known) = &known {
                self.forget(origin, target, known);
            }
            let _ = send.send(Update::Variant(provider, None));
            return;
        }
        if let Some(address) = direct.or_else(|| known.as_ref().map(|known| &known.object)) {
            let query =
                PageQuery::for_account(self.store, address, Some(target.clone()), self.region);
            let candidate = |page: ScopedPage| {
                if !has_address(&page.page, address) {
                    return None;
                }
                let saved = known
                    .as_ref()
                    .filter(|known| has_address(&page.page, &known.object));
                let evidence = match current {
                    Some(origin) => verify(&origin.page, &page.page).or_else(|| {
                        saved
                            .filter(|_| compatible(&origin.page, &page.page))
                            .map(|pair| pair.evidence)
                    })?,
                    None => saved?.evidence,
                };
                Some(Variant {
                    page,
                    evidence,
                    proof: saved.cloned(),
                })
            };
            let publish = |mut variant: Variant| {
                if self.cancelled.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(origin_page) = current
                    && variant.proof.is_none()
                {
                    variant.proof = self.remember(
                        origin,
                        &origin_page.page.reference,
                        target,
                        address,
                        &variant,
                    );
                }
                let _ = send.send(Update::Variant(provider, Some(Box::new(variant))));
            };
            if let Ok(Some(page)) = query.cached() {
                let fresh = page.fresh(ObjectKind::Album);
                if let Some(variant) = candidate(scoped_cache(page, &query)) {
                    publish(variant);
                    if fresh {
                        return;
                    }
                }
            }
            match self.refresh(address, &query) {
                Ok(page) => {
                    if let Some(variant) = candidate(page) {
                        publish(variant);
                        return;
                    }
                    if let Some(known) = &known {
                        self.forget(origin, target, known);
                    }
                    let _ = send.send(Update::Variant(provider, None));
                }
                Err(error) if error.kind == ErrorKind::Revoked => {
                    let _ = send.send(Update::Variant(provider, None));
                    return;
                }
                Err(error) if error.kind != ErrorKind::Unavailable => return,
                Err(_) => {}
            }
        }
        if direct.is_some() || self.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let scope = Discovery {
            store: self.store,
            region: self.region,
            generation: self.generation,
            cancelled: self.cancelled,
        };
        if let Some(source) = current
            && let Some((address, mut variant)) =
                discover(scope, source, origin.account.as_ref(), target, || {
                    self.search(&source.page, target)
                })
            && !self.cancelled.load(Ordering::Relaxed)
        {
            variant.proof =
                self.remember(origin, &source.page.reference, target, &address, &variant);
            let _ = send.send(Update::Variant(provider, Some(Box::new(variant))));
        }
    }

    fn search(&self, origin: &MusicPage, target: &Account) -> Option<(ObjectRef, Variant)> {
        let title = normalized(&origin.title);
        if title.is_empty() {
            return None;
        }
        let credentials = self.store.credentials(target).ok()??;
        let query = format!("{} {}", origin.title, origin.artists.join(" "));
        let results = match catalog::search(
            target.provider,
            &credentials,
            &target.profile,
            ObjectKind::Album,
            &query,
            self.cancelled,
        ) {
            Ok(results) => results,
            Err(error) if error.kind == ErrorKind::Revoked => {
                let _ = self.store.forget_music_account(target);
                return None;
            }
            Err(_) => return None,
        };
        let mut seen = HashSet::new();
        let candidates: Vec<_> = results
            .into_iter()
            .filter(|page| {
                page.reference.provider == target.provider
                    && is_release(&page.reference)
                    && (normalized(&page.title) == title || verify(origin, page).is_some())
            })
            .map(|page| page.reference)
            .filter(|object| seen.insert(object.clone()))
            .collect();
        if candidates.len() > CANDIDATE_LIMIT {
            return None;
        }
        let mut winner: Option<(ObjectRef, Variant)> = None;
        for address in candidates {
            if self.cancelled.load(Ordering::Relaxed) {
                return None;
            }
            let query =
                PageQuery::for_account(self.store, &address, Some(target.clone()), self.region);
            let page = match self.refresh(&address, &query) {
                Ok(page) => Some(page),
                Err(error) if error.kind == ErrorKind::Revoked => return None,
                Err(_) => query
                    .cached()
                    .ok()
                    .flatten()
                    .map(|page| scoped_cache(page, &query)),
            };
            if let Some(page) = page.filter(|page| has_address(&page.page, &address))
                && let Some(evidence) = verify(origin, &page.page)
            {
                if winner
                    .as_ref()
                    .is_some_and(|(_, known)| known.page.page.reference != page.page.reference)
                {
                    return None;
                }
                winner = Some((
                    address,
                    Variant {
                        page,
                        evidence,
                        proof: None,
                    },
                ));
            }
        }
        winner
    }
}
