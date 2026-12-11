use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};

use super::{Result, Store, binding_owner, parse_id, read_entity};
use crate::{
    model::PublicLink,
    music::{CatalogBinding, CatalogId, ObjectRef, likes::LikeIdentity},
};

#[derive(Default)]
pub(crate) struct SearchBindings {
    pub(crate) native: Option<ObjectRef>,
    pub(crate) canonical: Option<CatalogId>,
    pub(crate) members: Vec<CatalogBinding>,
    pub(crate) local: Vec<LikeIdentity>,
}

impl Store {
    pub(crate) fn search_bindings(
        &self,
        region: &str,
        links: &[&PublicLink],
        local: &[LikeIdentity],
    ) -> Result<Vec<SearchBindings>> {
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let mut alias_query = tx.prepare_cached(
            "SELECT native_object FROM music_public_alias WHERE region=?1 AND platform=?2 AND kind=?3 AND object_id=?4",
        )?;
        let mut result = Vec::with_capacity(links.len());
        let mut track_aliases = HashSet::new();
        let mut entities = HashMap::new();
        for link in links {
            let data: Option<String> = alias_query
                .query_row(
                    params![region, link.platform, link.kind.path(), link.id],
                    |r| r.get(0),
                )
                .optional()?;
            let native = data
                .and_then(|data| serde_json::from_str::<ObjectRef>(&data).ok())
                .filter(|object| {
                    object.kind == link.kind
                        && !object.provider.is_profile_scoped()
                        && object.is_valid()
                });
            let mut item = SearchBindings::default();
            if let Some(object) = &native {
                if let Some(binding) = CatalogBinding::new(object.clone(), None, None) {
                    if let Some((_, id)) = binding_owner(&tx, &binding)? {
                        let id = parse_id(&id)?;
                        if !entities.contains_key(&id)
                            && let Some(entity) = read_entity(&tx, &id)?
                        {
                            entities.insert(id.clone(), entity.bindings);
                        }
                        item.members = entities.get(&id).cloned().unwrap_or_default();
                        item.canonical = Some(id);
                    }
                } else if object.kind == crate::model::ObjectKind::Track {
                    track_aliases.insert(object.clone());
                }
            }
            item.native = native;
            result.push(item);
        }
        if !track_aliases.is_empty() && !local.is_empty() {
            let mut targets = HashMap::<ObjectRef, Vec<LikeIdentity>>::new();
            let mut query = tx.prepare_cached(
                "SELECT link.target FROM confirmed_track_link AS link
                    JOIN account_source AS active USING(provider,profile_id)
                    JOIN account USING(provider,profile_id)
                    WHERE link.source=?1
                    AND json_extract(link.target,'$.provider')=link.provider
                    AND json_extract(link.target,'$.profile')=link.profile_id
                    AND NOT EXISTS (SELECT 1 FROM music_revoked AS revoked
                        WHERE revoked.provider=link.provider AND revoked.profile_id=link.profile_id
                        AND revoked.credential_ref=account.credential_ref)",
            )?;
            for identity in local
                .iter()
                .filter(|id| id.provider.is_none() && id.profile.is_none())
            {
                let rows = query.query_map([serde_json::to_string(identity)?], |r| {
                    r.get::<_, String>(0)
                })?;
                for raw in rows {
                    let target: LikeIdentity = serde_json::from_str(&raw?)?;
                    if let Some(object) = target.provider.and_then(|provider| {
                        ObjectRef::native(provider, crate::model::ObjectKind::Track, target.id)
                    }) && track_aliases.contains(&object)
                    {
                        targets.entry(object).or_default().push(identity.clone());
                    }
                }
            }
            for item in &mut result {
                if let Some(list) = item.native.as_ref().and_then(|object| targets.get(object)) {
                    item.local.clone_from(list);
                }
            }
        }
        Ok(result)
    }
}
