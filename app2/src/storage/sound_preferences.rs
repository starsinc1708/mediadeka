use rusqlite::{Connection, OptionalExtension};

use crate::playback::SoundPreferences;

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "
    CREATE TABLE sound_preferences (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        payload TEXT NOT NULL
    ) STRICT;";

impl Store {
    pub(crate) fn sound_preferences(&self) -> Result<SoundPreferences> {
        let payload: Option<String> = self
            .connect()?
            .query_row("SELECT payload FROM sound_preferences", [], |row| {
                row.get(0)
            })
            .optional()?;
        let preferences: SoundPreferences = payload
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        preferences
            .validate()
            .map_err(|_| StoreError::InvalidData)?;
        Ok(preferences)
    }

    pub(super) fn set_sound_preferences_in(
        connection: &Connection,
        preferences: &SoundPreferences,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO sound_preferences (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload",
            [serde_json::to_string(preferences)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn sound_preferences_reopen_with_exact_device_assignments() {
    use crate::{
        playback::{EqBand, EqPreset, SourcePriority},
        providers::ProviderId,
        storage::LocalChange,
    };

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert_eq!(
        store.sound_preferences().unwrap(),
        SoundPreferences::default()
    );

    let mut preferences = SoundPreferences::default();
    preferences.transitions.crossfade_secs = 3;
    preferences.prefer_uncensored = true;
    preferences.playback.order.swap(0, 1);
    preferences.playback.fallback = false;
    preferences.playback.prefetch_count = 1;
    preferences.source_priority = SourcePriority::PreferProvider(ProviderId::YandexMusic);
    let mut bands = EqBand::default_bands();
    bands[0].gain_db = 6.0;
    preferences.equalizer.presets.insert(
        "Наушники".into(),
        EqPreset {
            preamp_db: -1.5,
            bands,
        },
    );
    preferences
        .equalizer
        .outputs
        .insert("pulse/lab".into(), "Наушники".into());
    store
        .write_local_change(LocalChange::SoundPreferences(preferences.clone()))
        .unwrap();

    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.sound_preferences().unwrap(), preferences);
    preferences
        .equalizer
        .outputs
        .insert("auto".into(), "Удалённый пресет".into());
    assert!(matches!(
        reopened.write_local_change(LocalChange::SoundPreferences(preferences)),
        Err(StoreError::InvalidData)
    ));
    assert_eq!(
        reopened
            .sound_preferences()
            .unwrap()
            .equalizer
            .preset_for("pulse/lab"),
        Some("Наушники")
    );
    assert_eq!(
        reopened
            .sound_preferences()
            .unwrap()
            .equalizer
            .preset_for("auto"),
        None
    );
}

#[cfg(test)]
#[test]
fn legacy_sound_preferences_default_to_regular_playback() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO sound_preferences (singleton, payload) VALUES (1, ?1)",
            [r#"{"transitions":{"crossfade_secs":3}}"#],
        )
        .unwrap();

    let preferences = store.sound_preferences().unwrap();
    assert!(!preferences.prefer_uncensored);
    assert_eq!(
        preferences.source_priority,
        crate::playback::SourcePriority::Automatic
    );
    assert_eq!(preferences.transitions.crossfade_secs, 3);
    let legacy: SoundPreferences =
        serde_json::from_str(r#"{"prefer_internal_audio":true}"#).unwrap();
    assert_eq!(
        legacy.source_priority,
        crate::playback::SourcePriority::PreferInternal
    );
}
