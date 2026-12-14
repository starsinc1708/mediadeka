use std::{
    collections::HashSet,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use crate::{
    music::{
        MusicPage, ObjectKind, ObjectRef, ScopedPage, normalized,
        page_cache::PageQuery,
        service::{
            catalog::{Discovery, discover},
            scoped_cache,
        },
    },
    providers::{ErrorKind, catalog},
    storage::Account,
};

use super::super::{
    IdentityEvidence, artist_reference, consistent, has_address, identity, profile_links,
};
use super::{Connected, OriginScope, Request, Update, associations::Association, editions};

const CANDIDATE_LIMIT: usize = 4;
const ARTIST_RELEASE_CONTINUATION_TIME: Duration = Duration::from_secs(12);

impl Request<'_> {
    pub(super) fn lookup(
        &self,
        origin_scope: &OriginScope<'_>,
        origin: &ScopedPage,
        account: &Account,
        known: Option<Association>,
        send: &mpsc::Sender<Update>,
    ) {
        let _cause = crate::telemetry::diagnostics::reason("cross_service_match");
        let provider = account.provider;
        let mut direct: Vec<_> = profile_links(&origin.page, provider).cloned().collect();
        direct.sort_by(|a, b| a.id.cmp(&b.id));
        direct.dedup();

        let known_target = known.as_ref().map(|known| &known.object);
        // A known profile has an exact account-scoped identity. Show its cache
        // before a refresh, but do not fall back to another account's page.
        let exact = match direct.as_slice() {
            [target] => Some(target),
            [] => known_target,
            _ => None,
        };
        if let Some(target) = exact {
            let query =
                PageQuery::for_account(self.store, target, Some(account.clone()), self.region);
            if let Ok(Some(cache)) = query.cached() {
                let fresh = cache.fresh(ObjectKind::Artist);
                let page = scoped_cache(cache, &query);
                let proof = known
                    .as_ref()
                    .filter(|known| &known.object == target)
                    .map(|known| known.evidence);
                if let Some(evidence) = cached_identity(&origin.page, &page.page, proof)
                    .filter(|_| has_address(&page.page, target))
                {
                    if send
                        .send(Update::Connected(Connected {
                            page: page.clone(),
                            evidence,
                        }))
                        .is_err()
                    {
                        return;
                    }
                    if fresh {
                        self.finish_source(
                            origin_scope,
                            origin,
                            target,
                            account,
                            page,
                            evidence,
                            send,
                            false,
                        );
                        return;
                    }
                }
            }
            match query.refresh_cached(self.cancelled) {
                Ok(found) => {
                    let page = scoped_cache(found, &query);
                    let proof = known
                        .as_ref()
                        .filter(|known| &known.object == target)
                        .map(|known| known.evidence);
                    if let Some(evidence) = cached_identity(&origin.page, &page.page, proof)
                        .filter(|_| has_address(&page.page, target))
                    {
                        self.finish_source(
                            origin_scope,
                            origin,
                            target,
                            account,
                            page,
                            evidence,
                            send,
                            true,
                        );
                        return;
                    }
                    let _ = send.send(Update::Removed(provider));
                }
                Err(error) if error.kind == ErrorKind::Revoked => {
                    let _ = send.send(Update::Removed(provider));
                    return;
                }
                Err(_) => return,
            }
        }
        if !direct.is_empty() {
            // A conflicting provider-published identifier is stronger than search rank.
            return;
        }
        let scope = Discovery {
            store: self.store,
            region: self.region,
            generation: self.generation,
            cancelled: self.cancelled,
        };
        if let Some((target, page, evidence)) = discover(
            scope,
            origin,
            origin_scope.account.as_ref(),
            account,
            || self.search(origin_scope, origin, account),
        ) {
            self.finish_source(
                origin_scope,
                origin,
                &target,
                account,
                page,
                evidence,
                send,
                true,
            );
        }
    }

    fn search(
        &self,
        origin_scope: &OriginScope<'_>,
        origin: &ScopedPage,
        account: &Account,
    ) -> Option<(ObjectRef, ScopedPage, IdentityEvidence)> {
        let title = normalized(&origin.page.title);
        if title.is_empty() || self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let credentials = self.store.credentials(account).ok()??;
        let candidates = catalog::search(
            account.provider,
            &credentials,
            &account.profile,
            ObjectKind::Artist,
            &origin.page.title,
            self.cancelled,
        )
        .ok()?;
        let mut seen = HashSet::new();
        let targets: Vec<_> = candidates
            .into_iter()
            .filter(|page| {
                normalized(&page.title) == title
                    && artist_reference(&page.reference)
                    && page.reference.provider == account.provider
            })
            .map(|page| page.reference)
            .filter(|target| seen.insert(target.clone()))
            .collect();
        if targets.len() > CANDIDATE_LIMIT {
            return None;
        }
        let mut accepted = None;
        for target in targets {
            if self.cancelled.load(Ordering::Relaxed) {
                return None;
            }
            let query =
                PageQuery::for_account(self.store, &target, Some(account.clone()), self.region);
            let found = match query.refresh_cached(self.cancelled) {
                Ok(page) => Some(page),
                Err(error) if error.kind == ErrorKind::Revoked => return None,
                Err(_) => query.cached().ok().flatten(),
            };
            let Some(found) = found else { continue };
            let found = scoped_cache(found, &query);
            if !has_address(&found.page, &target) {
                continue;
            }
            let evidence = identity(&origin.page, &found.page).or_else(|| {
                (consistent(&origin.page, &found.page)
                    && editions::corroborates(
                        self,
                        origin,
                        origin_scope.account.as_ref(),
                        &found,
                        account,
                    ))
                .then_some(IdentityEvidence::EditionCredits)
            });
            if let Some(evidence) = evidence {
                if accepted
                    .as_ref()
                    .is_some_and(|(_, source, _): &(_, ScopedPage, _)| {
                        source.page.reference != found.page.reference
                    })
                {
                    return None;
                }
                accepted = Some((target, found, evidence));
            }
        }
        accepted
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_source(
        &self,
        origin_scope: &OriginScope<'_>,
        origin: &ScopedPage,
        target: &ObjectRef,
        account: &Account,
        page: ScopedPage,
        evidence: IdentityEvidence,
        send: &mpsc::Sender<Update>,
        publish_initial: bool,
    ) {
        if self.cancelled.load(Ordering::Relaxed) || !has_address(&page.page, target) {
            return;
        }
        if publish_initial
            && send
                .send(Update::Connected(Connected {
                    page: page.clone(),
                    evidence,
                }))
                .is_err()
        {
            return;
        }
        self.remember(origin_scope, origin, target, &page, account, evidence);
        let query = PageQuery::for_account(self.store, target, Some(account.clone()), self.region);
        let page = self
            .extend(target, &query, &page, |extended| {
                let _ = send.send(Update::Connected(Connected {
                    page: extended.clone(),
                    evidence,
                }));
            })
            .unwrap_or(page);
        let editions =
            editions::confirmed(self, origin, origin_scope.account.as_ref(), &page, account);
        if !editions.is_empty() && !self.cancelled.load(Ordering::Relaxed) {
            let _ = send.send(Update::Editions(editions));
        }
    }

    pub(super) fn extend(
        &self,
        target: &ObjectRef,
        query: &PageQuery<'_>,
        current: &ScopedPage,
        mut publish: impl FnMut(&ScopedPage),
    ) -> Option<ScopedPage> {
        if !catalog::can_extend_artist_releases(target.provider)
            || self.cancelled.load(Ordering::Relaxed)
            || current
                .page
                .artist_details
                .as_ref()
                .is_some_and(|details| details.releases_extended)
        {
            return None;
        }
        let deadline = Instant::now() + ARTIST_RELEASE_CONTINUATION_TIME;
        let mut latest = None;
        while let Ok(Some(page)) = query.extend_artist_releases(self.cancelled, self.generation) {
            let previous = latest.as_ref().unwrap_or(current);
            if self.cancelled.load(Ordering::Relaxed) || page.data == previous.page {
                break;
            }
            let more = catalog::can_continue_artist_releases(&previous.page, &page.data);
            let page = scoped_cache(page, query);
            publish(&page);
            latest = Some(page);
            if !more || self.cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
                break;
            }
        }
        latest
    }

    pub(super) fn restore(
        &self,
        account: &Account,
        related: Association,
        send: &mpsc::Sender<Update>,
    ) {
        let query = PageQuery::for_account(
            self.store,
            &related.object,
            Some(account.clone()),
            self.region,
        );
        let publish = |page| {
            let page = scoped_cache(page, &query);
            if self.cancelled.load(Ordering::Relaxed) || !has_address(&page.page, &related.object) {
                return None;
            }
            let _ = send.send(Update::Connected(Connected {
                page: page.clone(),
                evidence: related.evidence,
            }));
            Some(page)
        };
        let cached = query.cached().ok().flatten();
        let fresh = cached
            .as_ref()
            .is_some_and(|page| page.fresh(ObjectKind::Artist));
        let cached = cached.and_then(publish);
        let latest = if fresh {
            cached
        } else {
            match query.refresh_cached(self.cancelled) {
                Ok(page) => publish(page),
                Err(error) if error.kind == ErrorKind::Revoked => {
                    let _ = send.send(Update::Removed(account.provider));
                    None
                }
                Err(_) => None,
            }
        };
        if let Some(page) = latest.as_ref() {
            let _ = self.extend(&related.object, &query, page, |extended| {
                let _ = send.send(Update::Connected(Connected {
                    page: extended.clone(),
                    evidence: related.evidence,
                }));
            });
        }
    }
}

fn cached_identity(
    a: &MusicPage,
    b: &MusicPage,
    cached: Option<IdentityEvidence>,
) -> Option<IdentityEvidence> {
    identity(a, b).or_else(|| cached.filter(|_| consistent(a, b)))
}
