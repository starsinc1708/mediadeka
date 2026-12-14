mod bencode;
mod peer;

use super::sources::ApprovedSource;
use bencode::Node;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const MAX_META: usize = 2 * 1024 * 1024;
const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024;
static RUNNING: Mutex<usize> = Mutex::new(0);
static AVAILABLE: Condvar = Condvar::new();
pub(crate) const CANCELLED: &str = "torrent transfer cancelled";

#[derive(Clone, Debug)]
pub(crate) struct TorrentFile {
    pub index: usize,
    pub relative_path: String,
    pub length: u64,
    offset: u64,
}

pub(crate) struct TorrentManifest {
    files: Vec<TorrentFile>,
    piece_size: u64,
    hashes: Vec<[u8; 20]>,
    info_hash: [u8; 20],
    metainfo_sha256: String,
    total: u64,
    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    native_closed: bool,
    peer: SocketAddr,
}

fn path_part(node: &Node<'_>) -> Result<String, String> {
    let name = std::str::from_utf8(node.bytes()?).map_err(|_| "non-UTF8 torrent filename")?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = ["CON", "NUL", "AUX", "PRN", "CONIN$", "CONOUT$", "CLOCK$"];
    let numbered_device = ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|tail| {
            matches!(
                tail,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if name.is_empty()
        || name.len() > 200
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || reserved.contains(&stem.as_str())
        || numbered_device
    {
        return Err("unsupported torrent path component".into());
    }
    Ok(name.into())
}

fn check_kind(node: &Node<'_>) -> Result<(), String> {
    if node.get(b"symlink path").is_some()
        || node.get(b"attr").is_some()
        || node.get(b"meta version").is_some()
        || node.get(b"file tree").is_some()
    {
        return Err("only ordinary BitTorrent v1 files are supported".into());
    }
    Ok(())
}

pub(super) fn magnet_hash(uri: &str) -> Result<String, String> {
    if uri.len() > 8192 || uri.bytes().any(|byte| byte.is_ascii_control()) {
        return Err("magnet exceeds size policy".into());
    }
    let url = url::Url::parse(uri).map_err(|_| "invalid magnet URI")?;
    if url.scheme() != "magnet"
        || !url.path().is_empty()
        || url.has_host()
        || url.fragment().is_some()
    {
        return Err("invalid magnet URI".into());
    }
    let mut keys = url
        .query_pairs()
        .filter_map(|(k, v)| (k == "xt").then(|| v.to_ascii_lowercase()));
    let xt = keys.next().ok_or("missing magnet topic")?;
    let hash = xt.strip_prefix("urn:btih:").ok_or("not a v1 magnet")?;
    if keys.next().is_some() {
        return Err("ambiguous magnet identity".into());
    }
    if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(hash.into());
    }
    if hash.len() != 32 {
        return Err("invalid magnet identity".into());
    }
    let mut bytes = Vec::with_capacity(20);
    let mut buffer = 0u16;
    let mut bits = 0;
    for byte in hash.bytes() {
        let digit = match byte {
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return Err("invalid base32 magnet".into()),
        };
        buffer = (buffer << 5) | u16::from(digit);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl TorrentManifest {
    pub(crate) fn admit(
        source: &ApprovedSource,
        raw: &[u8],
        magnet: Option<&str>,
    ) -> Result<Self, String> {
        source.check_current()?;
        if raw.is_empty()
            || raw.len() > MAX_META
            || !source.peer().ip().is_loopback()
            || source.peer().port() == 0
        {
            return Err("unsupported torrent metadata or peer".into());
        }
        let metainfo_sha256 = format!("{:x}", Sha256::digest(raw));
        if metainfo_sha256 != source.metainfo_sha256() {
            return Err("metainfo does not match the grant".into());
        }
        let document = bencode::decode(raw)?;
        let info = document.required(b"info")?;
        let hash = Sha1::digest(info.encoded);
        let id = format!("{hash:x}");
        if id != source.info_hash()
            || magnet
                .map(magnet_hash)
                .transpose()?
                .is_some_and(|h| h != id)
        {
            return Err("torrent identity does not match the grant".into());
        }
        check_kind(info)?;
        let root = path_part(info.required(b"name")?)?;
        let piece_size = info.required(b"piece length")?.integer()?;
        if !(16_384..=4_194_304).contains(&piece_size) || !piece_size.is_power_of_two() {
            return Err("torrent piece size outside policy".into());
        }
        let mut files = Vec::new();
        let mut total = 0u64;
        let mut add = |name: String, len: u64| -> Result<(), String> {
            if name.len() > 1024 || len > MAX_TOTAL.saturating_sub(total) {
                return Err("torrent size outside policy".into());
            }
            files.push(TorrentFile {
                index: files.len(),
                relative_path: name,
                length: len,
                offset: total,
            });
            total += len;
            Ok(())
        };
        match (info.get(b"files"), info.get(b"length")) {
            (None, Some(len)) => add(root, len.integer()?)?,
            (Some(list), None) => {
                let entries = list.list()?;
                if entries.is_empty() || entries.len() > 256 {
                    return Err("torrent file count outside policy".into());
                }
                for file in entries {
                    check_kind(file)?;
                    let parts = file.required(b"path")?.list()?;
                    if parts.is_empty() || parts.len() > 16 {
                        return Err("torrent path depth outside policy".into());
                    }
                    let mut name = root.clone();
                    for component in parts {
                        name.push('/');
                        name.push_str(&path_part(component)?);
                    }
                    add(name, file.required(b"length")?.integer()?)?;
                }
            }
            _ => return Err("ambiguous torrent file layout".into()),
        }
        let mut seen = BTreeSet::new();
        for file in &files {
            if !seen.insert(file.relative_path.to_lowercase()) {
                return Err("duplicate torrent path".into());
            }
        }
        for file in &seen {
            if file
                .match_indices('/')
                .any(|(i, _)| seen.contains(&file[..i]))
            {
                return Err("torrent path is both file and directory".into());
            }
        }
        let pieces = info.required(b"pieces")?.bytes()?;
        if total == 0 || pieces.len() as u64 != total.div_ceil(piece_size) * 20 {
            return Err("invalid torrent piece list".into());
        }
        let hashes = pieces.as_chunks::<20>().0.to_vec();
        Ok(Self {
            files,
            piece_size,
            hashes,
            info_hash: hash.into(),
            metainfo_sha256,
            total,
            #[cfg(any(
                all(target_os = "linux", feature = "bundled-torrent-worker"),
                all(
                    target_os = "windows",
                    target_arch = "x86_64",
                    feature = "windows-torrent-worker"
                )
            ))]
            native_closed: raw.len() == info.encoded.len() + 8
                && raw.starts_with(b"d4:info")
                && raw.ends_with(b"e")
                && info.get(b"private").and_then(|node| node.integer().ok()) == Some(1),
            peer: source.peer(),
        })
    }

    #[cfg(any(
        all(target_os = "linux", feature = "bundled-torrent-worker"),
        all(
            target_os = "windows",
            target_arch = "x86_64",
            feature = "windows-torrent-worker"
        )
    ))]
    pub(crate) fn check_bundled_policy(&self) -> Result<(), String> {
        if !self.native_closed {
            return Err("The bundled torrent worker requires private v1 metainfo with only an info dictionary".into());
        }
        if !matches!(self.peer.ip(), std::net::IpAddr::V4(ip) if ip.is_loopback()) {
            return Err(
                "The bundled torrent worker requires an approved IPv4 loopback peer".into(),
            );
        }
        if self.total > super::jobs::BUNDLED_MAX_TORRENT_BYTES {
            return Err("The torrent exceeds the bundled worker's closed storage budget".into());
        }
        Ok(())
    }

    pub(crate) fn files(&self) -> &[TorrentFile] {
        &self.files
    }

    #[cfg(test)]
    pub(crate) fn download_file(
        &self,
        source: &ApprovedSource,
        index: usize,
        staging: &mut File,
        cancel: &AtomicBool,
        progress: impl FnMut(u64),
    ) -> Result<(), String> {
        self.download_file_checked(source, index, staging, cancel, || Ok(()), progress)
    }

    pub(crate) fn download_file_checked(
        &self,
        source: &ApprovedSource,
        index: usize,
        staging: &mut File,
        cancel: &AtomicBool,
        check_lease: impl Fn() -> Result<(), String>,
        mut progress: impl FnMut(u64),
    ) -> Result<(), String> {
        let check = || {
            if cancel.load(Ordering::Acquire) {
                return Err(CANCELLED.into());
            }
            source.check_current()?;
            check_lease()
        };
        check()?;
        if source.peer() != self.peer || source.metainfo_sha256() != self.metainfo_sha256 {
            return Err("transfer grant changed".into());
        }
        let file = self.files.get(index).ok_or("unknown torrent file")?;
        let evidence = source
            .file(index)
            .ok_or("selected file is absent from the source catalog")?;
        if evidence.bytes != file.length {
            return Err("selected file length does not match the catalog".into());
        }
        if file.length == 0 {
            return Err("empty file is not audio".into());
        }
        let _slot = TransferSlot::acquire(&check)?;
        let old_len = staging.metadata().map_err(|e| e.to_string())?.len();
        if old_len > file.length {
            return Err("staging exceeds selected file length".into());
        }
        let end = file.offset + file.length;
        let mut session = None;
        let mut whole_file = Sha256::new();
        let mut buf = vec![0; self.piece_size as usize];
        for i in file.offset / self.piece_size..end.div_ceil(self.piece_size) {
            check()?;
            let start = i * self.piece_size;
            let len = (self.total - start).min(self.piece_size);
            let low = file.offset.saturating_sub(start);
            let high = len.min(end - start);
            let pos = start + low - file.offset;
            let buffer = &mut buf[..len as usize];
            let checksum = self.hashes[i as usize];
            let existing = low == 0 && high == len && pos + len <= old_len;
            let mut verified = false;
            if existing {
                staging
                    .seek(SeekFrom::Start(pos))
                    .and_then(|_| staging.read_exact(buffer))
                    .map_err(|e| e.to_string())?;
                verified = Sha1::digest(&*buffer)[..] == checksum;
            }
            if !verified {
                if session.is_none() {
                    session = Some(peer::Peer::connect(self.peer, &self.info_hash, &check)?);
                }
                let session = session.as_mut().ok_or("missing torrent peer session")?;
                session.read_piece(i as u32, buffer, &check)?;
                check()?;
                if Sha1::digest(&*buffer)[..] != checksum {
                    return Err("torrent piece failed integrity check".into());
                }
                staging
                    .seek(SeekFrom::Start(pos))
                    .and_then(|_| staging.write_all(&buffer[low as usize..high as usize]))
                    .map_err(|e| e.to_string())?;
            }
            whole_file.update(&buffer[low as usize..high as usize]);
            progress(pos + high - low);
        }
        check()?;
        if format!("{:x}", whole_file.finalize()) != evidence.sha256 {
            return Err("selected file failed the catalog SHA-256 check".into());
        }
        staging.sync_data().map_err(|e| e.to_string())?;
        check()
    }
}

struct TransferSlot;
impl TransferSlot {
    fn acquire(check: &impl Fn() -> Result<(), String>) -> Result<Self, String> {
        let until = Instant::now() + Duration::from_secs(2);
        let mut running = RUNNING.lock().map_err(|_| "torrent limiter unavailable")?;
        loop {
            check()?;
            if *running < 2 {
                *running += 1;
                return Ok(Self);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("torrent transfer resource limit reached".into());
            }
            running = AVAILABLE
                .wait_timeout(running, left.min(Duration::from_millis(100)))
                .map_err(|_| "torrent limiter unavailable")?
                .0;
        }
    }
}
impl Drop for TransferSlot {
    fn drop(&mut self) {
        if let Ok(mut running) = RUNNING.lock() {
            *running -= 1;
            AVAILABLE.notify_one();
        }
    }
}

#[cfg(test)]
mod tests;
