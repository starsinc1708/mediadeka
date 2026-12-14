use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{
    integrations::Preferences,
    model::ProviderId,
    music::likes::LikeIdentity,
    playback::{SoundDetails, SoundPreferences},
    playlist::PlaylistTrack,
};

use super::{
    MIGRATIONS, Result, SmartPlaylistRules, Store, StoreError,
    mini_player_geometry::MiniPlayerGeometry,
    schema_version,
    smart_playlists::{ACCOUNT_BINDING_SCHEMA_VERSION, ACCOUNT_RULES_VERSION},
    space_view,
};

pub(crate) const FORMAT: &str = "mediadeka-profile-backup";
pub(crate) const FORMAT_VERSION: u32 = 2;
const VIDEO_LIMIT: i64 = 512;

const MAX_BACKUP_BYTES: usize = 64 * 1024 * 1024;
const COMPLETE_SECTIONS_SCHEMA: i64 = 71;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ImportPolicy {
    Merge,
    Replace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ExportPolicy {
    Strict,
    Partial,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct BackupSectionPreview {
    pub(crate) name: &'static str,
    pub(crate) incoming: u64,
    pub(crate) duplicates: u64,
    pub(crate) conflicts: u64,
    pub(crate) skipped: u64,
}

impl BackupSectionPreview {
    pub(crate) fn fresh(
        name: &'static str,
        incoming: u64,
        duplicates: u64,
        conflicts: u64,
    ) -> Self {
        Self {
            name,
            incoming,
            duplicates,
            conflicts,
            skipped: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "warning", content = "details")]
pub(crate) enum BackupWarning {
    SchemaBehind { backup: i64, current: i64 },
    MissingLocalFiles(u64),
    UnverifiedLocalPaths(u64),
    ConnectedAccountsAffected(u64),
    OmittedSections { sections: Vec<String> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct BackupPreview {
    pub(crate) format_version: u32,
    pub(crate) schema_version: i64,
    pub(crate) created_at_ms: i64,
    pub(crate) app_version: String,
    pub(crate) sections: Vec<BackupSectionPreview>,
    pub(crate) warnings: Vec<BackupWarning>,
}

impl BackupPreview {
    pub(crate) fn incoming(&self) -> u64 {
        self.sections.iter().map(|section| section.incoming).sum()
    }

    pub(crate) fn duplicates(&self) -> u64 {
        self.sections.iter().map(|section| section.duplicates).sum()
    }

    pub(crate) fn conflicts(&self) -> u64 {
        self.sections.iter().map(|section| section.conflicts).sum()
    }

    pub(crate) fn skipped(&self) -> u64 {
        self.sections.iter().map(|section| section.skipped).sum()
    }
}
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct BackupSectionOutcome {
    pub(crate) name: &'static str,
    pub(crate) inserted: u64,
    pub(crate) duplicates: u64,
    pub(crate) conflicts: u64,
    pub(crate) skipped: u64,
    pub(crate) trimmed: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ImportReport {
    pub(crate) policy: ImportPolicy,
    pub(crate) sections: Vec<BackupSectionOutcome>,
    pub(crate) warnings: Vec<BackupWarning>,
    pub(crate) restart_required: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct BackupFile {
    format: String,
    format_version: u32,
    schema_version: i64,
    app_version: String,
    created_at_ms: i64,
    #[serde(default)]
    omitted: Vec<String>,
    sections: Sections,
    integrity: Integrity,
}

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
struct Integrity {
    algorithm: String,
    digest: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct Sections {
    settings: SettingsSection,
    playlists: PlaylistsSection,
    likes: LikesSection,
    pins: PinsSection,
    listening_history: Vec<HistoryRow>,
    video_history: Vec<VideoRow>,
    smart_playlists: Vec<SmartPlaylistRow>,
    space: SpaceSection,
    recommendation_reactions: Vec<RecommendationRow>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct SettingsSection {
    appearance: Option<AppearanceRow>,
    interface_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_preferences: Option<LocalPreferencesRow>,
    workspace_route: Option<String>,
    panel: Option<PanelRow>,
    collection_layout: Vec<CollectionLayoutRow>,
    track_density: Option<TrackDensityRow>,
    mini_player: Option<String>,
    sound_preferences: Option<String>,
    listening_preferences: Option<String>,
    like_destinations: Option<String>,
    sound_download_disabled: Vec<String>,
    antislop: Option<AntislopRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct LocalPreferencesRow {
    display_name: String,
    auto_refresh: bool,
    download_mib_per_second: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interface_size: Option<u8>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct AppearanceRow {
    glass_palette: String,
    pattern: String,
    pattern_intensity: i64,
    pattern_speed: i64,
    effects: i64,
    quality: String,
    audio_enabled: bool,
    audio_profile: String,
    audio_sensitivity: i64,
    audio_channels: i64,
    surface_opacity: i64,
    surface_blur: i64,
    neutral_background: bool,
    lyrics_font: String,
    lyrics_size: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct PanelRow {
    is_open: bool,
    tab: String,
    autoplay: bool,
    width_dip: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct CollectionLayoutRow {
    kind: String,
    view: String,
    card_edge: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct TrackDensityRow {
    density: String,
    hidden_columns: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    playlist_widths: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct AntislopRow {
    enabled: bool,
    tracks: Vec<AntislopTrackRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct AntislopTrackRow {
    track_id: String,
    title: String,
    artist: String,
    restored: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct PlaylistsSection {
    playlists: Vec<PlaylistRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct PlaylistRow {
    source_id: i64,
    name: String,
    revision: i64,
    folder: Option<String>,
    tracks: Vec<TrackRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct TrackRow {
    ordinal: i64,
    path: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration: Option<i64>,
    added: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    embedded_cover_sha256: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct LikesSection {
    favorites: Vec<FavoriteRow>,
    local: Vec<LocalLikeRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct FavoriteRow {
    kind: String,
    provider: String,
    profile_id: String,
    track_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct LocalLikeRow {
    identity: String,
    payload: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct PinsSection {
    pins: Vec<PinRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct PinRow {
    kind: String,
    provider: String,
    profile_id: String,
    object_id: String,
    local_playlist_id: Option<i64>,
    title: Option<String>,
    artwork: Option<String>,
    link: Option<String>,
    position: i64,
}

#[derive(Clone, Debug, Deserialize, Hash, Serialize, PartialEq, Eq)]
struct HistoryRow {
    started: i64,
    playlist_kind: String,
    provider: String,
    profile_id: String,
    playlist_id: String,
    platform: String,
    source_kind: String,
    source_provider: String,
    track: String,
    sound_details: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct VideoRow {
    file_key: String,
    position_ms: i64,
    saved_at_ms: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct SmartPlaylistRow {
    #[serde(default)]
    source_id: i64,
    name: String,
    rules_version: i64,
    rules: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
struct SpaceSection {
    views: Vec<SpaceViewRow>,
    selection: Option<SpaceSelectionRow>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct SpaceViewRow {
    scope_kind: String,
    provider: String,
    profile_id: String,
    tab: String,
    payload: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct SpaceSelectionRow {
    scope_kind: String,
    provider: String,
    profile_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct RecommendationRow {
    identity: String,
    reaction: String,
    artist: Option<String>,
    track_title: Option<String>,
    track_artist: Option<String>,
}

struct ParsedBackup {
    file: BackupFile,
}

impl Store {
    pub(crate) fn export_profile_backup(&self) -> Result<Vec<u8>> {
        self.export_profile_backup_with(ExportPolicy::Strict)
    }

    pub(crate) fn export_profile_backup_with(&self, policy: ExportPolicy) -> Result<Vec<u8>> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let mut sections = read_sections(&transaction)?;
        let schema_version = schema_version(&transaction)? as i64;
        transaction.commit()?;
        let mut omitted = Vec::new();
        if sections.validate().is_err() {
            if policy == ExportPolicy::Strict {
                return Err(StoreError::BackupInvalid);
            }
            omitted = sections.drop_invalid_sections();
            sections.validate()?;
        }
        let sections_value = serde_json::to_value(&sections)?;
        let created_at_ms = now_ms()?;
        let header = json!({
            "format": FORMAT,
            "format_version": FORMAT_VERSION,
            "schema_version": schema_version,
            "created_at_ms": created_at_ms,
            "omitted": omitted,
            "sections": sections_value,
        });
        let digest = digest(&header);
        let file = BackupFile {
            format: FORMAT.to_owned(),
            format_version: FORMAT_VERSION,
            schema_version,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            created_at_ms,
            omitted,
            sections,
            integrity: Integrity {
                algorithm: "sha256".to_owned(),
                digest,
            },
        };
        let bytes = serde_json::to_vec(&file)?;
        if bytes.len() > MAX_BACKUP_BYTES {
            return Err(StoreError::BackupTooLarge);
        }
        Ok(bytes)
    }

    pub(crate) fn save_profile_backup(&self, path: impl AsRef<Path>) -> Result<u64> {
        let bytes = self.export_profile_backup()?;
        write_atomically(path.as_ref(), &bytes)?;
        Ok(bytes.len() as u64)
    }

    pub(crate) fn save_profile_backup_with(
        &self,
        path: impl AsRef<Path>,
        policy: ExportPolicy,
    ) -> Result<u64> {
        let bytes = self.export_profile_backup_with(policy)?;
        write_atomically(path.as_ref(), &bytes)?;
        Ok(bytes.len() as u64)
    }

    pub(crate) fn preview_profile_backup(&self, bytes: &[u8]) -> Result<BackupPreview> {
        self.preview_profile_backup_with(bytes, ImportPolicy::Merge)
    }

    pub(crate) fn preview_profile_backup_with(
        &self,
        bytes: &[u8],
        policy: ImportPolicy,
    ) -> Result<BackupPreview> {
        let parsed = parse_backup(bytes, policy)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let existing = read_sections(&transaction)?;
        let current = schema_version(&transaction)? as i64;
        let accounts = active_account_pairs(&transaction)?;
        let account_count = accounts.len() as u64;
        transaction.commit()?;
        let maps = preview_maps(&parsed.file.sections, &existing, policy, accounts);
        let sections = parsed.file.sections.compare(&existing, policy, &maps);
        let mut warnings = Vec::new();
        if parsed.file.schema_version < current {
            warnings.push(BackupWarning::SchemaBehind {
                backup: parsed.file.schema_version,
                current,
            });
        }
        if policy == ImportPolicy::Replace && account_count > 0 {
            warnings.push(BackupWarning::ConnectedAccountsAffected(account_count));
        }
        let (missing, unverified) = missing_local_files(&parsed.file.sections.playlists);
        if missing > 0 {
            warnings.push(BackupWarning::MissingLocalFiles(missing));
        }
        if unverified > 0 {
            warnings.push(BackupWarning::UnverifiedLocalPaths(unverified));
        }
        if !parsed.file.omitted.is_empty() {
            warnings.push(BackupWarning::OmittedSections {
                sections: parsed.file.omitted.clone(),
            });
        }
        Ok(BackupPreview {
            format_version: parsed.file.format_version,
            schema_version: parsed.file.schema_version,
            created_at_ms: parsed.file.created_at_ms,
            app_version: parsed.file.app_version,
            sections,
            warnings,
        })
    }

    pub(crate) fn import_profile_backup(
        &self,
        bytes: &[u8],
        policy: ImportPolicy,
    ) -> Result<ImportReport> {
        let parsed = parse_backup(bytes, policy)?;
        let mut connection = self.connect()?;
        let current = schema_version(&connection)? as i64;
        let mut warnings = Vec::new();
        if parsed.file.schema_version < current {
            warnings.push(BackupWarning::SchemaBehind {
                backup: parsed.file.schema_version,
                current,
            });
        }
        let (missing, unverified) = missing_local_files(&parsed.file.sections.playlists);
        if missing > 0 {
            warnings.push(BackupWarning::MissingLocalFiles(missing));
        }
        if unverified > 0 {
            warnings.push(BackupWarning::UnverifiedLocalPaths(unverified));
        }
        if !parsed.file.omitted.is_empty() {
            warnings.push(BackupWarning::OmittedSections {
                sections: parsed.file.omitted.clone(),
            });
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if policy == ImportPolicy::Replace {
            let accounts = active_account_count(&transaction)?;
            if accounts > 0 {
                warnings.push(BackupWarning::ConnectedAccountsAffected(accounts));
            }
            clear_profile_data(&transaction)?;
        }
        let existing = read_sections(&transaction)?;
        let mut sections = Vec::new();
        let mapping = import_playlists(
            &transaction,
            &parsed.file.sections.playlists,
            &existing.playlists,
            policy,
            &mut sections,
        )?;
        let smart = import_smart_playlists(
            &transaction,
            &parsed.file.sections.smart_playlists,
            &existing.smart_playlists,
            policy,
            &mut sections,
        )?;
        import_settings(
            &transaction,
            &parsed.file.sections.settings,
            &existing.settings,
            &mapping,
            &smart,
            policy,
            &mut sections,
        )?;
        import_likes(
            &transaction,
            &parsed.file.sections.likes,
            &existing.likes,
            &mut sections,
        )?;
        import_pins(
            &transaction,
            &parsed.file.sections.pins,
            &existing.pins,
            &mapping,
            policy,
            &mut sections,
        )?;
        import_history(
            &transaction,
            &parsed.file.sections.listening_history,
            &existing.listening_history,
            &mapping,
            policy,
            &mut sections,
        )?;
        import_video(
            &transaction,
            &parsed.file.sections.video_history,
            &existing.video_history,
            policy,
            &mut sections,
        )?;
        import_space(
            &transaction,
            &parsed.file.sections.space,
            &existing.space,
            policy,
            &mut sections,
        )?;
        import_recommendations(
            &transaction,
            &parsed.file.sections.recommendation_reactions,
            &existing.recommendation_reactions,
            policy,
            &mut sections,
        )?;
        trim_imported_sections(&transaction, &mut sections)?;
        transaction.commit()?;
        sections.sort_by(|left, right| left.name.cmp(right.name));
        Ok(ImportReport {
            policy,
            sections,
            warnings,
            restart_required: true,
        })
    }
}

fn parse_backup(bytes: &[u8], policy: ImportPolicy) -> Result<ParsedBackup> {
    if bytes.len() > MAX_BACKUP_BYTES {
        return Err(StoreError::BackupTooLarge);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| StoreError::BackupInvalid)?;
    let mut file: BackupFile =
        serde_json::from_value(root.clone()).map_err(|_| StoreError::BackupInvalid)?;
    if file.format != FORMAT {
        return Err(StoreError::BackupUnsupported);
    }
    if file.format_version != FORMAT_VERSION {
        return Err(StoreError::BackupUnsupported);
    }
    let current = MIGRATIONS.len() as i64;
    if file.schema_version < 1 {
        return Err(StoreError::BackupInvalid);
    }
    if file.schema_version > current {
        return Err(StoreError::BackupNewer(file.schema_version));
    }
    if file.integrity.algorithm != "sha256" {
        return Err(StoreError::BackupUnsupported);
    }
    let header = json!({
        "format": file.format,
        "format_version": file.format_version,
        "schema_version": file.schema_version,
        "created_at_ms": file.created_at_ms,
        "omitted": file.omitted.clone(),
        "sections": root.get("sections").cloned().unwrap_or(Value::Null),
    });
    if digest(&header) != file.integrity.digest {
        return Err(StoreError::BackupInvalid);
    }
    file.sections.validate()?;
    if file.schema_version < ACCOUNT_BINDING_SCHEMA_VERSION
        && file
            .sections
            .smart_playlists
            .iter()
            .any(|row| row.rules_version == ACCOUNT_RULES_VERSION)
    {
        return Err(StoreError::BackupInvalid);
    }
    if file.schema_version >= COMPLETE_SECTIONS_SCHEMA {
        mark_missing_sections(&root["sections"], &mut file.omitted)?;
    }
    if policy == ImportPolicy::Replace && !file.omitted.is_empty() {
        return Err(StoreError::BackupMergeOnly);
    }
    Ok(ParsedBackup { file })
}

fn mark_missing_sections(raw: &Value, omitted: &mut Vec<String>) -> Result<()> {
    let sections = raw.as_object().ok_or(StoreError::BackupInvalid)?;
    let wire = serde_json::to_value(Sections::default())?;
    let expected = wire.as_object().ok_or(StoreError::BackupInvalid)?;
    for (field, shape) in expected {
        let incomplete = match (sections.get(field), shape.as_object()) {
            (None, _) => true,
            (Some(value), Some(fields)) => {
                let present = value.as_object().ok_or(StoreError::BackupInvalid)?;
                fields.keys().any(|key| !present.contains_key(key))
            }
            (Some(_), None) => false,
        };
        if incomplete {
            let label = if field == "recommendation_reactions" {
                "recommendations".to_owned()
            } else {
                field.replace('_', "-")
            };
            if !omitted.contains(&label) {
                omitted.push(label);
            }
        }
    }
    Ok(())
}

fn digest(value: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(&canonical(value)).unwrap_or_default());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::new();
            for key in keys {
                sorted.insert(key.clone(), canonical(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

fn now_ms() -> Result<i64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StoreError::InvalidData)?;
    i64::try_from(elapsed.as_millis()).map_err(|_| StoreError::InvalidData)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or(StoreError::NoProfileFolder)?;
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("mediadeka-backup");
    let partial = parent.join(format!("{name}.part"));
    let _ = fs::remove_file(&partial);
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> Result<()> {
        let mut file = options.open(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&partial, path)?;
        #[cfg(unix)]
        {
            if let Ok(directory) = fs::File::open(parent) {
                let _ = directory.sync_all();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

fn read_backup_file(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > MAX_BACKUP_BYTES as u64 {
        return Err(StoreError::BackupTooLarge);
    }
    Ok(fs::read(path)?)
}

fn missing_local_files(playlists: &PlaylistsSection) -> (u64, u64) {
    let mut missing = 0u64;
    let mut unverified = 0u64;
    for track in playlists
        .playlists
        .iter()
        .flat_map(|playlist| playlist.tracks.iter())
    {
        if !safe_local_path(&track.path) {
            unverified += 1;
        } else if !Path::new(&track.path).is_file() {
            missing += 1;
        }
    }
    (missing, unverified)
}

fn safe_local_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') {
        return false;
    }
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return false;
        }
        matches!(bytes[2], b'\\' | b'/')
    }
    #[cfg(not(windows))]
    {
        path.starts_with('/') && !path.starts_with("//")
    }
}

fn read_sections(connection: &Connection) -> Result<Sections> {
    Ok(Sections {
        settings: read_settings(connection)?,
        playlists: read_playlists(connection)?,
        likes: read_likes(connection)?,
        pins: read_pins(connection)?,
        listening_history: read_history(connection)?,
        video_history: read_video(connection)?,
        smart_playlists: read_smart_playlists(connection)?,
        space: read_space(connection)?,
        recommendation_reactions: read_recommendations(connection)?,
    })
}

fn read_settings(connection: &Connection) -> Result<SettingsSection> {
    let appearance = connection
        .query_row(
            "SELECT glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality,
                    audio_enabled, audio_profile, audio_sensitivity, audio_channels,
                    surface_opacity, surface_blur, neutral_background, lyrics_font, lyrics_size
             FROM appearance WHERE id = 1",
            [],
            |row| {
                Ok(AppearanceRow {
                    glass_palette: row.get(0)?,
                    pattern: row.get(1)?,
                    pattern_intensity: row.get(2)?,
                    pattern_speed: row.get(3)?,
                    effects: row.get(4)?,
                    quality: row.get(5)?,
                    audio_enabled: row.get(6)?,
                    audio_profile: row.get(7)?,
                    audio_sensitivity: row.get(8)?,
                    audio_channels: row.get(9)?,
                    surface_opacity: row.get(10)?,
                    surface_blur: row.get(11)?,
                    neutral_background: row.get(12)?,
                    lyrics_font: row.get(13)?,
                    lyrics_size: row.get(14)?,
                })
            },
        )
        .optional()?;
    let interface_language = connection
        .query_row("SELECT language_tag FROM interface_language", [], |row| {
            row.get(0)
        })
        .optional()?;
    let workspace_route = connection
        .query_row(
            "SELECT payload FROM workspace_route WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let panel = connection
        .query_row(
            "SELECT is_open, tab, autoplay, width_dip FROM right_panel WHERE id = 1",
            [],
            |row| {
                Ok(PanelRow {
                    is_open: row.get(0)?,
                    tab: row.get(1)?,
                    autoplay: row.get(2)?,
                    width_dip: row.get(3)?,
                })
            },
        )
        .optional()?;
    let collection_layout = read_collection_layout(connection)?;
    let track_density = connection
        .query_row(
            "SELECT density, hidden_columns, playlist_widths FROM track_density WHERE id = 1",
            [],
            |row| {
                Ok(TrackDensityRow {
                    density: row.get(0)?,
                    hidden_columns: row.get(1)?,
                    playlist_widths: row.get(2)?,
                })
            },
        )
        .optional()?;
    let mini_player = single_payload(connection, "mini_player_geometry")?;
    let sound_preferences = single_payload(connection, "sound_preferences")?;
    let listening_preferences = single_payload(connection, "listening_preferences")?;
    let like_destinations = single_payload(connection, "like_destinations")?;
    let sound_download_disabled = read_sound_download_disabled(connection)?;
    let antislop = read_antislop(connection)?;
    Ok(SettingsSection {
        appearance,
        interface_language,
        local_preferences: Store::profile_preferences_in(connection)?
            .filter(|profile| {
                !profile.display_name.is_empty()
                    || !profile.auto_refresh
                    || profile.download_mib_per_second != 0
                    || profile.interface_size != 100
            })
            .map(|profile| LocalPreferencesRow {
                display_name: profile.display_name,
                auto_refresh: profile.auto_refresh,
                download_mib_per_second: profile.download_mib_per_second,
                interface_size: (profile.interface_size != 100).then_some(profile.interface_size),
            }),
        workspace_route,
        panel,
        collection_layout,
        track_density,
        mini_player,
        sound_preferences,
        listening_preferences,
        like_destinations,
        sound_download_disabled,
        antislop,
    })
}

fn single_payload(connection: &Connection, table: &str) -> Result<Option<String>> {
    let sql = match table {
        "mini_player_geometry" => "SELECT payload FROM mini_player_geometry WHERE singleton = 1",
        "sound_preferences" => "SELECT payload FROM sound_preferences WHERE singleton = 1",
        "listening_preferences" => "SELECT payload FROM listening_preferences WHERE singleton = 1",
        "like_destinations" => "SELECT payload FROM like_destinations WHERE id = 1",
        _ => return Err(StoreError::InvalidData),
    };
    Ok(connection.query_row(sql, [], |row| row.get(0)).optional()?)
}

fn read_collection_layout(connection: &Connection) -> Result<Vec<CollectionLayoutRow>> {
    let mut statement =
        connection.prepare("SELECT kind, view, card_edge FROM collection_layout ORDER BY kind")?;
    let rows = statement.query_map([], |row| {
        Ok(CollectionLayoutRow {
            kind: row.get(0)?,
            view: row.get(1)?,
            card_edge: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn read_sound_download_disabled(connection: &Connection) -> Result<Vec<String>> {
    let mut statement =
        connection.prepare("SELECT provider FROM sound_download_disabled ORDER BY provider")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn read_antislop(connection: &Connection) -> Result<Option<AntislopRow>> {
    let enabled: Option<bool> = connection
        .query_row(
            "SELECT enabled FROM antislop_setting WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(enabled) = enabled else {
        return Ok(None);
    };
    let mut statement = connection
        .prepare("SELECT track_id, title, artist, restored FROM antislop_track ORDER BY ordinal")?;
    let rows = statement.query_map([], |row| {
        Ok(AntislopTrackRow {
            track_id: row.get(0)?,
            title: row.get(1)?,
            artist: row.get(2)?,
            restored: row.get(3)?,
        })
    })?;
    Ok(Some(AntislopRow {
        enabled,
        tracks: rows.collect::<rusqlite::Result<Vec<_>>>()?,
    }))
}

fn read_playlists(connection: &Connection) -> Result<PlaylistsSection> {
    let mut playlists = Vec::new();
    let mut statement =
        connection.prepare("SELECT id, name, revision FROM local_playlist ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (id, name, revision) = row?;
        let folder: Option<String> = connection
            .query_row(
                "SELECT path FROM local_playlist_folder WHERE playlist_id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        let mut tracks = Vec::new();
        let mut track_statement = connection.prepare(
            "SELECT ordinal, path, title, artist, album, duration, added, embedded_cover_sha256
             FROM local_playlist_track WHERE playlist_id = ?1 ORDER BY ordinal",
        )?;
        let track_rows = track_statement.query_map([id], |row| {
            Ok(TrackRow {
                ordinal: row.get(0)?,
                path: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                album: row.get(4)?,
                duration: row.get(5)?,
                added: row.get(6)?,
                embedded_cover_sha256: row.get(7)?,
            })
        })?;
        for track in track_rows {
            tracks.push(track?);
        }
        playlists.push(PlaylistRow {
            source_id: id,
            name,
            revision,
            folder,
            tracks,
        });
    }
    Ok(PlaylistsSection { playlists })
}

fn read_likes(connection: &Connection) -> Result<LikesSection> {
    let mut statement = connection.prepare(
        "SELECT kind, provider, profile_id, track_id FROM favorite_track
         ORDER BY kind, provider, profile_id, track_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(FavoriteRow {
            kind: row.get(0)?,
            provider: row.get(1)?,
            profile_id: row.get(2)?,
            track_id: row.get(3)?,
        })
    })?;
    let favorites = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement =
        connection.prepare("SELECT identity, payload FROM liked_local_record ORDER BY identity")?;
    let rows = statement.query_map([], |row| {
        Ok(LocalLikeRow {
            identity: row.get(0)?,
            payload: row.get(1)?,
        })
    })?;
    Ok(LikesSection {
        favorites,
        local: rows.collect::<rusqlite::Result<Vec<_>>>()?,
    })
}

fn read_pins(connection: &Connection) -> Result<PinsSection> {
    let mut statement = connection.prepare(
        "SELECT kind, provider, profile_id, object_id, local_playlist_id, title, artwork, link,
                position
         FROM pinned_object ORDER BY position, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(PinRow {
            kind: row.get(0)?,
            provider: row.get(1)?,
            profile_id: row.get(2)?,
            object_id: row.get(3)?,
            local_playlist_id: row.get(4)?,
            title: row.get(5)?,
            artwork: row.get(6)?,
            link: row.get(7)?,
            position: row.get(8)?,
        })
    })?;
    Ok(PinsSection {
        pins: rows.collect::<rusqlite::Result<Vec<_>>>()?,
    })
}

fn read_history(connection: &Connection) -> Result<Vec<HistoryRow>> {
    let mut statement = connection.prepare(
        "SELECT started, playlist_kind, provider, profile_id, playlist_id, platform,
                source_kind, source_provider, track, sound_details
         FROM listening_history ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(HistoryRow {
            started: row.get(0)?,
            playlist_kind: row.get(1)?,
            provider: row.get(2)?,
            profile_id: row.get(3)?,
            playlist_id: row.get(4)?,
            platform: row.get(5)?,
            source_kind: row.get(6)?,
            source_provider: row.get(7)?,
            track: row.get(8)?,
            sound_details: row.get(9)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn read_video(connection: &Connection) -> Result<Vec<VideoRow>> {
    let mut statement = connection.prepare(
        "SELECT lower(hex(file_key)), position_ms, saved_at_ms
         FROM local_video_resume ORDER BY saved_at_ms, file_key",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(VideoRow {
            file_key: row.get(0)?,
            position_ms: row.get(1)?,
            saved_at_ms: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn read_smart_playlists(connection: &Connection) -> Result<Vec<SmartPlaylistRow>> {
    let mut statement = connection
        .prepare("SELECT id, name, rules_version, rules FROM smart_playlist_rule ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok(SmartPlaylistRow {
            source_id: row.get(0)?,
            name: row.get(1)?,
            rules_version: row.get(2)?,
            rules: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn read_space(connection: &Connection) -> Result<SpaceSection> {
    let mut statement = connection.prepare(
        "SELECT scope_kind, provider, profile_id, tab, payload FROM space_view
         ORDER BY scope_kind, provider, profile_id, tab",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SpaceViewRow {
            scope_kind: row.get(0)?,
            provider: row.get(1)?,
            profile_id: row.get(2)?,
            tab: row.get(3)?,
            payload: row.get(4)?,
        })
    })?;
    let views = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let selection = connection
        .query_row(
            "SELECT scope_kind, provider, profile_id FROM space_selection WHERE id = 1",
            [],
            |row| {
                Ok(SpaceSelectionRow {
                    scope_kind: row.get(0)?,
                    provider: row.get(1)?,
                    profile_id: row.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(SpaceSection { views, selection })
}

fn read_recommendations(connection: &Connection) -> Result<Vec<RecommendationRow>> {
    let mut statement = connection.prepare(
        "SELECT identity, reaction, artist, track_title, track_artist
         FROM recommendation_reaction ORDER BY ordinal",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(RecommendationRow {
            identity: row.get(0)?,
            reaction: row.get(1)?,
            artist: row.get(2)?,
            track_title: row.get(3)?,
            track_artist: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn clear_profile_data(transaction: &Transaction<'_>) -> Result<()> {
    transaction.execute_batch(
        "DELETE FROM pinned_object;
         DELETE FROM local_playlist;
         DELETE FROM listening_history;
         DELETE FROM local_video_resume;
         DELETE FROM favorite_track;
         DELETE FROM liked_local_record;
         DELETE FROM like_destinations;
         DELETE FROM smart_playlist_rule;
         DELETE FROM space_view;
         DELETE FROM space_selection;
         DELETE FROM recommendation_reaction;
         DELETE FROM appearance;
         DELETE FROM interface_language;
         UPDATE profile_preferences
         SET display_name = '', auto_refresh = 1, download_mib_per_second = 0, interface_size = 100
         WHERE id = 1;
         DELETE FROM workspace_route;
         DELETE FROM right_panel;
         DELETE FROM collection_layout;
         DELETE FROM track_density;
         DELETE FROM mini_player_geometry;
         DELETE FROM sound_preferences;
         DELETE FROM listening_preferences;
         DELETE FROM sound_download_disabled;
         DELETE FROM antislop_setting;
         DELETE FROM antislop_track;
         DELETE FROM listening_stats_play;
         DELETE FROM invalid_local_change;
         DELETE FROM local_change;",
    )?;
    Ok(())
}

fn active_account_count(connection: &Connection) -> Result<u64> {
    Ok(active_account_pairs(connection)?.len() as u64)
}

fn active_account_pairs(connection: &Connection) -> Result<HashSet<(String, String)>> {
    let mut statement = connection.prepare(
        "SELECT provider, profile_id FROM account_source JOIN account USING (provider, profile_id)
         WHERE NOT EXISTS (
             SELECT 1 FROM music_revoked
             WHERE provider = account.provider AND profile_id = account.profile_id
               AND credential_ref = account.credential_ref
         )",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
}

struct PreviewMaps {
    playlists: HashMap<i64, i64>,
    smart: HashMap<i64, i64>,
    accounts: HashSet<(String, String)>,
}

fn preview_maps(
    incoming: &Sections,
    existing: &Sections,
    policy: ImportPolicy,
    accounts: HashSet<(String, String)>,
) -> PreviewMaps {
    let mut playlists = HashMap::new();
    if policy == ImportPolicy::Replace {
        for item in &incoming.playlists.playlists {
            playlists.insert(item.source_id, item.source_id);
        }
    } else {
        let mut folders: HashSet<String> = existing
            .playlists
            .playlists
            .iter()
            .filter_map(|item| item.folder.clone())
            .collect();
        for item in &incoming.playlists.playlists {
            let candidates: Vec<&PlaylistRow> = existing
                .playlists
                .playlists
                .iter()
                .filter(|current| current.name == item.name)
                .collect();
            if let Some(current) = candidates
                .iter()
                .find(|current| same_playlist(current, item))
            {
                playlists.insert(item.source_id, current.source_id);
                continue;
            }
            if !candidates.is_empty()
                || item
                    .folder
                    .as_ref()
                    .is_some_and(|folder| folders.contains(folder))
            {
                continue;
            }
            if let Some(folder) = &item.folder {
                folders.insert(folder.clone());
            }
            playlists.insert(item.source_id, -item.source_id);
        }
    }
    let mut smart = HashMap::new();
    if policy == ImportPolicy::Replace {
        for item in &incoming.smart_playlists {
            if item.source_id > 0 {
                smart.insert(item.source_id, item.source_id);
            }
        }
    } else {
        let by_name: HashMap<&str, &SmartPlaylistRow> = existing
            .smart_playlists
            .iter()
            .map(|item| (item.name.as_str(), item))
            .collect();
        for item in &incoming.smart_playlists {
            if item.source_id <= 0 {
                continue;
            }
            match by_name.get(item.name.as_str()) {
                Some(current)
                    if current.rules_version == item.rules_version
                        && current.rules == item.rules =>
                {
                    smart.insert(item.source_id, current.source_id);
                }
                Some(_) => {}
                None => {
                    smart.insert(item.source_id, -item.source_id);
                }
            }
        }
    }
    PreviewMaps {
        playlists,
        smart,
        accounts,
    }
}

fn import_playlists(
    transaction: &Transaction<'_>,
    section: &PlaylistsSection,
    existing: &PlaylistsSection,
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<HashMap<i64, i64>> {
    let mut mapping = HashMap::new();
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    if policy == ImportPolicy::Replace {
        for playlist in &section.playlists {
            insert_playlist(transaction, playlist, playlist.source_id)?;
            mapping.insert(playlist.source_id, playlist.source_id);
            inserted += 1;
        }
        update_playlist_sequence(transaction)?;
    } else {
        let mut by_name: HashMap<&str, Vec<&PlaylistRow>> = HashMap::new();
        for item in &existing.playlists {
            by_name.entry(item.name.as_str()).or_default().push(item);
        }
        let mut folders: HashSet<String> = existing
            .playlists
            .iter()
            .filter_map(|item| item.folder.clone())
            .collect();
        for playlist in &section.playlists {
            let candidates = by_name.get(playlist.name.as_str());
            let identical = candidates
                .into_iter()
                .flatten()
                .find(|item| same_playlist(item, playlist));
            if let Some(item) = identical {
                mapping.insert(playlist.source_id, item.source_id);
                duplicates += 1;
                continue;
            }
            if candidates.is_some_and(|items| !items.is_empty())
                || playlist
                    .folder
                    .as_ref()
                    .is_some_and(|folder| folders.contains(folder))
            {
                conflicts += 1;
                continue;
            }
            let id = insert_playlist_without_id(transaction, playlist)?;
            if let Some(folder) = &playlist.folder {
                folders.insert(folder.clone());
            }
            mapping.insert(playlist.source_id, id);
            inserted += 1;
        }
    }
    report.push(BackupSectionOutcome {
        name: "playlists",
        inserted,
        duplicates,
        conflicts,
        skipped: 0,
        trimmed: 0,
    });
    Ok(mapping)
}

fn same_playlist(left: &PlaylistRow, right: &PlaylistRow) -> bool {
    left.name == right.name && left.tracks == right.tracks
}

fn insert_playlist(transaction: &Transaction<'_>, playlist: &PlaylistRow, id: i64) -> Result<()> {
    transaction.execute(
        "INSERT INTO local_playlist (id, name, revision) VALUES (?1, ?2, ?3)",
        params![id, playlist.name, playlist.revision],
    )?;
    insert_playlist_rows(transaction, playlist, id)
}

fn insert_playlist_without_id(
    transaction: &Transaction<'_>,
    playlist: &PlaylistRow,
) -> Result<i64> {
    transaction.execute(
        "INSERT INTO local_playlist (name, revision) VALUES (?1, ?2)",
        params![playlist.name, playlist.revision],
    )?;
    let id = transaction.last_insert_rowid();
    insert_playlist_rows(transaction, playlist, id)?;
    Ok(id)
}

fn insert_playlist_rows(
    transaction: &Transaction<'_>,
    playlist: &PlaylistRow,
    id: i64,
) -> Result<()> {
    for track in &playlist.tracks {
        transaction.execute(
            "INSERT INTO local_playlist_track
                (playlist_id, ordinal, path, title, artist, album, duration, added, embedded_cover_sha256)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                track.ordinal,
                track.path,
                track.title,
                track.artist,
                track.album,
                track.duration,
                track.added,
                track.embedded_cover_sha256
            ],
        )?;
    }
    if let Some(folder) = &playlist.folder {
        transaction.execute(
            "INSERT INTO local_playlist_folder (playlist_id, path) VALUES (?1, ?2)",
            params![id, folder],
        )?;
    }
    Ok(())
}

fn update_playlist_sequence(transaction: &Transaction<'_>) -> Result<()> {
    transaction.execute(
        "UPDATE sqlite_sequence SET seq = COALESCE((SELECT MAX(id) FROM local_playlist), 0)
         WHERE name = 'local_playlist'",
        [],
    )?;
    transaction.execute(
        "INSERT INTO sqlite_sequence (name, seq)
         SELECT 'local_playlist', COALESCE((SELECT MAX(id) FROM local_playlist), 0)
         WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'local_playlist')",
        [],
    )?;
    Ok(())
}

fn import_settings(
    transaction: &Transaction<'_>,
    section: &SettingsSection,
    existing: &SettingsSection,
    playlists: &HashMap<i64, i64>,
    smart: &HashMap<i64, i64>,
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let replace = policy == ImportPolicy::Replace;
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;

    if let Some(appearance) = &section.appearance {
        match (&existing.appearance, replace) {
            (Some(current), false) if current == appearance => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                insert_appearance(transaction, appearance)?;
                inserted += 1;
            }
        }
    }
    if let Some(language) = &section.interface_language {
        match (&existing.interface_language, replace) {
            (Some(current), false) if current == language => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                transaction.execute(
                    "INSERT INTO interface_language (singleton, language_tag) VALUES (1, ?1)
                     ON CONFLICT (singleton) DO UPDATE SET language_tag = excluded.language_tag",
                    [language],
                )?;
                inserted += 1;
            }
        }
    }
    if let Some(profile) = &section.local_preferences {
        use super::ProfilePreferenceChange;
        match (&existing.local_preferences, replace) {
            (Some(current), false) if current == profile => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                for change in [
                    ProfilePreferenceChange::DisplayName(profile.display_name.clone()),
                    ProfilePreferenceChange::AutoRefresh(profile.auto_refresh),
                    ProfilePreferenceChange::DownloadSpeed(profile.download_mib_per_second),
                    ProfilePreferenceChange::InterfaceSize(profile.interface_size.unwrap_or(100)),
                ] {
                    Store::save_profile_preference_in(transaction, change)?;
                }
                inserted += 1;
            }
        }
    }
    if let Some(route) = &section.workspace_route {
        match remap_route(route, playlists, smart) {
            None => skipped += 1,
            Some(route) => match (&existing.workspace_route, replace) {
                (Some(current), false) if current == &route => duplicates += 1,
                (Some(_), false) => conflicts += 1,
                _ => {
                    transaction.execute(
                        "INSERT INTO workspace_route (id, payload) VALUES (1, ?1)
                         ON CONFLICT (id) DO UPDATE SET payload = excluded.payload",
                        [&route],
                    )?;
                    inserted += 1;
                }
            },
        }
    }
    if let Some(panel) = &section.panel {
        match (&existing.panel, replace) {
            (Some(current), false) if current == panel => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                transaction.execute(
                    "INSERT INTO right_panel (id, is_open, tab, autoplay, width_dip)
                     VALUES (1, ?1, ?2, ?3, ?4)
                     ON CONFLICT (id) DO UPDATE SET is_open = excluded.is_open,
                         tab = excluded.tab, autoplay = excluded.autoplay,
                         width_dip = excluded.width_dip",
                    params![panel.is_open, panel.tab, panel.autoplay, panel.width_dip],
                )?;
                inserted += 1;
            }
        }
    }
    for layout in &section.collection_layout {
        let current = existing
            .collection_layout
            .iter()
            .find(|item| item.kind == layout.kind);
        match (current, replace) {
            (Some(current), false) if current == layout => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                transaction.execute(
                    "INSERT INTO collection_layout (kind, view, card_edge) VALUES (?1, ?2, ?3)
                     ON CONFLICT (kind) DO UPDATE SET view = excluded.view,
                         card_edge = excluded.card_edge",
                    params![layout.kind, layout.view, layout.card_edge],
                )?;
                inserted += 1;
            }
        }
    }
    if let Some(density) = &section.track_density {
        match (&existing.track_density, replace) {
            (Some(current), false) if current == density => duplicates += 1,
            (Some(_), false) => conflicts += 1,
            _ => {
                transaction.execute(
                    "INSERT INTO track_density (id, density, hidden_columns, playlist_widths)
                     VALUES (1, ?1, ?2, ?3)
                     ON CONFLICT (id) DO UPDATE SET density = excluded.density,
                         hidden_columns = excluded.hidden_columns,
                         playlist_widths = excluded.playlist_widths",
                    params![
                        density.density,
                        density.hidden_columns,
                        density.playlist_widths
                    ],
                )?;
                inserted += 1;
            }
        }
    }
    inserted += import_payload(
        transaction,
        "mini_player_geometry",
        section.mini_player.as_deref(),
        existing.mini_player.as_deref(),
        replace,
        &mut duplicates,
        &mut conflicts,
    )?;
    inserted += import_payload(
        transaction,
        "sound_preferences",
        section.sound_preferences.as_deref(),
        existing.sound_preferences.as_deref(),
        replace,
        &mut duplicates,
        &mut conflicts,
    )?;
    inserted += import_payload(
        transaction,
        "listening_preferences",
        section.listening_preferences.as_deref(),
        existing.listening_preferences.as_deref(),
        replace,
        &mut duplicates,
        &mut conflicts,
    )?;
    inserted += import_payload(
        transaction,
        "like_destinations",
        section.like_destinations.as_deref(),
        existing.like_destinations.as_deref(),
        replace,
        &mut duplicates,
        &mut conflicts,
    )?;
    for provider in &section.sound_download_disabled {
        let added = transaction.execute(
            "INSERT OR IGNORE INTO sound_download_disabled (provider) VALUES (?1)",
            [provider],
        )?;
        if added == 0 {
            duplicates += 1;
        } else {
            inserted += 1;
        }
    }
    match (&section.antislop, &existing.antislop) {
        (None, _) => {}
        (Some(incoming), Some(current)) if !replace => {
            if current.enabled == incoming.enabled {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            for track in &incoming.tracks {
                match current
                    .tracks
                    .iter()
                    .find(|item| item.track_id == track.track_id)
                {
                    Some(current) if current == track => duplicates += 1,
                    Some(_) => conflicts += 1,
                    None => {
                        transaction.execute(
                            "INSERT INTO antislop_track (track_id, title, artist, restored)
                             VALUES (?1, ?2, ?3, ?4)",
                            params![track.track_id, track.title, track.artist, track.restored],
                        )?;
                        inserted += 1;
                    }
                }
            }
        }
        (Some(incoming), _) => {
            transaction.execute(
                "INSERT INTO antislop_setting (singleton, enabled) VALUES (1, ?1)
                 ON CONFLICT (singleton) DO UPDATE SET enabled = excluded.enabled",
                [incoming.enabled],
            )?;
            inserted += 1;
            for track in &incoming.tracks {
                transaction.execute(
                    "INSERT INTO antislop_track (track_id, title, artist, restored)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![track.track_id, track.title, track.artist, track.restored],
                )?;
                inserted += 1;
            }
        }
    }
    report.push(BackupSectionOutcome {
        name: "settings",
        inserted,
        duplicates,
        conflicts,
        skipped,
        trimmed: 0,
    });
    Ok(())
}

fn import_payload(
    transaction: &Transaction<'_>,
    table: &str,
    incoming: Option<&str>,
    existing: Option<&str>,
    replace: bool,
    duplicates: &mut u64,
    conflicts: &mut u64,
) -> Result<u64> {
    let Some(payload) = incoming else {
        return Ok(0);
    };
    if !replace && let Some(current) = existing {
        if current == payload {
            *duplicates += 1;
        } else {
            *conflicts += 1;
        }
        return Ok(0);
    }
    let sql = match table {
        "mini_player_geometry" => {
            "INSERT INTO mini_player_geometry (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload"
        }
        "sound_preferences" => {
            "INSERT INTO sound_preferences (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload"
        }
        "listening_preferences" => {
            "INSERT INTO listening_preferences (singleton, payload) VALUES (1, ?1)
             ON CONFLICT (singleton) DO UPDATE SET payload = excluded.payload"
        }
        "like_destinations" => {
            "INSERT INTO like_destinations (id, payload) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET payload = excluded.payload"
        }
        _ => return Err(StoreError::InvalidData),
    };
    transaction.execute(sql, [payload])?;
    Ok(1)
}

fn insert_appearance(transaction: &Transaction<'_>, appearance: &AppearanceRow) -> Result<()> {
    transaction.execute(
        "INSERT INTO appearance
            (id, glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality,
             audio_enabled, audio_profile, audio_sensitivity, audio_channels,
             surface_opacity, surface_blur, neutral_background, lyrics_font, lyrics_size)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET
             glass_palette = excluded.glass_palette,
             pattern = excluded.pattern,
             pattern_intensity = excluded.pattern_intensity,
             pattern_speed = excluded.pattern_speed,
             effects = excluded.effects,
             quality = excluded.quality,
             audio_enabled = excluded.audio_enabled,
             audio_profile = excluded.audio_profile,
             audio_sensitivity = excluded.audio_sensitivity,
             audio_channels = excluded.audio_channels,
             surface_opacity = excluded.surface_opacity,
             surface_blur = excluded.surface_blur,
             neutral_background = excluded.neutral_background,
             lyrics_font = excluded.lyrics_font,
             lyrics_size = excluded.lyrics_size",
        params![
            appearance.glass_palette,
            appearance.pattern,
            appearance.pattern_intensity,
            appearance.pattern_speed,
            appearance.effects,
            appearance.quality,
            appearance.audio_enabled,
            appearance.audio_profile,
            appearance.audio_sensitivity,
            appearance.audio_channels,
            appearance.surface_opacity,
            appearance.surface_blur,
            appearance.neutral_background,
            appearance.lyrics_font,
            appearance.lyrics_size
        ],
    )?;
    Ok(())
}

fn import_likes(
    transaction: &Transaction<'_>,
    section: &LikesSection,
    existing: &LikesSection,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut favorites: HashSet<(String, String, String, String)> = existing
        .favorites
        .iter()
        .map(|row| {
            (
                row.kind.clone(),
                row.provider.clone(),
                row.profile_id.clone(),
                row.track_id.clone(),
            )
        })
        .collect();
    for favorite in &section.favorites {
        let key = (
            favorite.kind.clone(),
            favorite.provider.clone(),
            favorite.profile_id.clone(),
            favorite.track_id.clone(),
        );
        if !favorites.insert(key) {
            duplicates += 1;
            continue;
        }
        transaction.execute(
            "INSERT INTO favorite_track (kind, provider, profile_id, track_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                favorite.kind,
                favorite.provider,
                favorite.profile_id,
                favorite.track_id
            ],
        )?;
        inserted += 1;
    }
    let mut local: HashMap<&str, &str> = existing
        .local
        .iter()
        .map(|row| (row.identity.as_str(), row.payload.as_str()))
        .collect();
    for like in &section.local {
        if let Some(current) = local.get(like.identity.as_str()) {
            if *current == like.payload {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        local.insert(like.identity.as_str(), like.payload.as_str());
        transaction.execute(
            "INSERT INTO liked_local_record (identity, payload) VALUES (?1, ?2)",
            params![like.identity, like.payload],
        )?;
        inserted += 1;
    }
    report.push(BackupSectionOutcome {
        name: "likes",
        inserted,
        duplicates,
        conflicts,
        skipped: 0,
        trimmed: 0,
    });
    Ok(())
}

fn import_pins(
    transaction: &Transaction<'_>,
    section: &PinsSection,
    existing: &PinsSection,
    mapping: &HashMap<i64, i64>,
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;
    let mut current: HashMap<(String, String, String, String), PinRow> = existing
        .pins
        .iter()
        .map(|row| {
            (
                (
                    row.kind.clone(),
                    row.provider.clone(),
                    row.profile_id.clone(),
                    row.object_id.clone(),
                ),
                row.clone(),
            )
        })
        .collect();
    for pin in &section.pins {
        let (local_id, object_id) = match pin.local_playlist_id {
            Some(source) => match mapping.get(&source).copied() {
                Some(id) => (Some(id), id.to_string()),
                None => {
                    skipped += 1;
                    continue;
                }
            },
            None => (None, pin.object_id.clone()),
        };
        let remapped = PinRow {
            local_playlist_id: local_id,
            object_id: object_id.clone(),
            ..pin.clone()
        };
        let key = (
            pin.kind.clone(),
            pin.provider.clone(),
            pin.profile_id.clone(),
            object_id,
        );
        if policy == ImportPolicy::Merge
            && let Some(existing) = current.get(&key)
        {
            if same_pin(existing, &remapped) {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        transaction.execute(
            "INSERT INTO pinned_object
                (kind, provider, profile_id, object_id, local_playlist_id, title, artwork, link,
                 position)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                pin.kind,
                pin.provider,
                pin.profile_id,
                remapped.object_id,
                remapped.local_playlist_id,
                pin.title,
                pin.artwork,
                pin.link,
                pin.position
            ],
        )?;
        current.insert(key, remapped);
        inserted += 1;
    }
    report.push(BackupSectionOutcome {
        name: "pins",
        inserted,
        duplicates,
        conflicts,
        skipped,
        trimmed: 0,
    });
    Ok(())
}

fn same_pin(left: &PinRow, right: &PinRow) -> bool {
    left.title == right.title
        && left.artwork == right.artwork
        && left.link == right.link
        && left.position == right.position
}

fn import_history(
    transaction: &Transaction<'_>,
    section: &[HistoryRow],
    existing: &[HistoryRow],
    mapping: &HashMap<i64, i64>,
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut skipped = 0u64;
    let mut current: HashSet<HistoryRow> = if policy == ImportPolicy::Merge {
        existing.iter().cloned().collect()
    } else {
        HashSet::new()
    };
    for entry in section {
        let mut entry = entry.clone();
        if entry.playlist_kind == "local" {
            let Some(source) = entry.playlist_id.parse::<i64>().ok() else {
                skipped += 1;
                continue;
            };
            let Some(mapped) = mapping.get(&source) else {
                skipped += 1;
                continue;
            };
            entry.playlist_id = mapped.to_string();
        }
        if current.contains(&entry) {
            duplicates += 1;
            continue;
        }
        transaction.execute(
            "INSERT INTO listening_history
                (started, playlist_kind, provider, profile_id, playlist_id, platform,
                 source_kind, source_provider, track, sound_details)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                entry.started,
                entry.playlist_kind,
                entry.provider,
                entry.profile_id,
                entry.playlist_id,
                entry.platform,
                entry.source_kind,
                entry.source_provider,
                entry.track,
                entry.sound_details
            ],
        )?;
        current.insert(entry);
        inserted += 1;
    }
    report.push(BackupSectionOutcome {
        name: "listening-history",
        inserted,
        duplicates,
        conflicts: 0,
        skipped,
        trimmed: 0,
    });
    Ok(())
}

fn import_video(
    transaction: &Transaction<'_>,
    section: &[VideoRow],
    existing: &[VideoRow],
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let current: HashMap<&str, &VideoRow> = existing
        .iter()
        .map(|row| (row.file_key.as_str(), row))
        .collect();
    for row in section {
        if policy == ImportPolicy::Merge
            && let Some(current) = current.get(row.file_key.as_str())
        {
            if current.position_ms == row.position_ms {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        let key = decode_file_key(&row.file_key)?;
        transaction.execute(
            "INSERT INTO local_video_resume (file_key, position_ms, saved_at_ms)
             VALUES (?1, ?2, ?3)",
            params![key.as_slice(), row.position_ms, row.saved_at_ms],
        )?;
        inserted += 1;
    }
    report.push(BackupSectionOutcome {
        name: "video-history",
        inserted,
        duplicates,
        conflicts,
        skipped: 0,
        trimmed: 0,
    });
    Ok(())
}

fn decode_file_key(value: &str) -> Result<[u8; 32]> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(StoreError::BackupInvalid);
    }
    let mut key = [0u8; 32];
    for (index, chunk) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let text = std::str::from_utf8(chunk).map_err(|_| StoreError::BackupInvalid)?;
        key[index] = u8::from_str_radix(text, 16).map_err(|_| StoreError::BackupInvalid)?;
    }
    Ok(key)
}

fn import_smart_playlists(
    transaction: &Transaction<'_>,
    section: &[SmartPlaylistRow],
    existing: &[SmartPlaylistRow],
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<HashMap<i64, i64>> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut mapping = HashMap::new();
    let current: HashMap<&str, &SmartPlaylistRow> = existing
        .iter()
        .map(|row| (row.name.as_str(), row))
        .collect();
    for row in section {
        if policy == ImportPolicy::Merge
            && let Some(current) = current.get(row.name.as_str())
        {
            if current.rules_version == row.rules_version && current.rules == row.rules {
                if row.source_id > 0 {
                    mapping.insert(row.source_id, current.source_id);
                }
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        let id = if policy == ImportPolicy::Replace && row.source_id > 0 {
            transaction.execute(
                "INSERT INTO smart_playlist_rule (id, name, rules_version, rules)
                 VALUES (?1, ?2, ?3, ?4)",
                params![row.source_id, row.name, row.rules_version, row.rules],
            )?;
            row.source_id
        } else {
            transaction.execute(
                "INSERT INTO smart_playlist_rule (name, rules_version, rules) VALUES (?1, ?2, ?3)",
                params![row.name, row.rules_version, row.rules],
            )?;
            transaction.last_insert_rowid()
        };
        if row.source_id > 0 {
            mapping.insert(row.source_id, id);
        }
        inserted += 1;
    }
    if policy == ImportPolicy::Replace {
        transaction.execute(
            "UPDATE sqlite_sequence SET seq = COALESCE((SELECT MAX(id) FROM smart_playlist_rule), 0)
             WHERE name = 'smart_playlist_rule'",
            [],
        )?;
        transaction.execute(
            "INSERT INTO sqlite_sequence (name, seq)
             SELECT 'smart_playlist_rule', COALESCE((SELECT MAX(id) FROM smart_playlist_rule), 0)
             WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'smart_playlist_rule')",
            [],
        )?;
    }
    report.push(BackupSectionOutcome {
        name: "smart-playlists",
        inserted,
        duplicates,
        conflicts,
        skipped: 0,
        trimmed: 0,
    });
    Ok(mapping)
}

fn trim_imported_sections(
    transaction: &Transaction<'_>,
    report: &mut [BackupSectionOutcome],
) -> Result<()> {
    let history = transaction.execute(
        "DELETE FROM listening_history WHERE id NOT IN (
             SELECT id FROM listening_history ORDER BY started DESC, id DESC LIMIT ?1
         )",
        [super::HISTORY_LIMIT as i64],
    )? as u64;
    let video = transaction.execute(
        "DELETE FROM local_video_resume WHERE file_key NOT IN (
             SELECT file_key FROM local_video_resume
             ORDER BY saved_at_ms DESC, rowid DESC LIMIT ?1
         )",
        [VIDEO_LIMIT],
    )? as u64;
    for section in report {
        match section.name {
            "listening-history" => section.trimmed = history,
            "video-history" => section.trimmed = video,
            _ => {}
        }
    }
    Ok(())
}

fn import_space(
    transaction: &Transaction<'_>,
    section: &SpaceSection,
    existing: &SpaceSection,
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;
    let current: HashMap<(&str, &str, &str, &str), &str> = existing
        .views
        .iter()
        .map(|row| {
            (
                (
                    row.scope_kind.as_str(),
                    row.provider.as_str(),
                    row.profile_id.as_str(),
                    row.tab.as_str(),
                ),
                row.payload.as_str(),
            )
        })
        .collect();
    for view in &section.views {
        let key = (
            view.scope_kind.as_str(),
            view.provider.as_str(),
            view.profile_id.as_str(),
            view.tab.as_str(),
        );
        if policy == ImportPolicy::Merge
            && let Some(payload) = current.get(&key)
        {
            if *payload == view.payload {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        transaction.execute(
            "INSERT INTO space_view (scope_kind, provider, profile_id, tab, payload)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (scope_kind, provider, profile_id, tab)
             DO UPDATE SET payload = excluded.payload",
            params![
                view.scope_kind,
                view.provider,
                view.profile_id,
                view.tab,
                view.payload
            ],
        )?;
        inserted += 1;
    }
    if let Some(selection) = &section.selection {
        let identical = existing.selection.as_ref().is_some_and(|current| {
            current.scope_kind == selection.scope_kind
                && current.provider == selection.provider
                && current.profile_id == selection.profile_id
        });
        if policy == ImportPolicy::Merge && existing.selection.is_some() {
            if identical {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
        } else if selection.scope_kind == "profile"
            && !account_exists(transaction, &selection.provider, &selection.profile_id)?
        {
            skipped += 1;
        } else {
            transaction.execute(
                "INSERT INTO space_selection (id, scope_kind, provider, profile_id)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT (id) DO UPDATE SET scope_kind = excluded.scope_kind,
                     provider = excluded.provider, profile_id = excluded.profile_id",
                params![
                    selection.scope_kind,
                    selection.provider,
                    selection.profile_id
                ],
            )?;
            inserted += 1;
        }
    }
    report.push(BackupSectionOutcome {
        name: "space",
        inserted,
        duplicates,
        conflicts,
        skipped,
        trimmed: 0,
    });
    Ok(())
}

fn account_exists(connection: &Connection, provider: &str, profile: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
         WHERE provider = ?1 AND profile_id = ?2
           AND NOT EXISTS (
               SELECT 1 FROM music_revoked
               WHERE provider = account.provider AND profile_id = account.profile_id
                 AND credential_ref = account.credential_ref
           ))",
        params![provider, profile],
        |row| row.get(0),
    )?)
}

fn remap_route(
    payload: &str,
    playlists: &HashMap<i64, i64>,
    smart: &HashMap<i64, i64>,
) -> Option<String> {
    let Ok(mut value) = serde_json::from_str(payload) else {
        return None;
    };
    if !remap_route_value(&mut value, playlists, smart) {
        return None;
    }
    serde_json::to_string(&value).ok()
}

fn remap_route_value(
    value: &mut Value,
    playlists: &HashMap<i64, i64>,
    smart: &HashMap<i64, i64>,
) -> bool {
    let Some(route) = value.as_object_mut() else {
        return true;
    };
    if let Some(id) = route.get_mut("SmartPlaylist") {
        return remap_id(id, smart);
    }
    if let Some(target) = route.get_mut("Playlist")
        && let Some(key) = target.get_mut("key")
    {
        return remap_route_key(key, playlists);
    }
    if let Some(target) = route.get_mut("LocalTrack")
        && let Some(key) = target.get_mut("key")
    {
        return remap_route_key(key, playlists);
    }
    true
}

fn remap_route_key(key: &mut Value, playlists: &HashMap<i64, i64>) -> bool {
    match key.get_mut("Local") {
        Some(id) => remap_id(id, playlists),
        None => true,
    }
}

fn remap_id(value: &mut Value, mapping: &HashMap<i64, i64>) -> bool {
    let Some(id) = value.as_i64() else {
        return false;
    };
    let Some(mapped) = mapping.get(&id) else {
        return false;
    };
    *value = json!(mapped);
    true
}

fn import_recommendations(
    transaction: &Transaction<'_>,
    section: &[RecommendationRow],
    existing: &[RecommendationRow],
    policy: ImportPolicy,
    report: &mut Vec<BackupSectionOutcome>,
) -> Result<()> {
    let mut inserted = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let current: HashMap<&str, &str> = existing
        .iter()
        .map(|row| (row.identity.as_str(), row.reaction.as_str()))
        .collect();
    for row in section {
        if policy == ImportPolicy::Merge
            && let Some(reaction) = current.get(row.identity.as_str())
        {
            if *reaction == row.reaction {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            continue;
        }
        transaction.execute(
            "INSERT INTO recommendation_reaction
                (identity, reaction, artist, track_title, track_artist)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                row.identity,
                row.reaction,
                row.artist,
                row.track_title,
                row.track_artist
            ],
        )?;
        inserted += 1;
    }
    report.push(BackupSectionOutcome {
        name: "recommendations",
        inserted,
        duplicates,
        conflicts,
        skipped: 0,
        trimmed: 0,
    });
    Ok(())
}

impl Sections {
    fn drop_invalid_sections(&mut self) -> Vec<String> {
        let mut omitted = Vec::new();
        let probe = Sections {
            settings: self.settings.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("settings".to_owned());
            self.settings = SettingsSection::default();
        }
        let probe = Sections {
            playlists: self.playlists.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("playlists".to_owned());
            self.playlists = PlaylistsSection::default();
        }
        let probe = Sections {
            likes: self.likes.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("likes".to_owned());
            self.likes = LikesSection::default();
        }
        let probe = Sections {
            pins: self.pins.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("pins".to_owned());
            self.pins = PinsSection::default();
        }
        let probe = Sections {
            listening_history: self.listening_history.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("listening-history".to_owned());
            self.listening_history.clear();
        }
        let probe = Sections {
            video_history: self.video_history.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("video-history".to_owned());
            self.video_history.clear();
        }
        let probe = Sections {
            smart_playlists: self.smart_playlists.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("smart-playlists".to_owned());
            self.smart_playlists.clear();
        }
        let probe = Sections {
            space: self.space.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("space".to_owned());
            self.space = SpaceSection::default();
        }
        let probe = Sections {
            recommendation_reactions: self.recommendation_reactions.clone(),
            ..Default::default()
        };
        if probe.validate().is_err() {
            omitted.push("recommendations".to_owned());
            self.recommendation_reactions.clear();
        }
        omitted
    }

    fn compare(
        &self,
        existing: &Self,
        policy: ImportPolicy,
        maps: &PreviewMaps,
    ) -> Vec<BackupSectionPreview> {
        let mut sections = vec![
            compare_settings(&self.settings, &existing.settings, maps),
            compare_playlists(&self.playlists, &existing.playlists),
            compare_likes(&self.likes, &existing.likes),
            compare_pins(&self.pins, &existing.pins, maps),
            compare_history(&self.listening_history, &existing.listening_history, maps),
            compare_video(&self.video_history, &existing.video_history),
            compare_smart(&self.smart_playlists, &existing.smart_playlists),
            compare_space(&self.space, &existing.space, policy, maps),
            compare_recommendations(
                &self.recommendation_reactions,
                &existing.recommendation_reactions,
            ),
        ];
        if policy == ImportPolicy::Replace {
            for section in &mut sections {
                section.duplicates = 0;
                section.conflicts = 0;
            }
        }
        sections
    }

    fn validate(&self) -> Result<()> {
        self.settings.validate()?;
        self.playlists.validate()?;
        self.likes.validate()?;
        self.pins.validate()?;
        if self.listening_history.len() > super::HISTORY_LIMIT {
            return Err(StoreError::BackupInvalid);
        }
        for row in &self.listening_history {
            if row.started < 0 {
                return Err(StoreError::BackupInvalid);
            }
            match row.playlist_kind.as_str() {
                "local" => {
                    if !row.provider.is_empty()
                        || !row.profile_id.is_empty()
                        || !row.platform.is_empty()
                        || row.playlist_id.parse::<i64>().is_err()
                    {
                        return Err(StoreError::BackupInvalid);
                    }
                }
                "source" | "station" => {
                    if row.provider.is_empty() || row.platform != row.provider {
                        return Err(StoreError::BackupInvalid);
                    }
                }
                _ => return Err(StoreError::BackupInvalid),
            }
            let stream = matches!(row.source_kind.as_str(), "stream" | "download");
            if (stream && row.source_provider.is_empty())
                || (!stream && !row.source_provider.is_empty())
                || !matches!(
                    row.source_kind.as_str(),
                    "local" | "soloist" | "stream" | "link" | "cache" | "download"
                )
            {
                return Err(StoreError::BackupInvalid);
            }
            serde_json::from_str::<PlaylistTrack>(&row.track)
                .map_err(|_| StoreError::BackupInvalid)?;
            if let Some(details) = &row.sound_details {
                serde_json::from_str::<SoundDetails>(details)
                    .map_err(|_| StoreError::BackupInvalid)?;
            }
        }
        if self.video_history.len() > VIDEO_LIMIT as usize {
            return Err(StoreError::BackupInvalid);
        }
        let mut video_keys = HashSet::new();
        for row in &self.video_history {
            decode_file_key(&row.file_key)?;
            if row.position_ms <= 0
                || row.saved_at_ms < 0
                || !video_keys.insert(row.file_key.as_str())
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        let mut smart_ids = HashSet::new();
        for row in &self.smart_playlists {
            if row.name.trim().is_empty()
                || row.source_id < 0
                || (row.source_id > 0 && !smart_ids.insert(row.source_id))
            {
                return Err(StoreError::BackupInvalid);
            }
            SmartPlaylistRules::decode(row.rules_version, &row.rules)
                .map_err(|_| StoreError::BackupInvalid)?;
        }
        self.space.validate()?;
        let mut identities = HashSet::new();
        for row in &self.recommendation_reactions {
            if !matches!(row.reaction.as_str(), "more" | "hide")
                || !identities.insert(row.identity.as_str())
                || serde_json::from_str::<LikeIdentity>(&row.identity).is_err()
                || row
                    .artist
                    .as_ref()
                    .is_some_and(|artist| row.reaction != "more" || artist.trim().is_empty())
                || row
                    .track_title
                    .as_ref()
                    .is_some_and(|title| row.reaction != "hide" || title.trim().is_empty())
                || row
                    .track_artist
                    .as_ref()
                    .is_some_and(|artist| row.reaction != "hide" || artist.trim().is_empty())
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        Ok(())
    }
}

impl SettingsSection {
    fn validate(&self) -> Result<()> {
        if let Some(appearance) = &self.appearance {
            appearance.validate()?;
        }
        if let Some(language) = &self.interface_language
            && language.trim().is_empty()
        {
            return Err(StoreError::BackupInvalid);
        }
        if let Some(profile) = &self.local_preferences
            && (!super::profile_preferences::valid_name(&profile.display_name)
                || !matches!(profile.download_mib_per_second, 0 | 1 | 4)
                || profile
                    .interface_size
                    .is_some_and(|size| !matches!(size, 90 | 100 | 115)))
        {
            return Err(StoreError::BackupInvalid);
        }
        if let Some(panel) = &self.panel {
            if !matches!(panel.tab.as_str(), "queue" | "track" | "lyrics") {
                return Err(StoreError::BackupInvalid);
            }
            if panel
                .width_dip
                .is_some_and(|width| !(1..=65535).contains(&width))
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        for layout in &self.collection_layout {
            if !matches!(layout.kind.as_str(), "albums" | "playlists" | "artists")
                || !matches!(layout.view.as_str(), "grid" | "list" | "compact")
                || !(112..=256).contains(&layout.card_edge)
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        if let Some(density) = &self.track_density
            && (!matches!(
                density.density.as_str(),
                "compact" | "standard" | "comfortable"
            ) || !(0..=15).contains(&density.hidden_columns)
                || density.playlist_widths.as_deref().is_some_and(|widths| {
                    !serde_json::from_str::<crate::appearance::PlaylistColumnWidths>(widths)
                        .is_ok_and(crate::appearance::PlaylistColumnWidths::is_valid)
                }))
        {
            return Err(StoreError::BackupInvalid);
        }
        if let Some(payload) = &self.mini_player {
            let geometry: MiniPlayerGeometry =
                serde_json::from_str(payload).map_err(|_| StoreError::BackupInvalid)?;
            geometry.validate().map_err(|_| StoreError::BackupInvalid)?;
        }
        if let Some(payload) = &self.sound_preferences {
            let preferences: SoundPreferences =
                serde_json::from_str(payload).map_err(|_| StoreError::BackupInvalid)?;
            preferences
                .validate()
                .map_err(|_| StoreError::BackupInvalid)?;
        }
        if let Some(payload) = &self.listening_preferences {
            let mut preferences: Preferences =
                serde_json::from_str(payload).map_err(|_| StoreError::BackupInvalid)?;
            preferences
                .validate()
                .map_err(|_| StoreError::BackupInvalid)?;
        }
        if let Some(payload) = &self.like_destinations {
            let defaults: Vec<Option<ProviderId>> =
                serde_json::from_str(payload).map_err(|_| StoreError::BackupInvalid)?;
            if defaults.is_empty() {
                return Err(StoreError::BackupInvalid);
            }
        }
        for provider in &self.sound_download_disabled {
            if provider.trim().is_empty() {
                return Err(StoreError::BackupInvalid);
            }
        }
        if let Some(antislop) = &self.antislop {
            let mut ids = HashSet::new();
            for track in &antislop.tracks {
                if track.track_id.is_empty()
                    || track.track_id.len() > 20
                    || !track.track_id.bytes().all(|byte| byte.is_ascii_digit())
                    || track.track_id.bytes().all(|byte| byte == b'0')
                    || !ids.insert(track.track_id.as_str())
                {
                    return Err(StoreError::BackupInvalid);
                }
            }
        }
        Ok(())
    }
}

impl AppearanceRow {
    fn validate(&self) -> Result<()> {
        if !matches!(
            self.glass_palette.as_str(),
            "auto"
                | "solar"
                | "abyss"
                | "ultraviolet"
                | "monochrome"
                | "ember"
                | "acid"
                | "glacier"
                | "rosewood"
        ) || !matches!(
            self.pattern.as_str(),
            "auto"
                | "thermal-flow"
                | "fluted-glass"
                | "interference"
                | "signal-distortion"
                | "optical-caustics"
                | "light-leak"
                | "gem-smoke"
                | "swirl"
                | "liquid-metal"
        ) || !matches!(
            self.quality.as_str(),
            "auto" | "ultra" | "high" | "balanced" | "eco" | "static"
        ) || !matches!(
            self.audio_profile.as_str(),
            "calm" | "balanced" | "immersive"
        ) || !matches!(
            self.lyrics_font.as_str(),
            "default" | "system-sans" | "serif"
        ) || !matches!(self.lyrics_size.as_str(), "small" | "standard" | "large")
            || !(0..=100).contains(&self.pattern_intensity)
            || !(0..=100).contains(&self.pattern_speed)
            || !(0..=127).contains(&self.effects)
            || !(0..=100).contains(&self.audio_sensitivity)
            || !(0..=63).contains(&self.audio_channels)
            || !(0..=100).contains(&self.surface_opacity)
            || !(0..=100).contains(&self.surface_blur)
        {
            return Err(StoreError::BackupInvalid);
        }
        Ok(())
    }
}

impl PlaylistsSection {
    fn validate(&self) -> Result<()> {
        let mut ids = HashSet::new();
        let mut folders = HashSet::new();
        for playlist in &self.playlists {
            if playlist.source_id <= 0
                || !ids.insert(playlist.source_id)
                || playlist.name.trim().is_empty()
                || playlist.revision < 0
            {
                return Err(StoreError::BackupInvalid);
            }
            if let Some(folder) = &playlist.folder
                && (folder.is_empty() || !folders.insert(folder.as_str()))
            {
                return Err(StoreError::BackupInvalid);
            }
            let mut ordinals = HashSet::new();
            for track in &playlist.tracks {
                if track.ordinal < 0
                    || !ordinals.insert(track.ordinal)
                    || track.path.is_empty()
                    || track.added.is_empty()
                    || track.duration.is_some_and(|duration| duration <= 0)
                    || track.embedded_cover_sha256.as_ref().is_some_and(|digest| {
                        digest.len() != 64
                            || !digest
                                .bytes()
                                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                    })
                {
                    return Err(StoreError::BackupInvalid);
                }
            }
        }
        Ok(())
    }
}

impl LikesSection {
    fn validate(&self) -> Result<()> {
        let mut favorites = HashSet::new();
        for row in &self.favorites {
            let scope_ok = match row.kind.as_str() {
                "local" => row.provider.is_empty() && row.profile_id.is_empty(),
                "guest" => !row.provider.is_empty() && row.profile_id.is_empty(),
                "account" => !row.provider.is_empty() && !row.profile_id.is_empty(),
                _ => false,
            };
            if !scope_ok
                || row.track_id.is_empty()
                || !favorites.insert((
                    row.kind.as_str(),
                    row.provider.as_str(),
                    row.profile_id.as_str(),
                    row.track_id.as_str(),
                ))
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        let mut identities = HashSet::new();
        for row in &self.local {
            if !identities.insert(row.identity.as_str()) {
                return Err(StoreError::BackupInvalid);
            }
            serde_json::from_str::<LikeIdentity>(&row.identity)
                .map_err(|_| StoreError::BackupInvalid)?;
            serde_json::from_str::<PlaylistTrack>(&row.payload)
                .map_err(|_| StoreError::BackupInvalid)?;
        }
        Ok(())
    }
}

impl PinsSection {
    fn validate(&self) -> Result<()> {
        let mut keys = HashSet::new();
        for row in &self.pins {
            let scope_ok = if row.provider.is_empty() {
                row.kind == "playlist"
                    && row
                        .local_playlist_id
                        .is_some_and(|id| row.object_id == id.to_string())
                    && row.title.is_none()
            } else {
                row.local_playlist_id.is_none()
                    && row
                        .title
                        .as_ref()
                        .is_some_and(|title| !title.trim().is_empty())
            };
            if !matches!(
                row.kind.as_str(),
                "playlist" | "album" | "artist" | "station"
            ) || row.object_id.is_empty()
                || row.position < 0
                || !scope_ok
                || !keys.insert((
                    row.kind.as_str(),
                    row.provider.as_str(),
                    row.profile_id.as_str(),
                    row.object_id.as_str(),
                ))
            {
                return Err(StoreError::BackupInvalid);
            }
        }
        Ok(())
    }
}

impl SpaceSection {
    fn validate(&self) -> Result<()> {
        let mut keys = HashSet::new();
        for row in &self.views {
            let kind =
                space_view::SpaceKind::parse(&row.scope_kind).ok_or(StoreError::BackupInvalid)?;
            if !space_view::valid_key(kind, &row.provider, &row.profile_id)
                || !space_view::valid_tab(&row.tab)
                || !keys.insert((
                    row.scope_kind.as_str(),
                    row.provider.as_str(),
                    row.profile_id.as_str(),
                    row.tab.as_str(),
                ))
            {
                return Err(StoreError::BackupInvalid);
            }
            serde_json::from_str::<Value>(&row.payload).map_err(|_| StoreError::BackupInvalid)?;
        }
        if let Some(selection) = &self.selection {
            let kind = space_view::SpaceKind::parse(&selection.scope_kind)
                .ok_or(StoreError::BackupInvalid)?;
            if !space_view::valid_key(kind, &selection.provider, &selection.profile_id) {
                return Err(StoreError::BackupInvalid);
            }
        }
        Ok(())
    }
}

fn compare_settings(
    incoming: &SettingsSection,
    existing: &SettingsSection,
    maps: &PreviewMaps,
) -> BackupSectionPreview {
    let mut total = 0u64;
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;
    let mut compare = |present: bool, same: bool, current: bool| {
        if !present {
            return;
        }
        total += 1;
        if same {
            duplicates += 1;
        } else if current {
            conflicts += 1;
        }
    };
    compare(
        incoming.appearance.is_some(),
        incoming.appearance == existing.appearance,
        existing.appearance.is_some(),
    );
    compare(
        incoming.interface_language.is_some(),
        incoming.interface_language == existing.interface_language,
        existing.interface_language.is_some(),
    );
    compare(
        incoming.local_preferences.is_some(),
        incoming.local_preferences == existing.local_preferences,
        existing.local_preferences.is_some(),
    );
    compare(
        incoming.panel.is_some(),
        incoming.panel == existing.panel,
        existing.panel.is_some(),
    );
    for layout in &incoming.collection_layout {
        let current = existing
            .collection_layout
            .iter()
            .find(|item| item.kind == layout.kind);
        compare(true, current == Some(layout), current.is_some());
    }
    compare(
        incoming.track_density.is_some(),
        incoming.track_density == existing.track_density,
        existing.track_density.is_some(),
    );
    compare(
        incoming.mini_player.is_some(),
        incoming.mini_player == existing.mini_player,
        existing.mini_player.is_some(),
    );
    compare(
        incoming.sound_preferences.is_some(),
        incoming.sound_preferences == existing.sound_preferences,
        existing.sound_preferences.is_some(),
    );
    compare(
        incoming.listening_preferences.is_some(),
        incoming.listening_preferences == existing.listening_preferences,
        existing.listening_preferences.is_some(),
    );
    compare(
        incoming.like_destinations.is_some(),
        incoming.like_destinations == existing.like_destinations,
        existing.like_destinations.is_some(),
    );
    for provider in &incoming.sound_download_disabled {
        compare(
            true,
            existing.sound_download_disabled.contains(provider),
            false,
        );
    }
    if let Some(incoming) = &incoming.antislop {
        total += 1 + incoming.tracks.len() as u64;
        if let Some(current) = &existing.antislop {
            if current.enabled == incoming.enabled {
                duplicates += 1;
            } else {
                conflicts += 1;
            }
            for track in &incoming.tracks {
                match current
                    .tracks
                    .iter()
                    .find(|item| item.track_id == track.track_id)
                {
                    Some(current) if current == track => duplicates += 1,
                    Some(_) => conflicts += 1,
                    None => {}
                }
            }
        }
    }
    if let Some(route) = &incoming.workspace_route {
        total += 1;
        match remap_route(route, &maps.playlists, &maps.smart) {
            None => skipped += 1,
            Some(route) => {
                if existing.workspace_route.as_deref() == Some(route.as_str()) {
                    duplicates += 1;
                } else if existing.workspace_route.is_some() {
                    conflicts += 1;
                }
            }
        }
    }
    let mut preview = BackupSectionPreview::fresh("settings", total, duplicates, conflicts);
    preview.skipped = skipped;
    preview
}

fn compare_playlists(
    incoming: &PlaylistsSection,
    existing: &PlaylistsSection,
) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut folders: HashSet<&str> = existing
        .playlists
        .iter()
        .filter_map(|item| item.folder.as_deref())
        .collect();
    for playlist in &incoming.playlists {
        let candidates: Vec<&PlaylistRow> = existing
            .playlists
            .iter()
            .filter(|item| item.name == playlist.name)
            .collect();
        if candidates.iter().any(|item| same_playlist(item, playlist)) {
            duplicates += 1;
        } else if !candidates.is_empty()
            || playlist
                .folder
                .as_deref()
                .is_some_and(|folder| folders.contains(folder))
        {
            conflicts += 1;
        } else if let Some(folder) = playlist.folder.as_deref() {
            folders.insert(folder);
        }
    }
    BackupSectionPreview::fresh(
        "playlists",
        incoming.playlists.len() as u64,
        duplicates,
        conflicts,
    )
}

fn compare_likes(incoming: &LikesSection, existing: &LikesSection) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let favorites: HashSet<(&str, &str, &str, &str)> = existing
        .favorites
        .iter()
        .map(|row| {
            (
                row.kind.as_str(),
                row.provider.as_str(),
                row.profile_id.as_str(),
                row.track_id.as_str(),
            )
        })
        .collect();
    for row in &incoming.favorites {
        if favorites.contains(&(
            row.kind.as_str(),
            row.provider.as_str(),
            row.profile_id.as_str(),
            row.track_id.as_str(),
        )) {
            duplicates += 1;
        }
    }
    let local: HashMap<&str, &str> = existing
        .local
        .iter()
        .map(|row| (row.identity.as_str(), row.payload.as_str()))
        .collect();
    for row in &incoming.local {
        match local.get(row.identity.as_str()) {
            Some(payload) if *payload == row.payload => duplicates += 1,
            Some(_) => conflicts += 1,
            None => {}
        }
    }
    BackupSectionPreview::fresh(
        "likes",
        (incoming.favorites.len() + incoming.local.len()) as u64,
        duplicates,
        conflicts,
    )
}

fn compare_pins(
    incoming: &PinsSection,
    existing: &PinsSection,
    maps: &PreviewMaps,
) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;
    let mut known: HashMap<(String, String, String, String), PinRow> = existing
        .pins
        .iter()
        .map(|row| {
            (
                (
                    row.kind.clone(),
                    row.provider.clone(),
                    row.profile_id.clone(),
                    row.object_id.clone(),
                ),
                row.clone(),
            )
        })
        .collect();
    for row in &incoming.pins {
        let (local_id, object_id) = match row.local_playlist_id {
            Some(source) => match maps.playlists.get(&source).copied() {
                Some(id) => (Some(id), id.to_string()),
                None => {
                    skipped += 1;
                    continue;
                }
            },
            None => (None, row.object_id.clone()),
        };
        let remapped = PinRow {
            local_playlist_id: local_id,
            object_id: object_id.clone(),
            ..row.clone()
        };
        let key = (
            row.kind.clone(),
            row.provider.clone(),
            row.profile_id.clone(),
            object_id,
        );
        match known.get(&key) {
            Some(current) if same_pin(current, &remapped) => duplicates += 1,
            Some(_) => conflicts += 1,
            None => {
                known.insert(key, remapped);
            }
        }
    }
    let mut preview =
        BackupSectionPreview::fresh("pins", incoming.pins.len() as u64, duplicates, conflicts);
    preview.skipped = skipped;
    preview
}

fn compare_history(
    incoming: &[HistoryRow],
    existing: &[HistoryRow],
    maps: &PreviewMaps,
) -> BackupSectionPreview {
    let mut current: HashSet<HistoryRow> = existing.iter().cloned().collect();
    let mut duplicates = 0u64;
    let mut skipped = 0u64;
    for row in incoming {
        let mut entry = row.clone();
        if entry.playlist_kind == "local" {
            let Some(source) = entry.playlist_id.parse::<i64>().ok() else {
                skipped += 1;
                continue;
            };
            let Some(mapped) = maps.playlists.get(&source) else {
                skipped += 1;
                continue;
            };
            entry.playlist_id = mapped.to_string();
        }
        if current.contains(&entry) {
            duplicates += 1;
        } else {
            current.insert(entry);
        }
    }
    let mut preview =
        BackupSectionPreview::fresh("listening-history", incoming.len() as u64, duplicates, 0);
    preview.skipped = skipped;
    preview
}

fn compare_video(incoming: &[VideoRow], existing: &[VideoRow]) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let current: HashMap<&str, &VideoRow> = existing
        .iter()
        .map(|row| (row.file_key.as_str(), row))
        .collect();
    for row in incoming {
        match current.get(row.file_key.as_str()) {
            Some(current) if current.position_ms == row.position_ms => duplicates += 1,
            Some(_) => conflicts += 1,
            None => {}
        }
    }
    BackupSectionPreview::fresh(
        "video-history",
        incoming.len() as u64,
        duplicates,
        conflicts,
    )
}

fn compare_smart(
    incoming: &[SmartPlaylistRow],
    existing: &[SmartPlaylistRow],
) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let current: HashMap<&str, &SmartPlaylistRow> = existing
        .iter()
        .map(|row| (row.name.as_str(), row))
        .collect();
    for row in incoming {
        match current.get(row.name.as_str()) {
            Some(current)
                if current.rules_version == row.rules_version && current.rules == row.rules =>
            {
                duplicates += 1
            }
            Some(_) => conflicts += 1,
            None => {}
        }
    }
    BackupSectionPreview::fresh(
        "smart-playlists",
        incoming.len() as u64,
        duplicates,
        conflicts,
    )
}

fn compare_space(
    incoming: &SpaceSection,
    existing: &SpaceSection,
    policy: ImportPolicy,
    maps: &PreviewMaps,
) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let mut skipped = 0u64;
    let current: HashMap<(&str, &str, &str, &str), &str> = existing
        .views
        .iter()
        .map(|row| {
            (
                (
                    row.scope_kind.as_str(),
                    row.provider.as_str(),
                    row.profile_id.as_str(),
                    row.tab.as_str(),
                ),
                row.payload.as_str(),
            )
        })
        .collect();
    for row in &incoming.views {
        match current.get(&(
            row.scope_kind.as_str(),
            row.provider.as_str(),
            row.profile_id.as_str(),
            row.tab.as_str(),
        )) {
            Some(payload) if *payload == row.payload => duplicates += 1,
            Some(_) => conflicts += 1,
            None => {}
        }
    }
    if let Some(selection) = &incoming.selection {
        if policy == ImportPolicy::Merge && existing.selection.is_some() {
            match &existing.selection {
                Some(current)
                    if current.scope_kind == selection.scope_kind
                        && current.provider == selection.provider
                        && current.profile_id == selection.profile_id =>
                {
                    duplicates += 1
                }
                Some(_) => conflicts += 1,
                None => {}
            }
        } else if selection.scope_kind == "profile"
            && !maps
                .accounts
                .contains(&(selection.provider.clone(), selection.profile_id.clone()))
        {
            skipped += 1;
        } else {
            match &existing.selection {
                Some(current)
                    if current.scope_kind == selection.scope_kind
                        && current.provider == selection.provider
                        && current.profile_id == selection.profile_id =>
                {
                    duplicates += 1
                }
                Some(_) => conflicts += 1,
                None => {}
            }
        }
    }
    let incoming_total = incoming.views.len() as u64 + u64::from(incoming.selection.is_some());
    let mut preview = BackupSectionPreview::fresh("space", incoming_total, duplicates, conflicts);
    preview.skipped = skipped;
    preview
}

fn compare_recommendations(
    incoming: &[RecommendationRow],
    existing: &[RecommendationRow],
) -> BackupSectionPreview {
    let mut duplicates = 0u64;
    let mut conflicts = 0u64;
    let current: HashMap<&str, &str> = existing
        .iter()
        .map(|row| (row.identity.as_str(), row.reaction.as_str()))
        .collect();
    for row in incoming {
        match current.get(row.identity.as_str()) {
            Some(reaction) if *reaction == row.reaction => duplicates += 1,
            Some(_) => conflicts += 1,
            None => {}
        }
    }
    BackupSectionPreview::fresh(
        "recommendations",
        incoming.len() as u64,
        duplicates,
        conflicts,
    )
}

pub(crate) fn cli() -> Option<i32> {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() != Some("--profile-backup") {
        return None;
    }
    let remaining: Vec<String> = arguments.collect();
    match run_cli(&remaining) {
        Ok(output) => {
            println!("{output}");
            Some(0)
        }
        Err(error) => {
            eprintln!("{error}");
            Some(2)
        }
    }
}

fn run_cli(arguments: &[String]) -> Result<String> {
    let mut command = None;
    let mut path = None;
    let mut profile = None;
    let mut replace = false;
    let mut partial = false;
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "export" | "preview" | "import" => command = Some(argument.clone()),
            "--replace" => replace = true,
            "--partial" => partial = true,
            "--profile" => {
                profile = Some(arguments.next().ok_or(StoreError::NoProfileFolder)?.clone());
            }
            value if !value.starts_with('-') => path = Some(value.to_owned()),
            _ => return Err(StoreError::BackupUnsupported),
        }
    }
    let command = command.ok_or(StoreError::BackupUnsupported)?;
    let path = path.ok_or(StoreError::BackupUnsupported)?;
    if replace && command == "export" {
        return Err(StoreError::BackupUnsupported);
    }
    if partial && command != "export" {
        return Err(StoreError::BackupUnsupported);
    }
    let directory = match profile {
        Some(directory) => std::path::PathBuf::from(directory),
        None => Store::profile_directory()?,
    };
    let store = Store::open(directory)?;
    match command.as_str() {
        "export" => {
            let bytes = if partial {
                store.save_profile_backup_with(&path, ExportPolicy::Partial)?
            } else {
                store.save_profile_backup(&path)?
            };
            Ok(serde_json::to_string_pretty(&json!({
                "command": "export",
                "path": path,
                "bytes": bytes,
                "partial": partial,
            }))?)
        }
        "preview" => {
            let bytes = read_backup_file(Path::new(&path))?;
            let preview = if replace {
                store.preview_profile_backup_with(&bytes, ImportPolicy::Replace)?
            } else {
                store.preview_profile_backup(&bytes)?
            };
            let response = json!({
                "format_version": preview.format_version,
                "schema_version": preview.schema_version,
                "created_at_ms": preview.created_at_ms,
                "app_version": preview.app_version,
                "incoming": preview.incoming(),
                "duplicates": preview.duplicates(),
                "conflicts": preview.conflicts(),
                "skipped": preview.skipped(),
                "sections": preview.sections,
                "warnings": preview.warnings,
            });
            Ok(serde_json::to_string_pretty(&response)?)
        }
        "import" => {
            let bytes = read_backup_file(Path::new(&path))?;
            let policy = if replace {
                ImportPolicy::Replace
            } else {
                ImportPolicy::Merge
            };
            let report = store.import_profile_backup(&bytes, policy)?;
            Ok(serde_json::to_string_pretty(&report)?)
        }
        _ => Err(StoreError::BackupUnsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_rules_survive_backup_and_require_their_schema() {
        use crate::storage::SmartSource;

        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let dynamic = source
            .create_smart_playlist(
                "Dynamic",
                &SmartPlaylistRules {
                    source: SmartSource::Provider(ProviderId::Spotify),
                    ..Default::default()
                },
            )
            .unwrap();
        let exact = source
            .create_smart_playlist(
                "Account",
                &SmartPlaylistRules {
                    source: SmartSource::Account {
                        provider: ProviderId::Spotify,
                        profile_id: "first".into(),
                    },
                    ..Default::default()
                },
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let file: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(file["schema_version"], crate::storage::MIGRATIONS.len());
        assert_eq!(file["sections"]["smart_playlists"][0]["rules_version"], 1);
        assert_eq!(
            file["sections"]["smart_playlists"][1]["rules_version"],
            ACCOUNT_RULES_VERSION
        );

        let target_path = directory.path().join("target");
        let target = Store::open(&target_path).unwrap();
        target.connect().unwrap().execute_batch(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES ('spotify', 'second', 'Other account', '{}', 'stub-ref');
             INSERT INTO account_source VALUES ('spotify', 'second');",
        ).unwrap();
        target
            .preview_profile_backup_with(&bytes, ImportPolicy::Merge)
            .unwrap();
        target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        drop(target);
        let target = Store::open(&target_path).unwrap();
        assert_eq!(
            target.smart_playlists().unwrap(),
            vec![exact.clone(), dynamic.clone()]
        );
        let edit = target
            .update_smart_playlist(&exact, "Renamed", &exact.rules)
            .unwrap()
            .unwrap();
        assert_eq!(edit.rules, exact.rules);
        assert!(target.delete_smart_playlist(&edit).unwrap());
        target
            .preview_profile_backup_with(&bytes, ImportPolicy::Replace)
            .unwrap();
        target
            .import_profile_backup(&bytes, ImportPolicy::Replace)
            .unwrap();
        assert_eq!(
            target.smart_playlists().unwrap(),
            vec![exact.clone(), dynamic.clone()]
        );

        let mut spoofed = file.clone();
        spoofed["schema_version"] = json!(ACCOUNT_BINDING_SCHEMA_VERSION - 1);
        let mut unknown = file.clone();
        unknown["sections"]["smart_playlists"][1]["rules_version"] = json!(3);
        let mut missing_profile = file.clone();
        missing_profile["sections"]["smart_playlists"][1]["rules"] = json!(
            r#"{"source":{"account":{"provider":"spotify"}},"artist":null,"history":"any","liked":"any"}"#
        );
        let mut misversioned = file.clone();
        misversioned["sections"]["smart_playlists"][1]["rules_version"] = json!(1);
        for invalid in [spoofed, unknown, missing_profile, misversioned] {
            let invalid = reseal(invalid);
            assert!(matches!(
                target.preview_profile_backup(&invalid),
                Err(StoreError::BackupInvalid)
            ));
            assert!(matches!(
                target.import_profile_backup(&invalid, ImportPolicy::Replace),
                Err(StoreError::BackupInvalid)
            ));
            assert_eq!(
                target.smart_playlists().unwrap(),
                vec![exact.clone(), dynamic.clone()]
            );
        }

        let mut legacy = file;
        legacy["schema_version"] = json!(ACCOUNT_BINDING_SCHEMA_VERSION - 1);
        legacy["sections"]["smart_playlists"]
            .as_array_mut()
            .unwrap()
            .pop();
        let legacy = reseal(legacy);
        target
            .import_profile_backup(&legacy, ImportPolicy::Merge)
            .unwrap();
        assert_eq!(target.smart_playlists().unwrap(), vec![exact, dynamic]);
    }
    use rusqlite::params;

    fn insert_playlist(
        connection: &Connection,
        name: &str,
        path: &Path,
        title: &str,
        folder: Option<&Path>,
    ) -> i64 {
        connection
            .execute(
                "INSERT INTO local_playlist (name, revision) VALUES (?1, 3)",
                [name],
            )
            .unwrap();
        let id = connection.last_insert_rowid();
        insert_track(connection, id, 0, path, title);
        if let Some(folder) = folder {
            connection
                .execute(
                    "INSERT INTO local_playlist_folder (playlist_id, path) VALUES (?1, ?2)",
                    params![id, folder.to_string_lossy()],
                )
                .unwrap();
        }
        id
    }

    fn insert_track(
        connection: &Connection,
        playlist: i64,
        ordinal: i64,
        path: &Path,
        title: &str,
    ) {
        connection
            .execute(
                "INSERT INTO local_playlist_track
                    (playlist_id, ordinal, path, title, artist, album, duration, added)
                 VALUES (?1, ?2, ?3, ?4, 'Artist', 'Album', 210, '2026-12-07T10:00:00Z')",
                params![playlist, ordinal, path.to_string_lossy(), title],
            )
            .unwrap();
    }

    fn track_json(id: &str) -> String {
        format!(
            r#"{{"id":"{id}","title":"Track","artist":"Artist","album":null,"artwork":null,"added":null,"duration":210,"media":null}}"#
        )
    }

    fn sound_json() -> &'static str {
        r#"{"quality":null,"time_to_sound_ms":null,"reason":null}"#
    }

    fn smart_rules() -> &'static str {
        r#"{"source":"any","artist":null,"history":"any","liked":"any"}"#
    }

    fn sample_profile(store: &Store, track: &Path) -> i64 {
        let connection = store.connect().unwrap();
        let folder = track.parent().unwrap();
        let playlist = insert_playlist(&connection, "Morning mix", track, "First", Some(folder));
        connection
            .execute(
                "INSERT INTO favorite_track (kind, provider, profile_id, track_id)
                 VALUES ('local', '', '', 'local-track')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO liked_local_record (identity, payload)
                 VALUES ('{\"provider\":null,\"profile\":null,\"id\":\"file\"}', ?1)",
                [track_json("file")],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pinned_object
                    (kind, provider, profile_id, object_id, local_playlist_id, title, artwork, link,
                     position)
                 VALUES ('playlist', '', '', ?1, ?2, NULL, NULL, NULL, 0)",
                params![playlist.to_string(), playlist],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pinned_object
                    (kind, provider, profile_id, object_id, local_playlist_id, title, artwork, link,
                     position)
                 VALUES ('album', 'spotify', 'listener', 'album-1', NULL, 'Album', NULL, NULL, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO listening_history
                    (started, playlist_kind, provider, profile_id, playlist_id, platform,
                     source_kind, source_provider, track, sound_details)
                 VALUES (1700000000, 'local', '', '', ?1, '', 'local', '', ?2, NULL)",
                params![playlist.to_string(), track_json("first")],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO listening_history
                    (started, playlist_kind, provider, profile_id, playlist_id, platform,
                     source_kind, source_provider, track, sound_details)
                 VALUES (1700000100, 'source', 'spotify', 'listener', 'playlist-1', 'spotify',
                         'stream', 'spotify', ?1, ?2)",
                params![track_json("second"), sound_json()],
            )
            .unwrap();
        let key = [7u8; 32];
        connection
            .execute(
                "INSERT INTO local_video_resume (file_key, position_ms, saved_at_ms)
                 VALUES (?1, 125000, 1700000200000)",
                [key.as_slice()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO appearance (id, glass_palette, pattern, quality, lyrics_font, lyrics_size)
                 VALUES (1, 'rosewood', 'auto', 'high', 'serif', 'large')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO interface_language (singleton, language_tag) VALUES (1, 'en')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO workspace_route (id, payload) VALUES (1, '\"Home\"')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO right_panel (id, is_open, tab, autoplay, width_dip)
                 VALUES (1, 1, 'lyrics', 1, 360)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO collection_layout (kind, view, card_edge)
                 VALUES ('albums', 'grid', 180), ('artists', 'list', 160)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO track_density (id, density, hidden_columns) VALUES (1, 'compact', 3)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO mini_player_geometry (singleton, payload)
                 VALUES (1, '{\"width\":320.0,\"height\":180.0}')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO sound_preferences (singleton, payload) VALUES (1, '{}')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO listening_preferences (singleton, payload) VALUES (1, '{}')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO like_destinations (id, payload) VALUES (1, '[null]')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO sound_download_disabled (provider) VALUES ('soundcloud')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO antislop_setting (singleton, enabled) VALUES (1, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO antislop_track (track_id, title, artist, restored)
                 VALUES ('12345', 'Title', 'Artist', 0)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO smart_playlist_rule (name, rules_version, rules)
                 VALUES ('Favourites', 1, ?1)",
                [smart_rules()],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO space_view (scope_kind, provider, profile_id, tab, payload)
                 VALUES ('local', '', '', 'tracks', '{\"density\":\"compact\"}')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO space_selection (id, scope_kind, provider, profile_id)
                 VALUES (1, 'local', '', '')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO recommendation_reaction
                    (identity, reaction, artist, track_title, track_artist)
                 VALUES ('{\"provider\":\"spotify\",\"profile\":\"listener\",\"id\":\"t1\"}',
                         'hide', NULL, 'Hidden', 'Artist')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO account
                    (provider, profile_id, display_name, capabilities, credential_ref)
                 VALUES ('spotify', 'listener', 'Listener', '{}', 'SECRET-REF')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO credential_cleanup (provider, credential_ref)
                 VALUES ('spotify', 'SECRET-OLD-REF')",
                [],
            )
            .unwrap();
        playlist
    }

    #[test]
    fn export_then_replace_restores_the_whole_user_profile() {
        use super::super::ProfilePreferenceChange;

        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let source_folder = directory.path().join("source-downloads");
        let target_folder = directory.path().join("target-downloads");
        fs::create_dir(&source_folder).unwrap();
        fs::create_dir(&target_folder).unwrap();
        for change in [
            ProfilePreferenceChange::DisplayName("Моя музыка".into()),
            ProfilePreferenceChange::AutoRefresh(false),
            ProfilePreferenceChange::DownloadSpeed(4),
            ProfilePreferenceChange::InterfaceSize(115),
            ProfilePreferenceChange::DownloadFolder(Some(source_folder)),
        ] {
            source.save_profile_preference(change).unwrap();
        }
        let bytes = source.export_profile_backup().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("SECRET-REF"));
        assert!(!text.contains("SECRET-OLD-REF"));
        assert!(!text.contains("credential_ref"));
        assert!(!text.contains("liked_remote_change"));
        assert!(!text.contains("source-downloads"));

        let target = Store::open(directory.path().join("target")).unwrap();
        target
            .save_profile_preference(ProfilePreferenceChange::DownloadFolder(Some(
                target_folder.clone(),
            )))
            .unwrap();
        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert_eq!(preview.conflicts(), 0);
        assert_eq!(preview.duplicates(), 0);
        assert!(preview.incoming() > 0);

        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Replace)
            .unwrap();
        assert_eq!(report.policy, ImportPolicy::Replace);
        assert!(report.restart_required);
        let restored = read_sections(&target.connect().unwrap()).unwrap();
        let original = read_sections(&source.connect().unwrap()).unwrap();
        assert_eq!(restored, original);
        assert_eq!(
            target.profile_preferences().unwrap().download_folder,
            Some(target_folder.canonicalize().unwrap()),
        );
        let accounts: i64 = target
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM account", [], |row| row.get(0))
            .unwrap();
        assert_eq!(accounts, 0);
    }

    #[test]
    fn merge_keeps_existing_data_and_reports_conflicts() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let first = directory.path().join("first.flac");
        let second = directory.path().join("second.flac");
        fs::write(&first, b"audio").unwrap();
        fs::write(&second, b"audio").unwrap();
        let source_connection = source.connect().unwrap();
        let source_shared = insert_playlist(&source_connection, "Shared", &first, "Shared", None);
        insert_playlist(
            &source_connection,
            "Changed",
            &second,
            "Source version",
            None,
        );
        source_connection
            .execute(
                "INSERT INTO pinned_object
                    (kind, provider, profile_id, object_id, local_playlist_id, title, artwork, link,
                     position)
                 VALUES ('playlist', '', '', ?1, ?2, NULL, NULL, NULL, 0)",
                params![source_shared.to_string(), source_shared],
            )
            .unwrap();
        source_connection
            .execute(
                "INSERT INTO listening_history
                    (started, playlist_kind, provider, profile_id, playlist_id, platform,
                     source_kind, source_provider, track, sound_details)
                 VALUES (1700000000, 'local', '', '', ?1, '', 'local', '', ?2, NULL)",
                params![source_shared.to_string(), track_json("first")],
            )
            .unwrap();
        source_connection
            .execute(
                "INSERT INTO workspace_route (id, payload) VALUES (1, ?1)",
                [format!(
                    r#"{{"Playlist":{{"key":{{"Local":{source_shared}}},"name":"Shared","artwork":null,"link":null}}}}"#
                )],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();

        let target = Store::open(directory.path().join("target")).unwrap();
        let target_connection = target.connect().unwrap();
        let target_changed = insert_playlist(
            &target_connection,
            "Changed",
            &first,
            "Target version",
            None,
        );
        let shared = insert_playlist(&target_connection, "Shared", &first, "Shared", None);
        insert_playlist(&target_connection, "Extra", &second, "Extra", None);

        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert_eq!(preview.duplicates(), 1);
        assert_eq!(preview.conflicts(), 1);

        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let playlists = report
            .sections
            .iter()
            .find(|section| section.name == "playlists")
            .unwrap();
        assert_eq!(playlists.inserted, 0);
        assert_eq!(playlists.duplicates, 1);
        assert_eq!(playlists.conflicts, 1);
        let total: i64 = target_connection
            .query_row("SELECT COUNT(*) FROM local_playlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 3);
        let title: String = target_connection
            .query_row(
                "SELECT title FROM local_playlist_track WHERE playlist_id = ?1",
                [target_changed],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(title, "Target version");
        let (pinned, object): (i64, String) = target_connection
            .query_row(
                "SELECT local_playlist_id, object_id FROM pinned_object",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(pinned, shared);
        assert_eq!(object, shared.to_string());
        let history: String = target_connection
            .query_row("SELECT playlist_id FROM listening_history", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(history, shared.to_string());
        let route: String = target_connection
            .query_row(
                "SELECT payload FROM workspace_route WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(route.contains(&format!(r#""Local":{shared}"#)));
        assert!(!route.contains(&format!(r#""Local":{source_shared}"#)));
    }

    #[test]
    fn a_damaged_archive_is_rejected_without_touching_the_profile() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let mut bytes = source.export_profile_backup().unwrap();
        let position = bytes.len() / 2;
        bytes[position] ^= 0x01;

        let target = Store::open(directory.path().join("target")).unwrap();
        let connection = target.connect().unwrap();
        insert_playlist(&connection, "Existing", &track, "Existing", None);
        assert!(matches!(
            target.preview_profile_backup(&bytes),
            Err(StoreError::BackupInvalid)
        ));
        assert!(matches!(
            target.import_profile_backup(&bytes, ImportPolicy::Replace),
            Err(StoreError::BackupInvalid)
        ));
        let total: i64 = connection
            .query_row("SELECT COUNT(*) FROM local_playlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 1);
    }

    #[test]
    fn tampering_with_the_payload_is_detected_by_the_checksum() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["sections"]["playlists"]["playlists"][0]["name"] = json!("Renamed");
        let tampered = serde_json::to_vec(&value).unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.preview_profile_backup(&tampered),
            Err(StoreError::BackupInvalid)
        ));
    }

    #[test]
    fn a_pre_release_format_version_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["format_version"] = json!(1);
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.preview_profile_backup(&sealed),
            Err(StoreError::BackupUnsupported)
        ));
    }

    #[test]
    fn a_backup_from_a_newer_schema_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        let newer = MIGRATIONS.len() as i64 + 1;
        value["schema_version"] = json!(newer);
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.import_profile_backup(&sealed, ImportPolicy::Merge),
            Err(StoreError::BackupNewer(version)) if version == newer
        ));
    }

    #[test]
    fn a_constraint_failure_rolls_back_every_section() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let bytes = source.export_profile_backup().unwrap();

        let target = Store::open(directory.path().join("target")).unwrap();
        let connection = target.connect().unwrap();
        insert_playlist(&connection, "Existing", &track, "Existing", None);
        connection
            .execute_batch(
                "CREATE TRIGGER backup_failure BEFORE INSERT ON favorite_track
                 BEGIN SELECT RAISE(ABORT, 'forced'); END;",
            )
            .unwrap();
        let before = read_sections(&connection).unwrap();
        assert!(
            target
                .import_profile_backup(&bytes, ImportPolicy::Replace)
                .is_err()
        );
        assert_eq!(read_sections(&connection).unwrap(), before);
    }

    #[test]
    fn preview_reports_missing_local_files() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("missing.flac");
        let connection = source.connect().unwrap();
        insert_playlist(&connection, "Gone", &track, "Gone", None);
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert!(
            preview
                .warnings
                .contains(&BackupWarning::MissingLocalFiles(1))
        );
        serde_json::to_string(&preview).unwrap();
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Replace)
            .unwrap();
        serde_json::to_string(&report).unwrap();
    }

    #[test]
    fn settings_conflicts_keep_the_existing_values_in_merge_mode() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        source
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO appearance (id, glass_palette) VALUES (1, 'rosewood')",
                [],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        target
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO appearance (id, glass_palette) VALUES (1, 'abyss')",
                [],
            )
            .unwrap();
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let settings = report
            .sections
            .iter()
            .find(|section| section.name == "settings")
            .unwrap();
        assert_eq!(settings.conflicts, 1);
        assert_eq!(settings.inserted, 0);
        let palette: String = target
            .connect()
            .unwrap()
            .query_row(
                "SELECT glass_palette FROM appearance WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(palette, "abyss");
    }

    #[test]
    fn an_older_backup_without_newer_sections_imports_with_a_warning() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        source
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO appearance (id, glass_palette) VALUES (1, 'solar')",
                [],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        let legacy = COMPLETE_SECTIONS_SCHEMA - 1;
        value["schema_version"] = json!(legacy);
        let sections = value["sections"].as_object_mut().unwrap();
        sections.remove("video_history");
        sections.remove("recommendation_reactions");
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        let preview = target.preview_profile_backup(&sealed).unwrap();
        assert!(preview.warnings.iter().any(|warning| matches!(
            warning,
            BackupWarning::SchemaBehind { backup, current }
                if *backup == legacy && *current == MIGRATIONS.len() as i64
        )));
        let report = target
            .import_profile_backup(&sealed, ImportPolicy::Replace)
            .unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| matches!(warning, BackupWarning::SchemaBehind { .. }))
        );
        let palette: String = target
            .connect()
            .unwrap()
            .query_row(
                "SELECT glass_palette FROM appearance WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(palette, "solar");
    }

    #[test]
    fn a_folder_that_belongs_to_another_playlist_is_a_conflict() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let folder = directory.path().join("music");
        fs::create_dir_all(&folder).unwrap();
        let track = folder.join("one.flac");
        fs::write(&track, b"audio").unwrap();
        insert_playlist(
            &source.connect().unwrap(),
            "Source folder",
            &track,
            "One",
            Some(&folder),
        );
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let connection = target.connect().unwrap();
        insert_playlist(&connection, "Target folder", &track, "One", Some(&folder));
        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert_eq!(preview.conflicts(), 1);
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let playlists = report
            .sections
            .iter()
            .find(|section| section.name == "playlists")
            .unwrap();
        assert_eq!(playlists.inserted, 0);
        assert_eq!(playlists.conflicts, 1);
        let total: i64 = connection
            .query_row("SELECT COUNT(*) FROM local_playlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 1);
    }

    #[test]
    fn a_profile_selection_without_its_account_is_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        source
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO space_selection (id, scope_kind, provider, profile_id)
                 VALUES (1, 'profile', 'spotify', 'listener')",
                [],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Replace)
            .unwrap();
        let space = report
            .sections
            .iter()
            .find(|section| section.name == "space")
            .unwrap();
        assert_eq!(space.skipped, 1);
        let selection: Option<String> = target
            .connect()
            .unwrap()
            .query_row(
                "SELECT scope_kind FROM space_selection WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(selection, None);
    }

    #[test]
    fn a_reordered_archive_with_a_valid_digest_is_accepted() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let bytes = source.export_profile_backup().unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let sealed = reseal(reorder(&value));
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(target.preview_profile_backup(&sealed).is_ok());
    }

    #[test]
    fn invalid_domain_payloads_are_rejected_before_the_transaction() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["sections"]["listening_history"][0]["track"] = json!("not-json");
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.preview_profile_backup(&sealed),
            Err(StoreError::BackupInvalid)
        ));
        assert!(matches!(
            target.import_profile_backup(&sealed, ImportPolicy::Replace),
            Err(StoreError::BackupInvalid)
        ));
        let total: i64 = target
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM local_playlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 0);
    }

    #[test]
    fn an_antislop_id_outside_the_schema_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let connection = source.connect().unwrap();
        connection
            .execute(
                "INSERT INTO antislop_setting (singleton, enabled) VALUES (1, 1)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO antislop_track (track_id, title, artist, restored)
                 VALUES ('12345', 'Title', 'Artist', 0)",
                [],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["sections"]["settings"]["antislop"]["tracks"][0]["track_id"] =
            json!("123456789012345678901");
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.preview_profile_backup(&sealed),
            Err(StoreError::BackupInvalid)
        ));
    }

    #[test]
    fn unsafe_local_paths_are_not_probed() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let connection = source.connect().unwrap();
        insert_playlist(
            &connection,
            "Network",
            Path::new(r"\\server\share\track.flac"),
            "Network",
            None,
        );
        insert_playlist(
            &connection,
            "Device",
            Path::new(r"\\.\pipe\mediadeka"),
            "Device",
            None,
        );
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert!(
            preview
                .warnings
                .contains(&BackupWarning::UnverifiedLocalPaths(2))
        );
    }

    #[test]
    fn a_connected_account_is_reported_before_replace() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        target
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO account
                    (provider, profile_id, display_name, capabilities, credential_ref)
                 VALUES ('spotify', 'listener', 'Listener', '{}', 'REF')",
                [],
            )
            .unwrap();
        target
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES ('spotify', 'listener')",
                [],
            )
            .unwrap();
        let preview = target
            .preview_profile_backup_with(&bytes, ImportPolicy::Replace)
            .unwrap();
        assert!(
            preview
                .warnings
                .contains(&BackupWarning::ConnectedAccountsAffected(1))
        );
    }

    #[test]
    fn a_route_to_a_missing_playlist_is_skipped_in_merge() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        let source_connection = source.connect().unwrap();
        let playlist = insert_playlist(&source_connection, "Changed", &track, "Source", None);
        source_connection
            .execute(
                "INSERT INTO workspace_route (id, payload) VALUES (1, ?1)",
                [format!(
                    r#"{{"Playlist":{{"key":{{"Local":{playlist}}},"name":"Changed","artwork":null,"link":null}}}}"#
                )],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let connection = target.connect().unwrap();
        insert_playlist(&connection, "Changed", &track, "Target", None);
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let settings = report
            .sections
            .iter()
            .find(|section| section.name == "settings")
            .unwrap();
        assert_eq!(settings.skipped, 1);
        let route: Option<String> = connection
            .query_row(
                "SELECT payload FROM workspace_route WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(route, None);
    }

    #[test]
    fn replace_preserves_smart_playlist_ids_for_restored_routes() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let connection = source.connect().unwrap();
        connection
            .execute(
                "INSERT INTO smart_playlist_rule (name, rules_version, rules) VALUES ('Favourites', 1, ?1)",
                [smart_rules()],
            )
            .unwrap();
        let id = connection.last_insert_rowid();
        connection
            .execute(
                "INSERT INTO workspace_route (id, payload) VALUES (1, ?1)",
                [format!(r#"{{"SmartPlaylist":{id}}}"#)],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        target
            .import_profile_backup(&bytes, ImportPolicy::Replace)
            .unwrap();
        let restored: i64 = target
            .connect()
            .unwrap()
            .query_row("SELECT id FROM smart_playlist_rule", [], |row| row.get(0))
            .unwrap();
        assert_eq!(restored, id);
        let route: String = target
            .connect()
            .unwrap()
            .query_row(
                "SELECT payload FROM workspace_route WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(route, format!(r#"{{"SmartPlaylist":{id}}}"#));
    }

    #[test]
    fn merge_deduplicates_identical_source_playlists_and_their_links() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        let connection = source.connect().unwrap();
        let first = insert_playlist(&connection, "Shared", &track, "One", None);
        let second = insert_playlist(&connection, "Shared", &track, "One", None);
        for (index, playlist) in [first, second].into_iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO pinned_object
                        (kind, provider, profile_id, object_id, local_playlist_id, title, artwork,
                         link, position)
                     VALUES ('playlist', '', '', ?1, ?2, NULL, NULL, NULL, ?3)",
                    params![playlist.to_string(), playlist, index as i64],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO listening_history
                        (started, playlist_kind, provider, profile_id, playlist_id, platform,
                         source_kind, source_provider, track, sound_details)
                     VALUES (1700000000, 'local', '', '', ?1, '', 'local', '', ?2, NULL)",
                    params![playlist.to_string(), track_json("one")],
                )
                .unwrap();
        }
        let bytes = source.export_profile_backup().unwrap();

        let target = Store::open(directory.path().join("target")).unwrap();
        let target_connection = target.connect().unwrap();
        let shared = insert_playlist(&target_connection, "Shared", &track, "One", None);
        let preview = target.preview_profile_backup(&bytes).unwrap();
        let pins = preview
            .sections
            .iter()
            .find(|section| section.name == "pins")
            .unwrap();
        assert_eq!(pins.incoming, 2);
        assert_eq!(pins.conflicts, 1);
        assert_eq!(pins.skipped, 0);
        let history = preview
            .sections
            .iter()
            .find(|section| section.name == "listening-history")
            .unwrap();
        assert_eq!(history.incoming, 2);
        assert_eq!(history.duplicates, 1);
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let pins = report
            .sections
            .iter()
            .find(|section| section.name == "pins")
            .unwrap();
        assert_eq!(pins.inserted, 1);
        assert_eq!(pins.conflicts, 1);
        let stored: Vec<(String, i64)> = target_connection
            .prepare("SELECT object_id, local_playlist_id FROM pinned_object")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(stored, vec![(shared.to_string(), shared)]);
        let history = report
            .sections
            .iter()
            .find(|section| section.name == "listening-history")
            .unwrap();
        assert_eq!(history.inserted, 1);
        assert_eq!(history.duplicates, 1);
    }

    #[test]
    fn preview_replace_reports_a_route_to_a_missing_playlist() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        let connection = source.connect().unwrap();
        insert_playlist(&connection, "Present", &track, "One", None);
        connection
            .execute(
                "INSERT INTO workspace_route (id, payload) VALUES (1, ?1)",
                [r#"{"Playlist":{"key":{"Local":999},"name":"Missing","artwork":null,"link":null}}"#],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        let preview = target
            .preview_profile_backup_with(&bytes, ImportPolicy::Replace)
            .unwrap();
        let settings = preview
            .sections
            .iter()
            .find(|section| section.name == "settings")
            .unwrap();
        assert_eq!(settings.skipped, 1);
    }

    #[test]
    fn partial_backup_refuses_replace_and_merges_into_nonempty_profile() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        let connection = source.connect().unwrap();
        insert_playlist(&connection, "Kept", &track, "One", None);
        connection
            .execute(
                "INSERT INTO credential_cleanup (provider, credential_ref) VALUES ('spotify', 'source-only-marker')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO listening_history
                    (started, playlist_kind, provider, profile_id, playlist_id, platform,
                     source_kind, source_provider, track, sound_details)
                 VALUES (1, 'local', '', '', '1', '', 'local', '', 'not-json', NULL)",
                [],
            )
            .unwrap();
        assert!(matches!(
            source.export_profile_backup(),
            Err(StoreError::BackupInvalid)
        ));
        let bytes = source
            .export_profile_backup_with(ExportPolicy::Partial)
            .unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(
            !std::str::from_utf8(&bytes)
                .unwrap()
                .contains("source-only-marker")
        );
        sample_profile(&target, &track);
        let before = read_sections(&target.connect().unwrap()).unwrap();
        assert!(!before.listening_history.is_empty());
        assert!(matches!(
            target.preview_profile_backup_with(&bytes, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert!(matches!(
            target.import_profile_backup(&bytes, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert_eq!(read_sections(&target.connect().unwrap()).unwrap(), before);
        let preview = target.preview_profile_backup(&bytes).unwrap();
        assert!(preview.warnings.iter().any(|warning| matches!(
            warning,
            BackupWarning::OmittedSections { sections }
                if sections == &vec!["listening-history".to_owned()]
        )));
        assert_eq!(
            preview
                .sections
                .iter()
                .find(|section| section.name == "playlists")
                .unwrap()
                .incoming,
            1
        );
        target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let after = read_sections(&target.connect().unwrap()).unwrap();
        assert_eq!(after.listening_history, before.listening_history);
        let total: i64 = target
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM local_playlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(total, 2);
    }

    #[test]
    fn current_schema_missing_section_does_not_replace_nonempty_profile() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let target_directory = directory.path().join("target");
        let target = Store::open(&target_directory).unwrap();
        let track = directory.path().join("track.flac");
        fs::write(&track, b"synthetic path fixture").unwrap();
        insert_playlist(&source.connect().unwrap(), "Recovered", &track, "One", None);
        sample_profile(&target, &track);
        let before = read_sections(&target.connect().unwrap()).unwrap();
        assert!(!before.listening_history.is_empty());

        let complete = source.export_profile_backup().unwrap();
        let mut archive: Value = serde_json::from_slice(&complete).unwrap();
        assert_eq!(archive["omitted"], json!([]));
        assert_eq!(archive["sections"]["listening_history"], json!([]));
        for key in archive["sections"].as_object().unwrap().keys() {
            let mut sections = archive["sections"].clone();
            sections.as_object_mut().unwrap().remove(key);
            let mut omitted = Vec::new();
            mark_missing_sections(&sections, &mut omitted).unwrap();
            assert_eq!(omitted.len(), 1, "{key}");
        }
        assert!(
            target
                .preview_profile_backup_with(&complete, ImportPolicy::Replace)
                .is_ok()
        );
        archive["sections"]
            .as_object_mut()
            .unwrap()
            .remove("listening_history");
        let incomplete = reseal(archive);
        let database = target_directory.join(super::super::DATABASE);
        let db_before = fs::read(&database).unwrap();
        assert!(matches!(
            target.preview_profile_backup_with(&incomplete, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert!(matches!(
            target.import_profile_backup(&incomplete, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert_eq!(fs::read(&database).unwrap(), db_before);
        assert_eq!(read_sections(&target.connect().unwrap()).unwrap(), before);

        let warning = BackupWarning::OmittedSections {
            sections: vec!["listening-history".into()],
        };
        let preview = target.preview_profile_backup(&incomplete).unwrap();
        assert!(preview.warnings.contains(&warning));
        let report = target
            .import_profile_backup(&incomplete, ImportPolicy::Merge)
            .unwrap();
        assert!(report.warnings.contains(&warning));
        let after = read_sections(&target.connect().unwrap()).unwrap();
        assert_eq!(after.listening_history, before.listening_history);
        assert_eq!(
            after.playlists.playlists.len(),
            before.playlists.playlists.len() + 1
        );
    }

    #[test]
    fn current_schema_missing_compound_field_merges_present_data_without_replace() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let target_directory = directory.path().join("target");
        let target = Store::open(&target_directory).unwrap();
        let track = directory.path().join("track.flac");
        fs::write(&track, b"synthetic path fixture").unwrap();
        sample_profile(&target, &track);
        source
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO favorite_track (kind, provider, profile_id, track_id)
                 VALUES ('local', '', '', 'recovered-favorite')",
                [],
            )
            .unwrap();
        let before = read_sections(&target.connect().unwrap()).unwrap();
        assert_eq!(before.likes.local.len(), 1);
        assert_eq!(before.likes.favorites.len(), 1);

        let complete = source.export_profile_backup().unwrap();
        let mut archive: Value = serde_json::from_slice(&complete).unwrap();
        assert_eq!(archive["sections"]["settings"]["appearance"], Value::Null);
        assert_eq!(archive["sections"]["likes"]["local"], json!([]));
        assert!(
            target
                .preview_profile_backup_with(&complete, ImportPolicy::Replace)
                .is_ok()
        );
        let report_label = |key| match key {
            "settings" => "settings",
            "playlists" => "playlists",
            "likes" => "likes",
            "pins" => "pins",
            "space" => "space",
            _ => panic!("unexpected wire section object: {key}"),
        };
        for (section, value) in archive["sections"].as_object().unwrap() {
            if let Some(fields) = value.as_object() {
                for key in fields.keys() {
                    let mut sections = archive["sections"].clone();
                    sections[section].as_object_mut().unwrap().remove(key);
                    let mut omitted = vec!["video-history".to_owned()];
                    mark_missing_sections(&sections, &mut omitted).unwrap();
                    mark_missing_sections(&sections, &mut omitted).unwrap();
                    assert_eq!(
                        omitted,
                        ["video-history", report_label(section.as_str())],
                        "{section}.{key}"
                    );
                }
            }
        }
        archive["sections"]["likes"]
            .as_object_mut()
            .unwrap()
            .remove("local");
        archive["sections"]["likes"]["future_field"] = json!({"unknown": true});
        let incomplete = reseal(archive);
        let database = target_directory.join(super::super::DATABASE);
        let db_before = fs::read(&database).unwrap();
        assert!(matches!(
            target.preview_profile_backup_with(&incomplete, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert!(matches!(
            target.import_profile_backup(&incomplete, ImportPolicy::Replace),
            Err(StoreError::BackupMergeOnly)
        ));
        assert_eq!(fs::read(&database).unwrap(), db_before);
        assert_eq!(read_sections(&target.connect().unwrap()).unwrap(), before);

        let warning = BackupWarning::OmittedSections {
            sections: vec!["likes".into()],
        };
        let preview = target.preview_profile_backup(&incomplete).unwrap();
        assert!(preview.warnings.contains(&warning));
        let report = target
            .import_profile_backup(&incomplete, ImportPolicy::Merge)
            .unwrap();
        assert!(report.warnings.contains(&warning));
        let after = read_sections(&target.connect().unwrap()).unwrap();
        assert_eq!(after.likes.local, before.likes.local);
        assert_eq!(after.likes.favorites.len(), 2);
        assert!(
            after
                .likes
                .favorites
                .iter()
                .any(|row| row.track_id == "recovered-favorite")
        );
    }

    #[test]
    fn preview_merge_existing_selection_is_a_conflict_not_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        source
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO space_selection (id, scope_kind, provider, profile_id)
                 VALUES (1, 'profile', 'spotify', 'listener')",
                [],
            )
            .unwrap();
        let bytes = source.export_profile_backup().unwrap();
        let target = Store::open(directory.path().join("target")).unwrap();
        target
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO space_selection (id, scope_kind, provider, profile_id)
                 VALUES (1, 'local', '', '')",
                [],
            )
            .unwrap();
        let preview = target.preview_profile_backup(&bytes).unwrap();
        let space = preview
            .sections
            .iter()
            .find(|section| section.name == "space")
            .unwrap();
        assert_eq!(space.conflicts, 1);
        assert_eq!(space.skipped, 0);
        let report = target
            .import_profile_backup(&bytes, ImportPolicy::Merge)
            .unwrap();
        let space = report
            .sections
            .iter()
            .find(|section| section.name == "space")
            .unwrap();
        assert_eq!(space.conflicts, 1);
        assert_eq!(space.skipped, 0);
    }

    #[test]
    fn a_local_pin_with_a_mismatched_object_id_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let source = Store::open(directory.path().join("source")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let bytes = source.export_profile_backup().unwrap();
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["sections"]["pins"]["pins"][0]["object_id"] = json!("999");
        let sealed = reseal(value);
        let target = Store::open(directory.path().join("target")).unwrap();
        assert!(matches!(
            target.preview_profile_backup(&sealed),
            Err(StoreError::BackupInvalid)
        ));
    }

    #[test]
    fn cli_export_preview_import_round_trip_and_argument_guards() {
        let directory = tempfile::tempdir().unwrap();
        let source_directory = directory.path().join("source");
        let target_directory = directory.path().join("target");
        let source = Store::open(&source_directory).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&source, &track);
        let archive = directory.path().join("copy.mediadeka-backup");
        let archive_text = archive.to_string_lossy().into_owned();
        let source_text = source_directory.to_string_lossy().into_owned();
        let target_text = target_directory.to_string_lossy().into_owned();

        let exported = run_cli(&[
            "export".to_owned(),
            archive_text.clone(),
            "--profile".to_owned(),
            source_text,
        ])
        .unwrap();
        let exported: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(exported["command"], json!("export"));
        assert_eq!(exported["partial"], json!(false));
        assert!(archive.is_file());
        assert!(!directory.path().join("copy.mediadeka-backup.part").exists());

        let previewed = run_cli(&[
            "preview".to_owned(),
            archive_text.clone(),
            "--profile".to_owned(),
            target_text.clone(),
        ])
        .unwrap();
        let previewed: Value = serde_json::from_str(&previewed).unwrap();
        assert!(previewed["incoming"].as_u64().unwrap() > 0);
        assert_eq!(previewed["conflicts"], json!(0));
        assert!(
            previewed["sections"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );

        let report = run_cli(&[
            "import".to_owned(),
            archive_text.clone(),
            "--profile".to_owned(),
            target_text.clone(),
        ])
        .unwrap();
        let report: Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["policy"], json!("merge"));
        assert_eq!(report["restart_required"], json!(true));

        let target = Store::open(&target_directory).unwrap();
        assert_eq!(
            read_sections(&target.connect().unwrap()).unwrap(),
            read_sections(&source.connect().unwrap()).unwrap()
        );

        assert!(matches!(
            run_cli(&[
                "export".to_owned(),
                archive_text.clone(),
                "--replace".to_owned(),
                "--profile".to_owned(),
                target_text.clone(),
            ]),
            Err(StoreError::BackupUnsupported)
        ));
        assert!(matches!(
            run_cli(&[
                "preview".to_owned(),
                archive_text,
                "--partial".to_owned(),
                "--profile".to_owned(),
                target_text,
            ]),
            Err(StoreError::BackupUnsupported)
        ));
    }

    #[test]
    fn saving_twice_replaces_the_archive_without_partial_files() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().join("profile")).unwrap();
        let track = directory.path().join("first.flac");
        fs::write(&track, b"audio").unwrap();
        sample_profile(&store, &track);
        let path = directory.path().join("copy.mediadeka-backup");
        store.save_profile_backup(&path).unwrap();
        store.save_profile_backup(&path).unwrap();
        assert!(path.is_file());
        assert!(!directory.path().join("copy.mediadeka-backup.part").exists());
        let reader = Store::open(directory.path().join("reader")).unwrap();
        assert!(
            reader
                .preview_profile_backup(&fs::read(&path).unwrap())
                .is_ok()
        );
    }

    fn reorder(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut items: Vec<(&String, &Value)> = map.iter().collect();
                items.reverse();
                let mut reversed = serde_json::Map::new();
                for (key, value) in items {
                    reversed.insert(key.clone(), reorder(value));
                }
                Value::Object(reversed)
            }
            Value::Array(items) => Value::Array(items.iter().map(reorder).collect()),
            other => other.clone(),
        }
    }

    fn reseal(mut value: Value) -> Vec<u8> {
        let header = json!({
            "format": value["format"].clone(),
            "format_version": value["format_version"].clone(),
            "schema_version": value["schema_version"].clone(),
            "created_at_ms": value["created_at_ms"].clone(),
            "omitted": value["omitted"].clone(),
            "sections": value["sections"].clone(),
        });
        value["integrity"]["digest"] = json!(digest(&header));
        serde_json::to_vec(&value).unwrap()
    }
}
