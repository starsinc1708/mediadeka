use std::{
    fs::{self, DirBuilder, Metadata},
    io,
    path::Path,
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};

use super::{
    ApprovedSource, SourceCatalog,
    endpoints::check_network_endpoint_in_registry,
    network::receipt::{self, NetworkReceipt},
    valid_sha256,
};
use crate::acquisition::torrent::TorrentManifest;

const DIRECTORY: &str = "torrent-source-catalogs";
const DATABASE: &str = "catalogs.sqlite3";
pub(super) const MAX_ACTIVE: i64 = 8;
const MAX_RECORDS: i64 = 256;
const MAX_SOURCES: usize = 128;
const MAX_PACKAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_REGISTRY_BYTES: i64 = 32 * 1024 * 1024;
const MAX_DATABASE_PAGES: i64 = 10_240;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SavedCatalog {
    pub(crate) pin: String,
    pub(crate) label: String,
}

struct Package {
    manifest: Vec<u8>,
    metainfo: Vec<(String, Vec<u8>)>,
    payload_bytes: usize,
}

impl Package {
    fn read(path: &Path, pin: &str) -> Result<(SavedCatalog, SourceCatalog, Self), String> {
        let manifest = SourceCatalog::read_local_bytes(path)?;
        let catalog = SourceCatalog::parse(&manifest)?;
        if catalog.digest() != pin {
            return Err("The catalog does not match the independently approved SHA-256".into());
        }
        if catalog.entries().is_empty() || catalog.entries().len() > MAX_SOURCES {
            return Err("A saved catalog must contain between one and 128 sources".into());
        }
        let mut payload_bytes = manifest.len();
        let mut metainfo = Vec::with_capacity(catalog.entries().len());
        for entry in catalog.entries() {
            let approved = catalog.approve(pin, &entry.source_id, true, false)?;
            let bytes = approved.read_metainfo(path)?;
            payload_bytes += bytes.len();
            if payload_bytes > MAX_PACKAGE_BYTES {
                return Err("The reviewed source package exceeds the size limit".into());
            }
            let torrent = TorrentManifest::admit(&approved, &bytes, entry.magnet.as_deref())?;
            if !entry.files.iter().all(|evidence| {
                torrent
                    .files()
                    .get(evidence.index)
                    .is_some_and(|file| file.length == evidence.bytes)
            }) {
                return Err("The package files do not match the reviewed catalog".into());
            }
            metainfo.push((entry.source_id.clone(), bytes));
        }
        Ok((
            SavedCatalog {
                pin: pin.to_owned(),
                label: catalog.catalog_id().to_owned(),
            },
            catalog,
            Self {
                manifest,
                metainfo,
                payload_bytes,
            },
        ))
    }
}

pub(crate) fn install_catalog(
    profile_dir: &Path,
    manifest_path: &Path,
    trusted_sha256: &str,
) -> Result<SavedCatalog, String> {
    install_package(profile_dir, manifest_path, trusted_sha256, None)
}

pub(super) fn install_network_catalog(
    profile_dir: &Path,
    manifest_path: &Path,
    trusted_sha256: &str,
    receipt: &NetworkReceipt,
) -> Result<SavedCatalog, String> {
    install_package(profile_dir, manifest_path, trusted_sha256, Some(receipt))
}

fn install_package(
    profile_dir: &Path,
    manifest_path: &Path,
    trusted_sha256: &str,
    network_receipt: Option<&NetworkReceipt>,
) -> Result<SavedCatalog, String> {
    let pin = canonical_pin(trusted_sha256.trim())?;
    check_not_revoked(profile_dir, &pin)?;
    let (review, catalog, package) = Package::read(manifest_path, &pin)?;
    let mut db = connect(profile_dir, true)?.ok_or("Cannot create the source catalog registry")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    if let Some(receipt) = network_receipt {
        check_network_endpoint_in_registry(&tx, &receipt.endpoint()?)?;
    }
    match state(&tx, &pin)? {
        Some(true) => return Err("This catalog was revoked; review a new catalog revision".into()),
        Some(false) => {
            if let Some(receipt) = network_receipt {
                receipt::save(&tx, &catalog, receipt)?;
                tx.commit().map_err(error)?;
            } else {
                receipt::check(&tx, &catalog)?;
            }
            return Ok(review);
        }
        None => (),
    }
    check_budget(&tx, 1, 1, package.payload_bytes as i64)?;
    tx.execute(
        "INSERT INTO catalogs(pin, label, manifest, payload_bytes, revoked)
         VALUES (?1, ?2, ?3, ?4, 0)",
        params![
            review.pin,
            review.label,
            package.manifest,
            package.payload_bytes as i64
        ],
    )
    .map_err(error)?;
    for (source, bytes) in package.metainfo {
        tx.execute(
            "INSERT INTO metainfo(pin, source_id, bytes) VALUES (?1, ?2, ?3)",
            params![review.pin, source, bytes],
        )
        .map_err(error)?;
    }
    if let Some(receipt) = network_receipt {
        receipt::save(&tx, &catalog, receipt)?;
    }
    tx.commit().map_err(error)?;
    Ok(review)
}

pub(crate) fn list_catalogs(profile_dir: &Path) -> Result<Vec<SavedCatalog>, String> {
    let Some(db) = connect(profile_dir, false)? else {
        return Ok(Vec::new());
    };
    let mut stmt = db
        .prepare("SELECT pin, label FROM catalogs WHERE revoked = 0 ORDER BY label, pin LIMIT ?1")
        .map_err(error)?;
    stmt.query_map([MAX_ACTIVE], |row| {
        Ok(SavedCatalog {
            pin: row.get(0)?,
            label: row.get(1)?,
        })
    })
    .map_err(error)?
    .collect::<Result<Vec<_>, _>>()
    .map_err(error)
}

pub(crate) fn load_catalog(
    profile_dir: &Path,
    pin: &str,
) -> Result<(SourceCatalog, Vec<u8>), String> {
    let pin = canonical_pin(pin)?;
    let db = connect(profile_dir, false)?.ok_or("No saved source catalog registry")?;
    let read = db.unchecked_transaction().map_err(error)?;
    let bytes: Vec<u8> = read
        .query_row(
            "SELECT manifest FROM catalogs WHERE pin = ?1 AND revoked = 0
             AND length(manifest) BETWEEN 1 AND ?2",
            params![pin, super::MAX_CATALOG_BYTES as i64],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?
        .ok_or("This catalog is not saved or has been revoked")?;
    let catalog = SourceCatalog::parse(&bytes)?;
    if catalog.digest() != pin {
        return Err("The saved source catalog no longer matches its pinned digest".into());
    }
    receipt::check(&read, &catalog)?;
    read.commit().map_err(error)?;
    Ok((catalog, bytes))
}

pub(super) fn visit_searchable_catalogs(
    profile_dir: &Path,
    mut visit: impl FnMut(&SourceCatalog),
) -> Result<(), String> {
    let Some(db) = connect(profile_dir, false)? else {
        return Ok(());
    };
    let mut statement = db
        .prepare("SELECT pin, manifest FROM catalogs WHERE revoked = 0 ORDER BY pin LIMIT ?1")
        .map_err(error)?;
    let mut rows = statement.query([MAX_ACTIVE]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let pin: String = row.get(0).map_err(error)?;
        let bytes = row.get_ref(1).map_err(error)?.as_blob().map_err(error)?;
        let catalog = SourceCatalog::parse(bytes)?;
        if catalog.digest() != pin {
            return Err("The saved source catalog no longer matches its pinned digest".into());
        }
        receipt::check(&db, &catalog)?;
        visit(&catalog);
    }
    Ok(())
}

pub(crate) fn read_registered_metainfo(
    profile_dir: &Path,
    pin: &str,
    approved: &ApprovedSource,
) -> Result<Vec<u8>, String> {
    approved.check_current()?;
    let pin = canonical_pin(pin)?;
    if approved.catalog_digest != pin {
        return Err("The reviewed source belongs to a different catalog".into());
    }
    let db = connect(profile_dir, false)?.ok_or("No saved source catalog registry")?;
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT m.bytes FROM metainfo m JOIN catalogs c USING (pin)
             WHERE m.pin = ?1 AND m.source_id = ?2 AND c.revoked = 0
             AND length(m.bytes) BETWEEN 1 AND ?3",
            params![
                pin,
                approved.candidate.source_id,
                super::MAX_METAINFO_BYTES as i64
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?
        .ok_or("The reviewed metainfo is not saved or has been revoked")?;
    approved.verify_metainfo(bytes)
}

pub(crate) fn check_registered(profile_dir: &Path, pin: &str) -> Result<(), String> {
    let pin = canonical_pin(pin)?;
    let db = connect(profile_dir, false)?.ok_or("No saved source catalog registry")?;
    match state(&db, &pin)? {
        Some(false) => Ok(()),
        _ => Err("This catalog is not saved or has been revoked".into()),
    }
}

pub(crate) fn check_registered_receipt(
    profile_dir: &Path,
    catalog: &SourceCatalog,
) -> Result<(), String> {
    let db = connect(profile_dir, false)?.ok_or("No saved source catalog registry")?;
    let read = db.unchecked_transaction().map_err(error)?;
    if state(&read, catalog.digest())? != Some(false) {
        return Err("This catalog is not saved or has been revoked".into());
    }
    receipt::check(&read, catalog)?;
    read.commit().map_err(error)
}

pub(crate) fn check_not_revoked(profile_dir: &Path, pin: &str) -> Result<(), String> {
    let pin = canonical_pin(pin)?;
    if let Some(db) = connect(profile_dir, false)?
        && state(&db, &pin)? == Some(true)
    {
        return Err("This catalog was revoked; review a new catalog revision".into());
    }
    Ok(())
}

pub(crate) fn revoke_catalog(profile_dir: &Path, pin: &str) -> Result<(), String> {
    let pin = canonical_pin(pin)?;
    let mut db = connect(profile_dir, false)?.ok_or("No saved source catalog registry")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    if state(&tx, &pin)?.is_none() {
        return Err("This catalog is not saved".into());
    }
    receipt::remove(&tx, &pin)?;
    tx.execute("DELETE FROM metainfo WHERE pin = ?1", [&pin])
        .map_err(error)?;
    tx.execute(
        "UPDATE catalogs SET label = '', manifest = NULL, payload_bytes = 0, revoked = 1
         WHERE pin = ?1",
        [&pin],
    )
    .map_err(error)?;
    tx.commit().map_err(error)
}

fn state(db: &Connection, pin: &str) -> Result<Option<bool>, String> {
    db.query_row(
        "SELECT revoked FROM catalogs WHERE pin = ?1",
        [pin],
        |row| row.get(0),
    )
    .optional()
    .map_err(error)
}

fn canonical_pin(pin: &str) -> Result<String, String> {
    if !valid_sha256(pin) {
        return Err("Supply the independently approved SHA-256 of the catalog".into());
    }
    Ok(pin.to_ascii_lowercase())
}

pub(super) fn connect(profile_dir: &Path, create: bool) -> Result<Option<Connection>, String> {
    let root = profile_dir.canonicalize().map_err(error)?.join(DIRECTORY);
    if create {
        let builder = DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;

            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        if let Err(e) = builder.create(&root)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error(e));
        }
    }
    if !check_path(&root, true)? {
        return Ok(None);
    }
    let path = root.join(DATABASE);
    let exists = check_path(&path, false)?;
    for sidecar in [
        "catalogs.sqlite3-journal",
        "catalogs.sqlite3-wal",
        "catalogs.sqlite3-shm",
    ] {
        check_path(&root.join(sidecar), false)?;
    }
    if !create && !exists {
        return Ok(None);
    }
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let mut db = Connection::open_with_flags(path, flags).map_err(error)?;
    db.busy_timeout(Duration::from_secs(3)).map_err(error)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")
        .map_err(error)?;
    if create {
        let version: u16 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(error)?;
        if version == 0 {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(error)?;
            if tx
                .pragma_query_value(None, "user_version", |r| r.get::<_, u16>(0))
                .map_err(error)?
                == 0
            {
                tx.execute_batch(include_str!("registry.sql"))
                    .map_err(error)?;
            }
            tx.commit().map_err(error)?;
        }
        let page_size: i64 = db
            .pragma_query_value(None, "page_size", |r| r.get(0))
            .map_err(error)?;
        if page_size != 4096 {
            return Err("Unsupported source catalog registry page size".into());
        }
        let max_pages: i64 = db
            .pragma_update_and_check(None, "max_page_count", MAX_DATABASE_PAGES, |r| r.get(0))
            .map_err(error)?;
        if max_pages != MAX_DATABASE_PAGES {
            return Err("The source catalog registry exceeds its storage limit".into());
        }
    }
    let version: u16 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(error)?;
    if !matches!(version, 1 | 2) {
        return Err("Unsupported source catalog registry version".into());
    }
    Ok(Some(db))
}

pub(super) fn upgrade_owned_http(db: &Connection) -> Result<(), String> {
    let version = db
        .pragma_query_value(None, "user_version", |row| row.get::<_, u16>(0))
        .map_err(error)?;
    if version == 1 {
        db.execute_batch(include_str!("registry_owned_http.sql"))
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn check_budget(
    db: &Connection,
    new_records: i64,
    new_active: i64,
    new_bytes: i64,
) -> Result<(), String> {
    let (mut records, mut active, mut bytes): (i64, i64, i64) = db
        .query_row(
            "SELECT count(*), count(*) FILTER (WHERE revoked = 0), coalesce(sum(payload_bytes), 0)
             FROM catalogs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(error)?;
    let version = db
        .pragma_query_value(None, "user_version", |row| row.get::<_, u16>(0))
        .map_err(error)?;
    if version == 2 {
        let (http_records, http_active, http_bytes): (i64, i64, i64) = db
            .query_row(
                "SELECT count(*), count(manifest), coalesce(sum(length(manifest)), 0)
                 FROM owned_http_grants",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(error)?;
        records += http_records;
        active += http_active;
        bytes += http_bytes;
    }
    if records.saturating_add(new_records) > MAX_RECORDS
        || active.saturating_add(new_active) > MAX_ACTIVE
        || bytes.saturating_add(new_bytes) > MAX_REGISTRY_BYTES
    {
        return Err("The profile's source catalog registry has reached its limit".into());
    }
    Ok(())
}

fn check_path(path: &Path, directory: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if !redirected(&meta)
                && if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                } =>
        {
            Ok(true)
        }
        Ok(_) => Err("Unsafe source catalog registry storage".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

fn redirected(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
