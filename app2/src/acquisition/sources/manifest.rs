use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::model::{ObjectKind, ObjectRef};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CatalogManifest {
    schema: u16,
    pub(super) catalog_id: String,
    pub(super) entries: Vec<SourceCandidate>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceCandidate {
    pub(crate) source_id: String,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: Option<String>,
    pub(crate) year: Option<u16>,
    pub(crate) edition: Option<String>,
    pub(crate) info_hash: String,
    pub(crate) metainfo_sha256: String,
    pub(crate) metainfo_file: String,
    pub(crate) magnet: Option<String>,
    pub(crate) peer: SocketAddr,
    pub(crate) rights: SourceGrant,
    pub(crate) files: Vec<FileEvidence>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceGrant {
    pub(crate) holder: String,
    pub(crate) reference: String,
    pub(crate) download: bool,
    pub(crate) redistribution: bool,
    pub(crate) whole_torrent: bool,
    pub(crate) valid_from_unix: Option<u64>,
    pub(crate) expires_unix: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileEvidence {
    pub(crate) title: Option<String>,
    pub(crate) index: usize,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    pub(crate) version: Option<String>,
    pub(crate) audio_format: Option<DeclaredAudioFormat>,
    pub(crate) provider_recording: Option<ObjectRef>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DeclaredAudioFormat {
    Flac,
    Wav,
    Aiff,
    Mp3,
    Aac,
    Opus,
    Vorbis,
}

impl DeclaredAudioFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::Mp3 => "mp3",
            Self::Aac => "aac",
            Self::Opus => "opus",
            Self::Vorbis => "ogg",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Flac => "FLAC",
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Opus => "Opus",
            Self::Vorbis => "Vorbis",
        }
    }

    pub(crate) fn lossless_container(self) -> bool {
        matches!(self, Self::Flac | Self::Wav | Self::Aiff)
    }
}

impl CatalogManifest {
    pub(super) fn decode(bytes: &[u8]) -> Result<Self, String> {
        Self::decode_with_peer_policy(bytes, |peer| {
            if peer.ip().is_loopback() && peer.port() != 0 {
                Ok(())
            } else {
                Err("Only a pinned numeric loopback peer with a nonzero port is allowed")
            }
        })
    }

    pub(super) fn decode_with_peer_policy(
        bytes: &[u8],
        check_peer: impl Fn(SocketAddr) -> Result<(), &'static str>,
    ) -> Result<Self, String> {
        let mut data: Self = serde_json::from_slice(bytes)
            .map_err(|e| format!("Invalid source catalog at {}:{}", e.line(), e.column()))?;
        if data.schema != 1 || !valid_id(&data.catalog_id) || data.entries.len() > 512 {
            return Err("Unsupported schema, invalid catalog ID, or too many sources".into());
        }
        let mut ids = HashSet::new();
        let mut hashes = HashSet::new();
        for entry in &mut data.entries {
            entry.validate()?;
            check_peer(entry.peer)?;
            if !ids.insert(&entry.source_id) || !hashes.insert(&entry.info_hash) {
                return Err("Duplicate source ID or torrent identity in catalog".into());
            }
        }
        Ok(data)
    }
}

impl SourceCandidate {
    fn validate(&mut self) -> Result<(), String> {
        if !valid_id(&self.source_id) || !text(&self.title, 512) || !text(&self.artist, 512) {
            return Err("Invalid source identity or display labels".into());
        }
        if self.album.as_deref().is_some_and(|value| !text(value, 512))
            || self
                .edition
                .as_deref()
                .is_some_and(|value| !text(value, 512))
            || self.year.is_some_and(|year| !(1..=9999).contains(&year))
        {
            return Err("Invalid release metadata".into());
        }
        if !valid_hex(&self.info_hash, 40)
            || !valid_sha256(&self.metainfo_sha256)
            || !torrent_basename(&self.metainfo_file)
        {
            return Err(
                "Expected a pinned v1 infohash, SHA-256 and local .torrent basename".into(),
            );
        }
        self.info_hash.make_ascii_lowercase();
        self.metainfo_sha256.make_ascii_lowercase();
        if self
            .magnet
            .as_ref()
            .is_some_and(|m| m != &format!("magnet:?xt=urn:btih:{}", self.info_hash))
        {
            return Err("Expected exactly the pinned v1 magnet with no extra parameters".into());
        }
        self.rights.validate()?;
        if self.files.is_empty() || self.files.len() > 256 {
            return Err("An explicit bounded list of verified audio files is required".into());
        }
        let mut indices = HashSet::new();
        for file in &mut self.files {
            if file.title.as_deref().is_some_and(|title| !text(title, 512))
                || file.index >= 256
                || !indices.insert(file.index)
                || file.bytes == 0
                || !valid_sha256(&file.sha256)
                || file.provider_recording.as_ref().is_some_and(|recording| {
                    recording.kind != ObjectKind::Track
                        || recording.provider.is_profile_scoped()
                        || !recording.is_valid()
                })
            {
                return Err("Invalid file evidence or duplicate file index".into());
            }
            if !matches!(
                file.version.as_deref(),
                None | Some("explicit" | "clean" | "unknown")
            ) {
                return Err("Unsupported recording version".into());
            }
            file.sha256.make_ascii_lowercase();
        }
        Ok(())
    }
}

impl SourceGrant {
    fn validate(&self) -> Result<(), String> {
        if !text(&self.holder, 256) || !text(&self.reference, 1024) {
            return Err(
                "The grant must identify its holder and a reviewable evidence reference".into(),
            );
        }
        if self
            .valid_from_unix
            .zip(self.expires_unix)
            .is_some_and(|(start, end)| end <= start)
        {
            return Err("Invalid grant validity interval".into());
        }
        Ok(())
    }

    pub(crate) fn check_current(&self) -> Result<(), String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "Cannot check rights without a valid local clock")?
            .as_secs();
        self.check_at(now)
    }

    pub(super) fn check_at(&self, now: u64) -> Result<(), String> {
        if !self.download || !self.redistribution || !self.whole_torrent {
            return Err(
                "Confirmed download and redistribution rights for the entire torrent are required"
                    .into(),
            );
        }
        if self.valid_from_unix.is_some_and(|start| now < start)
            || self.expires_unix.is_some_and(|end| now >= end)
        {
            return Err("The source grant is not currently valid".into());
        }
        Ok(())
    }
}

pub(super) fn valid_sha256(value: &str) -> bool {
    valid_hex(value, 64)
}

fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn torrent_basename(value: &str) -> bool {
    let Some(stem) = value.strip_suffix(".torrent") else {
        return false;
    };
    if !valid_id(stem) {
        return false;
    }
    let upper = stem.to_ascii_uppercase();
    !matches!(upper.as_str(), "AUX" | "CON" | "NUL" | "PRN")
        && !((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}
