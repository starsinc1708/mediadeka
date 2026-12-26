mod antislop;
mod appearance;
mod artwork_palette;
mod backup;
pub(crate) mod cache;
mod catalog_identity;
mod collection_layout;
mod collection_listening;
mod connection_lock;
mod credential_cleanup;
pub(crate) mod discogs;
pub(crate) mod file_binding;
mod genius;
mod history;
mod home_cache;
pub(crate) mod import_receipt;
mod interface_language;
pub(crate) mod library_projection;
pub(crate) mod lidarr;
mod likes;
mod listening_integrations;
mod listening_stats;
mod local_changes;
mod local_search;
mod lyrics;
mod mini_player_geometry;
mod music;
pub(crate) mod native_catalog;
pub(crate) mod native_inventory;
pub(crate) mod native_metadata;
pub(crate) mod native_watch;
mod panel;
mod pins;
mod playlists;
mod profile_preferences;
mod queue_resume;
mod recommendations;
mod smart_playlists;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod soloist;
mod sound_cache;
mod sound_preferences;
mod space_view;
pub(crate) mod transfer;
mod vault;
mod video_library;
mod video_playback;
mod video_resume;
mod workspace;

#[cfg(test)]
#[path = "../tests/native_library/acceptance.rs"]
mod native_library_acceptance;
#[cfg(test)]
mod query_plan_tests;
#[cfg(test)]
pub(crate) mod test_support;

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};

use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, functions::FunctionFlags,
    params,
};

use crate::providers::{Capabilities, Credentials, Profile, ProviderId, Session};

pub(crate) use profile_preferences::{ProfilePreferenceChange, ProfilePreferences};

pub(crate) use antislop::AntislopTrack;
pub(crate) use backup::cli as run_backup_cli;
pub(crate) use backup::{
    BackupPreview, BackupSectionPreview, BackupWarning, FORMAT as BACKUP_FORMAT, ImportPolicy,
    ImportReport,
};
pub(crate) use collection_layout::{
    CollectionDisplay, CollectionDisplayChange, CollectionKind, CollectionView,
};
pub(crate) use collection_listening::CollectionRecord;
#[cfg(all(test, windows))]
pub(crate) use credential_cleanup::{
    CONNECTION_RESTORE_TEST_CHILD, CONNECTION_WRITE_BUSY_ATTEMPTS,
};
#[cfg(test)]
pub(crate) use genius::GENIUS_BUSY_OBSERVED;
pub(crate) use genius::{GeniusSession, GeniusSnapshot, GeniusSnapshotKind};
pub(crate) use history::{HistoryPlayback, HistoryRecord, LIMIT as HISTORY_LIMIT, LocalTimestamp};
#[cfg(test)]
pub(crate) use home_cache::{CONNECTED_FEED_TEST_CHILD, HOME_CACHE_BUSY_OBSERVED};
pub(crate) use home_cache::{CacheScope, Snapshot};
pub(crate) use listening_stats::{
    ListeningStatsDetail, ListeningStatsEntity, ListeningStatsPeriod, ListeningStatsReport,
    ListeningStatsSourceFilter, listening_metadata_scope,
};
pub(crate) use local_changes::{LocalChange, LocalChangeReceipt, LocalChangeState};
pub(crate) use lyrics::LyricsSnapshotSave;
pub(crate) use mini_player_geometry::{MiniPlayerGeometry, MiniPlayerMode};
pub(crate) use music::{CatalogSave, MusicSnapshot};
#[cfg(test)]
use panel::PanelState;
pub(crate) use panel::{PanelChange, PanelTab};
pub(crate) use pins::{NewPin, PinId, PinnedKind, PinnedObject};
pub(crate) use playlists::membership::ManualPlaylistMembership;
pub(crate) use playlists::{
    FavoriteScope, FolderChange, FolderScan, ImportProgress, LocalPlaylistSnapshot,
    LocalPlaylistSummary, PlaylistOriginal, is_m3u_path, playlist_name,
};
pub(crate) use recommendations::{HIDDEN_RECOMMENDATIONS_PAGE_SIZE, HiddenRecommendation};
pub(crate) use smart_playlists::{
    SmartHistory, SmartHistoryPeriod, SmartLike, SmartPlaylist, SmartPlaylistFacts,
    SmartPlaylistRules, SmartSource, valid_smart_release_year,
};

pub(crate) use sound_cache::staging::{AudioStaging, MAX_STAGED_AUDIO_BYTES};
pub(crate) use space_view::SpaceKind;
pub(crate) use video_library::{
    ContinueRow, VideoDetail, VideoHistoryRow, VideoSourceRow, VideoTitleRow,
};
pub(crate) use video_playback::{
    NextEpisode, PlaybackItem, PlaybackProgress, PlaybackResume, PlaybackTracks, WatchProgress,
};

const DATABASE: &str = "mediadeka.sqlite3";
const BUSY_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) fn register_functions(connection: &Connection) -> Result<()> {
    connection.create_scalar_function(
        "mediadeka_normalize",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            let value: String = context.get(0)?;
            Ok(crate::model::normalized(&value))
        },
    )?;
    connection.create_scalar_function(
        "mediadeka_search_normalize",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            let value: String = context.get(0)?;
            Ok(crate::model::normalized_search(&value))
        },
    )?;
    Ok(())
}

const ACTIVE_ACCOUNT: &str = "
    SELECT provider, profile_id
    FROM account_source JOIN account USING (provider, profile_id)
    WHERE NOT EXISTS (
        SELECT 1 FROM music_revoked
        WHERE provider = account.provider AND profile_id = account.profile_id
          AND credential_ref = account.credential_ref
    )";

const MIGRATIONS: &[&[&str]] = &[
    &["CREATE TABLE account (
        provider TEXT NOT NULL,
        profile_id TEXT NOT NULL,
        display_name TEXT NOT NULL,
        capabilities TEXT NOT NULL,
        credential_ref TEXT NOT NULL,
        PRIMARY KEY (provider, profile_id)
    ) STRICT;
    CREATE TABLE startup (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        kind TEXT NOT NULL,
        provider TEXT,
        profile_id TEXT,
        CHECK ((kind = 'guest' AND provider IS NULL AND profile_id IS NULL) OR
               (kind = 'account' AND provider IS NOT NULL AND profile_id IS NOT NULL)),
        FOREIGN KEY (provider, profile_id) REFERENCES account (provider, profile_id)
    ) STRICT;"],
    &["CREATE TABLE home_cache (
        kind TEXT NOT NULL,
        provider TEXT NOT NULL,
        profile_id TEXT NOT NULL,
        received_at_ms INTEGER NOT NULL CHECK (received_at_ms >= 0),
        payload TEXT NOT NULL,
        CHECK ((kind = 'guest' AND provider = 'youtube-music' AND profile_id = '') OR
               (kind = 'account' AND profile_id <> '')),
        PRIMARY KEY (kind, provider, profile_id)
    ) STRICT;"],
    &["CREATE TABLE account_source (
        provider TEXT PRIMARY KEY NOT NULL,
        profile_id TEXT NOT NULL,
        FOREIGN KEY (provider, profile_id) REFERENCES account (provider, profile_id)
    ) STRICT;
    INSERT INTO account_source (provider, profile_id)
    SELECT provider, profile_id
    FROM account
    WHERE rowid IN (SELECT MAX(rowid) FROM account GROUP BY provider);
    UPDATE account_source
    SET profile_id = (SELECT profile_id FROM startup WHERE id = 1)
    WHERE provider = (SELECT provider FROM startup WHERE id = 1 AND kind = 'account');"],
    &["CREATE TABLE credential_cleanup (
        provider TEXT NOT NULL,
        credential_ref TEXT NOT NULL,
        PRIMARY KEY (provider, credential_ref)
    ) STRICT;
    INSERT INTO startup (id, kind, provider, profile_id)
    SELECT 1, 'account', provider, profile_id FROM account_source
    WHERE NOT EXISTS (SELECT 1 FROM startup WHERE id = 1)
    ORDER BY provider LIMIT 1;"],
    &[playlists::MIGRATION],
    &[music::MIGRATION],
    &[music::REVOCATION_MIGRATION],
    &[music::ALIAS_MIGRATION],
    &[history::MIGRATION],
    &[pins::MIGRATION],
    &[panel::MIGRATION],
    &[pins::STATION_MIGRATION, history::STATION_MIGRATION],
    &[likes::MIGRATION],
    &[collection_listening::MIGRATION],
    &[collection_listening::LOCAL_ALBUM_MIGRATION],
    &[sound_cache::MIGRATION, history::SOUND_MIGRATION],
    &[
        lyrics::MIGRATION,
        genius::MIGRATION,
        panel::LYRICS_TAB_MIGRATION,
    ],
    // Previous versions recorded ambiguous HTTP 401 and missing vault entries as revocations.
    &["DELETE FROM music_revoked;"],
    &[recommendations::MIGRATION],
    &[recommendations::ARTIST_MIGRATION],
    &[panel::AUTOPLAY_MIGRATION],
    &[playlists::TAG_CACHE_MIGRATION],
    &[workspace::MIGRATION, playlists::LIBRARY_LOOKUP_MIGRATION],
    &[listening_integrations::MIGRATION],
    &[appearance::MIGRATION],
    &[appearance::VISUAL_MIGRATION],
    &[collection_layout::MIGRATION],
    &[collection_layout::TRACK_COLUMNS_MIGRATION],
    &[appearance::AUDIO_RESPONSE_MIGRATION],
    &[music::SNAPSHOT_TIMESTAMP_MIGRATION],
    &[playlists::LOCAL_PLAYLIST_REVISION_MIGRATION],
    &[music::CATALOG_GENERATION_MIGRATION],
    &[queue_resume::MIGRATION],
    &[music::PLAYLIST_SNAPSHOT_BUDGET_MIGRATION],
    &[artwork_palette::MIGRATION],
    &[panel::WIDTH_MIGRATION],
    &[appearance::SURFACE_MIGRATION],
    &[catalog_identity::MIGRATION],
    &[playlists::LOCAL_FOLDERS_MIGRATION],
    &[appearance::SHELL_REMOVAL_MIGRATION],
    &[playlists::LIBRARY_ORDER_MIGRATION],
    &[likes::PENDING_MIGRATION],
    &[local_changes::MIGRATION],
    &[local_changes::QUARANTINE_MIGRATION],
    &[
        "CREATE INDEX sound_cache_origin_scope ON sound_cache_origin(provider, profile_id);
         CREATE INDEX music_snapshot_detail_recency ON music_snapshot(saved_at_ms DESC)
             WHERE slot GLOB 'track:*' OR slot GLOB 'album:*' OR slot GLOB 'artist:*' OR slot GLOB 'genre:*';
         CREATE INDEX music_snapshot_discovery_recency ON music_snapshot(saved_at_ms DESC)
             WHERE slot GLOB 'catalog-discovery:*';
         CREATE INDEX music_match_region_kind ON music_match(region, kind);
         CREATE INDEX music_public_alias_region_kind ON music_public_alias(region, kind);
         CREATE INDEX liked_local_record_scope
             ON liked_local_record(json_extract(identity,'$.provider'), json_extract(identity,'$.profile'));
         CREATE INDEX local_playlist_track_playlist_path
             ON local_playlist_track(playlist_id, path COLLATE NOCASE);
         CREATE INDEX local_tag_cache_path_nocase
             ON local_tag_cache(path COLLATE NOCASE);",
    ],
    &[playlists::LOCAL_PATH_NOCASE_MIGRATION],
    &[credential_cleanup::MIGRATION],
    &[video_resume::MIGRATION],
    &[lyrics::SNAPSHOT_BUDGET_MIGRATION],
    &[home_cache::SNAPSHOT_BUDGET_MIGRATION],
    &[playlists::TAG_CACHE_BUDGET_MIGRATION],
    &[sound_preferences::MIGRATION],
    &[mini_player_geometry::MIGRATION],
    &[recommendations::HIDDEN_RECOMMENDATIONS_MIGRATION],
    &[listening_stats::MIGRATION],
    &[smart_playlists::MIGRATION],
    &[sound_cache::PROVENANCE_MIGRATION],
    &[catalog_identity::SCOPED_PROVIDER_MIGRATION],
    &[appearance::LYRICS_TYPOGRAPHY_MIGRATION],
    &[interface_language::MIGRATION],
    &[antislop::MIGRATION],
    &[music::CATALOG_BUDGET_MIGRATION],
    &[space_view::MIGRATION],
    &[space_view::SELECTION_MIGRATION],
    &[history::SPACE_INDEX_MIGRATION],
    &[local_search::MIGRATION],
    &[crate::video::MIGRATION],
    &[local_search::METADATA_MIGRATION],
    &[collection_layout::ARTIST_LAYOUT_MIGRATION],
    &[collection_layout::PLAYLIST_COLUMN_WIDTHS_MIGRATION],
    &[transfer::MIGRATION],
    &[smart_playlists::ACCOUNT_BINDING_MIGRATION],
    &[playlists::EMBEDDED_COVER_MIGRATION],
    &[profile_preferences::MIGRATION],
    &[likes::SEPARATE_PENDING_MIGRATION],
    &[native_inventory::MIGRATION],
    &[native_metadata::MIGRATION],
    &[native_catalog::MIGRATION],
    &[native_watch::MIGRATION],
    &[lidarr::MIGRATION],
    &[file_binding::MIGRATION],
    &[
        include_str!("acquisition/jobs/download_job.sql"),
        import_receipt::MIGRATION,
    ],
    &[music::SYNC_MIGRATION],
    &[file_binding::REFERENCE_MIGRATION],
];

#[derive(Clone, Debug)]
pub(crate) struct Store {
    database: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Account {
    pub provider: ProviderId,
    pub profile: Profile,
    pub capabilities: Capabilities,
    credential_ref: String,
}

impl Account {
    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        self.provider == other.provider
            && self.profile.id == other.profile.id
            && self.credential_ref == other.credential_ref
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AccountSummary {
    pub provider: ProviderId,
    pub profile: Profile,
}

#[derive(Debug)]
pub(crate) enum Startup {
    Welcome,
    Guest,
    Account(Account),
}

enum AccountWrite<'a> {
    Activate,
    Connect,
    Update(&'a str),
    UpdateUnrevoked(&'a str),
}

#[derive(Debug)]
pub(crate) enum StoreError {
    Io(io::Error),
    Sqlite(rusqlite::Error),
    InvalidData,
    LocalChangeRejected,
    PlaylistInput(String),
    ImportCancelled,
    NoProfileFolder,
    ProfileBusy,
    NewerVersion(i64),
    BackupInvalid,
    BackupMergeOnly,
    BackupUnsupported,
    BackupNewer(i64),
    BackupTooLarge,
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                let storage = if cfg!(windows) {
                    crate::tr!("storage.windows")
                } else {
                    crate::tr!("storage.profile")
                };
                write!(formatter, "{storage}: {error}")
            }
            Self::Sqlite(error) => formatter.write_str(&crate::trf!("storage.sqlite-error", error)),
            Self::InvalidData => formatter.write_str(crate::tr!("storage.damaged-profile")),
            Self::LocalChangeRejected => formatter.write_str(crate::tr!("storage.change-rejected")),
            Self::PlaylistInput(message) => formatter.write_str(message),
            Self::ImportCancelled => formatter.write_str(crate::tr!("storage.import-canceled")),
            Self::NoProfileFolder => formatter.write_str(crate::tr!("storage.profile-unavailable")),
            Self::ProfileBusy => formatter.write_str(crate::tr!("storage.profile-busy")),
            Self::NewerVersion(version) => {
                formatter.write_str(&crate::trf!("storage.newer-version", version))
            }
            Self::BackupInvalid => formatter.write_str(crate::tr!("backup.invalid")),
            Self::BackupMergeOnly => formatter.write_str(crate::tr!("backup.merge-only")),
            Self::BackupUnsupported => formatter.write_str(crate::tr!("backup.unsupported")),
            Self::BackupNewer(version) => {
                formatter.write_str(&crate::trf!("backup.newer", version))
            }
            Self::BackupTooLarge => formatter.write_str(crate::tr!("backup.too-large")),
        }
    }
}

impl StoreError {
    pub(crate) fn contended(&self) -> bool {
        match self {
            Self::Sqlite(rusqlite::Error::SqliteFailure(error, _)) => matches!(
                error.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ),
            Self::Io(error) => error.kind() == io::ErrorKind::TimedOut,
            Self::ProfileBusy => true,
            _ => false,
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(_: serde_json::Error) -> Self {
        Self::InvalidData
    }
}

type Result<T> = std::result::Result<T, StoreError>;

impl Store {
    fn with_database(database: PathBuf) -> Self {
        Self { database }
    }

    #[cfg(test)]
    pub(crate) fn versioned_fixture(directory: &Path, version: usize) -> Result<Self> {
        let store = Self::with_database(directory.join(DATABASE));
        let mut connection = store.connect()?;
        let transaction = connection.transaction()?;
        for sql in MIGRATIONS[..version]
            .iter()
            .flat_map(|migration| *migration)
        {
            transaction.execute_batch(sql)?;
        }
        transaction.pragma_update(None, "user_version", version as i64)?;
        transaction.commit()?;
        Ok(store)
    }

    #[cfg(test)]
    pub(crate) fn seed_legacy_account(&self, session: &Session) -> Result<()> {
        let provider = session.provider;
        let profile = &session.profile;
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let reference: String = tx.query_row("SELECT hex(randomblob(16))", [], |row| row.get(0))?;
        let secret = serde_json::to_vec(&(&profile.id, &session.credentials))?;
        let capabilities = serde_json::to_string(&session.capabilities)?;
        tx.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                provider.as_str(),
                profile.id,
                profile.name,
                capabilities,
                reference
            ],
        )?;
        tx.execute(
            "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)",
            params![provider.as_str(), profile.id],
        )?;
        activate_account(&tx, provider, &profile.id)?;
        let target = target(provider, &reference)?;
        vault::write(&target, &secret)?;
        if let Err(error) = tx.commit() {
            let _ = vault::delete(&target);
            return Err(error.into());
        }
        Ok(())
    }

    pub(crate) fn directory(&self) -> &Path {
        self.database
            .parent()
            .expect("the profile store always has a parent directory")
    }
    pub(crate) fn open_default() -> Result<Self> {
        static DEFAULT: OnceLock<Store> = OnceLock::new();
        static OPENING: Mutex<()> = Mutex::new(());
        if let Some(store) = DEFAULT.get() {
            return Ok(store.clone());
        }
        let _opening = OPENING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(store) = DEFAULT.get() {
            return Ok(store.clone());
        }
        let store = Self::open(Self::profile_directory()?)?;
        store.recover_local_changes()?;
        let _ = DEFAULT.set(store.clone());
        Ok(store)
    }

    pub(crate) fn profile_directory() -> Result<PathBuf> {
        crate::profile::directory().ok_or(StoreError::NoProfileFolder)
    }

    #[cfg(windows)]
    pub(crate) fn uses_default_profile() -> bool {
        !cfg!(test)
            && std::env::var_os(crate::profile::OVERRIDE).is_none_or(|value| value.is_empty())
    }

    pub(crate) fn open(directory: impl AsRef<Path>) -> Result<Self> {
        vault::register_services();
        fs::create_dir_all(directory.as_ref())?;
        let store = Self::with_database(directory.as_ref().join(DATABASE));
        let mut connection = store.connect()?;
        if schema_version(&connection)? < MIGRATIONS.len() {
            drop(connection);
            store.migrate()?;
            connection = store.connect()?;
        }
        let journal_mode: String =
            connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            connection.pragma_update(None, "journal_mode", "WAL")?;
        }
        file_binding::backfill(&mut connection)?;
        store.clean_stale_partials();
        if let Err(error) = store.recover_sound_cache() {
            eprintln!("Не удалось восстановить аудиокэш Mediadeka: {error}");
        }
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        let mut connection = self.connect()?;
        connection.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Exclusive)
            .map_err(|error| {
                let error = StoreError::from(error);
                if error.contended() {
                    StoreError::ProfileBusy
                } else {
                    error
                }
            })?;
        let version = schema_version(&transaction)?;
        for (index, migrations) in MIGRATIONS.iter().enumerate().skip(version) {
            for migration in *migrations {
                transaction.execute_batch(migration)?;
            }
            if migrations.contains(&music::PLAYLIST_SNAPSHOT_BUDGET_MIGRATION) {
                music::trim_playlist_snapshots(&transaction)?;
            }
            if migrations.contains(&lyrics::SNAPSHOT_BUDGET_MIGRATION) {
                lyrics::install_lyrics_snapshot_budget(&transaction)?;
            }
            if migrations.contains(&home_cache::SNAPSHOT_BUDGET_MIGRATION) {
                home_cache::install_home_snapshot_budget(&transaction)?;
            }
            if migrations.contains(&playlists::TAG_CACHE_BUDGET_MIGRATION)
                || migrations.contains(&native_metadata::MIGRATION)
            {
                playlists::install_tag_cache_budget(&transaction)?;
            }
            if migrations.contains(&music::CATALOG_BUDGET_MIGRATION) {
                music::install_catalog_budget(&transaction)?;
            }
            transaction.pragma_update(None, "user_version", index as i64 + 1)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Interrupted downloads keep resumable checkpoints, but a profile that
    /// never resumes them must not grow without bound. A week is long enough
    /// for a reconnect and short enough to reclaim abandoned transfers.
    fn clean_stale_partials(&self) {
        let directory = self.database.with_file_name("sound-cache/partial");
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        let cutoff = sound_cache::abandoned_sound_cutoff();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name
                .to_str()
                .and_then(|name| name.strip_prefix("ready-"))
                .is_some_and(|suffix| {
                    !cfg!(windows)
                        || suffix.len() != 6
                        || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
            {
                continue;
            }
            let stale = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified < cutoff);
            if stale && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                let _ = sound_cache::staging::remove_if_present(&path);
            }
        }
    }

    pub(crate) fn connect(&self) -> Result<Connection> {
        crate::runtime::assert_not_foreground("SQLite");
        let connection = Connection::open(&self.database)?;
        // The WAL and SHM files inherit the directory's access; 0700 there is
        // what keeps the whole profile private on a shared Unix host.
        #[cfg(unix)]
        if let Some(directory) = self.database.parent() {
            restrict_profile_permissions(directory, &self.database)?;
        }
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        register_functions(&connection)?;
        Ok(connection)
    }

    pub(crate) fn startup(&self) -> Result<Startup> {
        let connection = self.connect()?;
        Self::startup_in(&connection)
    }

    pub(crate) fn retry_credential_cleanup(&self) {
        credential_cleanup::report((|| {
            if let Some(changes) = credential_cleanup::CredentialChanges::try_lock(self)? {
                changes.recover(&self.connect()?)?;
            }
            Ok(())
        })());
    }

    fn startup_in(connection: &Connection) -> Result<Startup> {
        let route = connection
            .query_row(
                "SELECT startup.kind, account.provider, account.profile_id, account.display_name,
                    account.capabilities, account.credential_ref
             FROM startup LEFT JOIN account USING (provider, profile_id) WHERE startup.id = 1",
                [],
                |row| {
                    if row.get::<_, String>(0)? == "guest" {
                        return Ok(None);
                    }
                    Ok(Some((
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    )))
                },
            )
            .optional()?;
        match route {
            None => Ok(Self::first_account(connection)?.map_or(Startup::Welcome, Startup::Account)),
            Some(None) => Ok(Startup::Guest),
            Some(Some(account)) => Ok(Startup::Account(account_from_columns(account)?)),
        }
    }

    fn first_account(connection: &Connection) -> Result<Option<Account>> {
        connection
            .query_row(
                "SELECT provider, profile_id, display_name, capabilities, credential_ref
                 FROM account_source JOIN account USING (provider, profile_id)
                 ORDER BY provider LIMIT 1",
                [],
                account_columns,
            )
            .optional()?
            .map(account_from_columns)
            .transpose()
    }

    pub(crate) fn accounts(&self) -> Result<Vec<AccountSummary>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT provider, profile_id, display_name
             FROM account_source JOIN account USING (provider, profile_id)
             ORDER BY provider",
        )?;
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    Profile {
                        id: row.get(1)?,
                        name: row.get(2)?,
                    },
                ))
            })?
            .map(|row| {
                let (provider, profile) = row?;
                let provider = parse_provider(&provider).ok_or(StoreError::InvalidData)?;
                Ok(AccountSummary { provider, profile })
            })
            .collect()
    }

    pub(crate) fn account(&self, provider: ProviderId, id: &str) -> Result<Option<Account>> {
        self.source_account(provider, Some(id))
    }

    pub(crate) fn preferred_account(&self, provider: ProviderId) -> Result<Option<Account>> {
        self.source_account(provider, None)
    }

    fn source_account(&self, provider: ProviderId, id: Option<&str>) -> Result<Option<Account>> {
        self.connect()?
            .query_row(
                "SELECT provider, profile_id, display_name, capabilities, credential_ref
                 FROM account_source JOIN account USING (provider, profile_id)
                 WHERE provider = ?1 AND (?2 IS NULL OR profile_id = ?2)",
                params![provider.as_str(), id],
                account_columns,
            )
            .optional()?
            .map(account_from_columns)
            .transpose()
    }

    #[cfg(any(test, feature = "capture"))]
    pub(crate) fn select_account<T>(
        &self,
        provider: ProviderId,
        id: &str,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<bool> {
        self.select_account_binding(provider, id, None, permit)
    }

    pub(crate) fn select_account_with_receipt<T>(
        &self,
        account: &Account,
        revoked: bool,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<bool> {
        self.select_account_binding(
            account.provider,
            &account.profile.id,
            Some((&account.credential_ref, revoked)),
            permit,
        )
    }

    fn select_account_binding<T>(
        &self,
        provider: ProviderId,
        id: &str,
        expected: Option<(&str, bool)>,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<bool> {
        let (credential_ref, revoked) = expected.unzip();
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let is_current = transaction.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM account_source AS source
                 JOIN account AS binding USING (provider, profile_id)
                 WHERE source.provider = ?1 AND source.profile_id = ?2
                   AND (?3 IS NULL OR (
                       binding.credential_ref = ?3 AND ?4 = EXISTS (
                           SELECT 1 FROM music_revoked AS marker
                           WHERE marker.provider = binding.provider
                             AND marker.profile_id = binding.profile_id
                             AND marker.credential_ref = binding.credential_ref
                       )
                   ))
             )",
            params![provider.as_str(), id, credential_ref, revoked],
            |row| row.get::<_, bool>(0),
        )?;
        if !is_current {
            return Ok(false);
        }
        activate_account(&transaction, provider, id)?;
        commit_if_current(transaction, permit)
    }

    pub(crate) fn use_guest<T>(&self, permit: impl FnOnce() -> Option<T>) -> Result<bool> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        set_guest_route(&transaction)?;
        commit_if_current(transaction, permit)
    }

    #[cfg(test)]
    pub(crate) fn welcome<T>(&self, permit: impl FnOnce() -> Option<T>) -> Result<()> {
        self.update_route("DELETE FROM startup WHERE id = 1", permit)
    }

    #[cfg(test)]
    fn update_route<T>(&self, sql: &str, permit: impl FnOnce() -> Option<T>) -> Result<()> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(sql, [])?;
        commit_if_current(transaction, permit)?;
        Ok(())
    }

    pub(crate) fn credentials(&self, account: &Account) -> Result<Option<Credentials>> {
        let connection = self.connect()?;
        let mut reference =
            match credential_ref(&connection, account.provider, &account.profile.id)? {
                Some(reference) => reference,
                None => return Ok(None),
            };
        let mut bytes = vault::read(&target(account.provider, &reference)?)?;
        if bytes.is_none()
            && let Some(current) =
                credential_ref(&connection, account.provider, &account.profile.id)?
            && current != reference
        {
            reference = current;
            bytes = vault::read(&target(account.provider, &reference)?)?;
        }
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        let (profile_id, mut credentials): (String, Credentials) = serde_json::from_slice(&bytes)?;
        if profile_id != account.profile.id || credentials.provider() != account.provider {
            return Err(StoreError::InvalidData);
        }
        if account.provider == ProviderId::Spotify {
            if reference != account.credential_ref {
                return Ok(None);
            }
            self.bind_spotify_credentials(account, &mut credentials);
        }
        Ok(Some(credentials))
    }

    pub(crate) fn bind_spotify_credentials(
        &self,
        account: &Account,
        credentials: &mut Credentials,
    ) {
        if let Credentials::Spotify {
            librespot: Some(saved),
            ..
        } = credentials
            && account.provider == ProviderId::Spotify
        {
            let store = self.clone();
            let account = account.clone();
            saved.binding = Some(std::sync::Arc::new(
                crate::providers::SpotifyCatalogBinding::new(
                    self.directory().to_path_buf(),
                    account.profile.id.clone(),
                    account.catalog_access_digest(),
                    move || store.account_binding_is_current(&account).ok(),
                ),
            ));
        }
    }

    #[cfg(test)]
    pub(crate) fn use_account<T>(
        &self,
        session: &Session,
        permit: impl FnOnce() -> Option<T>,
        committed: impl FnOnce(),
    ) -> Result<bool> {
        self.use_account_with_receipt(session, permit, committed)
            .map(|account| account.is_some())
    }

    pub(crate) fn use_account_with_receipt<T>(
        &self,
        session: &Session,
        permit: impl FnOnce() -> Option<T>,
        committed: impl FnOnce(),
    ) -> Result<Option<Account>> {
        self.save_account(session, AccountWrite::Activate, permit, committed)
            .map(|saved| saved.map(|(_, account)| account))
    }

    pub(crate) fn connect_account<T>(
        &self,
        session: &Session,
        permit: impl FnOnce() -> Option<T>,
        committed: impl FnOnce(),
    ) -> Result<Option<Startup>> {
        self.save_account(session, AccountWrite::Connect, permit, committed)
            .map(|saved| saved.map(|(route, _)| route))
    }

    #[cfg(test)]
    pub(crate) fn update_account<T>(
        &self,
        session: &Session,
        previous: &Account,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<bool> {
        self.reconnect_account(session, previous, permit, || {})
            .map(|route| route.is_some())
    }

    pub(crate) fn update_account_with_receipt<T>(
        &self,
        session: &Session,
        previous: &Account,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<Option<Account>> {
        if previous.provider != session.provider || previous.profile.id != session.profile.id {
            return Err(StoreError::InvalidData);
        }
        self.save_account(
            session,
            AccountWrite::UpdateUnrevoked(&previous.credential_ref),
            permit,
            || {},
        )
        .map(|saved| saved.map(|(_, account)| account))
    }

    pub(crate) fn reconnect_account<T>(
        &self,
        session: &Session,
        previous: &Account,
        permit: impl FnOnce() -> Option<T>,
        committed: impl FnOnce(),
    ) -> Result<Option<Startup>> {
        if previous.provider != session.provider || previous.profile.id != session.profile.id {
            return Err(StoreError::InvalidData);
        }
        self.save_account(
            session,
            AccountWrite::Update(&previous.credential_ref),
            permit,
            committed,
        )
        .map(|saved| saved.map(|(route, _)| route))
    }

    fn save_account<T>(
        &self,
        session: &Session,
        write: AccountWrite<'_>,
        permit: impl FnOnce() -> Option<T>,
        committed: impl FnOnce(),
    ) -> Result<Option<(Startup, Account)>> {
        if session.profile.id.trim().is_empty()
            || session.credentials.provider() != session.provider
        {
            return Err(StoreError::InvalidData);
        }
        let credential = serde_json::to_vec(&(&session.profile.id, &session.credentials))?;
        let capabilities = serde_json::to_string(&session.capabilities)?;
        let provider = session.provider;
        let profile = &session.profile;
        let service = provider.as_str();
        let changes = credential_cleanup::CredentialChanges::lock(self)?;
        let mut connection = self.connect()?;
        #[cfg(all(test, windows))]
        credential_cleanup::observe_restore_contention(&mut connection)?;
        let reference = changes.stage(&connection, service, &credential)?;

        let saved = (|| -> Result<Option<(Startup, Option<String>)>> {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let previous_ref = credential_ref(&transaction, provider, &profile.id)?;
            match write {
                AccountWrite::Update(expected) | AccountWrite::UpdateUnrevoked(expected) => {
                    let bound = transaction.query_row(
                        "SELECT EXISTS (SELECT 1 FROM account_source WHERE provider = ?1 AND profile_id = ?2)",
                        params![provider.as_str(), profile.id],
                        |row| row.get::<_, bool>(0),
                    )?;
                    if !bound || previous_ref.as_deref() != Some(expected) {
                        return Ok(None);
                    }
                    if matches!(write, AccountWrite::UpdateUnrevoked(_))
                        && transaction.query_row(
                            "SELECT EXISTS (SELECT 1 FROM music_revoked WHERE provider = ?1 AND profile_id = ?2 AND credential_ref = ?3)",
                            params![provider.as_str(), profile.id, expected],
                            |row| row.get::<_, bool>(0),
                        )?
                    {
                        return Ok(None);
                    }
                }
                AccountWrite::Connect
                    if transaction.query_row(
                        "SELECT EXISTS (SELECT 1 FROM account_source WHERE provider = ?1)",
                        [provider.as_str()],
                        |row| row.get::<_, bool>(0),
                    )? =>
                {
                    return Ok(None);
                }
                _ => {}
            }
            let existing_route = matches!(write, AccountWrite::Connect)
                .then(|| Self::startup_in(&transaction))
                .transpose()?;
            transaction.execute(
                "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (provider, profile_id) DO UPDATE SET display_name = excluded.display_name,
                    capabilities = excluded.capabilities, credential_ref = excluded.credential_ref",
                params![provider.as_str(), profile.id, profile.name, capabilities, reference],
            )?;
            if !matches!(
                write,
                AccountWrite::Update(_) | AccountWrite::UpdateUnrevoked(_)
            ) {
                transaction.execute(
                    "INSERT INTO account_source (provider, profile_id) VALUES (?1, ?2)
                     ON CONFLICT (provider) DO UPDATE SET profile_id = excluded.profile_id",
                    params![provider.as_str(), profile.id],
                )?;
                match existing_route {
                    Some(Startup::Account(account)) => {
                        activate_account(&transaction, account.provider, &account.profile.id)?;
                    }
                    Some(Startup::Guest) => {}
                    Some(Startup::Welcome) => set_guest_route(&transaction)?,
                    None => activate_account(&transaction, provider, &profile.id)?,
                }
            }
            if let Some(previous) = &previous_ref {
                changes.defer_cleanup(&transaction, service, previous)?;
            }
            changes.keep(&transaction, service, &reference)?;
            let route = Self::startup_in(&transaction)?;
            let Some(_permit) = permit() else {
                return Ok(None);
            };
            transaction.commit()?;
            crate::runtime::services::invalidate(provider.as_str());
            committed();
            Ok(Some((route, previous_ref)))
        })();
        match saved {
            Ok(Some((route, previous_ref))) => {
                if provider == ProviderId::Spotify {
                    crate::providers::refresh_spotify_catalog_bindings(self.directory());
                }
                if let Some(previous) = previous_ref {
                    changes.discard_retired(&connection, service, &previous);
                }
                let account = Account {
                    provider,
                    profile: session.profile.clone(),
                    capabilities: session.capabilities,
                    credential_ref: reference,
                };
                Ok(Some((route, account)))
            }
            Ok(None) => {
                changes.discard_staged(&connection, service, &reference);
                Ok(None)
            }
            Err(error) => {
                changes.discard_staged(&connection, service, &reference);
                Err(error)
            }
        }
    }

    pub(crate) fn disconnect_account<T>(
        &self,
        provider: ProviderId,
        id: &str,
        permit: impl FnOnce() -> Option<T>,
    ) -> Result<Option<Startup>> {
        let changes = credential_cleanup::CredentialChanges::lock(self)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let reference = transaction
            .query_row(
                "SELECT credential_ref FROM account_source JOIN account USING (provider, profile_id)
                 WHERE provider = ?1 AND profile_id = ?2",
                params![provider.as_str(), id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(reference) = reference else {
            return Ok(None);
        };
        // Validate the vault key before recording the durable deletion.
        target(provider, &reference)?;
        let route = Self::startup_in(&transaction)?;
        transaction.execute(
            "DELETE FROM account_source WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        let route = if matches!(&route, Startup::Account(account)
            if account.provider == provider && account.profile.id == id)
        {
            if let Some(account) = Self::first_account(&transaction)? {
                activate_account(&transaction, account.provider, &account.profile.id)?;
                Startup::Account(account)
            } else {
                set_guest_route(&transaction)?;
                Startup::Guest
            }
        } else {
            route
        };
        transaction.execute(
            "DELETE FROM home_cache WHERE kind = 'account' AND provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        playlists::delete_account_favorites(&transaction, provider, id)?;
        likes::delete_account_like_links(&transaction, provider, id)?;
        music::delete_account_snapshots(&transaction, provider, id)?;
        Store::delete_account_space_views_in(&transaction, provider.as_str(), id)?;
        Store::reset_space_selection_for_account_in(&transaction, provider.as_str(), id)?;
        transaction.execute(
            "DELETE FROM collection_listening WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        Self::redact_account_history(&transaction, provider, id)?;
        listening_stats::delete_account_listening_stats(&transaction, &provider, id)?;
        transaction.execute(
            "DELETE FROM recommendation_reaction
             WHERE json_extract(identity, '$.provider') = ?1
               AND json_extract(identity, '$.profile') = ?2",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM pinned_object WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM catalog_preference WHERE binding_id IN (
                 SELECT binding_id FROM catalog_binding
                 WHERE provider = ?1 AND profile_scope = ?2)",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM catalog_binding WHERE provider = ?1 AND profile_scope = ?2",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM catalog_entity
             WHERE NOT EXISTS (
                 SELECT 1 FROM catalog_binding
                 WHERE entity_id = COALESCE(catalog_entity.redirect_to, catalog_entity.id)
             )",
            [],
        )?;
        Store::delete_queue_account(&transaction, provider, id)?;
        transaction.execute(
            "INSERT OR IGNORE INTO sound_cache_garbage (file_name)
             SELECT file_name FROM sound_cache AS cache
             WHERE EXISTS (SELECT 1 FROM sound_cache_origin AS origin
                           WHERE origin.identity = cache.identity AND origin.provider = ?1 AND origin.profile_id = ?2)
               AND NOT EXISTS (SELECT 1 FROM sound_cache_origin AS origin
                               WHERE origin.identity = cache.identity AND (origin.provider != ?1 OR origin.profile_id != ?2))",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM sound_cache AS cache
             WHERE EXISTS (SELECT 1 FROM sound_cache_origin AS origin
                           WHERE origin.identity = cache.identity AND origin.provider = ?1 AND origin.profile_id = ?2)
               AND NOT EXISTS (SELECT 1 FROM sound_cache_origin AS origin
                               WHERE origin.identity = cache.identity AND (origin.provider != ?1 OR origin.profile_id != ?2))",
            params![provider.as_str(), id],
        )?;
        transaction.execute(
            "DELETE FROM sound_cache_origin WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        changes.defer_cleanup(&transaction, provider.as_str(), &reference)?;
        transaction.execute(
            "DELETE FROM account WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), id],
        )?;
        if !commit_if_current(transaction, permit)? {
            return Ok(None);
        }
        crate::runtime::services::invalidate(provider.as_str());
        if provider == ProviderId::Spotify {
            crate::providers::refresh_spotify_catalog_bindings(self.directory());
        }
        credential_cleanup::report(changes.recover(&connection));
        drop(changes);
        if let Err(error) = self.clean_sound_cache() {
            eprintln!("Не удалось очистить аудиокэш Mediadeka: {error}");
        }
        Ok(Some(route))
    }
}

#[cfg(unix)]
fn restrict_profile_permissions(directory: &Path, database: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    if database.exists() {
        fs::set_permissions(database, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn unsigned_column<T: TryFrom<i64>>(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<T> {
    let value = row.get(index)?;
    T::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn schema_version(connection: &Connection) -> Result<usize> {
    let version =
        connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?;
    usize::try_from(version)
        .ok()
        .filter(|version| *version <= MIGRATIONS.len())
        .ok_or(StoreError::NewerVersion(version))
}

type AccountColumns = (String, String, String, String, String);

fn account_columns(row: &rusqlite::Row<'_>) -> rusqlite::Result<AccountColumns> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

fn account_from_columns(
    (provider, id, name, capabilities, credential_ref): AccountColumns,
) -> Result<Account> {
    Ok(Account {
        provider: parse_provider(&provider).ok_or(StoreError::InvalidData)?,
        profile: Profile { id, name },
        capabilities: serde_json::from_str(&capabilities)?,
        credential_ref,
    })
}

fn set_guest_route(connection: &Connection) -> Result<()> {
    connection.execute(
        "INSERT INTO startup (id, kind) VALUES (1, 'guest')
         ON CONFLICT (id) DO UPDATE SET kind = 'guest', provider = NULL, profile_id = NULL",
        [],
    )?;
    Ok(())
}

fn activate_account(connection: &Connection, provider: ProviderId, id: &str) -> Result<()> {
    connection.execute(
        "INSERT INTO startup (id, kind, provider, profile_id) VALUES (1, 'account', ?1, ?2)
         ON CONFLICT (id) DO UPDATE SET kind = 'account', provider = excluded.provider,
            profile_id = excluded.profile_id",
        params![provider.as_str(), id],
    )?;
    Ok(())
}

fn commit_if_current<T>(
    transaction: Transaction<'_>,
    permit: impl FnOnce() -> Option<T>,
) -> Result<bool> {
    let Some(_permit) = permit() else {
        return Ok(false);
    };
    transaction.commit()?;
    Ok(true)
}

fn credential_ref(
    connection: &Connection,
    provider: ProviderId,
    profile_id: &str,
) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT credential_ref FROM account WHERE provider = ?1 AND profile_id = ?2",
            params![provider.as_str(), profile_id],
            |row| row.get(0),
        )
        .optional()?)
}

fn target(provider: ProviderId, reference: &str) -> Result<String> {
    target_for_service(provider.as_str(), reference)
}

fn target_for_service(service: &str, reference: &str) -> Result<String> {
    if service != genius::SERVICE
        && service != lidarr::SERVICE
        && !listening_integrations::is_listening_service(service)
        && parse_provider(service).is_none()
    {
        return Err(StoreError::InvalidData);
    }
    credential_target(service, reference)
}

fn credential_target(service: &str, reference: &str) -> Result<String> {
    if reference.len() != 32 || !reference.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(StoreError::InvalidData);
    }
    Ok(format!("Mediadeka/app2/{service}/{reference}"))
}

#[cfg(test)]
fn remove_credential(target: &str) {
    if let Err(error) = vault::delete(target) {
        eprintln!("Не удалось убрать старые данные подключения Mediadeka: {error}");
    }
}

fn parse_provider(id: &str) -> Option<ProviderId> {
    ProviderId::ALL
        .into_iter()
        .find(|provider| provider.as_str() == id)
}

/// A provider column of a profile table. An unknown value means damaged data.
fn provider_id(id: &str) -> Result<ProviderId> {
    parse_provider(id).ok_or(StoreError::InvalidData)
}

#[cfg(test)]
#[path = "storage/tests.rs"]
mod tests;
