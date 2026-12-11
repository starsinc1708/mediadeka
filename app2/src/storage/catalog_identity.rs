use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{
    music::{
        CatalogBinding, CatalogEntity, CatalogId, ObjectKind, ObjectRef,
        catalog_identity::jellyfin_lookup_address, links::public_link,
    },
    providers::ProviderId,
};

use super::{Result, Store, StoreError, music::catalog_generation};

mod search;
#[cfg(test)]
mod tests;

pub(super) const MIGRATION: &str = "
    CREATE TABLE catalog_entity (
        ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
        id TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
        kind TEXT NOT NULL CHECK (kind IN ('artist', 'album')),
        redirect_to TEXT,
        CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
        CHECK (redirect_to IS NULL OR redirect_to <> id),
        UNIQUE (id, kind),
        FOREIGN KEY (redirect_to, kind) REFERENCES catalog_entity (id, kind)
    ) STRICT;
    CREATE INDEX catalog_entity_redirect ON catalog_entity (redirect_to);
    CREATE TABLE catalog_binding (
        binding_id INTEGER PRIMARY KEY,
        entity_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        provider TEXT NOT NULL,
        object_id TEXT NOT NULL,
        native_key TEXT NOT NULL,
        identity_scope TEXT NOT NULL,
        profile_scope TEXT NOT NULL,
        address TEXT,
        CHECK ((provider = 'jellyfin' AND profile_scope <> '' AND identity_scope = profile_scope)
            OR (provider <> 'jellyfin' AND identity_scope = '')),
        UNIQUE (kind, provider, native_key, identity_scope, profile_scope),
        FOREIGN KEY (entity_id, kind) REFERENCES catalog_entity (id, kind)
    ) STRICT;
    CREATE INDEX catalog_binding_entity ON catalog_binding (entity_id);
    CREATE TABLE catalog_address (
        address TEXT NOT NULL,
        binding_id INTEGER NOT NULL REFERENCES catalog_binding (binding_id) ON DELETE CASCADE,
        PRIMARY KEY (address, binding_id)
    ) STRICT;
    CREATE TABLE catalog_preference (
        entity_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog_entity (id),
        binding_id INTEGER NOT NULL REFERENCES catalog_binding (binding_id)
    ) STRICT;";

pub(super) const SCOPED_PROVIDER_MIGRATION: &str = "
    CREATE TABLE catalog_binding_scoped (
        binding_id INTEGER PRIMARY KEY,
        entity_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        provider TEXT NOT NULL,
        object_id TEXT NOT NULL,
        native_key TEXT NOT NULL,
        identity_scope TEXT NOT NULL,
        profile_scope TEXT NOT NULL,
        address TEXT,
        CHECK ((provider IN ('jellyfin', 'opensubsonic') AND profile_scope <> ''
                    AND identity_scope = profile_scope)
            OR (provider NOT IN ('jellyfin', 'opensubsonic') AND identity_scope = '')),
        UNIQUE (kind, provider, native_key, identity_scope, profile_scope),
        FOREIGN KEY (entity_id, kind) REFERENCES catalog_entity (id, kind)
    ) STRICT;
    CREATE TABLE catalog_address_scoped (
        address TEXT NOT NULL,
        binding_id INTEGER NOT NULL REFERENCES catalog_binding_scoped (binding_id) ON DELETE CASCADE,
        PRIMARY KEY (address, binding_id)
    ) STRICT;
    CREATE TABLE catalog_preference_scoped (
        entity_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog_entity (id),
        binding_id INTEGER NOT NULL REFERENCES catalog_binding_scoped (binding_id)
    ) STRICT;
    INSERT INTO catalog_binding_scoped SELECT * FROM catalog_binding;
    INSERT INTO catalog_address_scoped SELECT * FROM catalog_address;
    INSERT INTO catalog_preference_scoped SELECT * FROM catalog_preference;
    DROP TABLE catalog_preference;
    DROP TABLE catalog_address;
    DROP TABLE catalog_binding;
    ALTER TABLE catalog_binding_scoped RENAME TO catalog_binding;
    ALTER TABLE catalog_address_scoped RENAME TO catalog_address;
    ALTER TABLE catalog_preference_scoped RENAME TO catalog_preference;
    CREATE INDEX catalog_binding_entity ON catalog_binding (entity_id);";

impl Store {
    pub(crate) fn catalog_ids_for_public(
        &self,
        region: &str,
        links: &[crate::model::PublicLink],
    ) -> Result<Vec<Option<CatalogId>>> {
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let mut statement = tx.prepare_cached(
            "SELECT native_object FROM music_public_alias WHERE region=?1 AND platform=?2 AND kind=?3 AND object_id=?4"
        )?;
        let mut ids = Vec::with_capacity(links.len());
        for link in links {
            let payload: Option<String> = statement
                .query_row(
                    params![region, link.platform, link.kind.path(), link.id],
                    |r| r.get(0),
                )
                .optional()?;
            let binding = payload
                .and_then(|data| serde_json::from_str::<ObjectRef>(&data).ok())
                .filter(|object| object.kind == link.kind && !object.provider.is_profile_scoped())
                .and_then(|object| CatalogBinding::new(object, None, None));
            let id = match binding {
                Some(binding) => {
                    binding_owner(&tx, &binding)?.and_then(|(_, id)| CatalogId::parse(&id))
                }
                None => None,
            };
            ids.push(id);
        }
        Ok(ids)
    }

    pub(crate) fn resolve_catalog_binding(&self, binding: &CatalogBinding) -> Result<CatalogId> {
        let binding = binding.checked().ok_or(StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let entity = match binding_owner(&tx, &binding)? {
            Some((_, id)) => parse_id(&id)?,
            None => new_entity(&tx, binding.object.kind)?,
        };
        save_binding(&tx, &entity, &binding)?;
        tx.commit()?;
        Ok(entity)
    }

    pub(crate) fn get_catalog_binding(
        &self,
        binding: &CatalogBinding,
    ) -> Result<Option<CatalogId>> {
        let binding = binding.checked().ok_or(StoreError::InvalidData)?;
        binding_owner(&self.connect()?, &binding)?
            .map(|(_, id)| parse_id(&id))
            .transpose()
    }

    pub(crate) fn catalog_entity(&self, id: &CatalogId) -> Result<Option<CatalogEntity>> {
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        read_entity(&tx, id)
    }

    pub(crate) fn catalog_by_address(
        &self,
        address: &str,
        profile: Option<&str>,
    ) -> Result<Option<CatalogEntity>> {
        let (address, provider, profile) = if let Some(link) = public_link(address) {
            (link.url, link.platform, None)
        } else if let Some((address, profile)) =
            profile.and_then(|profile| jellyfin_lookup_address(address, profile))
        {
            (
                address,
                ProviderId::Jellyfin.as_str().to_owned(),
                Some(profile),
            )
        } else {
            return Ok(None);
        };
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let ids = {
            let mut statement = tx.prepare(
                "SELECT DISTINCT binding.entity_id
                 FROM catalog_address AS known
                 JOIN catalog_binding AS binding USING (binding_id)
                 WHERE known.address = ?1 AND binding.provider = ?2
                   AND (?3 IS NULL OR binding.profile_scope = ?3)
                 LIMIT 2",
            )?;
            statement
                .query_map(params![address, provider, profile], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        match ids.as_slice() {
            [id] => read_entity(&tx, &parse_id(id)?),
            _ => Ok(None),
        }
    }

    pub(crate) fn confirm_catalog_bindings(
        &self,
        bindings: &[CatalogBinding],
        expected_generation: i64,
    ) -> Result<Option<CatalogId>> {
        let bindings = bindings
            .iter()
            .map(|binding| binding.checked().ok_or(StoreError::InvalidData))
            .collect::<Result<Vec<_>>>()?;
        let Some(first) = bindings.first() else {
            return Ok(None);
        };
        let kind = first.object.kind;
        if bindings.iter().any(|binding| binding.object.kind != kind) {
            return Err(StoreError::InvalidData);
        }
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if catalog_generation(&tx)? != expected_generation {
            return Ok(None);
        }
        let mut owners = BTreeMap::new();
        for binding in &bindings {
            if let Some((ordinal, id)) = binding_owner(&tx, binding)? {
                owners.insert(ordinal, id);
            }
        }
        let canonical = match owners.pop_first() {
            Some((_, id)) => parse_id(&id)?,
            None => new_entity(&tx, kind)?,
        };
        for id in owners.into_values() {
            redirect_entity(&tx, &id, &canonical)?;
        }
        for binding in &bindings {
            save_binding(&tx, &canonical, binding)?;
        }
        tx.commit()?;
        Ok(Some(canonical))
    }

    #[cfg(test)]
    pub(crate) fn set_catalog_preference(
        &self,
        id: &CatalogId,
        binding: &CatalogBinding,
    ) -> Result<bool> {
        let binding = binding.checked().ok_or(StoreError::InvalidData)?;
        Ok(self.connect()?.execute(
            "INSERT INTO catalog_preference (entity_id, binding_id)
             SELECT entity_id, binding_id FROM catalog_binding
             WHERE entity_id = (SELECT coalesce(redirect_to, id) FROM catalog_entity WHERE id = ?1)
               AND kind = ?2 AND provider = ?3 AND native_key = ?4
               AND identity_scope = ?5 AND profile_scope = ?6
             ON CONFLICT (entity_id) DO UPDATE SET binding_id = excluded.binding_id",
            params![
                id.as_str(),
                binding.object.kind.path(),
                binding.object.provider.as_str(),
                binding.native_key().as_ref(),
                binding.identity_scope(),
                binding.access_scope(),
            ],
        )? == 1)
    }
}

fn parse_id(raw: &str) -> Result<CatalogId> {
    CatalogId::parse(raw).ok_or(StoreError::InvalidData)
}

fn new_entity(connection: &Connection, kind: ObjectKind) -> Result<CatalogId> {
    let id: String = connection.query_row(
        "INSERT INTO catalog_entity (kind) VALUES (?1) RETURNING id",
        [kind.path()],
        |row| row.get(0),
    )?;
    parse_id(&id)
}

fn binding_owner(
    connection: &Connection,
    binding: &CatalogBinding,
) -> Result<Option<(i64, String)>> {
    Ok(connection
        .query_row(
            "SELECT entity.ordinal, entity.id
             FROM catalog_binding AS binding JOIN catalog_entity AS entity ON binding.entity_id = entity.id
             WHERE binding.kind = ?1 AND provider = ?2 AND native_key = ?3 AND identity_scope = ?4
             ORDER BY entity.ordinal LIMIT 1",
            params![
                binding.object.kind.path(),
                binding.object.provider.as_str(),
                binding.native_key().as_ref(),
                binding.identity_scope(),
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn save_binding(
    connection: &Connection,
    entity: &CatalogId,
    binding: &CatalogBinding,
) -> Result<()> {
    connection.execute(
        "INSERT INTO catalog_binding
             (entity_id, kind, provider, object_id, native_key, identity_scope, profile_scope, address)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (kind, provider, native_key, identity_scope, profile_scope)
         DO UPDATE SET address = coalesce(catalog_binding.address, excluded.address)
         WHERE catalog_binding.address IS NULL AND excluded.address IS NOT NULL",
        params![
            entity.as_str(),
            binding.object.kind.path(),
            binding.object.provider.as_str(),
            binding.object.id,
            binding.native_key().as_ref(),
            binding.identity_scope(),
            binding.access_scope(),
            binding.address,
        ],
    )?;
    if let Some(address) = &binding.address {
        connection.execute(
            "INSERT OR IGNORE INTO catalog_address (address, binding_id)
             SELECT ?1, binding_id FROM catalog_binding
             WHERE kind = ?2 AND provider = ?3 AND native_key = ?4
               AND identity_scope = ?5 AND profile_scope = ?6",
            params![
                address,
                binding.object.kind.path(),
                binding.object.provider.as_str(),
                binding.native_key().as_ref(),
                binding.identity_scope(),
                binding.access_scope(),
            ],
        )?;
    }
    Ok(())
}

fn redirect_entity(connection: &Connection, previous: &str, canonical: &CatalogId) -> Result<()> {
    let canonical = canonical.as_str();
    connection.execute(
        "INSERT OR IGNORE INTO catalog_preference (entity_id, binding_id)
         SELECT ?1, binding_id FROM catalog_preference WHERE entity_id = ?2",
        [canonical, previous],
    )?;
    connection.execute(
        "DELETE FROM catalog_preference WHERE entity_id = ?1",
        [previous],
    )?;
    connection.execute(
        "UPDATE catalog_binding SET entity_id = ?1 WHERE entity_id = ?2",
        [canonical, previous],
    )?;
    connection.execute(
        "UPDATE catalog_entity SET redirect_to = ?1 WHERE id = ?2 OR redirect_to = ?2",
        [canonical, previous],
    )?;
    Ok(())
}

fn read_entity(connection: &Connection, requested: &CatalogId) -> Result<Option<CatalogEntity>> {
    let entity = connection
        .query_row(
            "SELECT id, kind FROM catalog_entity
             WHERE id = (SELECT coalesce(redirect_to, id) FROM catalog_entity WHERE id = ?1)",
            [requested.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((id, kind)) = entity else {
        return Ok(None);
    };
    let id = parse_id(&id)?;
    let kind = match kind.as_str() {
        "artist" => ObjectKind::Artist,
        "album" => ObjectKind::Album,
        _ => return Err(StoreError::InvalidData),
    };
    let mut statement = connection.prepare(
        "SELECT provider, object_id, profile_scope, address, preference.entity_id IS NOT NULL
         FROM catalog_binding AS binding
         LEFT JOIN catalog_preference AS preference
             ON preference.binding_id = binding.binding_id AND preference.entity_id = binding.entity_id
         WHERE binding.entity_id = ?1 ORDER BY provider, native_key, profile_scope",
    )?;
    let rows = statement.query_map([id.as_str()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, bool>(4)?,
        ))
    })?;
    let mut bindings = Vec::new();
    let mut preferred = None;
    for row in rows {
        let (provider, object, profile, address, selected) = row?;
        let provider = ProviderId::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == provider)
            .ok_or(StoreError::InvalidData)?;
        let object = ObjectRef::native(provider, kind, object).ok_or(StoreError::InvalidData)?;
        let binding =
            CatalogBinding::new(object, (!profile.is_empty()).then_some(profile), address)
                .ok_or(StoreError::InvalidData)?;
        if selected {
            preferred = Some(binding.clone());
        }
        bindings.push(binding);
    }
    Ok(Some(CatalogEntity {
        id,
        kind,
        bindings,
        preferred,
    }))
}
