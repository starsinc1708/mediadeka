use rusqlite::{Connection, OptionalExtension};

use crate::localization::Locale;

use super::{Result, Store};

pub(super) const MIGRATION: &str = "
    CREATE TABLE interface_language (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        language_tag TEXT NOT NULL CHECK (length(language_tag) > 0)
    ) STRICT;";

impl Store {
    pub(crate) fn interface_language(&self) -> Result<Locale> {
        let tag: Option<String> = self
            .connect()?
            .query_row("SELECT language_tag FROM interface_language", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(tag
            .as_deref()
            .and_then(Locale::from_code)
            .unwrap_or_default())
    }

    pub(super) fn set_interface_language_in(connection: &Connection, locale: Locale) -> Result<()> {
        connection.execute(
            "INSERT INTO interface_language (singleton, language_tag) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET language_tag = excluded.language_tag",
            [locale.code()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{LocalChange, LocalChangeState, MIGRATIONS, Startup};

    #[test]
    fn pre_language_guest_profile_migrates_and_keeps_its_choice_on_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let old_version = MIGRATIONS
            .iter()
            .position(|migration| migration.contains(&MIGRATION))
            .unwrap();
        let previous = Store::versioned_fixture(directory.path(), old_version).unwrap();
        assert!(previous.use_guest(|| Some(())).unwrap());
        let store = Store::open(directory.path()).unwrap();
        assert_eq!(store.interface_language().unwrap(), Locale::Russian);

        for locale in [Locale::English, Locale::Russian] {
            assert!(matches!(
                store.write_local_change(LocalChange::InterfaceLanguage(locale)),
                Ok(LocalChangeState::Applied)
            ));
            let reopened = Store::open(directory.path()).unwrap();
            assert_eq!(reopened.interface_language().unwrap(), locale);
            assert!(matches!(reopened.startup().unwrap(), Startup::Guest));
        }
    }

    #[test]
    fn unavailable_saved_locale_uses_base_without_overwriting_its_tag() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO interface_language (singleton, language_tag) VALUES (1, 'future')",
                [],
            )
            .unwrap();
        assert_eq!(store.interface_language().unwrap(), Locale::Russian);
        let tag: String = store
            .connect()
            .unwrap()
            .query_row("SELECT language_tag FROM interface_language", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(tag, "future");
    }
}
