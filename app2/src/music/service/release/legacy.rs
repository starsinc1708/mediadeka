use std::{collections::BTreeMap, sync::atomic::Ordering};

use crate::{music::ObjectRef, providers::ProviderId, storage::Account};

use super::{
    PageQuery, Request, Variant,
    evidence::{Evidence, has_address, is_release},
    scoped_cache,
};

pub(super) fn cached_variants(
    request: &Request<'_>,
    origin: &ObjectRef,
    accounts: &[Account],
) -> BTreeMap<ProviderId, Variant> {
    if origin.provider == ProviderId::Jellyfin {
        return BTreeMap::new();
    }
    let links =
        super::super::cached_links(request.store, request.region, origin).unwrap_or_default();
    let mut addresses = BTreeMap::<_, Option<ObjectRef>>::new();
    for link in links {
        // Older profiles recorded this proof only after both UPC/EAN and the
        // release track list were checked. Other legacy labels used weaker data.
        if link.evidence != "UPC/EAN и треклист" {
            continue;
        }
        let Some(address) = ObjectRef::from_url(&link.url).filter(|address| {
            is_release(address)
                && link.platform == address.provider.as_str()
                && address.provider != origin.provider
                && address.provider != ProviderId::Jellyfin
        }) else {
            continue;
        };
        addresses
            .entry(address.provider)
            .and_modify(|previous| {
                if previous.as_ref() != Some(&address) {
                    *previous = None;
                }
            })
            .or_insert(Some(address));
    }
    addresses
        .into_values()
        .flatten()
        .filter_map(|address| {
            if request.cancelled.load(Ordering::Relaxed) {
                return None;
            }
            let account = accounts
                .iter()
                .find(|account| account.provider == address.provider);
            let page = account
                .into_iter()
                .map(Some)
                .chain([None])
                .find_map(|account| {
                    let query = PageQuery::for_account(
                        request.store,
                        &address,
                        account.cloned(),
                        request.region,
                    );
                    let page = query.cached().ok()??;
                    has_address(&page.data, &address).then(|| scoped_cache(page, &query))
                })?;
            Some((
                address.provider,
                Variant {
                    page,
                    evidence: Evidence::Barcode,
                    proof: None,
                },
            ))
        })
        .collect()
}
