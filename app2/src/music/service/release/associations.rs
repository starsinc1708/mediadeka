use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};

use crate::{music::ObjectRef, storage::Account};

use super::{
    Origin, Request, Variant,
    evidence::{Evidence, is_release},
};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Association {
    pub(super) object: ObjectRef,
    canonical: ObjectRef,
    pub(super) profile: String,
    origin: ObjectRef,
    origin_canonical: ObjectRef,
    origin_profile: Option<String>,
    pub(super) evidence: Evidence,
    nonce: [u8; 16],
}

impl Association {
    fn reverse(&self) -> Option<Self> {
        Some(Self {
            object: self.origin.clone(),
            canonical: self.origin_canonical.clone(),
            profile: self.origin_profile.clone()?,
            origin: self.object.clone(),
            origin_canonical: self.canonical.clone(),
            origin_profile: Some(self.profile.clone()),
            evidence: self.evidence,
            nonce: self.nonce,
        })
    }

    fn slots(&self) -> impl Iterator<Item = String> {
        aliases(&self.origin, &self.origin_canonical)
            .map(|object| slot(object, self.origin_profile.as_deref()))
    }
}

impl Request<'_> {
    pub(super) fn association(&self, origin: &Origin<'_>, target: &Account) -> Option<Association> {
        let known: Association = self
            .store
            .music_snapshot(
                target.provider,
                Some(target),
                self.region,
                &slot(origin.object, origin.profile.as_deref()),
            )
            .ok()??;
        (known.object.provider == target.provider
            && is_release(&known.object)
            && known.profile == target.profile.id
            && known.origin_profile == origin.profile
            && aliases(&known.origin, &known.origin_canonical).any(|id| id == origin.object))
        .then_some(known)
    }

    pub(super) fn remember(
        &self,
        origin: &Origin<'_>,
        canonical: &ObjectRef,
        target: &Account,
        address: &ObjectRef,
        variant: &Variant,
    ) -> Option<Association> {
        if self.cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).ok()?;
        let alternate = Association {
            object: address.clone(),
            canonical: variant.page.page.reference.clone(),
            profile: target.profile.id.clone(),
            origin: origin.object.clone(),
            origin_canonical: canonical.clone(),
            origin_profile: origin.profile.clone(),
            evidence: variant.evidence,
            nonce,
        };
        self.store_association(target, &alternate);
        if let Some(account) = &origin.account
            && let Some(reverse) = alternate.reverse()
        {
            self.store_association(account, &reverse);
        }
        Some(alternate)
    }

    pub(super) fn forget(&self, origin: &Origin<'_>, target: &Account, known: &Association) {
        if self.cancelled.load(Ordering::Relaxed) {
            return;
        }
        self.remove_association(target, known);
        if let Some(account) = &origin.account
            && let Some(reverse) = known.reverse()
        {
            self.remove_association(account, &reverse);
        }
    }

    fn store_association(&self, owner: &Account, alternate: &Association) {
        for slot in alternate.slots() {
            let _ = self.store.save_catalog_snapshot(
                owner.provider,
                Some(owner),
                self.region,
                &slot,
                alternate,
                self.generation,
            );
        }
    }

    fn remove_association(&self, owner: &Account, alternate: &Association) {
        for slot in alternate.slots() {
            let _ = self.store.remove_catalog_snapshot_if(
                owner,
                self.region,
                &slot,
                alternate,
                self.generation,
            );
        }
    }
}

fn aliases<'a>(
    address: &'a ObjectRef,
    canonical: &'a ObjectRef,
) -> impl Iterator<Item = &'a ObjectRef> {
    std::iter::once(address).chain((canonical != address).then_some(canonical))
}

fn slot(origin: &ObjectRef, profile: Option<&str>) -> String {
    format!(
        "catalog-identity:album:{}:equivalent:{}:{}",
        origin.id,
        origin.provider.as_str(),
        profile.unwrap_or_default()
    )
}
