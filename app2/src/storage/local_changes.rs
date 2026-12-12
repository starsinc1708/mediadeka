use std::{thread, time::Duration};

use rusqlite::{Connection, ErrorCode, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{
    appearance::{
        GlassPalette, LyricsTypography, PlaylistColumnWidths, TrackColumnVisibility, TrackDensity,
    },
    integrations::Preferences,
    localization::Locale,
    model::ProviderId,
    playback::SoundPreferences,
    visual::{AudioResponse, VisualFlags, VisualSettings},
};

use super::{
    CollectionDisplay, CollectionDisplayChange, CollectionKind, MiniPlayerGeometry, NewPin,
    PanelChange, PinId, Result, SpaceKind, Store, StoreError,
};

pub(super) const MIGRATION: &str = "CREATE TABLE local_change (
    id INTEGER PRIMARY KEY,
    payload TEXT NOT NULL
) STRICT;";

pub(super) const QUARANTINE_MIGRATION: &str = "CREATE TABLE invalid_local_change (
    id INTEGER PRIMARY KEY,
    payload TEXT NOT NULL,
    reason TEXT NOT NULL
) STRICT;";

pub(crate) struct LocalChangeReceipt(String);

pub(crate) enum LocalChangeState {
    Applied,
    Pending(LocalChangeReceipt),
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", tag = "change", content = "value")]
pub(crate) enum LocalChange {
    Pin(NewPin),
    Unpin(PinId),
    MovePin(PinId, bool),
    MovePinTo(PinId, i64),
    Panel(PanelChange),
    Collection(CollectionKind, CollectionDisplayChange),
    WorkspaceRoute(String),
    Palette(GlassPalette),
    Visual(VisualSettings, GlassPalette),
    LyricsTypography(LyricsTypography),
    InterfaceLanguage(Locale),
    TrackDensity(TrackDensity),
    TrackColumns(u8),
    PlaylistColumnWidths(PlaylistColumnWidths),
    LikeDefaults(Vec<Option<ProviderId>>),
    SoundDownload(ProviderId, bool),
    ListeningPreferences(Preferences),
    SoundPreferences(SoundPreferences),
    MiniPlayerGeometry(MiniPlayerGeometry),
    SpaceView {
        kind: SpaceKind,
        provider: String,
        profile_id: String,
        tab: String,
        payload: String,
    },
}

impl LocalChange {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Pin(pin) => super::pins::validate(pin),
            Self::Panel(PanelChange {
                width_dip: Some(0), ..
            }) => Err(StoreError::InvalidData),
            Self::Collection(_, CollectionDisplayChange::CardEdge(edge))
                if !(CollectionDisplay::MIN_CARD_EDGE..=CollectionDisplay::MAX_CARD_EDGE)
                    .contains(edge) =>
            {
                Err(StoreError::InvalidData)
            }
            Self::TrackColumns(bits) if TrackColumnVisibility::parse(*bits).is_none() => {
                Err(StoreError::InvalidData)
            }
            Self::PlaylistColumnWidths(widths) if !widths.is_valid() => {
                Err(StoreError::InvalidData)
            }
            Self::LikeDefaults(defaults)
                if defaults.is_empty()
                    || defaults
                        .iter()
                        .enumerate()
                        .any(|(index, provider)| defaults[..index].contains(provider)) =>
            {
                Err(StoreError::InvalidData)
            }
            Self::SoundPreferences(preferences) => {
                preferences.validate().map_err(|_| StoreError::InvalidData)
            }
            Self::MiniPlayerGeometry(geometry) => geometry.validate(),
            Self::ListeningPreferences(preferences) => preferences
                .clone()
                .validate()
                .map_err(|_| StoreError::InvalidData),
            Self::SpaceView {
                kind,
                provider,
                profile_id,
                tab,
                ..
            } => {
                if !super::space_view::valid_key(*kind, provider, profile_id)
                    || !super::space_view::valid_tab(tab)
                {
                    return Err(StoreError::InvalidData);
                }
                Ok(())
            }
            Self::Visual(visual, _)
                if !visual.intensity.is_finite()
                    || !visual.speed.is_finite()
                    || visual.effects.bits() > VisualFlags::ALL.bits()
                    || AudioResponse::from_stored(
                        visual.audio.enabled,
                        visual.audio.profile,
                        visual.audio.sensitivity(),
                        visual.audio.channels(),
                    )
                    .is_none() =>
            {
                Err(StoreError::InvalidData)
            }
            _ => Ok(()),
        }
    }

    fn apply(self, connection: &Connection) -> Result<()> {
        match self {
            Self::Pin(pin) => {
                if pin.id.provider.is_none()
                    && !connection.query_row(
                        "SELECT EXISTS(SELECT 1 FROM local_playlist WHERE id = ?1)",
                        [&pin.id.object_id],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Ok(());
                }
                Store::pin_object_in(connection, &pin)?;
            }
            Self::Unpin(id) => {
                Store::unpin_object_in(connection, &id)?;
            }
            Self::MovePin(id, up) => {
                Store::move_pin_in(connection, &id, up)?;
            }
            Self::MovePinTo(id, position) => {
                Store::move_pin_to_in(connection, &id, position)?;
            }
            Self::Panel(change) => {
                Store::save_panel_change_in(connection, change, change.width_dip.is_some())?;
            }
            Self::Collection(kind, change) => {
                Store::save_collection_display_in(connection, kind, change)?;
            }
            Self::WorkspaceRoute(route) => Store::save_workspace_route_in(connection, &route)?,
            Self::Palette(palette) => Store::save_glass_palette_in(connection, palette)?,
            Self::Visual(visual, initial_palette) => {
                Store::save_visual_in(connection, visual, initial_palette)?
            }
            Self::LyricsTypography(typography) => {
                Store::save_lyrics_typography_in(connection, typography)?
            }
            Self::InterfaceLanguage(locale) => {
                Store::set_interface_language_in(connection, locale)?
            }
            Self::TrackDensity(density) => Store::save_track_density_in(connection, density)?,
            Self::PlaylistColumnWidths(widths) => {
                Store::save_playlist_column_widths_in(connection, widths)?;
            }
            Self::TrackColumns(bits) => Store::save_track_columns_in(
                connection,
                TrackColumnVisibility::parse(bits).ok_or(StoreError::InvalidData)?,
            )?,
            Self::LikeDefaults(defaults) => Store::set_like_defaults_in(connection, &defaults)?,
            Self::SoundDownload(provider, enabled) => {
                Store::set_sound_download_enabled_in(connection, provider, enabled)?
            }
            Self::SoundPreferences(preferences) => {
                Store::set_sound_preferences_in(connection, &preferences)?
            }
            Self::MiniPlayerGeometry(geometry) => {
                Store::set_mini_player_geometry_in(connection, geometry)?
            }
            Self::ListeningPreferences(preferences) => {
                Store::set_listening_preferences_in(connection, &preferences)?
            }
            Self::SpaceView {
                kind,
                provider,
                profile_id,
                tab,
                payload,
            } => {
                Store::save_space_view_in(connection, kind, &provider, &profile_id, &tab, &payload)?
            }
        }
        Ok(())
    }
}

impl Store {
    pub(crate) fn write_local_change(&self, change: LocalChange) -> Result<LocalChangeState> {
        let mut connection = self.connect()?;
        let receipt = stage(&connection, &change)?;
        resolve(&mut connection, receipt)
    }

    pub(crate) fn resume_local_change(
        &self,
        receipt: LocalChangeReceipt,
    ) -> Result<LocalChangeState> {
        match self.connect() {
            Ok(mut connection) => resolve(&mut connection, receipt),
            Err(error) => {
                eprintln!("Не удалось открыть журнал Mediadeka: {error}");
                Ok(LocalChangeState::Pending(receipt))
            }
        }
    }

    pub(super) fn recover_local_changes(&self) -> Result<()> {
        let mut connection = self.connect()?;
        if connection.query_row("SELECT EXISTS(SELECT 1 FROM local_change)", [], |row| {
            row.get::<_, bool>(0)
        })? {
            retry_busy(|| replay(&mut connection))?;
        }
        Ok(())
    }
}

fn resolve(connection: &mut Connection, receipt: LocalChangeReceipt) -> Result<LocalChangeState> {
    if let Err(error) = replay(connection) {
        eprintln!("Изменения в журнале Mediadeka ожидают применения: {error}");
    }
    let status = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_change WHERE payload=?1),
                EXISTS(SELECT 1 FROM invalid_local_change WHERE payload=?1)",
        [&receipt.0],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
    );
    match status {
        Ok((_, true)) => Err(StoreError::LocalChangeRejected),
        Ok((false, false)) => Ok(LocalChangeState::Applied),
        Ok((true, false)) => Ok(LocalChangeState::Pending(receipt)),
        Err(error) => {
            eprintln!("Не удалось проверить результат записи Mediadeka: {error}");
            Ok(LocalChangeState::Pending(receipt))
        }
    }
}

fn sqlite_code(error: &StoreError) -> Option<ErrorCode> {
    match error {
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _)) => Some(code.code),
        _ => None,
    }
}

fn busy(error: &StoreError) -> bool {
    matches!(
        sqlite_code(error),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn leave_pending(error: &StoreError) -> bool {
    busy(error)
        || matches!(error, StoreError::Io(_))
        || matches!(
            sqlite_code(error),
            Some(
                ErrorCode::SystemIoFailure
                    | ErrorCode::DiskFull
                    | ErrorCode::CannotOpen
                    | ErrorCode::OperationInterrupted
                    | ErrorCode::FileLockingProtocolFailed
            )
        )
}

fn retry_busy<T>(mut work: impl FnMut() -> Result<T>) -> Result<T> {
    let mut delay = Duration::from_millis(25);
    let mut attempts = 0;
    loop {
        match work() {
            Err(error) if attempts < 3 && busy(&error) => {
                attempts += 1;
                thread::sleep(delay);
                delay = delay.saturating_mul(2);
            }
            result => return result,
        }
    }
}

fn stage(connection: &Connection, change: &LocalChange) -> Result<LocalChangeReceipt> {
    #[derive(Serialize)]
    struct Record<'a> {
        receipt: String,
        #[serde(flatten)]
        change: &'a LocalChange,
    }

    change.validate()?;
    let receipt = connection.query_row("SELECT hex(randomblob(16))", [], |row| row.get(0))?;
    let payload = serde_json::to_string(&Record { receipt, change })?;
    retry_busy(|| {
        connection.execute("INSERT INTO local_change (payload) VALUES (?1)", [&payload])?;
        Ok(())
    })?;
    Ok(LocalChangeReceipt(payload))
}

fn replay(connection: &mut Connection) -> Result<()> {
    let mut transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let staged = {
        let mut query = transaction.prepare("SELECT id, payload FROM local_change ORDER BY id")?;
        query
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, payload) in staged {
        let change = serde_json::from_str::<LocalChange>(&payload)
            .map_err(|error| error.to_string())
            .and_then(|change| {
                change.validate().map_err(|error| error.to_string())?;
                Ok(change)
            });
        match change {
            Ok(change) => {
                let rejected = {
                    let mut savepoint = transaction.savepoint()?;
                    match change.apply(&savepoint) {
                        Ok(()) => {
                            savepoint.commit()?;
                            None
                        }
                        Err(error) if leave_pending(&error) => return Err(error),
                        Err(error) => {
                            savepoint.rollback()?;
                            Some(error.to_string())
                        }
                    }
                };
                if let Some(reason) = rejected {
                    transaction.execute(
                        "INSERT INTO invalid_local_change (payload, reason) VALUES (?1, ?2)",
                        params![payload, reason],
                    )?;
                    eprintln!(
                        "Mediadeka: локальное изменение {id} отложено после ошибки применения."
                    );
                }
            }
            Err(error) => {
                transaction.execute(
                    "INSERT INTO invalid_local_change (payload, reason) VALUES (?1, ?2)",
                    params![payload, error],
                )?;
                eprintln!(
                    "Mediadeka: локальное изменение {id} отложено из-за неподдерживаемого формата."
                );
            }
        }
        transaction.execute("DELETE FROM local_change WHERE id = ?1", [id])?;
    }
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests;
