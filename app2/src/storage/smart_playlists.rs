use crate::tr;

use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::{
    model::{ObjectKind, ObjectRef, normalized, parse_scoped_key, region},
    music::likes::LikeIdentity,
    playlist::Media,
    providers::ProviderId,
};

use super::{Result, Store, StoreError, playlist_name, provider_id};

pub(super) const MIGRATION: &str = "
    CREATE TABLE smart_playlist (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL CHECK (length(trim(name)) > 0),
        rules_version INTEGER NOT NULL CHECK (rules_version > 0),
        rules TEXT NOT NULL CHECK (json_valid(rules))
    ) STRICT;";

const RULES_VERSION: i64 = 1;
const ACTIVE_ACCOUNT: &str = "
    SELECT provider, profile_id
    FROM account_source JOIN account USING (provider, profile_id)
    WHERE NOT EXISTS (
        SELECT 1 FROM music_revoked
        WHERE provider = account.provider AND profile_id = account.profile_id
          AND credential_ref = account.credential_ref
    )";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct SmartPlaylistRules {
    pub source: SmartSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_profile: Option<String>,
    pub artist: Option<String>,
    pub history: SmartHistory,
    pub liked: SmartLike,
    #[serde(default)]
    pub offline_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_year: Option<u32>,
}

impl SmartPlaylistRules {
    pub(crate) fn source_available(&self, active_profiles: &HashMap<ProviderId, String>) -> bool {
        self.source_profile.as_ref().is_none_or(|profile| {
            matches!(self.source, SmartSource::Provider(provider)
                if valid_source_profile(profile) && active_profiles.get(&provider) == Some(profile))
        })
    }

    pub(crate) fn bound_source(&self) -> Option<(ProviderId, &str)> {
        let SmartSource::Provider(provider) = self.source else {
            return None;
        };
        self.source_profile
            .as_deref()
            .map(|profile| (provider, profile))
    }

    pub(crate) fn has_legacy_source(&self) -> bool {
        matches!(self.source, SmartSource::Provider(_)) && self.source_profile.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmartSource {
    #[default]
    Any,
    Local,
    Provider(ProviderId),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmartHistory {
    #[default]
    Any,
    PlayedWithin(SmartHistoryPeriod),
    NoRecordWithin(SmartHistoryPeriod),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmartHistoryPeriod {
    Days7,
    Days30,
    Days90,
}

impl SmartHistoryPeriod {
    pub(crate) fn seconds(self) -> i64 {
        let days = match self {
            Self::Days7 => 7,
            Self::Days30 => 30,
            Self::Days90 => 90,
        };
        days * 86_400
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SmartLike {
    #[default]
    Any,
    Liked,
    NotLiked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SmartPlaylist {
    pub id: i64,
    pub name: String,
    pub rules: SmartPlaylistRules,
}

pub(crate) fn valid_smart_release_year(year: u32) -> bool {
    (1000..=9999).contains(&year)
}

fn stored_rule(row: &Row<'_>) -> rusqlite::Result<(i64, String, i64, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

fn decode((id, name, version, rules): (i64, String, i64, String)) -> Result<SmartPlaylist> {
    if version != RULES_VERSION {
        return Err(StoreError::InvalidData);
    }
    Ok(SmartPlaylist {
        id,
        name,
        rules: serde_json::from_str(&rules)?,
    })
}

fn valid_source_profile(profile: &str) -> bool {
    !profile.trim().is_empty() && !profile.contains('\0')
}

fn validate(rules: &SmartPlaylistRules) -> Result<SmartPlaylistRules> {
    let mut rules = rules.clone();
    if rules.source_profile.as_ref().is_some_and(|profile| {
        !matches!(rules.source, SmartSource::Provider(_)) || !valid_source_profile(profile)
    }) {
        return Err(StoreError::InvalidData);
    }
    rules.artist = rules
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if rules
        .artist
        .as_deref()
        .is_some_and(|artist| normalized(artist).is_empty() || artist.contains('\0'))
    {
        return Err(StoreError::PlaylistInput(
            tr!("smart-playlist.artist-required").into(),
        ));
    }
    if let Some(year) = rules.release_year {
        if !valid_smart_release_year(year) {
            return Err(StoreError::PlaylistInput(
                tr!("smart-playlist.year-invalid").into(),
            ));
        }
        if rules.source == SmartSource::Local {
            return Err(StoreError::PlaylistInput(
                tr!("smart-playlist.year-local-unsupported").into(),
            ));
        }
    }
    Ok(rules)
}

impl Store {
    pub(crate) fn smart_playlists(&self) -> Result<Vec<SmartPlaylist>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT id, name, rules_version, rules FROM smart_playlist ORDER BY id DESC",
        )?;
        query
            .query_map([], stored_rule)?
            .map(|row| decode(row?))
            .collect()
    }

    pub(crate) fn smart_playlist(&self, id: i64) -> Result<Option<SmartPlaylist>> {
        self.connect()?
            .query_row(
                "SELECT id, name, rules_version, rules FROM smart_playlist WHERE id = ?1",
                [id],
                stored_rule,
            )
            .optional()?
            .map(decode)
            .transpose()
    }

    pub(crate) fn create_smart_playlist(
        &self,
        name: &str,
        rules: &SmartPlaylistRules,
    ) -> Result<SmartPlaylist> {
        let name = playlist_name(name)?.to_owned();
        let rules = validate(rules)?;
        let id = self.connect()?.query_row(
            "INSERT INTO smart_playlist (name, rules_version, rules) VALUES (?1, ?2, ?3)
             RETURNING id",
            params![name, RULES_VERSION, serde_json::to_string(&rules)?],
            |row| row.get(0),
        )?;
        Ok(SmartPlaylist { id, name, rules })
    }

    pub(crate) fn update_smart_playlist(
        &self,
        id: i64,
        name: &str,
        rules: &SmartPlaylistRules,
    ) -> Result<Option<SmartPlaylist>> {
        let name = playlist_name(name)?.to_owned();
        let rules = validate(rules)?;
        let updated = self.connect()?.execute(
            "UPDATE smart_playlist SET name = ?2, rules = ?3 WHERE id = ?1 AND rules_version = ?4",
            params![id, name, serde_json::to_string(&rules)?, RULES_VERSION],
        )?;
        Ok((updated != 0).then_some(SmartPlaylist { id, name, rules }))
    }

    pub(crate) fn delete_smart_playlist(&self, id: i64) -> Result<bool> {
        Ok(self
            .connect()?
            .execute("DELETE FROM smart_playlist WHERE id = ?1", [id])?
            != 0)
    }
}

#[derive(Default)]
pub(crate) struct SmartPlaylistFacts {
    pub active_profiles: HashMap<ProviderId, String>,
    pub local_likes: HashSet<LikeIdentity>,
    pub remote_likes: HashMap<LikeIdentity, bool>,
    pub latest_starts: HashMap<LikeIdentity, i64>,
    pub next_start: HashMap<LikeIdentity, i64>,
    pub release_years: HashMap<ProviderId, HashMap<ObjectRef, u32>>,
    pub now: i64,
}

impl SmartPlaylistFacts {
    pub(crate) fn read(store: &Store, rules: &SmartPlaylistRules) -> Result<Self> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| i64::try_from(time.as_secs()).unwrap_or(i64::MAX));
        Self::read_at(store, rules, now)
    }

    fn read_release_years(
        connection: &Connection,
        source: SmartSource,
    ) -> Result<HashMap<ProviderId, HashMap<ObjectRef, u32>>> {
        let mut query = connection.prepare(&format!(
            "SELECT provider, slot,
                    json_extract(CASE WHEN json_valid(payload) THEN payload END, '$.reference'),
                    json_extract(CASE WHEN json_valid(payload) THEN payload END, '$.year')
             FROM music_snapshot JOIN ({ACTIVE_ACCOUNT}) USING (provider, profile_id)
             WHERE region=?1 AND (slot GLOB 'track:*' OR slot GLOB 'album:*')
               AND CASE WHEN json_valid(payload) THEN
                   json_type(payload, '$.year') = 'integer'
                   AND json_type(payload, '$.reference') = 'object' END
               AND (?2 IS NULL OR provider=?2)"
        ))?;
        let provider = match source {
            SmartSource::Provider(provider) => Some(provider.as_str()),
            _ => None,
        };
        let mut rows = query.query(params![region(), provider])?;
        let mut years = HashMap::<_, HashMap<_, _>>::new();
        while let Some(row) = rows.next()? {
            let provider = provider_id(&row.get::<_, String>(0)?)?;
            let slot: String = row.get(1)?;
            let Some((kind, id)) = parse_scoped_key(&slot) else {
                continue;
            };
            let Ok(reference) = serde_json::from_str::<ObjectRef>(&row.get::<_, String>(2)?) else {
                continue;
            };
            let Ok(year) = u32::try_from(row.get::<_, i64>(3)?) else {
                continue;
            };
            if reference.provider == provider
                && reference.kind == kind
                && matches!(kind, ObjectKind::Track | ObjectKind::Album)
                && reference.id == id
                && reference.is_valid()
                && valid_smart_release_year(year)
            {
                years.entry(provider).or_default().insert(reference, year);
            }
        }
        Ok(years)
    }

    pub(crate) fn read_at(store: &Store, rules: &SmartPlaylistRules, now: i64) -> Result<Self> {
        let mut connection = store.connect()?;
        let transaction = connection.transaction()?;
        let mut facts = Self {
            now,
            ..Self::default()
        };
        let mut profiles = transaction.prepare(ACTIVE_ACCOUNT)?;
        let mut rows = profiles.query([])?;
        while let Some(row) = rows.next()? {
            let provider: String = row.get(0)?;
            facts
                .active_profiles
                .insert(provider_id(&provider)?, row.get(1)?);
        }
        if !rules.source_available(&facts.active_profiles) {
            return Ok(facts);
        }
        if let Some((provider, _)) = rules.bound_source() {
            facts
                .active_profiles
                .retain(|active, _| *active == provider);
        }
        if rules.release_year.is_some() && rules.source != SmartSource::Local {
            facts.release_years = Self::read_release_years(&transaction, rules.source)?;
        }
        if rules.liked != SmartLike::Any {
            let mut local = transaction.prepare("SELECT identity FROM liked_local_record")?;
            facts.local_likes = local
                .query_map([], |row| row.get::<_, String>(0))?
                .map(|row| Ok(serde_json::from_str(&row?)?))
                .collect::<Result<_>>()?;
            let mut legacy =
                transaction.prepare("SELECT track_id FROM favorite_track WHERE kind = 'local'")?;
            for id in legacy.query_map([], |row| row.get(0))? {
                facts.local_likes.insert(LikeIdentity {
                    provider: None,
                    profile: None,
                    id: id?,
                });
            }
            let mut remote = transaction.prepare(&format!(
                "SELECT provider, profile_id, track_id, payload IS NOT NULL
                 FROM liked_remote_change JOIN ({ACTIVE_ACCOUNT}) USING (provider, profile_id)
                 WHERE state = 1"
            ))?;
            let mut rows = remote.query([])?;
            while let Some(row) = rows.next()? {
                let provider = provider_id(&row.get::<_, String>(0)?)?;
                if !facts.active_profiles.contains_key(&provider) {
                    continue;
                }
                facts.remote_likes.insert(
                    LikeIdentity {
                        provider: Some(provider),
                        profile: Some(row.get(1)?),
                        id: row.get(2)?,
                    },
                    row.get(3)?,
                );
            }
        }
        if rules.history != SmartHistory::Any {
            for record in Store::read_listening_history(&transaction, 0)? {
                let Some(identity) = LikeIdentity::from_track(&record.key, &record.track) else {
                    continue;
                };
                if identity.provider.is_none()
                    && !matches!(record.track.media, Some(Media::File(_)))
                {
                    continue;
                }
                if record.started > now {
                    facts
                        .next_start
                        .entry(identity)
                        .and_modify(|started| *started = (*started).min(record.started))
                        .or_insert(record.started);
                } else {
                    facts
                        .latest_starts
                        .entry(identity)
                        .or_insert(record.started);
                }
            }
        }
        Ok(facts)
    }
}

#[cfg(test)]
mod tests;
