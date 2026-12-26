use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use super::{
    CatalogBinding, ObjectKind, ObjectRef, ScopedPage,
    identity::{
        IdentityScheme, VersionMarker, normalize_identity_value, page_identity_evidence,
        version_markers,
    },
    independent::{CatalogHit, CatalogSource},
    library::{Entry, EntryAction, Scope},
    likes::LikeIdentity,
};
use crate::{model::qualified_track_title, storage::Store};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum SearchGroup {
    Confirmed(usize),
    Native(&'static str, &'static str, String),
}

#[derive(Default)]
pub(crate) struct SearchGroups {
    native: HashMap<ObjectRef, usize>,
    choices: HashMap<LikeIdentity, usize>,
}

impl SearchGroups {
    pub(crate) fn load(kind: ObjectKind) -> Result<Self, crate::storage::StoreError> {
        let links = super::matching::MatchLinks::load(
            &Store::open_default()?,
            &crate::model::region(),
            kind,
        )?;
        Ok(Self::from_links(&links))
    }

    fn from_links(links: &super::matching::MatchLinks) -> Self {
        let members: Vec<_> = links
            .native
            .iter()
            .flat_map(|(a, b)| [a, b])
            .map(|object| (Some(object.clone()), None))
            .chain(
                links
                    .choices
                    .iter()
                    .flat_map(|(a, b)| [a, b])
                    .map(|id| (id.reference(), Some(id.clone()))),
            )
            .collect();
        let groups = links.groups(members.iter().cloned());
        let mut index = Self::default();
        for ((object, identity), group) in members.into_iter().zip(groups) {
            if let Some(object) = object.filter(|o| !o.provider.is_profile_scoped()) {
                index
                    .native
                    .insert(super::matching::native_key(object), group);
            }
            if let Some(id) = identity {
                index.choices.insert(id, group);
            }
        }
        index
    }

    pub(crate) fn entry(&self, entry: &Entry) -> Option<SearchGroup> {
        if let EntryAction::Track(key, track) = &entry.action
            && let Some(id) = LikeIdentity::from_track(key, track)
            && let Some(group) = self.choices.get(&id)
        {
            return Some(SearchGroup::Confirmed(*group));
        }
        self.object(entry.object()?)
    }

    pub(crate) fn object(&self, object: ObjectRef) -> Option<SearchGroup> {
        if object.provider.is_profile_scoped()
            || object.kind == ObjectKind::Playlist
            || !object.is_valid()
        {
            return None;
        }
        let object = super::matching::native_key(object);
        Some(match self.native.get(&object) {
            Some(group) => SearchGroup::Confirmed(*group),
            None => SearchGroup::Native(object.provider.as_str(), object.kind.path(), object.id),
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PublicEvidence {
    kind: ObjectKind,
    mbid: BTreeSet<String>,
    isrc: BTreeSet<String>,
    versions: BTreeSet<VersionMarker>,
    native: Vec<ObjectRef>,
    members: Vec<CatalogBinding>,
    local: Vec<LikeIdentity>,
    eligible: bool,
}

impl PublicEvidence {
    pub(crate) fn for_hits(hits: &[CatalogHit], region: &str, saved: &[Arc<Entry>]) -> Vec<Self> {
        if hits.is_empty() {
            return Vec::new();
        }
        Self::for_hits_in(Store::open_default().ok().as_ref(), hits, region, saved)
    }

    fn for_hits_in(
        store: Option<&Store>,
        hits: &[CatalogHit],
        region: &str,
        saved: &[Arc<Entry>],
    ) -> Vec<Self> {
        let mut evidence: Vec<_> = hits.iter().map(Self::from_hit).collect();
        let mut pending = Vec::new();
        for (i, hit) in hits
            .iter()
            .enumerate()
            .filter(|(i, _)| evidence[*i].eligible)
        {
            for link in std::iter::once(&hit.link).chain(&hit.sources) {
                if link.kind == hit.link.kind
                    && matches!(
                        CatalogSource::from_link(link),
                        Some(CatalogSource::ITunes | CatalogSource::Deezer)
                    )
                {
                    pending.push((i, link));
                }
            }
        }
        if pending.is_empty() {
            return evidence;
        }
        let locals: Vec<_> = saved
            .iter()
            .filter_map(|entry| match (&entry.key.0, &entry.action) {
                (Scope::Local, EntryAction::Track(key, track)) => {
                    LikeIdentity::from_track(key, track)
                        .filter(|id| id.provider.is_none() && id.profile.is_none())
                }
                _ => None,
            })
            .collect();
        let links: Vec<_> = pending.iter().map(|(_, l)| *l).collect();
        let Some(bindings) =
            store.and_then(|store| store.search_bindings(region, &links, &locals).ok())
        else {
            return evidence;
        };
        let mut owners: Vec<_> = hits.iter().map(|hit| hit.canonical.clone()).collect();
        for ((i, _), association) in pending.into_iter().zip(bindings) {
            let item = &mut evidence[i];
            if let Some(id) = association.canonical {
                if owners[i].as_ref().is_some_and(|existing| existing != &id) {
                    item.eligible = false;
                    continue;
                }
                owners[i] = Some(id);
            }
            item.native.extend(association.native);
            item.members.extend(association.members);
            item.local.extend(association.local);
        }
        evidence
    }

    fn from_hit(hit: &CatalogHit) -> Self {
        let scheme = match hit.link.kind {
            ObjectKind::Album => IdentityScheme::ReleaseMbid,
            ObjectKind::Artist => IdentityScheme::ArtistMbid,
            _ => IdentityScheme::RecordingMbid,
        };
        let claims = |scheme| {
            hit.identities
                .iter()
                .filter(|(s, _)| *s == scheme)
                .filter_map(|(_, v)| normalize_identity_value(scheme, v))
                .collect::<BTreeSet<_>>()
        };
        let mbid = claims(scheme);
        let versions = version_markers(&qualified_track_title(&hit.title, hit.edition.as_deref()));
        let group = hit
            .identities
            .iter()
            .any(|(s, _)| *s == IdentityScheme::ReleaseGroupMbid)
            && mbid.is_empty();
        let eligible = mbid.len() <= 1
            && !group
            && CatalogSource::from_link(&hit.link).is_some()
            && !hit
                .link
                .url
                .starts_with("https://musicbrainz.org/release-group/")
            && !(hit.link.platform == "discogs" && hit.link.id.starts_with("master:"));
        Self {
            kind: hit.link.kind,
            mbid,
            isrc: claims(IdentityScheme::Isrc),
            versions,
            native: Vec::new(),
            members: Vec::new(),
            local: Vec::new(),
            eligible,
        }
    }

    pub(crate) fn matches_entry(&self, entry: &Entry) -> bool {
        if !self.eligible {
            return false;
        }
        if self.kind != ObjectKind::Artist && self.versions != version_markers(&entry.title) {
            return false;
        }
        match &entry.action {
            EntryAction::Track(key, track) if self.kind == ObjectKind::Track => {
                let Some(identity) = LikeIdentity::from_track(key, track) else {
                    return false;
                };
                self.local.contains(&identity)
                    || identity
                        .reference()
                        .is_some_and(|o| self.matches_native(&o, identity.profile.as_deref()))
            }
            EntryAction::Object {
                object, profile, ..
            } => self.matches_native(object, Some(profile)),
            _ => false,
        }
    }

    pub(crate) fn matches_page(&self, candidate: &ScopedPage) -> bool {
        let page = &candidate.page;
        let object = &page.reference;
        let profile = candidate.profile.as_deref();
        if !self.eligible
            || self.kind != object.kind
            || !object.is_valid()
            || object.provider.is_profile_scoped() && profile.is_none_or(|s| s.trim().is_empty())
        {
            return false;
        }
        let title = qualified_track_title(&page.title, page.version.as_deref());
        if self.kind != ObjectKind::Artist && self.versions != version_markers(&title) {
            return false;
        }
        let ids = page_identity_evidence(page, profile);
        let mbids: BTreeSet<_> = ids
            .iter()
            .filter(|e| {
                matches!(
                    e.scheme,
                    IdentityScheme::ReleaseMbid | IdentityScheme::ArtistMbid
                )
            })
            .map(|e| e.value.clone())
            .collect();
        if mbids.len() > 1 || !self.mbid.is_empty() && !mbids.is_empty() && self.mbid != mbids {
            return false;
        }
        if self.kind == ObjectKind::Track
            && !self.isrc.is_empty()
            && let Some(isrc) = page
                .isrc
                .as_deref()
                .and_then(super::identity::normalize_isrc)
            && !self.isrc.contains(&isrc)
        {
            return false;
        }
        (!self.mbid.is_empty() && self.mbid == mbids) || self.matches_native(object, profile)
    }

    fn matches_native(&self, object: &ObjectRef, profile: Option<&str>) -> bool {
        if self.kind != object.kind {
            return false;
        }
        if !object.provider.is_profile_scoped() && self.native.contains(object) {
            return true;
        }
        if self.members.is_empty() {
            return false;
        }
        CatalogBinding::new(object.clone(), profile.map(str::to_owned), None).is_some_and(
            |binding| {
                self.members.iter().any(|member| {
                    member.object.provider == object.provider
                        && member.native_key() == binding.native_key()
                        && member.identity_scope() == binding.identity_scope()
                })
            },
        )
    }
}

#[cfg(test)]
mod tests;
