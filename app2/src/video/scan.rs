use std::{
    collections::HashSet,
    fmt, fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use image::ImageFormat;
use sha2::{Digest, Sha256};

use crate::{tr, trf};

use super::{
    EpisodeId, ResumeKey, SeasonId, SourceId, TitleId, TitleKind, VideoId, file_resume_key,
};

const VIDEO_EXTENSIONS: [&str; 10] = [
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "wmv", "ts", "m2ts", "flv",
];

const RELEASE_TAGS: [&str; 13] = [
    "2160p", "1080p", "720p", "480p", "4k", "bluray", "brrip", "webrip", "webdl", "web-dl", "x264",
    "x265", "hevc",
];

const GENERIC_FOLDERS: [&str; 20] = [
    "season",
    "сезон",
    "series",
    "сериалы",
    "tv",
    "shows",
    "show",
    "video",
    "videos",
    "видео",
    "movie",
    "movies",
    "фильмы",
    "кино",
    "films",
    "downloads",
    "загрузки",
    "media",
    "медиа",
    "медиатека",
];

const POSTER_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

const POSTER_NAMES: [&str; 3] = ["poster", "folder", "cover"];

const MAX_POSTER_BYTES: u64 = 8 * 1024 * 1024;

const MAX_POSTER_EDGE: u32 = 12_000;

pub const POSTER_URI_PREFIX: &str = "video-poster://";

pub fn valid_poster_key(key: &str) -> bool {
    let Some((hash, extension)) = key.split_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && POSTER_EXTENSIONS.contains(&extension)
}

fn poster_format(extension: &str) -> Option<ImageFormat> {
    match extension {
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "png" => Some(ImageFormat::Png),
        "webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedName {
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u16>,
    pub episode: Option<u16>,
    pub episode_name: String,
}

#[derive(Clone, Debug)]
pub struct ScannedVideo {
    pub id: VideoId,
    pub title_id: TitleId,
    pub season_id: Option<SeasonId>,
    pub episode_id: Option<EpisodeId>,
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u16>,
    pub episode: Option<u16>,
    pub episode_name: String,
    pub locator: String,
    pub size_bytes: u64,
    pub modified_at_ms: u64,
    pub resume_key: ResumeKey,
    pub poster: Option<PathBuf>,
    pub poster_uri: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct FolderScan {
    pub files: Vec<ScannedVideo>,
}

#[derive(Debug)]
pub enum ScanError {
    RootUnavailable(io::Error),
    Io(io::Error),
}

impl ScanError {
    pub fn is_root_unavailable(&self) -> bool {
        matches!(self, Self::RootUnavailable(_))
    }
}

impl fmt::Display for ScanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootUnavailable(error) | Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ScanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RootUnavailable(error) | Self::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for ScanError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn scan_folder(source: &SourceId, root: &Path) -> Result<FolderScan, ScanError> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if directory != root => {
                let _ = error;
                continue;
            }
            Err(error) => return Err(ScanError::RootUnavailable(error)),
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
                continue;
            }
            if !kind.is_file() || !is_video(&entry.path()) {
                continue;
            }
            if let Some(video) = scanned_video(source, root, &entry.path()) {
                files.push(video);
            }
        }
    }
    files.sort_by(|left, right| left.locator.cmp(&right.locator));
    Ok(FolderScan { files })
}

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            VIDEO_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn scanned_video(source: &SourceId, root: &Path, path: &Path) -> Option<ScannedVideo> {
    let canonical = fs::canonicalize(path).ok()?;
    let metadata = fs::metadata(&canonical).ok()?;
    let modified = metadata.modified().ok()?;
    let modified_nanos = modified.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let locator = canonical.to_string_lossy().into_owned();
    let folders = parent_folders(path, root);
    let folder_names = folders.iter().map(String::as_str).collect::<Vec<_>>();
    let parsed = parse_name_with_folders(path.file_stem()?.to_str()?, &folder_names);
    let title_id = TitleId::for_title(
        parsed.kind,
        &[&title_key(&parsed.title), &year_key(parsed.year)],
    );
    let (season_id, episode_id) = match (parsed.season, parsed.episode) {
        (Some(season), Some(episode)) => (
            Some(SeasonId::for_season(&title_id, season)),
            Some(EpisodeId::for_episode(&title_id, season, episode)),
        ),
        _ => (None, None),
    };
    Some(ScannedVideo {
        id: VideoId::for_video(source, &locator),
        title_id,
        season_id,
        episode_id,
        kind: parsed.kind,
        title: parsed.title,
        year: parsed.year,
        season: parsed.season,
        episode: parsed.episode,
        episode_name: parsed.episode_name,
        locator,
        size_bytes: metadata.len(),
        modified_at_ms: u64::try_from(modified_nanos / 1_000_000).unwrap_or(u64::MAX),
        resume_key: file_resume_key(&canonical, metadata.len(), modified_nanos),
        poster: poster_source(path, root),
        poster_uri: None,
    })
}

fn parent_folders(path: &Path, root: &Path) -> Vec<String> {
    let mut folders = Vec::new();
    let mut current = path.parent();
    while let Some(directory) = current {
        if let Some(name) = directory.file_name().and_then(|name| name.to_str()) {
            folders.push(name.to_owned());
        }
        if directory == root || folders.len() >= 16 {
            break;
        }
        current = directory.parent();
    }
    folders
}

fn poster_candidate(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn poster_source(path: &Path, root: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_str()?;
    let mut directory = path.parent();
    let mut own_directory = true;
    while let Some(current) = directory {
        if own_directory {
            for extension in POSTER_EXTENSIONS {
                let candidate = current.join(format!("{stem}.{extension}"));
                if poster_candidate(&candidate) {
                    return Some(candidate);
                }
            }
        }
        for name in POSTER_NAMES {
            for extension in POSTER_EXTENSIONS {
                let candidate = current.join(format!("{name}.{extension}"));
                if poster_candidate(&candidate) {
                    return Some(candidate);
                }
            }
        }
        if current == root {
            break;
        }
        own_directory = false;
        directory = current.parent();
    }
    None
}

pub fn cache_posters(scan: &mut FolderScan, cache_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    for file in &mut scan.files {
        file.poster_uri = None;
        let Some(source) = file.poster.take() else {
            continue;
        };
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let Some(expected) = poster_format(&extension) else {
            continue;
        };
        let Ok(metadata) = fs::symlink_metadata(&source) else {
            continue;
        };
        if !metadata.file_type().is_file() || metadata.len() > MAX_POSTER_BYTES {
            continue;
        }
        let Ok(handle) = fs::File::open(&source) else {
            continue;
        };
        let mut bytes = Vec::new();
        if handle
            .take(MAX_POSTER_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.is_empty()
            || bytes.len() as u64 > MAX_POSTER_BYTES
        {
            continue;
        }
        let Ok(format) = image::guess_format(&bytes) else {
            continue;
        };
        if format != expected {
            continue;
        }
        let Ok(reader) = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format() else {
            continue;
        };
        let Ok((width, height)) = reader.into_dimensions() else {
            continue;
        };
        if width == 0
            || height == 0
            || width > MAX_POSTER_EDGE
            || height > MAX_POSTER_EDGE
            || u64::from(width) * u64::from(height) > 64_000_000
        {
            continue;
        }
        let mut digest = Sha256::new();
        digest.update(&bytes);
        let hash = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let key = format!("{hash}.{extension}");
        if !valid_poster_key(&key) {
            continue;
        }
        let target = cache_dir.join(&key);
        if !target.is_file() {
            let temporary = cache_dir.join(format!("{key}.tmp"));
            fs::write(&temporary, &bytes)?;
            fs::rename(&temporary, &target)?;
        }
        file.poster_uri = Some(format!("{POSTER_URI_PREFIX}{key}"));
    }
    Ok(())
}

pub fn prune_posters(cache_dir: &Path, keep: &[String]) -> io::Result<usize> {
    let keep = keep.iter().map(String::as_str).collect::<HashSet<&str>>();
    let mut removed = 0;
    let entries = match fs::read_dir(cache_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !valid_poster_key(name) || keep.contains(name) {
            continue;
        }
        if fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn parse_name(stem: &str) -> ParsedName {
    let parsed = parse_stem(stem);
    ParsedName {
        kind: parsed.kind,
        title: parsed.title.unwrap_or_else(|| stem.to_owned()),
        year: parsed.year,
        season: parsed.season,
        episode: parsed.episode,
        episode_name: parsed.episode_name,
    }
}

pub fn parse_name_with_folders(stem: &str, folders: &[&str]) -> ParsedName {
    let parsed = parse_stem(stem);
    let folder = folders.iter().find_map(|folder| {
        let (title, year) = split_year(folder);
        title
            .filter(|title| is_usable_title(title))
            .map(|title| (title, year))
    });
    let title = parsed
        .title
        .clone()
        .filter(|title| is_usable_title(title))
        .or_else(|| folder.as_ref().map(|(title, _)| title.clone()))
        .unwrap_or_else(|| tr!("video.library.untitled").to_owned());
    ParsedName {
        kind: parsed.kind,
        title,
        year: parsed
            .year
            .or_else(|| folder.as_ref().and_then(|(_, year)| *year)),
        season: parsed.season,
        episode: parsed.episode,
        episode_name: parsed.episode_name,
    }
}

struct ParsedStem {
    kind: TitleKind,
    title: Option<String>,
    year: Option<u16>,
    season: Option<u16>,
    episode: Option<u16>,
    episode_name: String,
}

fn parse_stem(stem: &str) -> ParsedStem {
    if let Some((title, season, episode, remainder)) = episode_marker(stem) {
        let (title, year) = split_year(&title);
        let fallback = trf!("video.episode-name", episode);
        let episode_name = clean(&remainder);
        return ParsedStem {
            kind: TitleKind::Series,
            title,
            year,
            season: Some(season),
            episode: Some(episode),
            episode_name: episode_name.unwrap_or(fallback),
        };
    }
    let (title, year) = split_year(stem);
    ParsedStem {
        kind: TitleKind::Movie,
        title,
        year,
        season: None,
        episode: None,
        episode_name: String::new(),
    }
}

fn is_usable_title(title: &str) -> bool {
    if !title.chars().any(char::is_alphabetic) {
        return false;
    }
    let first = title
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_lowercase();
    !GENERIC_FOLDERS.contains(&first.as_str())
}

fn episode_marker(stem: &str) -> Option<(String, u16, u16, String)> {
    let bytes = stem.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if matches!(bytes[index], b's' | b'S') {
            let mut cursor = index + 1;
            let season_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > season_start
                && cursor < bytes.len()
                && matches!(bytes[cursor], b'e' | b'E')
                && bytes.get(cursor + 1).is_some_and(u8::is_ascii_digit)
            {
                let season = stem[season_start..cursor].parse().ok()?;
                let episode_start = cursor + 1;
                let mut end = episode_start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let episode = stem[episode_start..end].parse().ok()?;
                return Some((
                    stem[..index].to_owned(),
                    season,
                    episode,
                    stem[end..].to_owned(),
                ));
            }
        }
        if bytes[index].is_ascii_digit() {
            let mut cursor = index;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > index
                && cursor + 1 < bytes.len()
                && matches!(bytes[cursor], b'x' | b'X')
                && bytes[cursor + 1].is_ascii_digit()
            {
                let season = stem[index..cursor].parse().ok()?;
                let episode_start = cursor + 1;
                let mut end = episode_start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let episode = stem[episode_start..end].parse().ok()?;
                return Some((
                    stem[..index].to_owned(),
                    season,
                    episode,
                    stem[end..].to_owned(),
                ));
            }
            index = cursor;
            continue;
        }
        index += 1;
    }
    None
}

fn split_year(value: &str) -> (Option<String>, Option<u16>) {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index + 4 <= bytes.len() {
        if bytes[index].is_ascii_digit() {
            let mut end = index;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end - index == 4
                && let Ok(year) = value[index..end].parse::<u16>()
                && (1870..=2200).contains(&year)
            {
                let mut title = String::with_capacity(value.len());
                title.push_str(&value[..index]);
                title.push(' ');
                title.push_str(&value[end..]);
                return (clean(&title).or_else(|| clean(value)), Some(year));
            }
            index = end;
            continue;
        }
        index += 1;
    }
    (clean(value), None)
}

fn clean(value: &str) -> Option<String> {
    let words = value
        .split(|character: char| !(character.is_alphanumeric() || character == '\''))
        .filter(|word| !word.is_empty())
        .filter(|word| !RELEASE_TAGS.contains(&word.to_ascii_lowercase().as_str()))
        .collect::<Vec<_>>();
    let result = words.join(" ");
    (!result.is_empty()).then_some(result)
}

fn title_key(title: &str) -> String {
    title.to_lowercase()
}

fn year_key(year: Option<u16>) -> String {
    year.map_or_else(String::new, |year| year.to_string())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}
