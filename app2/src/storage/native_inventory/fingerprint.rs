use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use sha2::{Digest, Sha256};

use super::{Result, StoreError};

pub(super) fn read(path: &Path, expected: &str, cancel: &AtomicBool) -> Result<Option<String>> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() || super::stamp::handle(&f)?.0 != expected {
        return Ok(None);
    }
    let size = meta.len();
    let mut header = [0; 12];
    let (kind, spans) = if size >= 12 {
        f.read_exact(&mut header)?;
        if header.starts_with(b"RIFF") && &header[8..] == b"WAVE" {
            (b"wave".as_slice(), wave(&mut f, size)?)
        } else if header.starts_with(b"fLaC") {
            (b"flac".as_slice(), flac(&mut f, size)?)
        } else if path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("mp3"))
        {
            (b"mp3".as_slice(), mpeg(&mut f, size, &header)?)
        } else {
            (b"file".as_slice(), None)
        }
    } else {
        (b"file".as_slice(), None)
    };
    let (domain, spans) =
        spans.map_or_else(|| (b"file".as_slice(), vec![(0, size)]), |s| (kind, s));
    let mut hash = Sha256::new();
    hash.update(domain);
    let mut buf = [0; 32 * 1024];
    for (offset, mut len) in spans {
        f.seek(SeekFrom::Start(offset))?;
        hash.update(len.to_le_bytes());
        while len > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(StoreError::ImportCancelled);
            }
            let n = len.min(buf.len() as u64) as usize;
            f.read_exact(&mut buf[..n])?;
            hash.update(&buf[..n]);
            len -= n as u64;
        }
    }
    Ok(
        (super::stamp::handle(&f)?.0 == expected && super::stamp::path(path)?.0 == expected)
            .then(|| format!("{:x}", hash.finalize())),
    )
}

type Ranges = io::Result<Option<Vec<(u64, u64)>>>;

fn wave(f: &mut File, size: u64) -> Ranges {
    let mut cursor = 12;
    let mut fmt = None;
    let mut data = None;
    while cursor + 8 <= size {
        f.seek(SeekFrom::Start(cursor))?;
        let mut h = [0; 8];
        f.read_exact(&mut h)?;
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
        cursor += 8;
        if len > size - cursor {
            return Ok(None);
        }
        match &h[..4] {
            b"fmt " if fmt.is_none() && len >= 16 => fmt = Some((cursor, len)),
            b"data" if data.is_none() && len > 0 => data = Some((cursor, len)),
            b"LIST" | b"ID3 " | b"id3 " | b"JUNK" | b"bext" | b"PAD " => (),
            _ => return Ok(None),
        }
        cursor += len + (len % 2);
    }
    Ok(fmt.zip(data).map(|(f, d)| vec![f, d]))
}

fn flac(f: &mut File, size: u64) -> Ranges {
    let mut cursor = 4;
    let mut info = None;
    while cursor + 4 <= size {
        f.seek(SeekFrom::Start(cursor))?;
        let mut h = [0; 4];
        f.read_exact(&mut h)?;
        let len = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
        cursor += 4;
        if len > size - cursor {
            return Ok(None);
        }
        if h[0] & 127 == 0 {
            if info.is_some() || len != 34 {
                return Ok(None);
            }
            info = Some((cursor, len));
        }
        cursor += len;
        if h[0] & 128 != 0 {
            return Ok(info
                .filter(|_| cursor < size)
                .map(|i| vec![i, (cursor, size - cursor)]));
        }
    }
    Ok(None)
}

fn mpeg(f: &mut File, size: u64, h: &[u8; 12]) -> Ranges {
    let mut start = 0;
    if &h[..3] == b"ID3" {
        if !(2..=4).contains(&h[3]) || h[6..10].iter().any(|b| *b >= 128) {
            return Ok(None);
        }
        start = 10
            + h[6..10]
                .iter()
                .fold(0u64, |acc, &b| acc * 128 + u64::from(b));
        if h[3] == 4 && h[5] & 16 != 0 {
            start += 10;
        }
    }
    let mut end = size;
    if size >= 128 {
        f.seek(SeekFrom::Start(size - 128))?;
        let mut tag = [0; 3];
        f.read_exact(&mut tag)?;
        if &tag == b"TAG" {
            end -= 128;
        }
    }
    if start + 2 > end {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(start))?;
    let mut sync = [0; 2];
    f.read_exact(&mut sync)?;
    Ok((sync[0] == 255 && sync[1] & 224 == 224).then(|| vec![(start, end - start)]))
}
