use std::path::Path;

use rusqlite::{OptionalExtension, TransactionBehavior};

use super::registry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum QualityPreference {
    Ask,
    #[default]
    Maximum,
    Lossless,
    SpaceSaver,
}

impl QualityPreference {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Maximum => "maximum",
            Self::Lossless => "lossless",
            Self::SpaceSaver => "space-saver",
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "ask" => Ok(Self::Ask),
            "maximum" => Ok(Self::Maximum),
            "lossless" => Ok(Self::Lossless),
            "space-saver" => Ok(Self::SpaceSaver),
            _ => Err("Unrecognized acquisition quality preference".into()),
        }
    }
}

pub(crate) fn load_quality_preference(profile_dir: &Path) -> Result<QualityPreference, String> {
    let Some(db) = registry::connect(profile_dir, false)? else {
        return Ok(QualityPreference::default());
    };
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='acquisition_preferences')",
        [], |row| row.get::<_, bool>(0),
    ).map_err(error)? {
        return Ok(QualityPreference::default());
    }
    let value = db
        .query_row(
            "SELECT quality FROM acquisition_preferences WHERE id = 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(error)?;
    value
        .as_deref()
        .map(QualityPreference::parse)
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(crate) fn save_quality_preference(
    profile_dir: &Path,
    value: QualityPreference,
) -> Result<(), String> {
    let mut db = registry::connect(profile_dir, true)?
        .ok_or("Cannot create the acquisition preferences registry")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS acquisition_preferences(
            id INTEGER PRIMARY KEY CHECK(id = 1),
            quality TEXT NOT NULL CHECK(quality IN ('ask', 'maximum', 'lossless', 'space-saver'))
         ) STRICT;",
    )
    .map_err(error)?;
    tx.execute(
        "INSERT INTO acquisition_preferences(id,quality) VALUES (1,?1)
         ON CONFLICT(id) DO UPDATE SET quality = excluded.quality",
        [value.as_str()],
    )
    .map_err(error)?;
    tx.commit().map_err(error)
}

fn error(err: rusqlite::Error) -> String {
    format!("Cannot access acquisition preferences: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_survives_reopen_in_only_the_selected_profile() {
        let owner = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert_eq!(
            load_quality_preference(owner.path()).unwrap(),
            QualityPreference::Maximum
        );
        assert!(registry::connect(owner.path(), false).unwrap().is_none());
        for choice in [
            QualityPreference::Lossless,
            QualityPreference::Maximum,
            QualityPreference::SpaceSaver,
            QualityPreference::Ask,
        ] {
            save_quality_preference(owner.path(), choice).unwrap();
            assert_eq!(load_quality_preference(owner.path()).unwrap(), choice);
            assert_eq!(
                load_quality_preference(other.path()).unwrap(),
                QualityPreference::Maximum
            );
        }
    }
}
