pub(crate) mod selection;

#[cfg(test)]
mod tests;

use std::{
    fs::{self, File},
    io::{BufReader, Read, Seek},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use lofty::{
    config::{ParseOptions, ParsingMode},
    file::{AudioFile, FileType},
    probe::Probe,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ContentVersion {
    Explicit,
    Clean,
    #[default]
    Unknown,
}

impl ContentVersion {
    pub(super) fn manifest_value(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Clean => "clean",
            Self::Unknown => "unknown",
        }
    }

    pub(crate) fn from_manifest(value: Option<&str>) -> Self {
        match value {
            Some("explicit") => Self::Explicit,
            Some("clean") => Self::Clean,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct VerifiedAudio {
    pub(crate) extension: &'static str,
    pub(crate) sha256: String,
    pub(crate) codec: String,
    pub(crate) bitrate_bps: Option<u32>,
    pub(crate) sample_rate_hz: u32,
    pub(crate) bit_depth: Option<u8>,
    pub(crate) duration_ms: u64,
    pub(crate) version: ContentVersion,
    pub(crate) suspected_lossy_source: bool,
}

struct Header {
    container: FileType,
    bitrate_bps: Option<u32>,
    sample_rate_hz: u32,
    bit_depth: Option<u8>,
    duration: Duration,
}

pub(crate) fn verify(
    path: &Path,
    pcm_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    version: ContentVersion,
    cancelled: &AtomicBool,
) -> Result<VerifiedAudio, String> {
    let (header, sha256) = inspect(path, expected_size, expected_sha256, cancelled)?;
    let audio =
        crate::playback::validate_acquired_audio(path, pcm_path, header.duration, cancelled)?;
    let extension = match (header.container, audio.codec.as_str()) {
        (FileType::Flac, "flac") => "flac",
        (FileType::Wav, codec) if codec.starts_with("pcm_") => "wav",
        (FileType::Aiff, codec) if codec.starts_with("pcm_") => "aiff",
        (FileType::Mpeg, "mp3") => "mp3",
        (FileType::Aac, "aac") => "aac",
        (FileType::Opus, "opus") => "opus",
        (FileType::Vorbis, "vorbis") => "ogg",
        _ => return Err("Контейнер и декодированный кодек несовместимы для импорта.".into()),
    };
    if audio.sample_rate_hz != header.sample_rate_hz {
        return Err("Частота декодированного звука отличается от данных контейнера.".into());
    }
    let lossless_encoding =
        selection::Encoding::from_decode(&audio.codec) == selection::Encoding::Lossless;
    Ok(VerifiedAudio {
        extension,
        sha256,
        suspected_lossy_source: lossless_encoding && !audio.rank().0,
        codec: audio.codec,
        bitrate_bps: audio.bitrate_bps.or(header.bitrate_bps),
        sample_rate_hz: header.sample_rate_hz,
        bit_depth: header.bit_depth,
        duration_ms: header.duration.as_millis() as u64,
        version,
    })
}

fn inspect(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancelled: &AtomicBool,
) -> Result<(Header, String), String> {
    if !(1..=MAX_FILE_BYTES).contains(&expected_size)
        || expected_sha256.len() != 64
        || !expected_sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Недопустимый размер или SHA-256 в подтверждённом манифесте.".into());
    }
    let io_error = |e| format!("Не удалось проверить полученный файл: {e}");
    let meta = fs::symlink_metadata(path).map_err(io_error)?;
    if !path.is_absolute() || !meta.file_type().is_file() || meta.len() != expected_size {
        return Err("Файл в staging недоступен или имеет неожиданный размер.".into());
    }
    let mut file = File::open(path).map_err(io_error)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut read = 0;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("Проверка загрузки отменена.".into());
        }
        let n = file.read(&mut buffer).map_err(io_error)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > expected_size {
            return Err("Размер загрузки изменился.".into());
        }
        digest.update(&buffer[..n]);
    }
    let sha256 = format!("{:x}", digest.finalize());
    if read != expected_size || !sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err("SHA-256 или размер загрузки не соответствует манифесту.".into());
    }
    file.rewind().map_err(io_error)?;
    let probe = Probe::new(BufReader::new(file))
        .options(
            ParseOptions::new()
                .read_tags(false)
                .read_cover_art(false)
                .parsing_mode(ParsingMode::Strict),
        )
        .guess_file_type()
        .map_err(io_error)?;
    let container = match probe.file_type() {
        Some(
            t @ (FileType::Flac
            | FileType::Wav
            | FileType::Aiff
            | FileType::Mpeg
            | FileType::Aac
            | FileType::Opus
            | FileType::Vorbis),
        ) => t,
        _ => return Err("Фактический формат аудиофайла не поддерживается для загрузки.".into()),
    };
    let parsed = probe
        .read()
        .map_err(|error| format!("Не удалось прочитать аудиоконтейнер: {error}"))?;
    let properties = parsed.properties();
    let sample_rate_hz = properties
        .sample_rate()
        .filter(|rate| *rate > 0)
        .ok_or("Контейнер не подтверждает частоту аудио.")?;
    let duration = properties.duration();
    if duration.is_zero() {
        return Err("Контейнер не подтверждает длительность аудио.".into());
    }
    Ok((
        Header {
            container,
            bitrate_bps: properties
                .audio_bitrate()
                .filter(|&b| b > 0)
                .and_then(|b| b.checked_mul(1000)),
            sample_rate_hz,
            bit_depth: properties.bit_depth().filter(|&depth| depth > 0),
            duration,
        },
        sha256,
    ))
}
