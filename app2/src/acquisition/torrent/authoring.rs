use std::{
    fs::{self, File},
    io::{BufReader, Read, Seek},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use lofty::{
    config::ParseOptions,
    file::{FileType, TaggedFileExt},
    probe::Probe,
    tag::Accessor,
};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use sha2::Sha256;

use super::{MAX_META, TorrentManifest, bencode};
use crate::acquisition::{
    err,
    sources::{DeclaredAudioFormat, SourceCatalog, read_local_file},
};

pub(crate) struct ExportedCatalog {
    pub(crate) directory: PathBuf,
    pub(crate) pin: String,
}

pub(crate) fn export_owned_catalog(
    torrent_path: &Path,
    originals: &Path,
    destination: &Path,
    peer: SocketAddr,
    rights_holder: &str,
    confirmed: bool,
    stop: &AtomicBool,
) -> Result<ExportedCatalog, String> {
    if !confirmed {
        return Err("Confirm your right to download and distribute the whole torrent".into());
    }
    let rights_holder = label(Some(rights_holder)).ok_or("Enter the rights holder")?;
    let raw = read_local_file(torrent_path, MAX_META)?;
    let root = bencode::decode(&raw)?;
    let info = root.required(b"info")?;
    let sealed = [b"d4:info".as_slice(), info.encoded, b"e"].concat();
    let torrent = TorrentManifest::inspect(&sealed, peer)?;
    torrent.check_bundled_policy()?;
    let originals = originals.canonicalize().map_err(err)?;
    let (release, artist, files) = inspect_originals(&torrent, &originals, stop)?;
    let hash = torrent.info_hash_hex();
    let manifest = serde_json::to_vec_pretty(&json!({
        "schema": 1,
        "catalog_id": format!("owned-{hash}"),
        "entries": [{
            "source_id": hash,
            "title": release,
            "album": release,
            "artist": artist.as_deref().unwrap_or(rights_holder),
            "info_hash": hash,
            "metainfo_sha256": torrent.metainfo_sha256,
            "metainfo_file": "album.torrent",
            "magnet": format!("magnet:?xt=urn:btih:{hash}"),
            "peer": peer,
            "files": files,
            "rights": {
                "holder": rights_holder,
                "reference": "owner:reviewed-original-files",
                "download": true, "redistribution": true, "whole_torrent": true
            }
        }]
    }))
    .map_err(err)?;
    let review = SourceCatalog::parse(&manifest)?;
    check_stop(stop)?;
    let output = tempfile::Builder::new()
        .prefix("mediadeka-source-")
        .tempdir_in(destination)
        .map_err(err)?;
    fs::write(output.path().join("album.torrent"), sealed).map_err(err)?;
    fs::write(output.path().join("catalog.json"), manifest).map_err(err)?;
    check_stop(stop)?;
    Ok(ExportedCatalog {
        directory: output.keep(),
        pin: review.digest().to_owned(),
    })
}

fn inspect_originals(
    torrent: &TorrentManifest,
    originals: &Path,
    stop: &AtomicBool,
) -> Result<(String, Option<String>, Vec<Value>), String> {
    let mut buffer = vec![0; torrent.piece_size as usize];
    let mut piece = 0;
    let mut offset = 0;
    let mut files = Vec::new();
    let mut release = None;
    let mut artist = None;
    for item in &torrent.files {
        check_stop(stop)?;
        let path = originals.join(&item.relative_path);
        let named = fs::symlink_metadata(&path).map_err(err)?;
        if !named.is_file() || path.canonicalize().map_err(err)? != path {
            return Err("Expected every torrent file at its original relative path".into());
        }
        let mut file = File::open(&path).map_err(err)?;
        if !file
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == item.length)
        {
            return Err("A source file differs from the torrent's declared length".into());
        }
        let mut remaining = item.length;
        let mut digest = Sha256::new();
        while remaining != 0 {
            check_stop(stop)?;
            let count = remaining.min((buffer.len() - offset) as u64) as usize;
            let window = &mut buffer[offset..offset + count];
            file.read_exact(window).map_err(err)?;
            digest.update(window);
            remaining -= count as u64;
            offset += count;
            if offset == buffer.len() {
                verify_piece(torrent, piece, &buffer)?;
                piece += 1;
                offset = 0;
            }
        }
        if item.length == 0 {
            continue;
        }
        file.rewind().map_err(err)?;
        let probe = Probe::new(BufReader::new(&file))
            .guess_file_type()
            .map_err(err)?;
        let Some(format) = probe.file_type().and_then(audio_format) else {
            continue;
        };
        let audio = probe
            .options(
                ParseOptions::new()
                    .read_cover_art(false)
                    .read_properties(false),
            )
            .read()
            .map_err(err)?;
        let tag = audio.primary_tag();
        let title = tag.and_then(Accessor::title);
        let album = tag.and_then(Accessor::album);
        let performer = tag.and_then(Accessor::artist);
        release = release.or_else(|| label(album.as_deref()).map(str::to_owned));
        artist = artist.or_else(|| label(performer.as_deref()).map(str::to_owned));
        files.push(json!({
            "index": item.index,
            "title": label(title.as_deref()).or_else(|| path.file_stem().and_then(|name| name.to_str())),
            "bytes": item.length,
            "sha256": format!("{:x}", digest.finalize()),
            "audio_format": format,
        }));
    }
    if offset != 0 {
        verify_piece(torrent, piece, &buffer[..offset])?;
    }
    if files.is_empty() {
        return Err("There are no supported audio originals in this torrent".into());
    }
    let release = release.unwrap_or_else(|| {
        torrent.files[0]
            .relative_path
            .split('/')
            .next()
            .unwrap_or_default()
            .into()
    });
    Ok((release, artist, files))
}

fn verify_piece(torrent: &TorrentManifest, piece: usize, bytes: &[u8]) -> Result<(), String> {
    let digest: [u8; 20] = Sha1::digest(bytes).into();
    if torrent.hashes.get(piece) != Some(&digest) {
        return Err("The original files do not match the torrent's piece hashes".into());
    }
    Ok(())
}

fn check_stop(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Acquire) {
        return Err("Source export was cancelled".into());
    }
    Ok(())
}

fn label(value: Option<&str>) -> Option<&str> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control))
}

fn audio_format(kind: FileType) -> Option<DeclaredAudioFormat> {
    Some(match kind {
        FileType::Flac => DeclaredAudioFormat::Flac,
        FileType::Wav => DeclaredAudioFormat::Wav,
        FileType::Aiff => DeclaredAudioFormat::Aiff,
        FileType::Mpeg => DeclaredAudioFormat::Mp3,
        FileType::Aac => DeclaredAudioFormat::Aac,
        FileType::Opus => DeclaredAudioFormat::Opus,
        FileType::Vorbis => DeclaredAudioFormat::Vorbis,
        _ => return None,
    })
}
