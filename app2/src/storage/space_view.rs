use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "CREATE TABLE space_view (
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('all', 'local', 'profile')),
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    tab TEXT NOT NULL CHECK (tab IN ('tracks', 'albums', 'artists', 'playlists')),
    payload TEXT NOT NULL,
    CHECK ((scope_kind IN ('all', 'local') AND provider = '' AND profile_id = '') OR
           (scope_kind = 'profile' AND provider <> '' AND profile_id <> '')),
    PRIMARY KEY (scope_kind, provider, profile_id, tab)
) STRICT;";

pub(super) const SELECTION_MIGRATION: &str = "CREATE TABLE space_selection (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('all', 'local', 'profile')),
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    CHECK ((scope_kind IN ('all', 'local') AND provider = '' AND profile_id = '') OR
           (scope_kind = 'profile' AND provider <> '' AND profile_id <> ''))
) STRICT;";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SpaceKind {
    All,
    Local,
    Profile,
}

impl SpaceKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Local => "local",
            Self::Profile => "profile",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "local" => Some(Self::Local),
            "profile" => Some(Self::Profile),
            _ => None,
        }
    }
}

pub(super) fn valid_tab(tab: &str) -> bool {
    matches!(tab, "tracks" | "albums" | "artists" | "playlists")
}

pub(super) fn valid_key(kind: SpaceKind, provider: &str, profile_id: &str) -> bool {
    match kind {
        SpaceKind::All | SpaceKind::Local => provider.is_empty() && profile_id.is_empty(),
        SpaceKind::Profile => !provider.is_empty() && !profile_id.is_empty(),
    }
}

impl Store {
    pub(crate) fn space_view(
        &self,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
        tab: &str,
    ) -> Result<Option<String>> {
        if !valid_key(kind, provider, profile_id) || !valid_tab(tab) {
            return Ok(None);
        }
        Ok(self
            .connect()?
            .query_row(
                "SELECT payload FROM space_view
                 WHERE scope_kind = ?1 AND provider = ?2 AND profile_id = ?3 AND tab = ?4",
                params![kind.as_str(), provider, profile_id, tab],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(super) fn save_space_view_in(
        connection: &Connection,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
        tab: &str,
        payload: &str,
    ) -> Result<()> {
        if !valid_key(kind, provider, profile_id) || !valid_tab(tab) {
            return Err(StoreError::InvalidData);
        }
        connection.execute(
            "INSERT INTO space_view(scope_kind, provider, profile_id, tab, payload)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(scope_kind, provider, profile_id, tab)
             DO UPDATE SET payload = excluded.payload",
            params![kind.as_str(), provider, profile_id, tab, payload],
        )?;
        Ok(())
    }

    pub(super) fn delete_account_space_views_in(
        connection: &Connection,
        provider: &str,
        profile_id: &str,
    ) -> Result<()> {
        connection.execute(
            "DELETE FROM space_view
             WHERE scope_kind = 'profile' AND provider = ?1 AND profile_id = ?2",
            params![provider, profile_id],
        )?;
        Ok(())
    }

    pub(crate) fn space_selection(&self) -> Result<Option<(SpaceKind, String, String)>> {
        let row = self
            .connect()?
            .query_row(
                "SELECT scope_kind, provider, profile_id FROM space_selection WHERE id = 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(kind, provider, profile_id)| {
            SpaceKind::parse(&kind)
                .map(|kind| (kind, provider, profile_id))
                .ok_or(StoreError::InvalidData)
        })
        .transpose()
    }

    pub(crate) fn save_space_selection(
        &self,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
    ) -> Result<()> {
        if !valid_key(kind, provider, profile_id) {
            return Err(StoreError::InvalidData);
        }
        let connection = self.connect()?;
        let transaction = connection.unchecked_transaction()?;
        Self::save_space_selection_in(&transaction, kind, provider, profile_id)?;
        transaction.commit()?;
        Ok(())
    }

    pub(super) fn save_space_selection_in(
        connection: &Connection,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
    ) -> Result<()> {
        if !valid_key(kind, provider, profile_id) {
            return Err(StoreError::InvalidData);
        }
        connection.execute(
            "INSERT INTO space_selection(id, scope_kind, provider, profile_id)
             VALUES(1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE
             SET scope_kind = excluded.scope_kind,
                 provider = excluded.provider,
                 profile_id = excluded.profile_id",
            params![kind.as_str(), provider, profile_id],
        )?;
        Ok(())
    }

    pub(super) fn reset_space_selection_for_account_in(
        connection: &Connection,
        provider: &str,
        profile_id: &str,
    ) -> Result<()> {
        connection.execute(
            "UPDATE space_selection
             SET scope_kind = 'all', provider = '', profile_id = ''
             WHERE id = 1 AND scope_kind = 'profile'
               AND provider = ?1 AND profile_id = ?2",
            params![provider, profile_id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_views_round_trip_and_stay_isolated_by_key_and_tab() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let connection = store.connect().unwrap();
        let rows = [
            (SpaceKind::All, "", "", "tracks", r#"{"query":"all"}"#),
            (SpaceKind::Local, "", "", "tracks", r#"{"query":"local"}"#),
            (
                SpaceKind::Profile,
                "spotify",
                "first",
                "tracks",
                r#"{"query":"first"}"#,
            ),
            (
                SpaceKind::Profile,
                "spotify",
                "first",
                "albums",
                r#"{"query":"albums"}"#,
            ),
            (
                SpaceKind::Profile,
                "spotify",
                "second",
                "tracks",
                r#"{"query":"second"}"#,
            ),
        ];
        for (kind, provider, profile_id, tab, payload) in rows {
            Store::save_space_view_in(&connection, kind, provider, profile_id, tab, payload)
                .unwrap();
        }
        drop(connection);

        for (kind, provider, profile_id, tab, payload) in rows {
            assert_eq!(
                store.space_view(kind, provider, profile_id, tab).unwrap(),
                Some(payload.to_owned())
            );
        }
        assert_eq!(
            store
                .space_view(SpaceKind::Profile, "spotify", "second", "albums")
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .space_view(SpaceKind::Profile, "jellyfin", "first", "tracks")
                .unwrap(),
            None
        );
    }

    #[test]
    fn staged_space_views_apply_through_the_local_change_journal() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let state = store
            .write_local_change(super::super::LocalChange::SpaceView {
                kind: SpaceKind::Profile,
                provider: "jellyfin".into(),
                profile_id: "profile-1".into(),
                tab: "artists".into(),
                payload: r#"{"query":"saved"}"#.into(),
            })
            .unwrap();
        assert!(matches!(state, super::super::LocalChangeState::Applied));
        assert_eq!(
            store
                .space_view(SpaceKind::Profile, "jellyfin", "profile-1", "artists")
                .unwrap()
                .as_deref(),
            Some(r#"{"query":"saved"}"#)
        );
    }

    #[test]
    fn disconnecting_a_profile_removes_only_its_space_views() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let connection = store.connect().unwrap();
        for (kind, provider, profile_id) in [
            (SpaceKind::Profile, "jellyfin", "first"),
            (SpaceKind::Profile, "jellyfin", "second"),
            (SpaceKind::Local, "", ""),
            (SpaceKind::All, "", ""),
        ] {
            Store::save_space_view_in(&connection, kind, provider, profile_id, "tracks", "{}")
                .unwrap();
        }
        Store::delete_account_space_views_in(&connection, "jellyfin", "first").unwrap();
        drop(connection);

        assert_eq!(
            store
                .space_view(SpaceKind::Profile, "jellyfin", "first", "tracks")
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .space_view(SpaceKind::Profile, "jellyfin", "second", "tracks")
                .unwrap()
                .as_deref(),
            Some("{}")
        );
        assert_eq!(
            store
                .space_view(SpaceKind::Local, "", "", "tracks")
                .unwrap()
                .as_deref(),
            Some("{}")
        );
        assert_eq!(
            store
                .space_view(SpaceKind::All, "", "", "tracks")
                .unwrap()
                .as_deref(),
            Some("{}")
        );
    }

    #[test]
    fn invalid_keys_tabs_and_payloads_follow_the_stored_contract() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let connection = store.connect().unwrap();
        assert!(matches!(
            Store::save_space_view_in(&connection, SpaceKind::Profile, "", "first", "tracks", "{}"),
            Err(StoreError::InvalidData)
        ));
        assert!(matches!(
            Store::save_space_view_in(&connection, SpaceKind::All, "spotify", "", "tracks", "{}"),
            Err(StoreError::InvalidData)
        ));
        assert!(matches!(
            Store::save_space_view_in(&connection, SpaceKind::Local, "", "", "history", "{}"),
            Err(StoreError::InvalidData)
        ));
        Store::save_space_view_in(&connection, SpaceKind::Local, "", "", "tracks", "{not json")
            .unwrap();
        drop(connection);
        assert_eq!(
            store
                .space_view(SpaceKind::Local, "", "", "tracks")
                .unwrap()
                .as_deref(),
            Some("{not json")
        );
        assert_eq!(
            store
                .space_view(SpaceKind::Local, "", "", "history")
                .unwrap(),
            None
        );
    }

    #[test]
    fn space_selection_round_trips_as_a_single_row() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert_eq!(store.space_selection().unwrap(), None);

        store
            .save_space_selection(SpaceKind::Local, "", "")
            .unwrap();
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::Local, String::new(), String::new()))
        );

        store
            .save_space_selection(SpaceKind::Profile, "jellyfin", "first")
            .unwrap();
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::Profile, "jellyfin".into(), "first".into()))
        );
        let rows: i64 = store
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM space_selection", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);

        store.save_space_selection(SpaceKind::All, "", "").unwrap();
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::All, String::new(), String::new()))
        );
    }

    #[test]
    fn space_selection_rejects_keys_that_violate_the_check_rules() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert!(matches!(
            store.save_space_selection(SpaceKind::Profile, "", "first"),
            Err(StoreError::InvalidData)
        ));
        assert!(matches!(
            store.save_space_selection(SpaceKind::Local, "spotify", ""),
            Err(StoreError::InvalidData)
        ));
        let connection = store.connect().unwrap();
        assert!(matches!(
            Store::save_space_selection_in(&connection, SpaceKind::All, "", "profile"),
            Err(StoreError::InvalidData)
        ));
        drop(connection);
        assert_eq!(store.space_selection().unwrap(), None);
    }

    #[test]
    fn disconnecting_the_selected_profile_falls_back_to_all() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        store
            .save_space_selection(SpaceKind::Profile, "jellyfin", "first")
            .unwrap();
        let connection = store.connect().unwrap();
        Store::reset_space_selection_for_account_in(&connection, "jellyfin", "second").unwrap();
        drop(connection);
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::Profile, "jellyfin".into(), "first".into()))
        );

        let connection = store.connect().unwrap();
        Store::reset_space_selection_for_account_in(&connection, "jellyfin", "first").unwrap();
        drop(connection);
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::All, String::new(), String::new()))
        );

        store
            .save_space_selection(SpaceKind::Local, "", "")
            .unwrap();
        let connection = store.connect().unwrap();
        Store::reset_space_selection_for_account_in(&connection, "jellyfin", "first").unwrap();
        drop(connection);
        assert_eq!(
            store.space_selection().unwrap(),
            Some((SpaceKind::Local, String::new(), String::new()))
        );
    }
}
