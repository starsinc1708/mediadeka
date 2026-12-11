use std::net::SocketAddr;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{NetworkCatalogEndpoint, NetworkSearchHit};
use crate::acquisition::sources::{SourceCandidate, SourceCatalog, valid_sha256};

const MAX_RECEIPT_BYTES: usize = 8192;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::acquisition::sources) struct NetworkReceipt {
    endpoint: String,
    snapshot_sha256: String,
    upstream_manifest_sha256: String,
    saved_manifest_sha256: String,
    source_id: String,
    peer: SocketAddr,
    info_hash: String,
    metainfo_sha256: String,
    magnet: Option<String>,
    release_indices: Vec<usize>,
}

impl NetworkReceipt {
    pub(super) fn from_review(
        hit: &NetworkSearchHit,
        source: &SourceCandidate,
        peer: SocketAddr,
        saved_pin: &str,
    ) -> Self {
        Self {
            endpoint: hit.endpoint.clone(),
            snapshot_sha256: hit.snapshot_sha256.clone(),
            upstream_manifest_sha256: hit.catalog_pin.clone(),
            saved_manifest_sha256: saved_pin.to_owned(),
            source_id: source.source_id.clone(),
            peer,
            info_hash: source.info_hash.clone(),
            metainfo_sha256: source.metainfo_sha256.clone(),
            magnet: source.magnet.clone(),
            release_indices: release_indices(source),
        }
    }

    pub(in crate::acquisition::sources) fn endpoint(
        &self,
    ) -> Result<NetworkCatalogEndpoint, String> {
        let endpoint = NetworkCatalogEndpoint::parse(&self.endpoint)?;
        if endpoint.as_str() != self.endpoint {
            return Err("The approved network catalog URL is not canonical".into());
        }
        Ok(endpoint)
    }

    fn check(&self, catalog: &SourceCatalog) -> Result<(), String> {
        self.endpoint()?;
        let [source] = catalog.entries() else {
            return Err("A reviewed network receipt must bind exactly one release".into());
        };
        if !valid_sha256(&self.snapshot_sha256)
            || !valid_sha256(&self.upstream_manifest_sha256)
            || self.saved_manifest_sha256 != catalog.digest()
            || source.source_id != self.source_id
            || source.peer != self.peer
            || !self.peer.ip().is_loopback()
            || self.peer.port() == 0
            || source.info_hash != self.info_hash
            || source.metainfo_sha256 != self.metainfo_sha256
            || source.magnet != self.magnet
            || release_indices(source) != self.release_indices
        {
            return Err("The network approval no longer matches the saved release".into());
        }
        Ok(())
    }
}

fn release_indices(source: &SourceCandidate) -> Vec<usize> {
    let mut indices: Vec<_> = source.files.iter().map(|file| file.index).collect();
    indices.sort_unstable();
    indices
}

pub(in crate::acquisition::sources) fn save(
    db: &Connection,
    catalog: &SourceCatalog,
    receipt: &NetworkReceipt,
) -> Result<(), String> {
    receipt.check(catalog)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS network_catalog_origins(
            pin TEXT PRIMARY KEY NOT NULL REFERENCES catalogs(pin) ON DELETE CASCADE,
            receipt_sha256 BLOB NOT NULL CHECK(length(receipt_sha256) = 32)
        ) WITHOUT ROWID, STRICT;
        CREATE TABLE IF NOT EXISTS network_catalog_receipts(
            pin TEXT PRIMARY KEY NOT NULL REFERENCES network_catalog_origins(pin) ON DELETE CASCADE,
            receipt BLOB NOT NULL CHECK(length(receipt) BETWEEN 1 AND 8192)
        ) STRICT;",
    )
    .map_err(error)?;
    if let Some(saved) = read(db, catalog)? {
        if saved.endpoint != receipt.endpoint {
            return Err(
                "The saved release is already bound to another reviewed catalog URL".into(),
            );
        }
        return Ok(());
    }
    let bytes = serde_json::to_vec(receipt).map_err(|_| "Cannot encode network catalog receipt")?;
    if bytes.len() > MAX_RECEIPT_BYTES {
        return Err("The network catalog receipt is too large".into());
    }
    db.execute(
        "INSERT INTO network_catalog_origins(pin,receipt_sha256) VALUES (?1,?2)",
        params![catalog.digest(), Sha256::digest(&bytes).as_slice()],
    )
    .map_err(error)?;
    db.execute(
        "INSERT INTO network_catalog_receipts(pin,receipt) VALUES (?1,?2)",
        params![catalog.digest(), bytes],
    )
    .map_err(error)?;
    Ok(())
}

pub(in crate::acquisition::sources) fn check(
    db: &Connection,
    catalog: &SourceCatalog,
) -> Result<(), String> {
    read(db, catalog).map(|_| ())
}

fn read(db: &Connection, catalog: &SourceCatalog) -> Result<Option<NetworkReceipt>, String> {
    if !configured(db)? {
        return Ok(None);
    }
    let record = db
        .query_row(
            "SELECT o.receipt_sha256,
                CASE WHEN length(r.receipt) BETWEEN 1 AND ?2 THEN r.receipt ELSE NULL END
             FROM network_catalog_origins o LEFT JOIN network_catalog_receipts r USING (pin)
             WHERE o.pin = ?1",
            params![catalog.digest(), MAX_RECEIPT_BYTES as i64],
            |row| {
                Ok((
                    row.get::<_, [u8; 32]>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                ))
            },
        )
        .optional()
        .map_err(error)?;
    if let Some((digest, bytes)) = record {
        let bytes = bytes.ok_or("Missing or invalid network catalog receipt")?;
        if <[u8; 32]>::from(Sha256::digest(&bytes)) != digest {
            return Err("The saved network catalog receipt has changed".into());
        }
        let receipt: NetworkReceipt =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid saved network catalog receipt")?;
        receipt.check(catalog)?;
        return Ok(Some(receipt));
    }
    Ok(None)
}

pub(in crate::acquisition::sources) fn remove(db: &Connection, pin: &str) -> Result<(), String> {
    if configured(db)? {
        db.execute("DELETE FROM network_catalog_origins WHERE pin = ?1", [pin])
            .map_err(error)?;
    }
    Ok(())
}

fn configured(db: &Connection) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='network_catalog_origins')",
        [],
        |row| row.get(0),
    )
    .map_err(error)
}

fn error(e: rusqlite::Error) -> String {
    format!("Cannot check the profile's network catalog approval: {e}")
}
