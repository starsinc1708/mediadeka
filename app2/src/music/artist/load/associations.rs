use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};

use crate::{
    music::{ObjectRef, ScopedPage},
    providers::ProviderId,
    storage::Account,
};

use super::super::{IdentityEvidence, artist_reference};
use super::{OriginScope, Request};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Association {
    pub(super) object: ObjectRef,
    pub(super) profile: String,
    pub(super) evidence: IdentityEvidence,
}

impl Request<'_> {
    pub(super) fn known(
        &self,
        origin: &OriginScope<'_>,
        page: Option<&ScopedPage>,
        other: &Account,
    ) -> Option<Association> {
        let direct = |object: &ObjectRef| {
            self.association(
                object.provider,
                origin.account.as_ref(),
                other,
                &association_slot(object, other.provider),
            )
        };
        let current_scope = origin.account.is_some() || origin.profile.is_none();
        current_scope
            .then(|| {
                direct(origin.requested)
                    .or_else(|| page.and_then(|page| direct(&page.page.reference)))
            })
            .flatten()
            .or_else(|| {
                // A healthy account owns this cache entry. The lookup does not
                // expose cached data from an unavailable starting account.
                let slot = reverse_slot(origin.requested, origin.profile.as_deref());
                self.association(other.provider, Some(other), other, &slot)
            })
    }

    fn association(
        &self,
        provider: ProviderId,
        account: Option<&Account>,
        other: &Account,
        slot: &str,
    ) -> Option<Association> {
        let found: Association = self
            .store
            .music_snapshot(provider, account, self.region, slot)
            .ok()??;
        (found.object.provider == other.provider
            && artist_reference(&found.object)
            && found.profile == other.profile.id)
            .then_some(found)
    }

    pub(super) fn remember(
        &self,
        origin_scope: &OriginScope<'_>,
        origin: &ScopedPage,
        target: &ObjectRef,
        other: &ScopedPage,
        account: &Account,
        evidence: IdentityEvidence,
    ) {
        let right = Association {
            object: target.clone(),
            profile: account.profile.id.clone(),
            evidence,
        };
        self.remember_one(
            origin_scope.requested,
            origin_scope.account.as_ref(),
            &right,
        );
        let source = &origin.page.reference;
        if source != origin_scope.requested {
            self.remember_one(source, origin_scope.account.as_ref(), &right);
        }
        self.store_association(
            account.provider,
            Some(account),
            &reverse_slot(origin_scope.requested, origin_scope.profile.as_deref()),
            &right,
        );
        if source != origin_scope.requested {
            self.store_association(
                account.provider,
                Some(account),
                &reverse_slot(source, origin_scope.profile.as_deref()),
                &right,
            );
        }
        if let Some(origin_account) = &origin_scope.account {
            let left = Association {
                object: origin_scope.requested.clone(),
                profile: origin_account.profile.id.clone(),
                evidence,
            };
            self.remember_one(&other.page.reference, Some(account), &left);
            if target != &other.page.reference {
                self.remember_one(target, Some(account), &left);
            }
            self.store_association(
                origin_account.provider,
                Some(origin_account),
                &reverse_slot(target, Some(&account.profile.id)),
                &left,
            );
            if target != &other.page.reference {
                self.store_association(
                    origin_account.provider,
                    Some(origin_account),
                    &reverse_slot(&other.page.reference, Some(&account.profile.id)),
                    &left,
                );
            }
        }
    }

    fn remember_one(&self, source: &ObjectRef, account: Option<&Account>, related: &Association) {
        self.store_association(
            source.provider,
            account,
            &association_slot(source, related.object.provider),
            related,
        );
    }

    pub(super) fn store_association(
        &self,
        provider: ProviderId,
        account: Option<&Account>,
        slot: &str,
        related: &Association,
    ) {
        if !self.cancelled.load(Ordering::Relaxed) {
            let _ = self.store.save_catalog_snapshot(
                provider,
                account,
                self.region,
                slot,
                related,
                self.generation,
            );
        }
    }
}

fn association_slot(object: &ObjectRef, provider: ProviderId) -> String {
    format!(
        "catalog-identity:artist:{}:linked:{}",
        object.id,
        provider.as_str()
    )
}

pub(super) fn reverse_slot(object: &ObjectRef, profile: Option<&str>) -> String {
    format!(
        "catalog-identity:artist:{}:available:{}:{}",
        object.id,
        object.provider.as_str(),
        profile.unwrap_or_default()
    )
}
