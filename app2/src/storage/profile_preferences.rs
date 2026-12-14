use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension};

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "
    CREATE TABLE profile_preferences (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        display_name TEXT NOT NULL DEFAULT '' CHECK (length(display_name) <= 64),
        auto_refresh INTEGER NOT NULL DEFAULT 1 CHECK (auto_refresh IN (0, 1)),
        download_folder TEXT,
        download_mib_per_second INTEGER NOT NULL DEFAULT 0 CHECK (download_mib_per_second IN (0, 1, 4)),
        interface_size INTEGER NOT NULL DEFAULT 100 CHECK (interface_size IN (90, 100, 115))
    ) STRICT;";

#[derive(Clone, Debug)]
pub(crate) struct ProfilePreferences {
    pub(crate) display_name: String,
    pub(crate) auto_refresh: bool,
    pub(crate) download_folder: Option<PathBuf>,
    pub(crate) download_mib_per_second: u8,
    pub(crate) interface_size: u8,
}

impl Default for ProfilePreferences {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            auto_refresh: true,
            download_folder: None,
            download_mib_per_second: 0,
            interface_size: 100,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ProfilePreferenceChange {
    DisplayName(String),
    AutoRefresh(bool),
    DownloadFolder(Option<PathBuf>),
    DownloadSpeed(u8),
    InterfaceSize(u8),
}

pub(super) fn valid_name(name: &str) -> bool {
    name.trim() == name && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

impl Store {
    pub(crate) fn profile_preferences(&self) -> Result<ProfilePreferences> {
        Ok(Self::profile_preferences_in(&self.connect()?)?.unwrap_or_default())
    }

    pub(super) fn profile_preferences_in(
        connection: &Connection,
    ) -> Result<Option<ProfilePreferences>> {
        Ok(connection.query_row(
            "SELECT display_name, auto_refresh, download_folder, download_mib_per_second, interface_size FROM profile_preferences WHERE id = 1",
            [],
            |row| Ok(ProfilePreferences {
                display_name: row.get(0)?,
                auto_refresh: row.get(1)?,
                download_folder: row.get::<_, Option<String>>(2)?.map(PathBuf::from),
                download_mib_per_second: row.get(3)?,
                interface_size: row.get(4)?,
            }),
        ).optional()?)
    }

    pub(crate) fn save_profile_preference(&self, change: ProfilePreferenceChange) -> Result<()> {
        Self::save_profile_preference_in(&self.connect()?, change)
    }

    pub(super) fn save_profile_preference_in(
        connection: &Connection,
        change: ProfilePreferenceChange,
    ) -> Result<()> {
        let (column, value) = match change {
            ProfilePreferenceChange::DisplayName(name) if valid_name(&name) => {
                ("display_name", rusqlite::types::Value::Text(name))
            }
            ProfilePreferenceChange::AutoRefresh(enabled) => {
                ("auto_refresh", i64::from(enabled).into())
            }
            ProfilePreferenceChange::DownloadFolder(folder) => {
                let folder = folder
                    .map(|path| {
                        let path = path.canonicalize()?;
                        if !path.is_dir() {
                            return Err(StoreError::LocalChangeRejected);
                        }
                        path.to_str()
                            .map(str::to_owned)
                            .ok_or(StoreError::LocalChangeRejected)
                    })
                    .transpose()?;
                (
                    "download_folder",
                    folder.map_or(rusqlite::types::Value::Null, Into::into),
                )
            }
            ProfilePreferenceChange::DownloadSpeed(value @ (0 | 1 | 4)) => {
                ("download_mib_per_second", i64::from(value).into())
            }
            ProfilePreferenceChange::InterfaceSize(value @ (90 | 100 | 115)) => {
                ("interface_size", i64::from(value).into())
            }
            _ => return Err(StoreError::LocalChangeRejected),
        };
        connection.execute(
            &format!(
                "INSERT INTO profile_preferences (id, {column}) VALUES (1, ?1)
                ON CONFLICT(id) DO UPDATE SET {column} = excluded.{column}"
            ),
            [value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_checkpoint_profiles_get_defaults_and_edits_survive_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let old_version = super::super::MIGRATIONS.len() - 1;
        let legacy = Store::versioned_fixture(directory.path(), old_version).unwrap();
        Store::set_interface_language_in(
            &legacy.connect().unwrap(),
            crate::localization::Locale::English,
        )
        .unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert_eq!(
            store.interface_language().unwrap(),
            crate::localization::Locale::English,
        );
        let profile = store.profile_preferences().unwrap();
        assert!(profile.display_name.is_empty());
        assert!(profile.auto_refresh);
        assert!(profile.download_folder.is_none());
        assert_eq!(profile.download_mib_per_second, 0);
        assert_eq!(profile.interface_size, 100);

        store
            .save_profile_preference(ProfilePreferenceChange::DisplayName("Музыка".into()))
            .unwrap();
        store
            .save_profile_preference(ProfilePreferenceChange::AutoRefresh(false))
            .unwrap();
        store
            .save_profile_preference(ProfilePreferenceChange::DownloadSpeed(4))
            .unwrap();
        store
            .save_profile_preference(ProfilePreferenceChange::InterfaceSize(115))
            .unwrap();
        let reopened = Store::open(directory.path())
            .unwrap()
            .profile_preferences()
            .unwrap();
        assert_eq!(reopened.display_name, "Музыка");
        assert!(!reopened.auto_refresh);
        assert_eq!(reopened.download_mib_per_second, 4);
        assert_eq!(reopened.interface_size, 115);
    }
}
