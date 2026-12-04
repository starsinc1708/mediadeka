use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{Result, Store, StoreError};

pub(super) const MIGRATION: &str = "
    CREATE TABLE mini_player_geometry (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        payload TEXT NOT NULL
    ) STRICT;";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum MiniPlayerMode {
    #[default]
    Wide,
    Compact,
    Minimal,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct MiniPlayerGeometry {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) origin: Option<(f32, f32)>,
    pub(crate) display: Option<[u8; 16]>,
    #[serde(default)]
    pub(crate) mode: MiniPlayerMode,
    #[serde(default)]
    pub(crate) pinned: bool,
}

impl MiniPlayerGeometry {
    pub(crate) fn validate(self) -> Result<()> {
        if self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.
            && self.height > 0.
            && self
                .origin
                .is_none_or(|(x, y)| x.is_finite() && y.is_finite())
        {
            Ok(())
        } else {
            Err(StoreError::InvalidData)
        }
    }
}

impl Store {
    pub(crate) fn mini_player_geometry(&self) -> Result<Option<MiniPlayerGeometry>> {
        let payload: Option<String> = self
            .connect()?
            .query_row("SELECT payload FROM mini_player_geometry", [], |row| {
                row.get(0)
            })
            .optional()?;
        payload
            .map(|payload| {
                let geometry: MiniPlayerGeometry = serde_json::from_str(&payload)?;
                geometry.validate()?;
                Ok(geometry)
            })
            .transpose()
    }

    pub(super) fn set_mini_player_geometry_in(
        connection: &Connection,
        geometry: MiniPlayerGeometry,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO mini_player_geometry (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload",
            [serde_json::to_string(&geometry)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn mini_player_geometry_journal_reopens_with_latest_windowed_geometry() {
    use super::{LocalChange, LocalChangeState};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    assert_eq!(store.mini_player_geometry().unwrap(), None);

    let geometry = MiniPlayerGeometry {
        width: 410.5,
        height: 190.,
        origin: Some((-720., 42.)),
        display: Some([1; 16]),
        mode: MiniPlayerMode::Compact,
        pinned: true,
    };
    assert!(matches!(
        store.write_local_change(LocalChange::MiniPlayerGeometry(geometry)),
        Ok(LocalChangeState::Applied)
    ));
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.mini_player_geometry().unwrap(), Some(geometry));

    let legacy: MiniPlayerGeometry = serde_json::from_str(
        r#"{"width":410.5,"height":190.0,"origin":[-720.0,42.0],"display":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}"#,
    )
    .unwrap();
    assert_eq!(legacy.mode, MiniPlayerMode::Wide);
    assert!(!legacy.pinned);

    let size_only = MiniPlayerGeometry {
        origin: None,
        display: None,
        ..geometry
    };
    assert!(matches!(
        reopened.write_local_change(LocalChange::MiniPlayerGeometry(size_only)),
        Ok(LocalChangeState::Applied)
    ));
    let invalid = MiniPlayerGeometry {
        width: f32::NAN,
        ..geometry
    };
    assert!(matches!(
        store.write_local_change(LocalChange::MiniPlayerGeometry(invalid)),
        Err(StoreError::InvalidData)
    ));
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.mini_player_geometry().unwrap(), Some(size_only));
}
