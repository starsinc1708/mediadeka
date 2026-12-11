use std::collections::HashSet;

use rusqlite::params;

use crate::music::{likes::LikeIdentity, recommendations::Reaction};

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "CREATE TABLE recommendation_reaction (
        ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
        identity TEXT NOT NULL UNIQUE,
        reaction TEXT NOT NULL CHECK (reaction IN ('more', 'hide'))
    ) STRICT;";

pub(super) const ARTIST_MIGRATION: &str = "ALTER TABLE recommendation_reaction
    ADD COLUMN artist TEXT CHECK (artist IS NULL OR (reaction = 'more' AND length(artist) > 0));";

pub(super) const HIDDEN_RECOMMENDATIONS_MIGRATION: &str =
    "ALTER TABLE recommendation_reaction ADD COLUMN track_title TEXT
         CHECK (track_title IS NULL OR (reaction = 'hide' AND length(track_title) > 0));
     ALTER TABLE recommendation_reaction ADD COLUMN track_artist TEXT
         CHECK (track_artist IS NULL OR (reaction = 'hide' AND length(track_artist) > 0));
     CREATE INDEX recommendation_hidden_order ON recommendation_reaction(ordinal)
         WHERE reaction = 'hide';
     CREATE VIEW visible_hidden_recommendation AS
        SELECT ordinal, COALESCE(track_title, json_extract(identity, '$.id')) AS title,
               track_artist AS artist
        FROM recommendation_reaction
        WHERE reaction = 'hide'
          AND (json_extract(identity, '$.profile') IS NULL OR EXISTS (
              SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
              WHERE account.provider = json_extract(identity, '$.provider')
                AND account.profile_id = json_extract(identity, '$.profile')
                AND NOT EXISTS (
                    SELECT 1 FROM music_revoked
                    WHERE provider = account.provider AND profile_id = account.profile_id
                      AND credential_ref = account.credential_ref
                )
          ));";

pub(crate) const HIDDEN_RECOMMENDATIONS_PAGE_SIZE: usize = 40;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HiddenRecommendation {
    pub ordinal: i64,
    pub title: String,
    pub artist: Option<String>,
}

impl Store {
    pub(crate) fn write_recommendation_reaction(
        &self,
        identity: &LikeIdentity,
        reaction: Reaction,
        artist: Option<&str>,
        hidden_track: Option<(&str, &str)>,
    ) -> Result<()> {
        let value = match reaction {
            Reaction::MoreLikeThis => "more",
            Reaction::Hide => "hide",
        };
        // Each known identity keeps only its latest action. A new ordinal also
        // preserves write order if different identities are later linked.
        let changed = self.connect()?.execute(
            "INSERT OR REPLACE INTO recommendation_reaction
                (identity, reaction, artist, track_title, track_artist)
             SELECT ?1, ?2, ?3, ?4, ?5
             WHERE ?2 <> 'hide' OR ?7 IS NULL OR EXISTS (
                 SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
                 WHERE account.provider = ?6 AND account.profile_id = ?7
                   AND NOT EXISTS (
                     SELECT 1 FROM music_revoked
                     WHERE provider = ?6 AND profile_id = ?7
                       AND credential_ref = account.credential_ref
                   )
             )",
            params![
                serde_json::to_string(identity)?,
                value,
                artist,
                hidden_track
                    .map(|(title, _)| title)
                    .filter(|title| !title.is_empty()),
                hidden_track
                    .map(|(_, artist)| artist)
                    .filter(|artist| !artist.is_empty()),
                identity.provider.map(|provider| provider.as_str()),
                identity.profile,
            ],
        )?;
        if changed == 0 {
            return Err(StoreError::InvalidData);
        }
        Ok(())
    }

    pub(crate) fn hidden_recommendations(
        &self,
        before: Option<i64>,
    ) -> Result<Vec<HiddenRecommendation>> {
        let upper = before.map_or(i64::MAX, |ordinal| ordinal.saturating_sub(1));
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT ordinal, title, artist FROM visible_hidden_recommendation
             WHERE ordinal <= ?1 ORDER BY ordinal DESC LIMIT ?2",
        )?;
        let rows = query.query_map(
            params![upper, HIDDEN_RECOMMENDATIONS_PAGE_SIZE as i64],
            |row| {
                Ok(HiddenRecommendation {
                    ordinal: row.get(0)?,
                    title: row.get(1)?,
                    artist: row.get(2)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn remove_hidden_recommendation(&self, ordinal: i64) -> Result<bool> {
        Ok(self.connect()?.execute(
            "DELETE FROM recommendation_reaction WHERE ordinal IN (
                 SELECT ordinal FROM visible_hidden_recommendation WHERE ordinal = ?1
             )",
            [ordinal],
        )? != 0)
    }

    pub(crate) fn locally_hidden_recording_ids(&self) -> Result<HashSet<String>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT json_extract(identity, '$.id') FROM recommendation_reaction
             WHERE reaction = 'hide'
               AND json_extract(identity, '$.provider') IS NULL
               AND json_extract(identity, '$.profile') IS NULL
               AND json_type(identity, '$.id') = 'text'",
        )?;
        Ok(query
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn recommendation_reactions(
        &self,
    ) -> Result<Vec<(LikeIdentity, Reaction, Option<String>)>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT identity, reaction, artist FROM recommendation_reaction ORDER BY ordinal",
        )?;
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                ))
            })?
            .map(|row| {
                let (identity, value, artist) = row?;
                let reaction = match value.as_str() {
                    "more" => Reaction::MoreLikeThis,
                    "hide" => Reaction::Hide,
                    _ => return Err(StoreError::InvalidData),
                };
                Ok((serde_json::from_str(&identity)?, reaction, artist))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MIGRATIONS;

    #[test]
    fn hidden_recommendations_scope_paging_and_stale_undo_preserve_current_reactions() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let identity = LikeIdentity {
            provider: Some(crate::providers::ProviderId::YandexMusic),
            profile: Some("first-profile".into()),
            id: "123".into(),
        };
        assert!(matches!(
            store.write_recommendation_reaction(
                &identity,
                Reaction::Hide,
                None,
                Some(("Stale", "Artist")),
            ),
            Err(StoreError::InvalidData)
        ));
        assert!(store.hidden_recommendations(None).unwrap().is_empty());
        let connection = store.connect().unwrap();
        connection
            .execute_batch(
                r#"INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
                 VALUES ('yandex-music', 'first-profile', 'Fixture',
                         '{"home":true,"profile_selection":false,"device_code":true}', 'fixture-reference');
                 INSERT INTO account_source (provider, profile_id)
                 VALUES ('yandex-music', 'first-profile');"#,
            )
            .unwrap();
        store
            .write_recommendation_reaction(
                &identity,
                Reaction::Hide,
                None,
                Some(("Track", "Artist")),
            )
            .unwrap();
        let row = store.hidden_recommendations(None).unwrap().pop().unwrap();
        assert_eq!(row.title, "Track");
        assert_eq!(row.artist.as_deref(), Some("Artist"));
        assert!(
            store
                .hidden_recommendations(Some(row.ordinal))
                .unwrap()
                .is_empty()
        );
        store
            .write_recommendation_reaction(&identity, Reaction::Hide, None, Some(("New hide", "")))
            .unwrap();
        assert!(!store.remove_hidden_recommendation(row.ordinal).unwrap());
        let current = store.hidden_recommendations(None).unwrap().pop().unwrap();
        assert_eq!(current.title, "New hide");
        assert_eq!(current.artist, None);
        let account = store
            .account(crate::providers::ProviderId::YandexMusic, "first-profile")
            .unwrap()
            .unwrap();
        assert!(store.forget_music_account(&account).unwrap());
        assert!(matches!(
            store.write_recommendation_reaction(
                &identity,
                Reaction::Hide,
                None,
                Some(("After revoke", "Artist")),
            ),
            Err(StoreError::InvalidData)
        ));
        assert!(!store.remove_hidden_recommendation(current.ordinal).unwrap());
        assert!(store.hidden_recommendations(None).unwrap().is_empty());
        connection
            .execute(
                "DELETE FROM account_source WHERE provider = 'yandex-music'",
                [],
            )
            .unwrap();
        assert!(!store.remove_hidden_recommendation(current.ordinal).unwrap());
        assert!(store.hidden_recommendations(None).unwrap().is_empty());
        assert_eq!(store.recommendation_reactions().unwrap().len(), 1);
    }

    #[test]
    fn legacy_hidden_recommendation_can_be_removed_without_touching_more_like_this() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let legacy = LikeIdentity {
            provider: None,
            profile: None,
            id: "legacy-id".into(),
        };
        let preferred = LikeIdentity {
            id: "preferred".into(),
            ..legacy.clone()
        };
        store
            .write_recommendation_reaction(&legacy, Reaction::Hide, None, None)
            .unwrap();
        store
            .write_recommendation_reaction(&preferred, Reaction::MoreLikeThis, Some("credit"), None)
            .unwrap();
        let rows = store.hidden_recommendations(None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "legacy-id");
        assert!(store.remove_hidden_recommendation(rows[0].ordinal).unwrap());
        assert_eq!(
            store.recommendation_reactions().unwrap(),
            [(preferred, Reaction::MoreLikeThis, Some("credit".into()))]
        );
    }

    #[test]
    fn adding_the_artist_credit_preserves_an_existing_reaction() {
        let directory = tempfile::tempdir().unwrap();
        let previous = MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&ARTIST_MIGRATION))
            .unwrap();
        let store = Store::versioned_fixture(directory.path(), previous).unwrap();
        let identity = LikeIdentity {
            provider: None,
            profile: None,
            id: "saved-recording".into(),
        };
        let connection = store.connect().unwrap();
        connection
            .execute(
                "INSERT INTO recommendation_reaction (identity, reaction) VALUES (?1, 'more')",
                [serde_json::to_string(&identity).unwrap()],
            )
            .unwrap();
        drop(connection);
        drop(store);

        let reopened = Store::open(directory.path()).unwrap();
        assert_eq!(
            reopened.recommendation_reactions().unwrap(),
            [(identity, Reaction::MoreLikeThis, None)]
        );
    }
}
