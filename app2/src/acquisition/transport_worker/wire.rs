use std::{
    net::{Ipv4Addr, SocketAddr},
    path::Path,
};

use sha2::{Digest, Sha256};

use super::{MAX_FILE_BYTES, WorkerTransfer};

const MAGIC: &[u8; 8] = b"MDLT0001";
const MAX_METAINFO_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 4096;

pub(super) struct Request {
    infohash: [u8; 20],
    metainfo_sha256: [u8; 32],
    pub(super) file_sha256: [u8; 32],
    ip: Ipv4Addr,
    port: u16,
    index: u32,
    pub(super) bytes: u64,
}

impl Request {
    pub(super) fn from_transfer(transfer: &WorkerTransfer<'_>) -> Result<Self, String> {
        let source = transfer.source;
        let SocketAddr::V4(peer) = source.peer() else {
            return Err(
                "The bundled BitTorrent worker only accepts an exact IPv4 loopback peer".into(),
            );
        };
        if !peer.ip().is_loopback() || peer.port() == 0 {
            return Err(
                "The bundled BitTorrent worker only accepts an exact IPv4 loopback peer".into(),
            );
        }
        let torrent_bytes = transfer
            .torrent
            .files()
            .iter()
            .try_fold(0_u64, |total, file| total.checked_add(file.length));
        if !torrent_bytes.is_some_and(|bytes| (1..=MAX_FILE_BYTES).contains(&bytes)) {
            return Err("The full torrent exceeds the managed worker storage bound".into());
        }
        let file = transfer
            .torrent
            .files()
            .get(transfer.file_index)
            .ok_or("The selected file is missing from admitted metainfo")?;
        let evidence = source
            .file(transfer.file_index)
            .ok_or("The selected file has no reviewed source evidence")?;
        if file.index != evidence.index
            || file.length != evidence.bytes
            || !(1..=MAX_FILE_BYTES).contains(&file.length)
        {
            return Err(
                "The selected file is outside the worker's approved size or identity".into(),
            );
        }
        Ok(Self {
            infohash: hex(source.info_hash())?,
            metainfo_sha256: hex(source.metainfo_sha256())?,
            file_sha256: hex(&evidence.sha256)?,
            ip: *peer.ip(),
            port: peer.port(),
            index: u32::try_from(file.index)
                .map_err(|_| "The selected file index exceeds the worker limit")?,
            bytes: file.length,
        })
    }

    pub(super) fn encode(&self, dir: &Path, metainfo: &[u8]) -> Result<Vec<u8>, String> {
        let path = dir
            .to_str()
            .filter(|value| !value.is_empty() && value.len() <= MAX_PATH_BYTES)
            .ok_or("The worker staging path must be bounded UTF-8")?;
        if !(1..=MAX_METAINFO_BYTES).contains(&metainfo.len())
            || <[u8; 32]>::from(Sha256::digest(metainfo)) != self.metainfo_sha256
        {
            return Err("The worker metainfo does not match the admitted source".into());
        }
        let mut frame = Vec::with_capacity(116 + path.len() + metainfo.len());
        frame.extend_from_slice(MAGIC);
        frame.extend_from_slice(&self.infohash);
        frame.extend_from_slice(&self.metainfo_sha256);
        frame.extend_from_slice(&self.file_sha256);
        frame.extend_from_slice(&self.ip.octets());
        frame.extend_from_slice(&self.port.to_be_bytes());
        frame.extend_from_slice(&(metainfo.len() as u32).to_be_bytes());
        frame.extend_from_slice(&self.index.to_be_bytes());
        frame.extend_from_slice(&self.bytes.to_be_bytes());
        frame.extend_from_slice(&(path.len() as u16).to_be_bytes());
        frame.extend_from_slice(path.as_bytes());
        frame.extend_from_slice(metainfo);
        Ok(frame)
    }
}

pub(super) fn hex<const N: usize>(value: &str) -> Result<[u8; N], String> {
    if value.len() != 2 * N || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("The approved BitTorrent worker hash is malformed".into());
    }
    let mut bytes = [0; N];
    for (out, pair) in bytes.iter_mut().zip(value.as_bytes().as_chunks::<2>().0) {
        let part =
            std::str::from_utf8(pair).map_err(|_| "The approved BitTorrent hash is malformed")?;
        *out = u8::from_str_radix(part, 16)
            .map_err(|_| "The approved BitTorrent hash is malformed")?;
    }
    Ok(bytes)
}
