use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{network::NetworkCatalogEndpoint, registry};

const MAX_ENDPOINTS: i64 = 4;
const MAX_URL_BYTES: usize = 2048;

#[derive(Clone, Copy)]
enum Kind {
    Snapshot,
    Torznab,
}

impl Kind {
    fn table(self) -> &'static str {
        match self {
            Self::Snapshot => "network_catalog_endpoints",
            Self::Torznab => "torznab_search_endpoints",
        }
    }
}

pub(crate) fn list_network_catalogs(
    profile_dir: &Path,
) -> Result<Vec<NetworkCatalogEndpoint>, String> {
    list(profile_dir, Kind::Snapshot)
}

pub(crate) fn list_torznab_indexes(
    profile_dir: &Path,
) -> Result<Vec<NetworkCatalogEndpoint>, String> {
    list(profile_dir, Kind::Torznab)
}

fn list(profile_dir: &Path, kind: Kind) -> Result<Vec<NetworkCatalogEndpoint>, String> {
    let Some(db) = registry::connect(profile_dir, false)? else {
        return Ok(Vec::new());
    };
    if !configured(&db, kind)? {
        return Ok(Vec::new());
    }
    let mut statement = db
        .prepare(&format!(
            "SELECT url FROM {} ORDER BY url LIMIT ?1",
            kind.table()
        ))
        .map_err(error)?;
    let urls = statement
        .query_map([MAX_ENDPOINTS], |row| row.get::<_, String>(0))
        .map_err(error)?;
    urls.map(|row| NetworkCatalogEndpoint::parse(&row.map_err(error)?))
        .collect()
}

pub(crate) fn save_network_catalog(
    profile_dir: &Path,
    raw: &str,
) -> Result<NetworkCatalogEndpoint, String> {
    save(profile_dir, raw, Kind::Snapshot)
}

pub(crate) fn save_torznab_index(
    profile_dir: &Path,
    raw: &str,
) -> Result<NetworkCatalogEndpoint, String> {
    save(profile_dir, raw, Kind::Torznab)
}

fn save(profile_dir: &Path, raw: &str, kind: Kind) -> Result<NetworkCatalogEndpoint, String> {
    let table = kind.table();
    if raw.len() > MAX_URL_BYTES {
        return Err("The network catalog URL is too long".into());
    }
    let endpoint = NetworkCatalogEndpoint::parse(raw)?;
    if endpoint.as_str().len() > MAX_URL_BYTES {
        return Err("The network catalog URL is too long".into());
    }
    let mut db =
        registry::connect(profile_dir, true)?.ok_or("Cannot create the source catalog registry")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    tx.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {table}(
            url TEXT PRIMARY KEY NOT NULL CHECK(length(CAST(url AS BLOB)) BETWEEN 1 AND 2048)
        ) STRICT;"
    ))
    .map_err(error)?;
    let known = tx
        .query_row(
            &format!("SELECT 1 FROM {table} WHERE url = ?1"),
            [endpoint.as_str()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(error)?
        .is_some();
    if !known {
        let count = tx
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(error)?;
        if count >= MAX_ENDPOINTS {
            return Err("This profile already uses the maximum number of network catalogs".into());
        }
        tx.execute(
            &format!("INSERT INTO {table} (url) VALUES (?1)"),
            params![endpoint.as_str()],
        )
        .map_err(error)?;
    }
    tx.commit().map_err(error)?;
    Ok(endpoint)
}

pub(super) fn check_network_endpoint_enrolled(
    profile_dir: &Path,
    endpoint: &NetworkCatalogEndpoint,
) -> Result<(), String> {
    let Some(db) = registry::connect(profile_dir, false)? else {
        return Err("The network catalog is not enrolled for this profile".into());
    };
    check_network_endpoint_in_registry(&db, endpoint)
}

pub(super) fn check_network_endpoint_in_registry(
    db: &Connection,
    endpoint: &NetworkCatalogEndpoint,
) -> Result<(), String> {
    if configured(db, Kind::Snapshot)?
        && db
            .query_row(
                "SELECT 1 FROM network_catalog_endpoints WHERE url = ?1",
                [endpoint.as_str()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(error)?
            .is_some()
    {
        Ok(())
    } else {
        Err("The network catalog is not enrolled for this profile".into())
    }
}

pub(crate) fn remove_network_catalog(
    profile_dir: &Path,
    endpoint: &NetworkCatalogEndpoint,
) -> Result<(), String> {
    remove(profile_dir, endpoint, Kind::Snapshot)
}

pub(crate) fn remove_torznab_index(
    profile_dir: &Path,
    endpoint: &NetworkCatalogEndpoint,
) -> Result<(), String> {
    remove(profile_dir, endpoint, Kind::Torznab)
}

fn remove(profile_dir: &Path, endpoint: &NetworkCatalogEndpoint, kind: Kind) -> Result<(), String> {
    if let Some(db) = registry::connect(profile_dir, false)?
        && configured(&db, kind)?
    {
        db.execute(
            &format!("DELETE FROM {} WHERE url = ?1", kind.table()),
            [endpoint.as_str()],
        )
        .map_err(error)?;
    }
    Ok(())
}

fn configured(db: &Connection, kind: Kind) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
        [kind.table()],
        |row| row.get(0),
    )
    .map_err(error)
}

fn error(e: rusqlite::Error) -> String {
    format!("Cannot update the profile's network catalogs: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torznab_enrollment_is_separate_from_snapshot_and_profile() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let url = "https://music.example/api";
        let endpoint = save_torznab_index(first.path(), url).unwrap();
        assert_eq!(
            list_torznab_indexes(first.path()).unwrap(),
            vec![endpoint.clone()]
        );
        assert!(list_network_catalogs(first.path()).unwrap().is_empty());
        save_network_catalog(second.path(), url).unwrap();
        assert!(list_torznab_indexes(second.path()).unwrap().is_empty());
        save_network_catalog(first.path(), url).unwrap();
        remove_torznab_index(first.path(), &endpoint).unwrap();
        assert!(list_torznab_indexes(first.path()).unwrap().is_empty());
        assert_eq!(list_network_catalogs(first.path()).unwrap(), vec![endpoint]);
    }

    #[test]
    fn endpoints_are_explicit_profile_scoped_and_bounded() {
        let first = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert!(list_network_catalogs(first.path()).unwrap().is_empty());
        assert!(!first.path().join("torrent-source-catalogs").exists());
        assert!(save_network_catalog(first.path(), "http://example.org/catalog").is_err());
        let url = "https://example.org/catalog";
        let endpoint = save_network_catalog(first.path(), url).unwrap();
        assert_eq!(save_network_catalog(first.path(), url).unwrap(), endpoint);
        for n in 2..=4 {
            save_network_catalog(first.path(), &format!("https://example.org/catalog/{n}"))
                .unwrap();
        }
        assert!(save_network_catalog(first.path(), "https://example.org/catalog/5").is_err());
        assert_eq!(list_network_catalogs(first.path()).unwrap().len(), 4);
        assert!(list_network_catalogs(other.path()).unwrap().is_empty());
        remove_network_catalog(first.path(), &endpoint).unwrap();
        assert_eq!(list_network_catalogs(first.path()).unwrap().len(), 3);
        assert!(
            !list_network_catalogs(first.path())
                .unwrap()
                .contains(&endpoint)
        );
        save_network_catalog(first.path(), "https://example.org/catalog/5").unwrap();
    }
}
