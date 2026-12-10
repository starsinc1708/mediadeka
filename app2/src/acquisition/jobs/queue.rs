use super::{
    Job, JobPresentation, JobState, JobStore, MAX_FILE_BYTES, MAX_FILES, MAX_RESERVED_BYTES,
    MAX_SELECTION, error, files,
};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PACKET: usize = 8 * 1024 * 1024;

const FIELDS: &str = "SELECT j.id,j.torrent,g.approval,j.file_index,j.expected,j.received,j.state,j.digest,j.extension,
    j.label,j.version,a.quality FROM jobs j JOIN grants g ON j.torrent=g.torrent
    LEFT JOIN assets a ON a.digest=j.digest AND j.state IN ('published','imported')";

impl JobStore {
    pub(crate) fn enqueue_approved(
        &self,
        info_hash: [u8; 20],
        approval_sha256: [u8; 32],
        selection: &[(u32, u64)],
        packet: &[u8],
        presentation: &[JobPresentation],
    ) -> Result<Vec<i64>, String> {
        self.enqueue_with_native_policy(
            info_hash,
            approval_sha256,
            selection,
            packet,
            presentation,
            Ok(()),
        )
    }

    pub(crate) fn enqueue_with_native_policy(
        &self,
        info_hash: [u8; 20],
        approval_sha256: [u8; 32],
        selection: &[(u32, u64)],
        packet: &[u8],
        presentation: &[JobPresentation],
        native_policy: Result<(), String>,
    ) -> Result<Vec<i64>, String> {
        if packet.is_empty()
            || packet.len() > MAX_PACKET
            || <[u8; 32]>::from(Sha256::digest(packet)) != approval_sha256
        {
            return Err("Invalid acquisition approval packet".into());
        }
        if selection.is_empty() || selection.len() > MAX_SELECTION {
            return Err("Invalid acquisition selection size".into());
        }
        let mut unique = BTreeSet::new();
        for &(index, bytes) in selection {
            if bytes == 0 || bytes > MAX_FILE_BYTES || !unique.insert(index) {
                return Err("Invalid or duplicated acquisition file".into());
            }
        }
        let captions = checked_presentation(&unique, presentation)?;
        let mut connection = self.connect()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        let existing: Option<[u8; 32]> = tx
            .query_row(
                "SELECT approval FROM grants WHERE torrent=?1",
                [info_hash],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?;
        let legacy = registered_legacy_packet(packet);
        if let Some(approved) = existing {
            if legacy
                .as_deref()
                .is_none_or(|legacy| !matches_receipt(&approved, legacy))
            {
                if approved == approval_sha256 {
                    native_policy?;
                } else {
                    let replacement = legacy.as_deref().unwrap_or(packet);
                    if !legacy_receipt_matches(&approved, replacement) {
                        native_policy?;
                        return Err("A different approval is bound to this torrent".into());
                    }
                    let active: bool = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM jobs WHERE torrent=?1 AND state IN ('downloading','verifying','published'))",
                            [info_hash],
                            |row| row.get(0),
                        )
                        .map_err(error)?;
                    if active {
                        return Err(
                            "Wait for the current acquisition before replacing its receipt".into(),
                        );
                    }
                    let replacement_hash = <[u8; 32]>::from(Sha256::digest(replacement));
                    tx.execute(
                        "UPDATE grants SET approval=?1,packet=?2 WHERE torrent=?3 AND approval=?4",
                        params![replacement_hash, replacement, info_hash, approved],
                    )
                    .map_err(error)?;
                }
            }
        } else {
            native_policy?;
            tx.execute(
                "INSERT INTO grants(torrent,approval,packet) VALUES (?1,?2,?3)",
                params![info_hash, approval_sha256, packet],
            )
            .map_err(error)?;
        }
        let within_budget: bool = tx
            .query_row(
                "SELECT count(*)<=64 AND sum(length(packet))<=134217728 FROM grants",
                [],
                |r| r.get(0),
            )
            .map_err(error)?;
        if !within_budget {
            return Err("Acquisition approval quota reached".into());
        }
        let mut ids = Vec::with_capacity(selection.len());
        for &(index, bytes) in selection {
            let (label, version) = captions
                .get(&index)
                .map_or((None, None), |(label, version)| (Some(*label), *version));
            tx.execute(
                "INSERT OR IGNORE INTO jobs(torrent,file_index,expected,label,version) VALUES (?1,?2,?3,?4,?5)",
                params![info_hash, index, bytes as i64, label, version],
            )
            .map_err(error)?;
            let (id, old_bytes, awaiting_discard): (i64, i64, bool) = tx
                .query_row(
                    "SELECT id,expected,(state='cancelled' AND discard_part=1) FROM jobs WHERE torrent=?1 AND file_index=?2",
                    params![info_hash, index],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(error)?;
            if awaiting_discard {
                return Err("The cancelled acquisition still has staged data to clear".into());
            }
            if bytes as i64 != old_bytes {
                return Err("Conflicting acquisition file length".into());
            }
            tx.execute("UPDATE jobs SET state='queued',generation=generation+1 WHERE id=?1 AND state='cancelled'",[id]).map_err(error)?;
            ids.push(id);
        }
        Self::budget(&tx)?;
        tx.commit().map_err(error)?;
        Ok(ids)
    }

    pub(crate) fn approval_packet(&self, job: &Job) -> Result<Vec<u8>, String> {
        let packet:Vec<u8>=self.connect()?.query_row("SELECT g.packet FROM grants g JOIN jobs j ON j.torrent=g.torrent WHERE j.id=?1 AND j.torrent=?2 AND g.approval=?3 AND length(g.packet) BETWEEN 1 AND 8388608",params![job.id,job.info_hash,job.approval_sha256], |r|r.get(0)).map_err(error)?;
        if <[u8; 32]>::from(Sha256::digest(&packet)) != job.approval_sha256 {
            return Err("Acquisition approval packet has changed".into());
        }
        Ok(packet)
    }

    pub(super) fn budget(tx: &Transaction<'_>) -> Result<(), String> {
        let (count,bytes):(i64,i64)=tx.query_row("SELECT count(*), coalesce((SELECT sum(size) FROM assets),0) + coalesce(sum(CASE WHEN state IN ('cancelled','published','imported') THEN expected*discard_part WHEN state='failed' AND digest IS NOT NULL THEN expected*discard_part ELSE 2*expected END),0) FROM jobs",[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(error)?;
        if count > MAX_FILES as i64
            || bytes > (MAX_RESERVED_BYTES - super::STORAGE_RESERVATION) as i64
        {
            return Err("Acquisition storage or queue quota reached".into());
        }
        Ok(())
    }

    fn decode(&self, r: &Row<'_>) -> rusqlite::Result<Job> {
        let state = JobState::decode(r.get(6)?)?;
        let published = if matches!(state, JobState::Published | JobState::Imported) {
            let digest: [u8; 32] = r.get(7)?;
            let ext: String = r.get(8)?;
            Some((
                files::destination(&self.library, &digest, &ext)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
                digest,
            ))
        } else {
            None
        };
        Ok(Job {
            id: r.get(0)?,
            info_hash: r.get(1)?,
            approval_sha256: r.get(2)?,
            file_index: r.get(3)?,
            expected_bytes: u64::from(r.get::<_, u32>(4)?),
            received_bytes: u64::from(r.get::<_, u32>(5)?),
            state,
            label: r.get(9)?,
            version: r.get(10)?,
            quality: r.get(11)?,
            published,
        })
    }

    pub(crate) fn list(&self) -> Result<Vec<Job>, String> {
        let db = self.connect()?;
        let mut stmt = db
            .prepare(&format!("{FIELDS} ORDER BY j.id"))
            .map_err(error)?;
        stmt.query_map([], |r| self.decode(r))
            .map_err(error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(error)
    }

    pub(crate) fn get(&self, id: i64) -> Result<Job, String> {
        self.connect()?
            .query_row(&format!("{FIELDS} WHERE j.id=?1"), [id], |r| self.decode(r))
            .optional()
            .map_err(error)?
            .ok_or_else(|| "Unknown acquisition job".into())
    }
}

fn checked_presentation<'a>(
    selection: &BTreeSet<u32>,
    items: &'a [JobPresentation],
) -> Result<BTreeMap<u32, (&'a str, Option<&'a str>)>, String> {
    if items.len() > selection.len() {
        return Err("Too many acquisition captions".into());
    }
    let mut captions = BTreeMap::new();
    for (index, label, version) in items {
        let label = label.trim();
        let version = version.as_deref();
        if !selection.contains(index)
            || label.is_empty()
            || label.len() > 512
            || label.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || !matches!(version, None | Some("clean" | "explicit" | "unknown"))
            || captions.insert(*index, (label, version)).is_some()
        {
            return Err("Invalid acquisition caption or recording version".into());
        }
    }
    Ok(captions)
}

fn registered_legacy_packet(packet: &[u8]) -> Option<Vec<u8>> {
    let (_, rest) = super::super::decode_part(packet).ok()?;
    let (_, selector) = super::super::decode_part(rest).ok()?;
    let source_id = selector.strip_prefix(&[0, 1])?;
    if !super::super::valid_receipt_source_id(source_id) {
        return None;
    }
    let mut legacy = Vec::with_capacity(packet.len() - 1);
    legacy.extend_from_slice(&packet[..packet.len() - selector.len()]);
    legacy.push(0);
    legacy.extend_from_slice(source_id);
    Some(legacy)
}

fn matches_receipt(approved: &[u8; 32], packet: &[u8]) -> bool {
    <[u8; 32]>::from(Sha256::digest(packet)) == *approved
}

fn legacy_receipt_matches(approved: &[u8; 32], packet: &[u8]) -> bool {
    let Ok((_, rest)) = super::super::decode_part(packet) else {
        return false;
    };
    let Ok((_, source)) = super::super::decode_part(rest) else {
        return false;
    };
    let Some(source_id) = source.strip_prefix(&[0]) else {
        return false;
    };
    if !super::super::valid_receipt_source_id(source_id) {
        return false;
    }
    let mut hash = Sha256::new();
    hash.update(&packet[..packet.len() - source.len()]);
    hash.update(source_id);
    <[u8; 32]>::from(hash.finalize()) == *approved
}
