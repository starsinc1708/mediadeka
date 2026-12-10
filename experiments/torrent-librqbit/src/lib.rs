use std::{
    collections::BTreeSet,
    net::SocketAddr,
    time::{SystemTime, UNIX_EPOCH},
};

use librqbit_core::torrent_metainfo::{ValidatedTorrentMetaV1Info, torrent_from_bytes};
use sha2::{Digest, Sha256};

#[allow(dead_code)]
#[path = "../../../app2/src/acquisition/torrent/bencode.rs"]
mod bencode;

#[allow(dead_code)]
#[path = "../../../app2/src/acquisition/sources/manifest.rs"]
mod manifest;

const MAX_META: usize = 2 * 1024 * 1024;
const MAX_TORRENT_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct OfflinePlan {
    pub peer: SocketAddr,
    pub files: Vec<PlannedFile>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PlannedFile {
    pub index: usize,
    pub bytes: u64,
}

pub fn review(
    manifest: &[u8],
    metainfo: &[u8],
    trusted_sha256: &str,
    source_id: &str,
    files: &[usize],
    expected_peer: SocketAddr,
    participate: bool,
) -> Result<OfflinePlan, String> {
    if !participate {
        return Err("BitTorrent participation has not been approved".into());
    }
    if manifest.len() > 1024 * 1024 || !matches_digest(manifest, trusted_sha256) {
        return Err("The catalog does not match the independently approved SHA-256".into());
    }
    let catalog = manifest::CatalogManifest::decode(manifest)?;
    let source = catalog
        .entries
        .iter()
        .find(|candidate| candidate.source_id == source_id)
        .ok_or("The approved source is unavailable")?;
    check_rights(source)?;
    if source.peer != expected_peer {
        return Err("The exact peer address and port do not match the approval".into());
    }
    let evidence = source
        .files
        .iter()
        .map(|file| PlannedFile {
            index: file.index,
            bytes: file.bytes,
        })
        .collect::<Vec<_>>();
    let plan = review_pinned_layout(
        metainfo,
        &source.metainfo_sha256,
        &source.info_hash,
        &evidence,
        files,
        expected_peer,
    )?;
    check_rights(source)?;
    Ok(plan)
}

pub fn review_pinned_layout(
    metainfo: &[u8],
    envelope_sha256: &str,
    approved_hash: &str,
    evidence: &[PlannedFile],
    files: &[usize],
    expected_peer: SocketAddr,
) -> Result<OfflinePlan, String> {
    if metainfo.len() > MAX_META || !matches_digest(metainfo, envelope_sha256) {
        return Err("The metainfo bytes do not match the approved source".into());
    }
    let layout = read_private_metainfo(metainfo, approved_hash)?;
    if files.is_empty() || files.len() > 256 || evidence.len() > 256 {
        return Err("The selection or evidence is empty or too large".into());
    }
    let mut existing = BTreeSet::new();
    let mut planned = Vec::with_capacity(files.len());
    let lengths: Vec<_> = layout.iter_file_lengths().collect();
    for &index in files {
        if !existing.insert(index) {
            return Err("The selection repeats a file".into());
        }
        let bytes = *lengths
            .get(index)
            .ok_or("File selection is out of bounds")?;
        if bytes == 0
            || bytes > MAX_FILE_BYTES
            || !evidence
                .iter()
                .any(|file| file.index == index && file.bytes == bytes)
        {
            return Err("File selection is not covered by the approved evidence".into());
        }
        planned.push(PlannedFile { index, bytes });
    }
    Ok(OfflinePlan {
        peer: expected_peer,
        files: planned,
    })
}

fn check_rights(source: &manifest::SourceCandidate) -> Result<(), String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Cannot check rights without a valid local clock")?
        .as_secs();
    source.rights.check_at(now)
}

fn matches_digest(bytes: &[u8], expected: &str) -> bool {
    manifest::valid_sha256(expected)
        && format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(expected)
}

fn read_private_metainfo<'a>(
    metainfo: &'a [u8],
    approved_hash: &str,
) -> Result<ValidatedTorrentMetaV1Info<impl AsRef<[u8]> + 'a>, String> {
    let envelope = bencode::decode(metainfo)?;
    let raw = envelope.required(b"info")?;
    if metainfo
        .strip_prefix(b"d4:info")
        .and_then(|bytes| bytes.strip_suffix(b"e"))
        != Some(raw.encoded)
    {
        return Err("The offline pilot accepts only an info-only metainfo envelope".into());
    }
    if raw.get(b"meta version").is_some() || raw.get(b"file tree").is_some() {
        return Err("The offline pilot accepts only BitTorrent v1".into());
    }
    let decoded = torrent_from_bytes(metainfo)
        .map_err(|error| format!("The pinned librqbit parser rejected metainfo: {error}"))?;
    if decoded.info_hash.as_string() != approved_hash
        || decoded.info.raw_bytes.as_ref() != raw.encoded
    {
        return Err("The parsers disagree on the exact approved v1 infohash or info bytes".into());
    }
    let info = decoded.info.data;
    let piece_length = u64::from(info.piece_length);
    if !info.private
        || !(16_384..=4_194_304).contains(&piece_length)
        || !piece_length.is_power_of_two()
    {
        return Err(
            "The offline pilot requires private v1 metainfo and a bounded piece size".into(),
        );
    }
    let total = if let Some(raw_files) = &info.files {
        if raw_files.is_empty() || raw_files.len() > 256 || info.length.is_some() {
            return Err("The offline pilot requires an ordinary bounded file list".into());
        }
        raw_files.iter().try_fold(0_u64, |sum, file| {
            if file.attr.is_some() || file.symlink_path.is_some() {
                return Err("The offline pilot accepts only ordinary files");
            }
            sum.checked_add(file.length).ok_or("Torrent size overflow")
        })?
    } else {
        if info.attr.is_some() || info.symlink_path.is_some() {
            return Err("The offline pilot accepts only ordinary files".into());
        }
        info.length.ok_or("No file length")?
    };
    if total == 0
        || total > MAX_TORRENT_BYTES
        || info.pieces.as_ref().len() as u64 != total.div_ceil(piece_length) * 20
    {
        return Err("Torrent lengths are outside pilot limits".into());
    }
    info.validate()
        .map_err(|error| format!("The pinned librqbit parser rejected the file layout: {error}"))
}
