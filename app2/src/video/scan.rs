use std::{
    borrow::Cow,
    collections::HashSet,
    fmt, fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use image::ImageFormat;
use sha2::{Digest, Sha256};

use crate::{model::video_file::is_video_file, tr, trf};

use super::{
    EpisodeId, ResumeKey, SeasonId, SourceId, TitleId, TitleKind, VideoId, file_resume_key,
};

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
    pub(crate) has_multiple_links: bool,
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
    poster_video_path: Option<PathBuf>,
    pub poster_uri: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct FolderScan {
    pub files: Vec<ScannedVideo>,
    pub(crate) coverage: Option<Vec<PathBuf>>,
    root: PathBuf,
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
    scan_selection(source, root, None, &AtomicBool::new(false))
}

pub(crate) fn scan_selection(
    source: &SourceId,
    root: &Path,
    changed: Option<&[PathBuf]>,
    cancelled: &AtomicBool,
) -> Result<FolderScan, ScanError> {
    let root = root.canonicalize().map_err(ScanError::RootUnavailable)?;
    if root.to_str().is_none() {
        return Err(ScanError::RootUnavailable(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr!("video.invalid-path"),
        )));
    }
    fs::read_dir(&root).map_err(ScanError::RootUnavailable)?;
    let coverage = changed.map(|paths| {
        let mut selected: Vec<PathBuf> = Vec::new();
        for path in paths {
            if !accepts_change(&root, path) {
                continue;
            }
            let scope = if is_poster(path) {
                path.parent().unwrap_or(&root)
            } else {
                path
            };
            if !selected.iter().any(|item| scope.starts_with(item)) {
                selected.retain(|item| !item.starts_with(scope));
                selected.push(scope.to_owned());
            }
        }
        selected
    });
    let mut pending: Vec<_> = match &coverage {
        Some(selected) => selected.iter().cloned().map(PendingPath::Changed).collect(),
        None => vec![PendingPath::Observed(root.clone())],
    };
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    while let Some(pending_path) = pending.pop() {
        check_cancelled(cancelled)?;
        let (path, may_be_missing) = match pending_path {
            PendingPath::Changed(path) => (path, true),
            PendingPath::Observed(path) => (path, false),
        };
        let metadata = match fs::symlink_metadata(&path) {
            Ok(value) => value,
            Err(error) if path == root => return Err(ScanError::RootUnavailable(error)),
            Err(error) if may_be_missing && error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if indirect(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            let canonical = path.canonicalize()?;
            if !canonical.starts_with(&root)
                || canonical.to_str().is_none()
                || !visited.insert(canonical)
            {
                continue;
            }
            let entries = fs::read_dir(&path).map_err(|error| {
                if path == root {
                    ScanError::RootUnavailable(error)
                } else {
                    error.into()
                }
            })?;
            for entry in entries {
                check_cancelled(cancelled)?;
                let entry = entry?;
                if visible_name(&entry.file_name()) {
                    pending.push(PendingPath::Observed(entry.path()));
                }
            }
        } else if metadata.is_file() && is_video_file(&path) {
            let canonical = path.canonicalize()?;
            if !canonical.starts_with(&root) {
                continue;
            }
            let Some(locator) = canonical.to_str() else {
                continue;
            };
            let video = scanned_video(source, &root, &canonical, locator)
                .ok_or_else(|| io::Error::other("video metadata unavailable"))?;
            files.push(video);
        }
    }
    fs::read_dir(&root).map_err(ScanError::RootUnavailable)?;
    files.sort_by(|left, right| left.locator.cmp(&right.locator));
    Ok(FolderScan {
        files,
        coverage,
        root,
    })
}

enum PendingPath {
    Changed(PathBuf),
    Observed(PathBuf),
}

pub(super) fn accepts_change(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|relative| {
        relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(name) if visible_name(name)))
    })
}

pub(super) fn visible_name(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|name| !name.starts_with('.'))
}

pub(crate) fn check_cancelled(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Acquire) {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        Ok(())
    }
}

pub(crate) fn indirect(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) fn is_poster(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            POSTER_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

fn scanned_video(
    source: &SourceId,
    root: &Path,
    path: &Path,
    locator: &str,
) -> Option<ScannedVideo> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let modified_nanos = modified
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let folders = parent_folders(path, root);
    let folder_names = folders.iter().map(String::as_str).collect::<Vec<_>>();
    let (parsed, has_title) = parse_local_name(path.file_stem()?.to_str()?, &folder_names);
    let (id, has_multiple_links) =
        super::file_identity::catalog_identity(source, path, &metadata, locator);
    let title_id = local_title_id(&parsed, has_title, &id);
    let (season_id, episode_id) = match (parsed.season, parsed.episode) {
        (Some(season), Some(episode)) => (
            Some(SeasonId::for_season(&title_id, season)),
            Some(EpisodeId::for_episode(&title_id, season, episode)),
        ),
        _ => (None, None),
    };
    let poster = poster_source(path, root);
    Some(ScannedVideo {
        id,
        has_multiple_links,
        title_id,
        season_id,
        episode_id,
        kind: parsed.kind,
        title: parsed.title,
        year: parsed.year,
        season: parsed.season,
        episode: parsed.episode,
        episode_name: parsed.episode_name,
        locator: locator.to_owned(),
        size_bytes: metadata.len(),
        modified_at_ms: u64::try_from(modified_nanos / 1_000_000).unwrap_or(u64::MAX),
        resume_key: file_resume_key(path, metadata.len(), modified_nanos),
        poster_video_path: poster.as_ref().map(|_| path.to_owned()),
        poster,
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

fn poster_candidates<'a>(path: &'a Path, root: &'a Path) -> impl Iterator<Item = PathBuf> + 'a {
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    path.ancestors()
        .skip(1)
        .take_while(move |directory| directory.starts_with(root))
        .enumerate()
        .flat_map(move |(level, directory)| {
            stem.filter(|_| level == 0)
                .into_iter()
                .chain(POSTER_NAMES)
                .flat_map(move |name| {
                    POSTER_EXTENSIONS
                        .into_iter()
                        .map(move |extension| directory.join(format!("{name}.{extension}")))
                })
        })
}

fn poster_source(path: &Path, root: &Path) -> Option<PathBuf> {
    poster_candidates(path, root).find(|candidate| {
        fs::symlink_metadata(candidate).is_ok_and(|metadata| metadata.file_type().is_file())
    })
}

pub fn cache_posters(scan: &mut FolderScan, cache_dir: &Path) -> io::Result<()> {
    cache_posters_cancellable(scan, cache_dir, &AtomicBool::new(false))
}

pub(crate) fn cache_posters_cancellable(
    scan: &mut FolderScan,
    cache_dir: &Path,
    cancelled: &AtomicBool,
) -> io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    for file in &mut scan.files {
        check_cancelled(cancelled)?;
        file.poster_uri = None;
        let video_path = file.poster_video_path.take();
        let Some(source) = file.poster.take() else {
            continue;
        };
        file.poster_uri = cache_local_poster(cache_dir, &source)?;
        if file.poster_uri.is_some() {
            continue;
        }
        let Some(video_path) = video_path else {
            continue;
        };
        for fallback in poster_candidates(&video_path, &scan.root) {
            check_cancelled(cancelled)?;
            if fallback != source {
                file.poster_uri = cache_local_poster(cache_dir, &fallback)?;
                if file.poster_uri.is_some() {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn cache_local_poster(cache_dir: &Path, source: &Path) -> io::Result<Option<String>> {
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let Some(expected) = poster_format(&extension) else {
        return Ok(None);
    };
    let Ok(metadata) = fs::symlink_metadata(source) else {
        return Ok(None);
    };
    if !metadata.file_type().is_file() || metadata.len() > MAX_POSTER_BYTES {
        return Ok(None);
    }
    let Ok(handle) = fs::File::open(source) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    if handle
        .take(MAX_POSTER_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Ok(None);
    }
    cache_poster_bytes(cache_dir, &bytes, &extension, expected)
}

pub(crate) fn cache_poster_bytes(
    cache_dir: &Path,
    bytes: &[u8],
    extension: &str,
    expected: ImageFormat,
) -> io::Result<Option<String>> {
    if bytes.is_empty()
        || bytes.len() as u64 > MAX_POSTER_BYTES
        || image::guess_format(bytes).ok() != Some(expected)
        || poster_format(extension) != Some(expected)
    {
        return Ok(None);
    }
    let Ok((width, height)) =
        image::ImageReader::with_format(Cursor::new(bytes), expected).into_dimensions()
    else {
        return Ok(None);
    };
    if width == 0
        || height == 0
        || width > MAX_POSTER_EDGE
        || height > MAX_POSTER_EDGE
        || u64::from(width) * u64::from(height) > 64_000_000
    {
        return Ok(None);
    }
    let key = format!("{:x}.{extension}", Sha256::digest(bytes));
    if !valid_poster_key(&key) {
        return Ok(None);
    }
    fs::create_dir_all(cache_dir)?;
    let target = cache_dir.join(&key);
    if !target.is_file() {
        use io::Write;
        let mut salt = [0; 8];
        getrandom::fill(&mut salt).map_err(|_| io::Error::other("poster cache unavailable"))?;
        let temp = cache_dir.join(format!("{key}.{}.tmp", u64::from_le_bytes(salt)));
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let result = file.write_all(bytes);
        drop(file);
        let result = result.and_then(|_| fs::rename(&temp, &target));
        if let Err(error) = result {
            let _ = fs::remove_file(temp);
            if !target.is_file() {
                return Err(error);
            }
        }
    }
    Ok(Some(format!("{POSTER_URI_PREFIX}{key}")))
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
    parse_local_name(stem, folders).0
}

fn parse_local_name(stem: &str, folders: &[&str]) -> (ParsedName, bool) {
    let parsed = parse_stem(stem);
    let folder = folders.iter().find_map(|folder| {
        if folder
            .trim()
            .strip_prefix(['S', 's'])
            .is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            return None;
        }
        let (title, year) = split_year(&without_frame_sizes(folder));
        title
            .filter(|title| is_usable_folder_title(title))
            .map(|title| (title, year))
    });
    let title = parsed
        .title
        .clone()
        .filter(|title| is_usable_stem_title(title))
        .or_else(|| folder.as_ref().map(|(title, _)| title.clone()));
    let has_title = title.is_some();
    (
        ParsedName {
            kind: parsed.kind,
            title: title.unwrap_or_else(|| tr!("video.library.untitled").to_owned()),
            year: parsed
                .year
                .or_else(|| folder.as_ref().and_then(|(_, year)| *year)),
            season: parsed.season,
            episode: parsed.episode,
            episode_name: parsed.episode_name,
        },
        has_title,
    )
}

fn local_title_id(parsed: &ParsedName, has_title: bool, file: &VideoId) -> TitleId {
    if has_title {
        TitleId::for_title(
            parsed.kind,
            &[&title_key(&parsed.title), &year_key(parsed.year)],
        )
    } else {
        TitleId::for_title(parsed.kind, &["local-untitled-file-v1", file.as_str()])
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
    let name = without_frame_sizes(stem);
    let stem = name.as_ref();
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

fn without_frame_sizes(name: &str) -> Cow<'_, str> {
    let mut previous = 0;
    let mut start = 0;
    let mut result = String::new();
    for (end, separator) in name
        .match_indices(|c: char| !c.is_alphanumeric())
        .chain(std::iter::once((name.len(), "")))
    {
        if is_frame_size(&name[start..end]) {
            result.push_str(&name[previous..start]);
            previous = end;
        }
        start = end + separator.len();
    }
    if previous == 0 {
        Cow::Borrowed(name)
    } else {
        result.push_str(&name[previous..]);
        Cow::Owned(result)
    }
}

fn is_frame_size(token: &str) -> bool {
    let Some((width, height)) = token.split_once(['x', 'X']) else {
        return false;
    };
    let landscape = |w: &str, h: &str| {
        matches!(
            (w, h),
            ("320", "240")
                | ("352", "240" | "288")
                | ("640", "360" | "480")
                | ("720", "480" | "576")
                | ("854", "480")
                | ("1280", "720")
                | ("1440", "1080")
                | ("1920", "1080")
                | ("2048", "1080")
                | ("2560", "1440")
                | ("3840", "2160")
                | ("4096", "2160")
                | ("7680", "4320")
        )
    };
    landscape(width, height) || landscape(height, width)
}

fn is_usable_stem_title(title: &str) -> bool {
    if !title.chars().any(char::is_alphabetic) {
        return false;
    }
    let (first, rest) = title.split_once(' ').unwrap_or((title, ""));
    let first = first.to_lowercase();
    if !GENERIC_FOLDERS.contains(&first.as_str()) {
        return true;
    }
    let numbered_season = matches!(first.as_str(), "season" | "сезон")
        && rest.bytes().all(|byte| byte.is_ascii_digit());
    !rest.is_empty() && !numbered_season
}

fn is_usable_folder_title(title: &str) -> bool {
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
